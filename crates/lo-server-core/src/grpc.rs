//! gRPC data-plane service over the v1 transfer frames.
//!
//! The streaming RPC is a transport adapter over the durable transfer session
//! operations: every DATA frame goes through `Server::post_frame`, ACK reads the
//! durable session, and FINISH completes it. HTTP/2 stream flow control and a
//! bounded event queue provide backpressure; session state remains resumable
//! after stream cancellation because partial frames are already committed.

use crate::server::{ApiError, HttpRequest, Server, MAX_GRPC_FRAME_PAYLOAD};
use lo_contracts_generated::data_plane::{
    DataPlaneEvent, DataPlaneEventEventType, TransferFrame as ProtoTransferFrame,
    TransferFrameFrameType,
};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use tonic::codegen::{BoxFuture, BoxStream};
use tonic::metadata::MetadataValue;
use tonic::{Request, Response, Status, Streaming};

const MAX_OBJECT_BYTES: u64 = 64 * 1024 * 1024;
const MAX_COMPRESSION_RATIO: u64 = 100;
const PROTOCOL_VERSION: u32 = 1;

/// Server streaming gRPC service trait for `lo.data.v1.LoDataPlane`.
#[tonic::async_trait]
pub trait LoDataPlane: Send + Sync + 'static {
    async fn transfer(
        &self,
        request: Request<Streaming<ProtoTransferFrame>>,
    ) -> Result<Response<BoxStream<DataPlaneEvent>>, Status>;
}

#[derive(Clone)]
pub struct GrpcDataPlane {
    server: Arc<Server>,
    event_counter: Arc<AtomicU64>,
}

impl GrpcDataPlane {
    pub fn new(server: Arc<Server>) -> Self {
        Self {
            server,
            event_counter: Arc::new(AtomicU64::new(1)),
        }
    }

    fn next_event_id(&self) -> String {
        format!(
            "grpc-{}",
            self.event_counter.fetch_add(1, Ordering::Relaxed)
        )
    }
}

fn api_error_to_status(err: ApiError) -> Status {
    let code = match err.status {
        400 => tonic::Code::InvalidArgument,
        401 => tonic::Code::Unauthenticated,
        403 => tonic::Code::PermissionDenied,
        404 => tonic::Code::NotFound,
        409 => tonic::Code::Aborted,
        413 | 429 => tonic::Code::ResourceExhausted,
        503 => tonic::Code::Unavailable,
        500..=599 => tonic::Code::Internal,
        _ => tonic::Code::Unknown,
    };
    let mut status = Status::new(code, err.message);
    if let Ok(v) = MetadataValue::try_from(err.code) {
        status.metadata_mut().insert("x-lo-error-code", v);
    }
    status
}

fn auth_request(method: &str, path: &str, token: &str) -> HttpRequest {
    HttpRequest::new(method, path).with_header("authorization", &format!("Bearer {token}"))
}

fn is_hex_64(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| b.is_ascii_hexdigit())
}

fn validate_common(frame: &ProtoTransferFrame) -> Result<(), Status> {
    if frame.protocol_version != PROTOCOL_VERSION {
        return Err(Status::invalid_argument(format!(
            "unsupported protocol_version {}",
            frame.protocol_version
        )));
    }
    if frame.payload.len() > MAX_GRPC_FRAME_PAYLOAD {
        return Err(Status::invalid_argument("frame payload exceeds 64 KiB"));
    }
    if frame.payload_length as usize != frame.payload.len() {
        return Err(Status::invalid_argument(
            "payload_length does not match payload",
        ));
    }
    if frame.frame_id == 0 || frame.sequence_no == 0 {
        return Err(Status::invalid_argument(
            "frame_id and sequence_no must be >= 1",
        ));
    }
    if frame.operation_id.is_empty() || frame.session_id.is_empty() {
        return Err(Status::invalid_argument(
            "operation_id and session_id required",
        ));
    }
    Ok(())
}

fn validate_data(frame: &ProtoTransferFrame) -> Result<(), Status> {
    if frame.object_id.is_empty() || frame.total_size == 0 || frame.total_size > MAX_OBJECT_BYTES {
        return Err(Status::invalid_argument(
            "object_id required and total_size must be in 1..=64 MiB",
        ));
    }
    if frame.offset > frame.total_size
        || frame.offset.saturating_add(frame.payload.len() as u64) > frame.total_size
    {
        return Err(Status::invalid_argument("offset outside object bounds"));
    }
    if !is_hex_64(&frame.content_hash) {
        return Err(Status::invalid_argument(
            "content_hash must be 64 hex chars",
        ));
    }
    match frame.compression.as_str() {
        "" | "none" => {
            if frame.declared_uncompressed_len != frame.payload.len() as u64 {
                return Err(Status::invalid_argument("declared length mismatch"));
            }
        }
        "zstd-raw" => {
            let declared = frame.declared_uncompressed_len;
            let payload_len = (frame.payload.len() as u64).max(1);
            if declared > MAX_OBJECT_BYTES
                || declared > MAX_GRPC_FRAME_PAYLOAD as u64 * MAX_COMPRESSION_RATIO
                || (frame.payload.len() > 0 && declared / payload_len > MAX_COMPRESSION_RATIO)
                || declared > frame.total_size
            {
                return Err(Status::invalid_argument(
                    "compression ratio or declared length exceeds limits",
                ));
            }
        }
        other => {
            return Err(Status::invalid_argument(format!(
                "unsupported compression {other}"
            )))
        }
    }
    Ok(())
}

impl GrpcDataPlane {
    fn event(
        &self,
        event_type: DataPlaneEventEventType,
        session_id: &str,
        sequence_no: u64,
        content_hash: &str,
        payload: Vec<u8>,
    ) -> DataPlaneEvent {
        DataPlaneEvent {
            protocol_version: PROTOCOL_VERSION,
            event_id: self.next_event_id(),
            session_id: session_id.to_string(),
            sequence_no,
            event_type: event_type as i32,
            content_hash: content_hash.to_string(),
            payload,
        }
    }

    fn process_frame(
        &self,
        token: &str,
        frame: ProtoTransferFrame,
    ) -> Result<(DataPlaneEvent, bool), Status> {
        validate_common(&frame)?;
        let frame_type = TransferFrameFrameType::try_from(frame.frame_type)
            .map_err(|_| Status::invalid_argument("unknown frame_type"))?;
        match frame_type {
            TransferFrameFrameType::Data => validate_data(&frame)?,
            TransferFrameFrameType::Ack | TransferFrameFrameType::Finish => {}
            TransferFrameFrameType::FrameTypeUnspecified => {
                return Err(Status::invalid_argument("frame_type required"))
            }
        }
        self.server
            .grpc_check_operation(token, &frame.session_id, &frame.operation_id)
            .map_err(api_error_to_status)?;
        let sid = frame.session_id.as_str();
        match frame_type {
            TransferFrameFrameType::Data => {
                let req = auth_request(
                    "POST",
                    &format!("/v1/transfer/sessions/{sid}/frames"),
                    token,
                )
                .with_header("x-frame-id", &frame.frame_id.to_string())
                .with_header("x-sequence-no", &frame.sequence_no.to_string())
                .with_header("x-object-id", &frame.object_id)
                .with_header("x-sha256", &frame.content_hash)
                .with_body(frame.payload.clone());
                let resp = self
                    .server
                    .post_frame(&req, sid)
                    .map_err(api_error_to_status)?;
                if resp.status != 200 {
                    return Err(Status::internal(format!(
                        "unexpected transfer frame status {}",
                        resp.status
                    )));
                }
                Ok((
                    self.event(
                        DataPlaneEventEventType::FrameAck,
                        sid,
                        frame.sequence_no,
                        &frame.content_hash,
                        resp.body,
                    ),
                    false,
                ))
            }
            TransferFrameFrameType::Ack => {
                let req = auth_request("GET", &format!("/v1/transfer/sessions/{sid}"), token);
                let resp = self
                    .server
                    .get_transfer_session(&req, sid)
                    .map_err(api_error_to_status)?;
                Ok((
                    self.event(
                        DataPlaneEventEventType::SessionState,
                        sid,
                        frame.sequence_no,
                        &frame.content_hash,
                        resp.body,
                    ),
                    false,
                ))
            }
            TransferFrameFrameType::Finish => {
                let req = auth_request(
                    "POST",
                    &format!("/v1/transfer/sessions/{sid}/complete"),
                    token,
                )
                .with_body(b"{}".to_vec());
                let resp = self
                    .server
                    .complete_transfer(&req, sid)
                    .map_err(api_error_to_status)?;
                Ok((
                    self.event(
                        DataPlaneEventEventType::SessionFinished,
                        sid,
                        frame.sequence_no,
                        &frame.content_hash,
                        resp.body,
                    ),
                    true,
                ))
            }
            TransferFrameFrameType::FrameTypeUnspecified => unreachable!(),
        }
    }
}

#[tonic::async_trait]
impl LoDataPlane for GrpcDataPlane {
    async fn transfer(
        &self,
        request: Request<Streaming<ProtoTransferFrame>>,
    ) -> Result<Response<BoxStream<DataPlaneEvent>>, Status> {
        let token = request
            .metadata()
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| {
                v.strip_prefix("Bearer ")
                    .or_else(|| v.strip_prefix("bearer "))
            })
            .map(str::to_string)
            .ok_or_else(|| Status::unauthenticated("authorization bearer metadata required"))?;
        let mut inbound = request.into_inner();
        let (tx, rx) = tokio::sync::mpsc::channel::<Result<DataPlaneEvent, Status>>(8);
        let service = self.clone();
        tokio::spawn(async move {
            loop {
                match inbound.message().await {
                    Ok(Some(frame)) => match service.process_frame(&token, frame) {
                        Ok((event, done)) => {
                            if tx.send(Ok(event)).await.is_err() || done {
                                break;
                            }
                        }
                        Err(status) => {
                            let _ = tx.send(Err(status)).await;
                            break;
                        }
                    },
                    Ok(None) => break,
                    Err(status) => {
                        let _ = tx.send(Err(status)).await;
                        break;
                    }
                }
            }
        });
        Ok(Response::new(Box::pin(
            tokio_stream::wrappers::ReceiverStream::new(rx),
        )))
    }
}

/// Tonic server wrapper for `LoDataPlane` (`lo.data.v1.LoDataPlane`).
#[derive(Debug)]
pub struct LoDataPlaneServer<T> {
    inner: Arc<T>,
    accept_compression_encodings: tonic::codegen::EnabledCompressionEncodings,
    send_compression_encodings: tonic::codegen::EnabledCompressionEncodings,
    max_decoding_message_size: Option<usize>,
    max_encoding_message_size: Option<usize>,
}

impl<T> LoDataPlaneServer<T> {
    pub fn new(inner: T) -> Self {
        Self::from_arc(Arc::new(inner))
    }
    pub fn from_arc(inner: Arc<T>) -> Self {
        Self {
            inner,
            accept_compression_encodings: Default::default(),
            send_compression_encodings: Default::default(),
            max_decoding_message_size: None,
            max_encoding_message_size: None,
        }
    }
    pub fn max_decoding_message_size(mut self, limit: usize) -> Self {
        self.max_decoding_message_size = Some(limit);
        self
    }
    pub fn max_encoding_message_size(mut self, limit: usize) -> Self {
        self.max_encoding_message_size = Some(limit);
        self
    }
}

impl<T> Clone for LoDataPlaneServer<T> {
    fn clone(&self) -> Self {
        Self {
            inner: self.inner.clone(),
            accept_compression_encodings: self.accept_compression_encodings,
            send_compression_encodings: self.send_compression_encodings,
            max_decoding_message_size: self.max_decoding_message_size,
            max_encoding_message_size: self.max_encoding_message_size,
        }
    }
}

impl<T> tonic::server::NamedService for LoDataPlaneServer<T> {
    const NAME: &'static str = "lo.data.v1.LoDataPlane";
}

#[allow(non_camel_case_types)]
struct TransferSvc<T: LoDataPlane>(Arc<T>);

impl<T: LoDataPlane> tonic::server::StreamingService<ProtoTransferFrame> for TransferSvc<T> {
    type Response = DataPlaneEvent;
    type ResponseStream = BoxStream<DataPlaneEvent>;
    type Future = BoxFuture<Response<Self::ResponseStream>, Status>;

    fn call(&mut self, request: Request<Streaming<ProtoTransferFrame>>) -> Self::Future {
        let inner = Arc::clone(&self.0);
        Box::pin(async move { <T as LoDataPlane>::transfer(inner.as_ref(), request).await })
    }
}

impl<T, B> tonic::codegen::Service<tonic::codegen::http::Request<B>> for LoDataPlaneServer<T>
where
    T: LoDataPlane,
    B: tonic::codegen::Body + Send + 'static,
    B::Error: Into<tonic::codegen::StdError> + Send + 'static,
{
    type Response = tonic::codegen::http::Response<tonic::body::Body>;
    type Error = std::convert::Infallible;
    type Future = BoxFuture<Self::Response, Self::Error>;

    fn poll_ready(
        &mut self,
        _cx: &mut std::task::Context<'_>,
    ) -> std::task::Poll<Result<(), Self::Error>> {
        std::task::Poll::Ready(Ok(()))
    }

    fn call(&mut self, req: tonic::codegen::http::Request<B>) -> Self::Future {
        match req.uri().path() {
            "/lo.data.v1.LoDataPlane/Transfer" => {
                let inner = self.inner.clone();
                let max_decoding = self.max_decoding_message_size;
                let max_encoding = self.max_encoding_message_size;
                let accept = self.accept_compression_encodings;
                let send = self.send_compression_encodings;
                Box::pin(async move {
                    let mut grpc = tonic::server::Grpc::new(tonic_prost::ProstCodec::default())
                        .apply_compression_config(accept, send)
                        .apply_max_message_size_config(max_decoding, max_encoding);
                    let method = TransferSvc(inner);
                    let res = grpc.streaming(method, req).await;
                    Ok(res)
                })
            }
            _ => Box::pin(async move {
                let mut response =
                    tonic::codegen::http::Response::new(tonic::body::Body::default());
                let headers = response.headers_mut();
                headers.insert(
                    tonic::Status::GRPC_STATUS,
                    (tonic::Code::Unimplemented as i32).into(),
                );
                headers.insert(
                    tonic::codegen::http::header::CONTENT_TYPE,
                    tonic::metadata::GRPC_CONTENT_TYPE,
                );
                Ok(response)
            }),
        }
    }
}
