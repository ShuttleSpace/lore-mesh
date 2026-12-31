// S3-compatible object store client.
//
// Only the object operations the peer protocol needs are implemented:
// put, get, head and list. Every request is signed with AWS SigV4, which is
// what S3, Cloudflare R2, Alibaba OSS and Tencent COS all accept.

use crate::error::ObjectStoreError;
use crate::http::{self, Endpoint, Transport};
use crate::sigv4::{self, SignableRequest, Timestamp};
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::thread;
use std::time::Duration;

const SERVICE: &str = "s3";
const MAX_CLOCK_SKEW_SECONDS: i64 = 7 * 24 * 60 * 60;
const DEFAULT_MAX_ATTEMPTS: u32 = 4;
const DEFAULT_BASE_DELAY_MS: u64 = 200;
const DEFAULT_MAX_DELAY_MS: u64 = 5_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Provider {
    Aws,
    R2,
    Oss,
    Cos,
    Compatible,
}

impl Provider {
    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "aws" | "s3" => Some(Provider::Aws),
            "r2" | "cloudflare" | "cloudflarer2" | "cloudflare-r2" | "cloudflare_r2" | "cf-r2" => {
                Some(Provider::R2)
            }
            "oss" | "aliyun" => Some(Provider::Oss),
            "cos" | "tencent" => Some(Provider::Cos),
            "compatible" | "s3-compatible" | "custom" | "cloudnext" | "rustfs" => {
                Some(Provider::Compatible)
            }
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Provider::Aws => "aws",
            Provider::R2 => "r2",
            Provider::Oss => "oss",
            Provider::Cos => "cos",
            Provider::Compatible => "compatible",
        }
    }

    fn default_path_style(self) -> bool {
        matches!(self, Provider::R2 | Provider::Compatible)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Credentials {
    pub access_key_id: String,
    pub secret_access_key: String,
    pub session_token: Option<String>,
}

impl Credentials {
    pub fn new(access_key_id: impl Into<String>, secret_access_key: impl Into<String>) -> Self {
        Self {
            access_key_id: access_key_id.into(),
            secret_access_key: secret_access_key.into(),
            session_token: None,
        }
    }

    pub fn with_session_token(mut self, token: impl Into<String>) -> Self {
        self.session_token = Some(token.into());
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObjectInfo {
    pub key: String,
    pub size: u64,
    pub etag: Option<String>,
    pub content_sha256: Option<String>,
    pub last_modified: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObjectData {
    pub key: String,
    pub bytes: Vec<u8>,
    pub etag: Option<String>,
    pub content_sha256: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UploadedPart {
    pub part_number: u32,
    pub etag: String,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PutPrecondition {
    IfNoneMatchStar,
    IfMatch(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetryPolicy {
    /// Total attempts including the initial request.
    pub max_attempts: u32,
    pub base_delay_ms: u64,
    pub max_delay_ms: u64,
}

impl Default for RetryPolicy {
    fn default() -> Self {
        Self {
            max_attempts: DEFAULT_MAX_ATTEMPTS,
            base_delay_ms: DEFAULT_BASE_DELAY_MS,
            max_delay_ms: DEFAULT_MAX_DELAY_MS,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct S3Config {
    pub bucket: String,
    pub key_prefix: String,
    pub provider: Provider,
    pub region: String,
    pub endpoint: Option<String>,
    /// Optional browser-facing endpoint used when signing presigned URLs.
    /// Requests made by this client still use `endpoint`.
    pub presign_endpoint: Option<String>,
    pub path_style: Option<bool>,
    pub retry: RetryPolicy,
    pub credentials: Credentials,
}

impl S3Config {
    pub fn new(bucket: impl Into<String>, credentials: Credentials) -> Self {
        Self {
            bucket: bucket.into(),
            key_prefix: String::new(),
            provider: Provider::Compatible,
            region: "us-east-1".to_string(),
            endpoint: None,
            presign_endpoint: None,
            path_style: None,
            retry: RetryPolicy::default(),
            credentials,
        }
    }
}

pub struct S3Client {
    bucket: String,
    key_prefix: String,
    provider: Provider,
    region: String,
    endpoint: Endpoint,
    presign_endpoint: Endpoint,
    path_style: bool,
    credentials: Credentials,
    transport: Box<dyn Transport>,
    clock_offset_seconds: AtomicI64,
    retry_jitter_counter: AtomicU64,
    retry: RetryPolicy,
}

impl S3Client {
    pub fn new(config: S3Config) -> Result<Self, ObjectStoreError> {
        if config.bucket.trim().is_empty() {
            return Err(ObjectStoreError::InvalidConfig(
                "object store bucket must not be empty".to_string(),
            ));
        }
        if config.credentials.access_key_id.trim().is_empty()
            || config.credentials.secret_access_key.trim().is_empty()
        {
            return Err(ObjectStoreError::MissingCredentials);
        }
        let endpoint = match &config.endpoint {
            Some(url) => Endpoint::parse(url)?,
            None => default_endpoint(config.provider, &config.region)?,
        };
        let presign_endpoint = match &config.presign_endpoint {
            Some(url) => Endpoint::parse(url)?,
            None => endpoint.clone(),
        };
        let path_style = config
            .path_style
            .unwrap_or_else(|| config.provider.default_path_style());
        let mut retry = config.retry;
        retry.max_attempts = retry.max_attempts.max(1);
        if retry.max_delay_ms < retry.base_delay_ms {
            retry.max_delay_ms = retry.base_delay_ms;
        }
        Ok(Self {
            bucket: config.bucket,
            key_prefix: config.key_prefix.trim_matches('/').to_string(),
            provider: config.provider,
            region: config.region,
            endpoint: endpoint.clone(),
            presign_endpoint,
            path_style,
            credentials: config.credentials,
            transport: Box::new(http::TcpTransport::new(endpoint)),
            clock_offset_seconds: AtomicI64::new(0),
            retry_jitter_counter: AtomicU64::new(0),
            retry,
        })
    }

    /// Replace the byte transport. Used by tests and by hosts that provide
    /// their own network stack.
    pub fn with_transport(mut self, transport: Box<dyn Transport>) -> Self {
        self.transport = transport;
        self
    }

    pub fn provider(&self) -> Provider {
        self.provider
    }

    pub fn region(&self) -> &str {
        &self.region
    }

    pub fn bucket(&self) -> &str {
        &self.bucket
    }

    /// Build a SigV4 presigned URL for an object key with the current clock.
    pub fn presign_object_url(
        &self,
        method: &str,
        key: &str,
        expires_seconds: u64,
    ) -> Result<String, ObjectStoreError> {
        self.presign_object_url_at(method, key, expires_seconds, self.now_timestamp())
    }

    /// Build a SigV4 presigned URL using an explicit timestamp (for tests).
    pub fn presign_object_url_at(
        &self,
        method: &str,
        key: &str,
        expires_seconds: u64,
        timestamp: Timestamp,
    ) -> Result<String, ObjectStoreError> {
        let method = method.trim().to_ascii_uppercase();
        if method != "GET" && method != "PUT" {
            return Err(ObjectStoreError::InvalidConfig(
                "presign method must be GET or PUT".to_string(),
            ));
        }
        self.presign_query_url_at(&method, key, &[], expires_seconds, timestamp)
    }

    /// Build a presigned URL for one S3 multipart upload part.
    pub fn presign_multipart_part_url(
        &self,
        key: &str,
        upload_id: &str,
        part_number: u32,
        expires_seconds: u64,
    ) -> Result<String, ObjectStoreError> {
        self.presign_multipart_part_url_at(
            key,
            upload_id,
            part_number,
            expires_seconds,
            self.now_timestamp(),
        )
    }

    /// Build a presigned multipart part URL using an explicit timestamp.
    pub fn presign_multipart_part_url_at(
        &self,
        key: &str,
        upload_id: &str,
        part_number: u32,
        expires_seconds: u64,
        timestamp: Timestamp,
    ) -> Result<String, ObjectStoreError> {
        if upload_id.trim().is_empty() {
            return Err(ObjectStoreError::InvalidConfig(
                "multipart upload id must not be empty".to_string(),
            ));
        }
        if !(1..=10_000).contains(&part_number) {
            return Err(ObjectStoreError::InvalidConfig(
                "multipart part number must be between 1 and 10000".to_string(),
            ));
        }
        let query = vec![
            ("partNumber".to_string(), part_number.to_string()),
            ("uploadId".to_string(), upload_id.to_string()),
        ];
        self.presign_query_url_at("PUT", key, &query, expires_seconds, timestamp)
    }

    fn presign_query_url_at(
        &self,
        method: &str,
        key: &str,
        query: &[(String, String)],
        expires_seconds: u64,
        timestamp: Timestamp,
    ) -> Result<String, ObjectStoreError> {
        if expires_seconds == 0 || expires_seconds > 604_800 {
            return Err(ObjectStoreError::InvalidConfig(
                "presign expiry must be between 1 and 604800 seconds".to_string(),
            ));
        }
        let endpoint = &self.presign_endpoint;
        let host = self.host_for(endpoint);
        let authority = if endpoint.port == 80 || endpoint.port == 443 {
            host
        } else {
            format!("{host}:{}", endpoint.port)
        };
        let path = self.object_path_for(endpoint, key);
        let scope = sigv4::credential_scope(&timestamp, &self.region, SERVICE);
        let mut query = query.to_vec();
        query.extend([
            (
                "X-Amz-Algorithm".to_string(),
                "AWS4-HMAC-SHA256".to_string(),
            ),
            (
                "X-Amz-Credential".to_string(),
                format!("{}/{}", self.credentials.access_key_id, scope),
            ),
            ("X-Amz-Date".to_string(), timestamp.amz_date.clone()),
            ("X-Amz-Expires".to_string(), expires_seconds.to_string()),
            ("X-Amz-SignedHeaders".to_string(), "host".to_string()),
        ]);
        if let Some(token) = &self.credentials.session_token {
            query.push(("X-Amz-Security-Token".to_string(), token.clone()));
        }
        let canonical_query = sigv4::canonical_query(&query);
        let signable = SignableRequest {
            method: method.to_string(),
            canonical_uri: path.clone(),
            canonical_query: canonical_query.clone(),
            headers: vec![("host".to_string(), authority.clone())],
            payload_hash: "UNSIGNED-PAYLOAD".to_string(),
        };
        let (canonical, _signed_headers) = sigv4::canonical_request(&signable);
        let to_sign = sigv4::string_to_sign(&timestamp, &self.region, SERVICE, &canonical);
        let key = sigv4::signing_key(
            &self.credentials.secret_access_key,
            &timestamp,
            &self.region,
            SERVICE,
        );
        let signature = sigv4::hex(&sigv4::hmac_sha256(&key, to_sign.as_bytes()));
        Ok(format!(
            "{}://{}{}?{}&X-Amz-Signature={}",
            endpoint.scheme, authority, path, canonical_query, signature
        ))
    }

    fn full_key(&self, key: &str) -> String {
        let key = key.trim_start_matches('/');
        if self.key_prefix.is_empty() {
            key.to_string()
        } else {
            format!("{}/{}", self.key_prefix, key)
        }
    }

    /// Convert a bucket-relative key returned by list/get into the
    /// prefix-relative key accepted by presign and put/get methods.
    pub fn relative_key(&self, key: &str) -> String {
        let key = key.trim_start_matches('/');
        if self.key_prefix.is_empty() {
            key.to_string()
        } else {
            key.strip_prefix(&format!("{}/", self.key_prefix))
                .unwrap_or(key)
                .to_string()
        }
    }

    fn host_for(&self, endpoint: &Endpoint) -> String {
        if self.path_style {
            endpoint.host.clone()
        } else {
            format!("{}.{}", self.bucket, endpoint.host)
        }
    }

    fn object_path_for(&self, endpoint: &Endpoint, key: &str) -> String {
        let encoded = sigv4::encode_key_path(&self.full_key(key));
        let mut path = endpoint.base_path.clone();
        if self.path_style {
            path.push('/');
            path.push_str(&self.bucket);
            if !encoded.is_empty() {
                path.push('/');
                path.push_str(&encoded);
            }
            return path;
        }
        if path.is_empty() {
            path.push('/');
        } else if !path.ends_with('/') {
            path.push('/');
        }
        path.push_str(&encoded);
        path
    }

    fn object_path(&self, key: &str) -> String {
        self.object_path_for(&self.endpoint, key)
    }

    fn bucket_path_for(&self, endpoint: &Endpoint) -> String {
        let mut path = endpoint.base_path.clone();
        if self.path_style {
            path.push('/');
            path.push_str(&self.bucket);
        }
        if path.is_empty() {
            path.push('/');
        }
        path
    }

    fn bucket_path(&self) -> String {
        self.bucket_path_for(&self.endpoint)
    }

    fn execute(
        &self,
        method: &str,
        key: &str,
        query: &[(String, String)],
        body: &[u8],
        content_type: Option<&str>,
        metadata: &[(String, String)],
    ) -> Result<http::HttpResponse, ObjectStoreError> {
        self.execute_with_headers(
            method,
            key,
            query,
            body,
            content_type,
            metadata,
            &[],
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn execute_with_headers(
        &self,
        method: &str,
        key: &str,
        query: &[(String, String)],
        body: &[u8],
        content_type: Option<&str>,
        metadata: &[(String, String)],
        extra_headers: &[(&str, &str)],
    ) -> Result<http::HttpResponse, ObjectStoreError> {
        let path = self.object_path(key);
        self.send_signed_with_headers(
            method,
            &path,
            query,
            body,
            content_type,
            metadata,
            extra_headers,
        )
    }

    fn execute_bucket(
        &self,
        method: &str,
        query: &[(String, String)],
    ) -> Result<http::HttpResponse, ObjectStoreError> {
        let path = self.bucket_path();
        self.send_signed(method, &path, query, &[], None, &[])
    }

    fn send_signed(
        &self,
        method: &str,
        path: &str,
        query: &[(String, String)],
        body: &[u8],
        content_type: Option<&str>,
        metadata: &[(String, String)],
    ) -> Result<http::HttpResponse, ObjectStoreError> {
        self.send_signed_with_headers(method, path, query, body, content_type, metadata, &[])
    }

    #[allow(clippy::too_many_arguments)]
    fn send_signed_with_headers(
        &self,
        method: &str,
        path: &str,
        query: &[(String, String)],
        body: &[u8],
        content_type: Option<&str>,
        metadata: &[(String, String)],
        extra_headers: &[(&str, &str)],
    ) -> Result<http::HttpResponse, ObjectStoreError> {
        let host = self.host_for(&self.endpoint);
        let authority = if self.endpoint.port == 80 || self.endpoint.port == 443 {
            host
        } else {
            format!("{host}:{}", self.endpoint.port)
        };
        let canonical_query = sigv4::canonical_query(query);
        let payload_hash = sigv4::sha256_hex(body);
        let mut retried_clock_skew = false;
        let mut attempt = 1u32;
        loop {
            let timestamp = self.now_timestamp();
            let mut headers: Vec<(String, String)> = vec![
                ("host".to_string(), authority.clone()),
                ("x-amz-content-sha256".to_string(), payload_hash.clone()),
                ("x-amz-date".to_string(), timestamp.amz_date.clone()),
            ];
            if let Some(content_type) = content_type {
                headers.push(("content-type".to_string(), content_type.to_string()));
            }
            for (name, value) in metadata {
                headers.push((format!("x-amz-meta-{name}"), value.clone()));
            }
            for (name, value) in extra_headers {
                headers.push((name.to_ascii_lowercase(), (*value).to_string()));
            }
            if let Some(token) = &self.credentials.session_token {
                headers.push(("x-amz-security-token".to_string(), token.clone()));
            }

            let signable = SignableRequest {
                method: method.to_string(),
                canonical_uri: path.to_string(),
                canonical_query: canonical_query.clone(),
                headers: headers.clone(),
                payload_hash: payload_hash.clone(),
            };
            let authorization = sigv4::authorization_header(
                &self.credentials.access_key_id,
                &self.credentials.secret_access_key,
                &timestamp,
                &self.region,
                SERVICE,
                &signable,
            );
            headers.push(("authorization".to_string(), authorization));

            let request = http::build_request(method, path, &canonical_query, &headers, body);
            let raw = match self.transport.round_trip(&request) {
                Ok(raw) => raw,
                Err(ObjectStoreError::Transport(_))
                    if is_safe_retry_method(method) && attempt < self.retry.max_attempts =>
                {
                    self.wait_before_retry(attempt, &[]);
                    attempt += 1;
                    continue;
                }
                Err(error) => return Err(error),
            };
            let response = http::parse_response(&raw)?;
            if response.status < 400 {
                return Ok(response);
            }
            if response.status == 412 {
                return Err(ObjectStoreError::PreconditionFailed(format!(
                    "conditional request for {} lost its compare-and-swap race",
                    path
                )));
            }
            let response_text = String::from_utf8_lossy(&response.body);
            let code = xml_value(&response_text, "Code");
            let message = xml_value(&response_text, "Message").unwrap_or_default();
            if !retried_clock_skew
                && is_clock_skew_response(
                    response.status,
                    code.as_deref(),
                    &message,
                )
            {
                if let Some(server_epoch) =
                    response_server_time(&response.headers, &response_text)
                {
                    let local_now = sigv4::now_epoch_seconds() as i64;
                    let offset = server_epoch as i64 - local_now;
                    if offset.abs() <= MAX_CLOCK_SKEW_SECONDS {
                        self.clock_offset_seconds.store(offset, Ordering::Relaxed);
                        retried_clock_skew = true;
                        continue;
                    }
                }
            }
            if should_retry_response(method, response.status, code.as_deref())
                && attempt < self.retry.max_attempts
            {
                self.wait_before_retry(attempt, &response.headers);
                attempt += 1;
                continue;
            }
            return Err(status_error(response.status, &response.body));
        }
    }

    fn wait_before_retry(&self, attempt: u32, headers: &[(String, String)]) {
        let delay_ms = self.retry_delay_ms(attempt, headers);
        if delay_ms > 0 {
            thread::sleep(Duration::from_millis(delay_ms));
        }
    }

    fn retry_delay_ms(&self, attempt: u32, headers: &[(String, String)]) -> u64 {
        if let Some(retry_after) = retry_after_ms(headers, sigv4::now_epoch_seconds()) {
            return retry_after.min(self.retry.max_delay_ms);
        }
        let shift = attempt.saturating_sub(1).min(31);
        let ceiling = self
            .retry
            .base_delay_ms
            .saturating_mul(1u64 << shift)
            .min(self.retry.max_delay_ms);
        if ceiling <= 1 {
            return ceiling;
        }
        // Jitter in [50%, 100%] avoids synchronized retries from multiple replicas.
        let floor = ceiling / 2;
        let counter = self.retry_jitter_counter.fetch_add(1, Ordering::Relaxed) + 1;
        let mixed = counter
            .wrapping_mul(0x9E37_79B9_7F4A_7C15)
            .rotate_left((attempt % 63) + 1);
        floor + mixed % (ceiling - floor + 1)
    }

    fn now_timestamp(&self) -> Timestamp {
        let offset = self.clock_offset_seconds.load(Ordering::Relaxed);
        let now = sigv4::now_epoch_seconds() as i64;
        let adjusted = now.saturating_add(offset).max(0) as u64;
        Timestamp::from_epoch_seconds(adjusted)
    }

    pub fn put_object(
        &self,
        key: &str,
        body: &[u8],
        content_type: &str,
        metadata: &[(String, String)],
    ) -> Result<ObjectInfo, ObjectStoreError> {
        let response = self.execute("PUT", key, &[], body, Some(content_type), metadata)?;
        Ok(ObjectInfo {
            key: self.full_key(key),
            size: body.len() as u64,
            etag: header_value(&response.headers, "etag"),
            content_sha256: metadata
                .iter()
                .find(|(name, _)| name == "lore-mesh-content-sha256")
                .map(|(_, value)| value.clone()),
            last_modified: header_value(&response.headers, "last-modified"),
        })
    }

    pub fn put_object_conditional(
        &self,
        key: &str,
        body: &[u8],
        content_type: &str,
        metadata: &[(String, String)],
        precondition: &PutPrecondition,
    ) -> Result<ObjectInfo, ObjectStoreError> {
        let (header_name, precondition_value) = match precondition {
            PutPrecondition::IfNoneMatchStar => ("if-none-match", "*".to_string()),
            PutPrecondition::IfMatch(etag) => {
                if etag.trim().is_empty() {
                    return Err(ObjectStoreError::InvalidConfig(
                        "conditional put requires a non-empty ETag".to_string(),
                    ));
                }
                ("if-match", format!("\"{}\"", etag.trim_matches('"')))
            }
        };
        let response = self.execute_with_headers(
            "PUT",
            key,
            &[],
            body,
            Some(content_type),
            metadata,
            &[(header_name, &precondition_value)],
        )?;
        Ok(ObjectInfo {
            key: self.full_key(key),
            size: body.len() as u64,
            etag: header_value(&response.headers, "etag"),
            content_sha256: metadata
                .iter()
                .find(|(name, _)| name == "lore-mesh-content-sha256")
                .map(|(_, value)| value.clone()),
            last_modified: header_value(&response.headers, "last-modified"),
        })
    }

    pub fn get_object(&self, key: &str) -> Result<ObjectData, ObjectStoreError> {
        let response = self.execute("GET", key, &[], &[], None, &[])?;
        Ok(ObjectData {
            key: self.full_key(key),
            bytes: response.body,
            etag: header_value(&response.headers, "etag"),
            content_sha256: header_value(&response.headers, "x-amz-meta-lore-mesh-content-sha256")
                .map(|value| value.to_string()),
        })
    }

    /// Fetch an inclusive byte range. Used to inspect small bundle headers
    /// without buffering a large multipart object.
    pub fn get_object_range(
        &self,
        key: &str,
        start: u64,
        end_inclusive: u64,
    ) -> Result<ObjectData, ObjectStoreError> {
        if start > end_inclusive {
            return Err(ObjectStoreError::InvalidConfig(
                "range start must not exceed range end".to_string(),
            ));
        }
        let range = format!("bytes={start}-{end_inclusive}");
        let response = self.execute_with_headers(
            "GET",
            key,
            &[],
            &[],
            None,
            &[],
            &[("range", &range)],
        )?;
        let expected = (end_inclusive - start + 1) as usize;
        let mut bytes = response.body;
        if response.status == 200 && bytes.len() > expected {
            bytes.truncate(expected);
        }
        Ok(ObjectData {
            key: self.full_key(key),
            bytes,
            etag: header_value(&response.headers, "etag"),
            content_sha256: header_value(&response.headers, "x-amz-meta-lore-mesh-content-sha256")
                .map(|value| value.to_string()),
        })
    }

    pub fn head_object(&self, key: &str) -> Result<Option<ObjectInfo>, ObjectStoreError> {
        let response = match self.execute("HEAD", key, &[], &[], None, &[]) {
            Ok(response) => response,
            Err(ObjectStoreError::NotFound(_))
            | Err(ObjectStoreError::Status { status: 404, .. }) => return Ok(None),
            Err(other) => return Err(other),
        };
        let size = header_value(&response.headers, "content-length")
            .and_then(|value| value.parse::<u64>().ok())
            .unwrap_or(0);
        Ok(Some(ObjectInfo {
            key: self.full_key(key),
            size,
            etag: header_value(&response.headers, "etag"),
            content_sha256: header_value(&response.headers, "x-amz-meta-lore-mesh-content-sha256")
                .map(|value| value.to_string()),
            last_modified: header_value(&response.headers, "last-modified"),
        }))
    }

    pub fn list_objects(&self, prefix: &str) -> Result<Vec<ObjectInfo>, ObjectStoreError> {
        let mut out = Vec::new();
        let mut continuation: Option<String> = None;
        let mut seen_tokens = std::collections::HashSet::new();
        let prefix = if self.key_prefix.is_empty() {
            prefix.trim_start_matches('/').to_string()
        } else {
            format!("{}/{}", self.key_prefix, prefix.trim_start_matches('/'))
        };
        loop {
            let mut query = vec![
                ("list-type".to_string(), "2".to_string()),
                ("max-keys".to_string(), "1000".to_string()),
            ];
            if !prefix.is_empty() {
                query.push(("prefix".to_string(), prefix.to_string()));
            }
            if let Some(token) = &continuation {
                query.push(("continuation-token".to_string(), token.clone()));
            }
            let response = self.execute_bucket("GET", &query)?;
            let text = String::from_utf8_lossy(&response.body).to_string();
            out.extend(parse_list_entries(&text));
            let truncated = xml_value(&text, "IsTruncated")
                .map(|value| value.eq_ignore_ascii_case("true"))
                .unwrap_or(false);
            if !truncated {
                break;
            }
            match xml_value(&text, "NextContinuationToken") {
                Some(token) if !token.is_empty() => {
                    if !seen_tokens.insert(token.clone()) {
                        return Err(ObjectStoreError::Transport(
                            "ListObjectsV2 returned a repeated continuation token".to_string(),
                        ));
                    }
                    continuation = Some(token);
                }
                _ => {
                    return Err(ObjectStoreError::Transport(
                        "ListObjectsV2 response is truncated without NextContinuationToken"
                            .to_string(),
                    ));
                }
            }
        }
        Ok(out)
    }

    pub fn create_multipart_upload(
        &self,
        key: &str,
        content_type: &str,
        metadata: &[(String, String)],
    ) -> Result<String, ObjectStoreError> {
        let query = vec![("uploads".to_string(), String::new())];
        let response = self.execute(
            "POST",
            key,
            &query,
            &[],
            Some(content_type),
            metadata,
        )?;
        let body = String::from_utf8_lossy(&response.body);
        xml_value(&body, "UploadId")
            .or_else(|| xml_value(&body, "UploadID"))
            .filter(|value| !value.is_empty())
            .ok_or_else(|| {
                ObjectStoreError::Transport(
                    "CreateMultipartUpload response is missing UploadId".to_string(),
                )
            })
    }

    pub fn upload_part(
        &self,
        key: &str,
        upload_id: &str,
        part_number: u32,
        body: &[u8],
    ) -> Result<UploadedPart, ObjectStoreError> {
        if upload_id.trim().is_empty() {
            return Err(ObjectStoreError::InvalidConfig(
                "multipart upload id must not be empty".to_string(),
            ));
        }
        if !(1..=10_000).contains(&part_number) {
            return Err(ObjectStoreError::InvalidConfig(
                "multipart part number must be between 1 and 10000".to_string(),
            ));
        }
        let query = vec![
            ("partNumber".to_string(), part_number.to_string()),
            ("uploadId".to_string(), upload_id.to_string()),
        ];
        let response = self.execute(
            "PUT",
            key,
            &query,
            body,
            Some("application/octet-stream"),
            &[],
        )?;
        let etag = header_value(&response.headers, "etag").ok_or_else(|| {
            ObjectStoreError::Transport(format!(
                "UploadPart {part_number} response is missing ETag"
            ))
        })?;
        Ok(UploadedPart {
            part_number,
            etag: normalize_etag(&etag),
            size: body.len() as u64,
        })
    }

    pub fn list_multipart_parts(
        &self,
        key: &str,
        upload_id: &str,
    ) -> Result<Vec<UploadedPart>, ObjectStoreError> {
        if upload_id.trim().is_empty() {
            return Err(ObjectStoreError::InvalidConfig(
                "multipart upload id must not be empty".to_string(),
            ));
        }
        let mut out = Vec::new();
        let mut marker: Option<String> = None;
        loop {
            let mut query = vec![
                ("uploadId".to_string(), upload_id.to_string()),
                ("max-parts".to_string(), "1000".to_string()),
            ];
            if let Some(marker) = &marker {
                query.push(("part-number-marker".to_string(), marker.clone()));
            }
            let response = self.execute("GET", key, &query, &[], None, &[])?;
            let text = String::from_utf8_lossy(&response.body).to_string();
            out.extend(parse_parts(&text));
            let truncated = xml_value(&text, "IsTruncated")
                .map(|value| value.eq_ignore_ascii_case("true"))
                .unwrap_or(false);
            if !truncated {
                break;
            }
            match xml_value(&text, "NextPartNumberMarker") {
                Some(next) if !next.is_empty() => marker = Some(next),
                _ => break,
            }
        }
        out.sort_by_key(|part| part.part_number);
        out.dedup_by_key(|part| part.part_number);
        Ok(out)
    }

    pub fn complete_multipart_upload(
        &self,
        key: &str,
        upload_id: &str,
        parts: &[UploadedPart],
    ) -> Result<Option<String>, ObjectStoreError> {
        if upload_id.trim().is_empty() {
            return Err(ObjectStoreError::InvalidConfig(
                "multipart upload id must not be empty".to_string(),
            ));
        }
        if parts.is_empty() {
            return Err(ObjectStoreError::InvalidConfig(
                "multipart completion requires at least one part".to_string(),
            ));
        }
        let mut xml = String::from("<CompleteMultipartUpload>");
        for part in parts {
            xml.push_str("<Part><PartNumber>");
            xml.push_str(&part.part_number.to_string());
            xml.push_str("</PartNumber><ETag>");
            xml.push_str(&xml_escape(&format!(
                "\"{}\"",
                part.etag.trim_matches('"')
            )));
            xml.push_str("</ETag></Part>");
        }
        xml.push_str("</CompleteMultipartUpload>");
        let query = vec![("uploadId".to_string(), upload_id.to_string())];
        let response = self.execute(
            "POST",
            key,
            &query,
            xml.as_bytes(),
            Some("application/xml"),
            &[],
        )?;
        let text = String::from_utf8_lossy(&response.body);
        if text.contains("<Error>") {
            let code = xml_value(&text, "Code").unwrap_or_else(|| "Unknown".to_string());
            let message =
                xml_value(&text, "Message").unwrap_or_else(|| "multipart completion failed".into());
            return Err(ObjectStoreError::Status {
                status: response.status,
                code,
                message,
            });
        }
        Ok(header_value(&response.headers, "etag")
            .or_else(|| xml_value(&text, "ETag")))
    }

    pub fn abort_multipart_upload(
        &self,
        key: &str,
        upload_id: &str,
    ) -> Result<(), ObjectStoreError> {
        if upload_id.trim().is_empty() {
            return Err(ObjectStoreError::InvalidConfig(
                "multipart upload id must not be empty".to_string(),
            ));
        }
        let query = vec![("uploadId".to_string(), upload_id.to_string())];
        match self.execute("DELETE", key, &query, &[], None, &[]) {
            Ok(_) => Ok(()),
            Err(ObjectStoreError::NotFound(_)) => Ok(()),
            Err(ObjectStoreError::Status {
                status: 404,
                code,
                ..
            }) if code == "NoSuchUpload" => Ok(()),
            Err(error) => Err(error),
        }
    }
}

fn header_value(headers: &[(String, String)], name: &str) -> Option<String> {
    headers
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.trim_matches('"').to_string())
}

fn normalize_etag(value: &str) -> String {
    value.trim().trim_matches('"').to_string()
}

fn is_safe_retry_method(method: &str) -> bool {
    matches!(method.to_ascii_uppercase().as_str(), "GET" | "HEAD")
}

fn is_clock_skew_response(status: u16, code: Option<&str>, message: &str) -> bool {
    if status != 403 {
        return false;
    }
    let Some(code) = code else {
        return false;
    };
    if code.eq_ignore_ascii_case("RequestTimeTooSkewed") {
        return true;
    }
    let message = message.to_ascii_lowercase();
    let mentions_time = message.contains("request time")
        || message.contains("clock")
        || message.contains("time skew")
        || message.contains("time is too large");
    mentions_time
        && matches!(
            code,
            "SignatureDoesNotMatch" | "InvalidArgument" | "AccessDenied"
        )
}

fn is_throttled_response(status: u16, code: Option<&str>) -> bool {
    status == 429
        || matches!(
            code,
            Some(
                "SlowDown"
                    | "Throttling"
                    | "ThrottlingException"
                    | "TooManyRequests"
                    | "RequestLimitExceeded"
                    | "BandwidthLimitExceeded"
            )
        )
}

fn should_retry_response(method: &str, status: u16, code: Option<&str>) -> bool {
    if is_throttled_response(status, code) {
        return true;
    }
    if !is_safe_retry_method(method) {
        return false;
    }
    matches!(status, 408 | 500 | 502 | 503 | 504)
        || matches!(
            code,
            Some("InternalError" | "ServiceUnavailable" | "RequestTimeout")
        )
}

fn retry_after_ms(headers: &[(String, String)], now_epoch_seconds: u64) -> Option<u64> {
    let value = header_value(headers, "retry-after")
        .or_else(|| header_value(headers, "x-amz-retry-after"))?;
    if let Ok(seconds) = value.parse::<u64>() {
        return Some(seconds.saturating_mul(1000));
    }
    let at = sigv4::parse_http_date(&value)?;
    Some(at.saturating_sub(now_epoch_seconds).saturating_mul(1000))
}

fn response_server_time(headers: &[(String, String)], body: &str) -> Option<u64> {
    header_value(headers, "x-amz-date")
        .and_then(|value| parse_server_time(&value))
        .or_else(|| header_value(headers, "date").and_then(|value| parse_server_time(&value)))
        .or_else(|| xml_value(body, "ServerTime").and_then(|value| parse_server_time(&value)))
}

fn parse_server_time(value: &str) -> Option<u64> {
    sigv4::parse_amz_date(value)
        .or_else(|| sigv4::parse_http_date(value))
        .or_else(|| sigv4::parse_rfc3339_utc(value))
}

fn status_error(status: u16, body: &[u8]) -> ObjectStoreError {
    let text = String::from_utf8_lossy(body);
    let code = xml_value(&text, "Code").unwrap_or_else(|| "Unknown".to_string());
    let message = xml_value(&text, "Message").unwrap_or_else(|| text.trim().to_string());
    if status == 404 && (code == "NoSuchKey" || xml_value(&text, "Key").is_some()) {
        return ObjectStoreError::NotFound(xml_value(&text, "Key").unwrap_or(message));
    }
    ObjectStoreError::Status {
        status,
        code,
        message,
    }
}

fn xml_value(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&close)? + start;
    Some(xml[start..end].trim().to_string())
}

fn parse_list_entries(xml: &str) -> Vec<ObjectInfo> {
    let mut out = Vec::new();
    let mut cursor = 0usize;
    while let Some(start) = xml[cursor..].find("<Contents>") {
        let start = cursor + start;
        let end = match xml[start..].find("</Contents>") {
            Some(index) => start + index,
            None => break,
        };
        let entry = &xml[start..end];
        if let Some(key) = xml_value(entry, "Key") {
            let size = xml_value(entry, "Size")
                .and_then(|value| value.parse::<u64>().ok())
                .unwrap_or(0);
            out.push(ObjectInfo {
                key,
                size,
                etag: xml_value(entry, "ETag"),
                content_sha256: None,
                last_modified: xml_value(entry, "LastModified"),
            });
        }
        cursor = end;
    }
    out
}

fn parse_parts(xml: &str) -> Vec<UploadedPart> {
    let mut out = Vec::new();
    let mut cursor = 0usize;
    while let Some(start) = xml[cursor..].find("<Part>") {
        let start = cursor + start;
        let end = match xml[start..].find("</Part>") {
            Some(index) => start + index,
            None => break,
        };
        let entry = &xml[start..end];
        if let (Some(part_number), Some(etag)) = (
            xml_value(entry, "PartNumber").and_then(|value| value.parse::<u32>().ok()),
            xml_value(entry, "ETag"),
        ) {
            let size = xml_value(entry, "Size")
                .and_then(|value| value.parse::<u64>().ok())
                .unwrap_or(0);
            out.push(UploadedPart {
                part_number,
                etag: normalize_etag(&etag),
                size,
            });
        }
        cursor = end;
    }
    out
}

fn xml_escape(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn default_endpoint(provider: Provider, region: &str) -> Result<Endpoint, ObjectStoreError> {
    let host = match provider {
        Provider::Aws => format!("s3.{region}.amazonaws.com"),
        Provider::Oss => format!("{region}.aliyuncs.com"),
        Provider::Cos => format!("cos.{region}.myqcloud.com"),
        Provider::R2 | Provider::Compatible => {
            return Err(ObjectStoreError::InvalidConfig(format!(
                "provider {} requires an explicit endpoint (for example https://<account>.r2.cloudflarestorage.com)",
                provider.as_str()
            )))
        }
    };
    Ok(Endpoint {
        scheme: "https".to_string(),
        host,
        port: 443,
        base_path: String::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::sync::{Arc, Mutex};

    fn client(provider: Provider, endpoint: Option<&str>, path_style: Option<bool>) -> S3Client {
        let mut config = S3Config::new(
            "examplebucket",
            Credentials::new("test-access-key-id", "test-secret-access-key"),
        );
        config.provider = provider;
        config.region = "us-east-1".to_string();
        config.endpoint = endpoint.map(str::to_string);
        config.path_style = path_style;
        S3Client::new(config).expect("client config")
    }

    #[test]
    fn presign_get_matches_reference_signature() {
        let client = client(Provider::Aws, None, None);
        let timestamp = Timestamp::from_epoch_seconds(1_369_353_600);
        let url = client
            .presign_object_url_at("GET", "test.txt", 86_400, timestamp)
            .expect("presign");
        assert!(url.starts_with("https://examplebucket.s3.us-east-1.amazonaws.com/test.txt?"));
        assert!(url.contains("X-Amz-Algorithm=AWS4-HMAC-SHA256"));
        assert!(url.contains("X-Amz-Expires=86400"));
        assert!(url.contains("X-Amz-SignedHeaders=host"));
        assert!(url.ends_with(
            "&X-Amz-Signature=5740fc7d0418dc8a7382dee9aa1b316b1d3cad682b07ddc1e7566ba12a6d35e1"
        ));
    }

    #[test]
    fn provider_aliases_cover_requested_s3_compatible_providers() {
        assert_eq!(Provider::parse("cloudflare-r2"), Some(Provider::R2));
        assert_eq!(Provider::parse("Cloudflare_R2"), Some(Provider::R2));
        assert_eq!(Provider::parse("cloudnext"), Some(Provider::Compatible));
        assert_eq!(Provider::parse("rustfs"), Some(Provider::Compatible));
        assert_eq!(Provider::parse("oss"), Some(Provider::Oss));
        assert_eq!(Provider::parse("cos"), Some(Provider::Cos));
    }

    #[test]
    fn presign_put_supports_path_style_prefix_and_session_token() {
        let mut config = S3Config::new(
            "examplebucket",
            Credentials::new("test-access-key-id", "test-secret-access-key")
                .with_session_token("session-token"),
        );
        config.provider = Provider::Compatible;
        config.region = "us-east-1".to_string();
        config.endpoint = Some("http://127.0.0.1:9000".to_string());
        config.path_style = Some(true);
        config.key_prefix = "offline".to_string();
        let client = S3Client::new(config).expect("client config");
        let timestamp = Timestamp::from_epoch_seconds(1_369_353_600);
        let url = client
            .presign_object_url_at(
                "put",
                "lore-mesh/v1/wasm-repos/repo-1/replicas/replica-a/bundles/snap.lmb",
                900,
                timestamp,
            )
            .expect("presign");
        assert!(url.starts_with(
            "http://127.0.0.1:9000/examplebucket/offline/lore-mesh/v1/wasm-repos/repo-1/replicas/replica-a/bundles/snap.lmb?"
        ));
        assert!(url.contains("X-Amz-Expires=900"));
        assert!(url.contains("X-Amz-Security-Token=session-token"));
        assert!(url.contains("&X-Amz-Signature="));
    }

    #[test]
    fn presign_uses_public_endpoint_while_requests_use_internal_endpoint() {
        let mut config = S3Config::new(
            "examplebucket",
            Credentials::new("test-access-key-id", "test-secret-access-key"),
        );
        config.provider = Provider::Compatible;
        config.region = "us-east-1".to_string();
        config.endpoint = Some("http://127.0.0.1:19000".to_string());
        config.presign_endpoint = Some("https://loremesh-rustfs.orb.local".to_string());
        config.path_style = Some(true);
        config.key_prefix = "offline".to_string();
        let client = S3Client::new(config).expect("client config");
        let timestamp = Timestamp::from_epoch_seconds(1_369_353_600);
        let url = client
            .presign_object_url_at("PUT", "snap.lmb", 900, timestamp)
            .expect("presign");
        assert!(url.starts_with(
            "https://loremesh-rustfs.orb.local/examplebucket/offline/snap.lmb?"
        ));
        assert!(!url.contains("127.0.0.1"));
    }

    #[test]
    fn presign_rejects_invalid_method_and_expiry() {
        let client = client(Provider::Aws, None, None);
        let timestamp = Timestamp::from_epoch_seconds(1_369_353_600);
        assert!(matches!(
            client.presign_object_url_at("DELETE", "test.txt", 60, timestamp.clone()),
            Err(ObjectStoreError::InvalidConfig(_))
        ));
        assert!(matches!(
            client.presign_object_url_at("GET", "test.txt", 0, timestamp.clone()),
            Err(ObjectStoreError::InvalidConfig(_))
        ));
        assert!(matches!(
            client.presign_object_url_at("GET", "test.txt", 604_801, timestamp),
            Err(ObjectStoreError::InvalidConfig(_))
        ));
    }

    #[test]
    fn presign_uses_virtual_host_for_oss_and_cos_without_duplicate_bucket() {
        let mut oss_config = S3Config::new(
            "examplebucket",
            Credentials::new("test-access-key-id", "test-secret-access-key"),
        );
        oss_config.provider = Provider::Oss;
        oss_config.region = "oss-cn-hangzhou".to_string();
        let oss = S3Client::new(oss_config).expect("oss config");
        let timestamp = Timestamp::from_epoch_seconds(1_369_353_600);
        let oss_url = oss
            .presign_object_url_at("GET", "snap.lmb", 900, timestamp.clone())
            .expect("oss presign");
        assert!(oss_url.starts_with("https://examplebucket.oss-cn-hangzhou.aliyuncs.com/snap.lmb?"));
        assert!(!oss_url.contains("examplebucket.oss-cn-hangzhou.aliyuncs.com/examplebucket/"));

        let mut cos_config = S3Config::new(
            "examplebucket",
            Credentials::new("test-access-key-id", "test-secret-access-key"),
        );
        cos_config.provider = Provider::Cos;
        cos_config.region = "ap-guangzhou".to_string();
        let cos = S3Client::new(cos_config).expect("cos config");
        let cos_url = cos
            .presign_object_url_at("PUT", "snap.lmb", 900, timestamp)
            .expect("cos presign");
        assert!(
            cos_url.starts_with("https://examplebucket.cos.ap-guangzhou.myqcloud.com/snap.lmb?")
        );
    }

    struct RecordingTransport {
        requests: std::sync::Arc<std::sync::Mutex<Vec<String>>>,
        response: Vec<u8>,
    }

    impl Transport for RecordingTransport {
        fn round_trip(&self, request: &[u8]) -> Result<Vec<u8>, ObjectStoreError> {
            self.requests
                .lock()
                .expect("request log")
                .push(String::from_utf8_lossy(request).to_string());
            Ok(self.response.clone())
        }
    }

    fn xml_response(body: &str) -> Vec<u8> {
        format!(
            "HTTP/1.1 200 OK\r\ncontent-type: application/xml\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
            body.len(),
            body
        )
        .into_bytes()
    }

    fn status_response(status: u16, reason: &str, headers: &[(&str, &str)], body: &str) -> Vec<u8> {
        let mut response = format!("HTTP/1.1 {status} {reason}\r\n");
        for (name, value) in headers {
            response.push_str(&format!("{name}: {value}\r\n"));
        }
        response.push_str(&format!(
            "content-length: {}\r\nconnection: close\r\n\r\n{body}",
            body.len()
        ));
        response.into_bytes()
    }

    fn recording_client(
        provider: Provider,
        endpoint: Option<&str>,
        path_style: Option<bool>,
        key_prefix: &str,
        response: Vec<u8>,
    ) -> (S3Client, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
        let mut config = S3Config::new(
            "examplebucket",
            Credentials::new("test-access-key-id", "test-secret-access-key"),
        );
        config.provider = provider;
        config.region = "us-east-1".to_string();
        config.endpoint = endpoint.map(str::to_string);
        config.path_style = path_style;
        config.key_prefix = key_prefix.to_string();
        let requests = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let client = S3Client::new(config)
            .expect("client config")
            .with_transport(Box::new(RecordingTransport {
                requests: std::sync::Arc::clone(&requests),
                response,
            }));
        (client, requests)
    }

    struct SequenceTransport {
        responses: Mutex<VecDeque<Vec<u8>>>,
        requests: Arc<Mutex<Vec<String>>>,
    }

    impl Transport for SequenceTransport {
        fn round_trip(&self, request: &[u8]) -> Result<Vec<u8>, ObjectStoreError> {
            self.requests
                .lock()
                .expect("request log")
                .push(String::from_utf8_lossy(request).to_string());
            self.responses
                .lock()
                .expect("responses")
                .pop_front()
                .ok_or_else(|| ObjectStoreError::Transport("no response queued".into()))
        }
    }

    fn sequence_client(
        provider: Provider,
        endpoint: Option<&str>,
        path_style: Option<bool>,
        key_prefix: &str,
        responses: Vec<Vec<u8>>,
    ) -> (S3Client, Arc<Mutex<Vec<String>>>) {
        let mut config = S3Config::new(
            "examplebucket",
            Credentials::new("test-access-key-id", "test-secret-access-key"),
        );
        config.provider = provider;
        config.region = "us-east-1".to_string();
        config.endpoint = endpoint.map(str::to_string);
        config.path_style = path_style;
        config.key_prefix = key_prefix.to_string();
        config.retry = RetryPolicy {
            max_attempts: 4,
            base_delay_ms: 1,
            max_delay_ms: 2,
        };
        let requests = Arc::new(Mutex::new(Vec::new()));
        let client = S3Client::new(config)
            .expect("client config")
            .with_transport(Box::new(SequenceTransport {
                responses: Mutex::new(responses.into()),
                requests: Arc::clone(&requests),
            }));
        (client, requests)
    }

    fn request_x_amz_date(request: &str) -> String {
        request
            .lines()
            .find_map(|line| line.strip_prefix("x-amz-date: "))
            .unwrap_or("")
            .trim()
            .to_string()
    }

    #[test]
    fn list_objects_uses_bucket_path_and_parses_contents() {
        let body = "<?xml version=\"1.0\" encoding=\"UTF-8\"?><ListBucketResult xmlns=\"http://s3.amazonaws.com/doc/2006-03-01/\"><Contents><Key>prefix/lore-mesh/v1/repos/repo-1/replicas/replica-a/bundles/demo.lbundle</Key><Size>648</Size><ETag>&quot;abc&quot;</ETag></Contents><IsTruncated>false</IsTruncated></ListBucketResult>";
        let (client, requests) = recording_client(
            Provider::Compatible,
            Some("http://127.0.0.1:19000"),
            Some(true),
            "prefix",
            xml_response(body),
        );
        let entries = client
            .list_objects("lore-mesh/v1/repos/repo-1/replicas/replica-a/bundles/")
            .expect("list objects");
        assert_eq!(entries.len(), 1);
        assert_eq!(
            entries[0].key,
            "prefix/lore-mesh/v1/repos/repo-1/replicas/replica-a/bundles/demo.lbundle"
        );
        assert_eq!(entries[0].size, 648);
        let requests = requests.lock().expect("request log");
        let request_line = requests[0].lines().next().expect("request line");
        assert_eq!(
            request_line,
            "GET /examplebucket?list-type=2&max-keys=1000&prefix=prefix%2Flore-mesh%2Fv1%2Frepos%2Frepo-1%2Freplicas%2Freplica-a%2Fbundles%2F HTTP/1.1"
        );
    }

    #[test]
    fn list_objects_uses_root_path_for_virtual_hosted_buckets() {
        let body = "<ListBucketResult><IsTruncated>false</IsTruncated></ListBucketResult>";
        let (client, requests) =
            recording_client(Provider::Aws, None, None, "", xml_response(body));
        client.list_objects("repos/").expect("list objects");
        let requests = requests.lock().expect("request log");
        let request_line = requests[0].lines().next().expect("request line");
        assert_eq!(
            request_line,
            "GET /?list-type=2&max-keys=1000&prefix=repos%2F HTTP/1.1"
        );
    }

    #[test]
    fn list_objects_follows_continuation_tokens_beyond_one_thousand_objects() {
        let mut first_page = String::from("<ListBucketResult>");
        for index in 0..1000 {
            first_page.push_str(&format!(
                "<Contents><Key>prefix/object-{index:04}</Key><Size>1</Size><LastModified>2026-12-31T00:00:00.000Z</LastModified></Contents>"
            ));
        }
        first_page.push_str(
            "<IsTruncated>true</IsTruncated><NextContinuationToken>page-2-token</NextContinuationToken></ListBucketResult>",
        );
        let second_page = "<ListBucketResult><Contents><Key>prefix/object-1000</Key><Size>2</Size><LastModified>2026-12-31T00:00:01.000Z</LastModified></Contents><IsTruncated>false</IsTruncated></ListBucketResult>";
        let (client, requests) = sequence_client(
            Provider::Compatible,
            Some("http://127.0.0.1:19000"),
            Some(true),
            "",
            vec![xml_response(&first_page), xml_response(second_page)],
        );
        let entries = client.list_objects("prefix/").expect("list objects");
        assert_eq!(entries.len(), 1001);
        assert_eq!(
            entries[0].last_modified.as_deref(),
            Some("2026-12-31T00:00:00.000Z")
        );
        assert_eq!(entries[1000].key, "prefix/object-1000");
        assert_eq!(entries[1000].size, 2);
        let requests = requests.lock().expect("request log");
        assert_eq!(requests.len(), 2);
        let second_line = requests[1].lines().next().expect("request line");
        assert!(second_line.contains("continuation-token=page-2-token"));
        assert!(second_line.contains("list-type=2"));
    }

    #[test]
    fn list_objects_retries_transient_pages_and_honors_retry_after() {
        let first_page =
            "<ListBucketResult><Contents><Key>prefix/a</Key><Size>1</Size></Contents><IsTruncated>true</IsTruncated><NextContinuationToken>token-2</NextContinuationToken></ListBucketResult>";
        let second_page =
            "<ListBucketResult><Contents><Key>prefix/b</Key><Size>2</Size></Contents><IsTruncated>false</IsTruncated></ListBucketResult>";
        let throttled = status_response(
            503,
            "Service Unavailable",
            &[("retry-after", "0")],
            "<Error><Code>SlowDown</Code><Message>reduce request rate</Message></Error>",
        );
        let internal = status_response(
            500,
            "Internal Server Error",
            &[],
            "<Error><Code>InternalError</Code><Message>try again</Message></Error>",
        );
        let (client, requests) = sequence_client(
            Provider::Aws,
            None,
            None,
            "",
            vec![
                throttled,
                xml_response(first_page),
                internal,
                xml_response(second_page),
            ],
        );
        let entries = client.list_objects("prefix/").expect("list objects");
        assert_eq!(
            entries.iter().map(|entry| entry.key.as_str()).collect::<Vec<_>>(),
            vec!["prefix/a", "prefix/b"]
        );
        let requests = requests.lock().expect("request log");
        assert_eq!(requests.len(), 4);
        assert!(!requests[0].contains("continuation-token="));
        assert!(!requests[1].contains("continuation-token="));
        assert!(requests[2].contains("continuation-token=token-2"));
        assert!(requests[3].contains("continuation-token=token-2"));
    }

    #[test]
    fn list_objects_rejects_malformed_truncated_pages() {
        let repeated = "<ListBucketResult><IsTruncated>true</IsTruncated><NextContinuationToken>same</NextContinuationToken></ListBucketResult>";
        let (client, requests) = sequence_client(
            Provider::Compatible,
            Some("http://127.0.0.1:19000"),
            Some(true),
            "",
            vec![xml_response(repeated), xml_response(repeated)],
        );
        let error = client.list_objects("prefix/").expect_err("repeated token");
        assert!(error.message().contains("repeated continuation token"));
        assert_eq!(requests.lock().expect("request log").len(), 2);

        let first = "<ListBucketResult><IsTruncated>true</IsTruncated><NextContinuationToken>loop-a</NextContinuationToken></ListBucketResult>";
        let second = "<ListBucketResult><IsTruncated>true</IsTruncated><NextContinuationToken>loop-b</NextContinuationToken></ListBucketResult>";
        let (client, requests) = sequence_client(
            Provider::Compatible,
            Some("http://127.0.0.1:19000"),
            Some(true),
            "",
            vec![
                xml_response(first),
                xml_response(second),
                xml_response(first),
            ],
        );
        let error = client.list_objects("prefix/").expect_err("token cycle");
        assert!(error.message().contains("repeated continuation token"));
        assert_eq!(requests.lock().expect("request log").len(), 3);

        let missing =
            "<ListBucketResult><IsTruncated>true</IsTruncated></ListBucketResult>";
        let (client, _) = sequence_client(
            Provider::Compatible,
            Some("http://127.0.0.1:19000"),
            Some(true),
            "",
            vec![xml_response(missing)],
        );
        let error = client.list_objects("prefix/").expect_err("missing token");
        assert!(error.message().contains("without NextContinuationToken"));
    }

    #[test]
    fn clock_skew_retries_once_with_server_corrected_timestamp() {
        let server_epoch = sigv4::now_epoch_seconds() + 3600;
        let server_date = Timestamp::from_epoch_seconds(server_epoch).amz_date;
        let skew_body =
            "<Error><Code>RequestTimeTooSkewed</Code><Message>clock skew</Message></Error>";
        let first = format!(
            "HTTP/1.1 403 Forbidden\r\nx-amz-date: {server_date}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{skew_body}",
            skew_body.len()
        )
        .into_bytes();
        let second =
            b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\nok".to_vec();
        let (client, requests) = sequence_client(
            Provider::Compatible,
            Some("http://127.0.0.1:19000"),
            Some(true),
            "",
            vec![first, second],
        );
        let object = client.get_object("skew.txt").expect("retry after skew");
        assert_eq!(object.bytes, b"ok");
        let requests = requests.lock().expect("request log");
        assert_eq!(requests.len(), 2);
        let retried_epoch = sigv4::parse_amz_date(&request_x_amz_date(&requests[1]))
            .expect("retried amz date");
        assert!(retried_epoch.abs_diff(server_epoch) <= 2);
    }

    #[test]
    fn clock_skew_uses_provider_rfc3339_body_time_and_time_phrase_variants() {
        let server_time = "2026-12-31T00:00:00.000Z";
        let server_epoch = sigv4::parse_rfc3339_utc(server_time).expect("server time");
        let body = format!(
            "<Error><Code>RequestTimeTooSkewed</Code><Message>clock skew</Message><ServerTime>{server_time}</ServerTime></Error>"
        );
        let first = status_response(403, "Forbidden", &[], &body);
        let second =
            b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\nok".to_vec();
        let (client, requests) = sequence_client(
            Provider::Oss,
            Some("http://127.0.0.1:19000"),
            Some(true),
            "",
            vec![first, second],
        );
        client.get_object("skew.txt").expect("retry after body skew");
        let requests = requests.lock().expect("request log");
        assert_eq!(requests.len(), 2);
        let retried_epoch = sigv4::parse_amz_date(&request_x_amz_date(&requests[1]))
            .expect("retried amz date");
        assert!(retried_epoch.abs_diff(server_epoch) <= 2);
        drop(requests);

        let date_header = Timestamp::from_epoch_seconds(server_epoch).amz_date;
        let phrase = status_response(
            403,
            "Forbidden",
            &[("date", &date_header)],
            "<Error><Code>SignatureDoesNotMatch</Code><Message>The difference between the request time and the current time is too large.</Message></Error>",
        );
        let ok = b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\nok".to_vec();
        let (client, requests) = sequence_client(
            Provider::Cos,
            Some("http://127.0.0.1:19000"),
            Some(true),
            "",
            vec![phrase, ok],
        );
        client.get_object("skew.txt").expect("retry after phrase skew");
        assert_eq!(requests.lock().expect("request log").len(), 2);
    }

    #[test]
    fn throttled_writes_retry_but_ambiguous_write_failures_do_not() {
        let throttled = status_response(
            429,
            "Too Many Requests",
            &[("retry-after", "0")],
            "<Error><Code>TooManyRequests</Code><Message>slow down</Message></Error>",
        );
        let ok = b"HTTP/1.1 200 OK\r\netag: \"abc\"\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
            .to_vec();
        let (client, requests) = sequence_client(
            Provider::Aws,
            None,
            None,
            "",
            vec![throttled, ok],
        );
        client
            .put_object("write.txt", b"data", "text/plain", &[])
            .expect("throttled put retry");
        assert_eq!(requests.lock().expect("request log").len(), 2);

        let ambiguous = status_response(
            500,
            "Internal Server Error",
            &[],
            "<Error><Code>InternalError</Code><Message>outcome unknown</Message></Error>",
        );
        let (client, requests) = sequence_client(
            Provider::Aws,
            None,
            None,
            "",
            vec![ambiguous],
        );
        assert!(client
            .put_object("write.txt", b"data", "text/plain", &[])
            .is_err());
        assert_eq!(requests.lock().expect("request log").len(), 1);
    }

    #[test]
    fn retry_after_supports_seconds_and_http_dates() {
        let headers = vec![("retry-after".to_string(), "3".to_string())];
        assert_eq!(retry_after_ms(&headers, 100), Some(3000));
        let headers = vec![(
            "retry-after".to_string(),
            "Wed, 21 Oct 2015 07:28:05 GMT".to_string(),
        )];
        let at = sigv4::parse_http_date("Wed, 21 Oct 2015 07:28:00 GMT").expect("date");
        assert_eq!(retry_after_ms(&headers, at), Some(5000));
    }

    #[test]
    fn transport_retries_safe_get_once_but_never_put() {
        struct FlakyTransport {
            attempts: Arc<Mutex<usize>>,
            fail_first_only: bool,
        }
        impl Transport for FlakyTransport {
            fn round_trip(&self, _request: &[u8]) -> Result<Vec<u8>, ObjectStoreError> {
                let mut attempts = self.attempts.lock().expect("attempts");
                *attempts += 1;
                if !self.fail_first_only || *attempts == 1 {
                    return Err(ObjectStoreError::Transport("connection reset".into()));
                }
                Ok(
                    b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\nok"
                        .to_vec(),
                )
            }
        }
        let get_attempts = Arc::new(Mutex::new(0));
        let mut config = S3Config::new(
            "examplebucket",
            Credentials::new("test-access-key-id", "test-secret-access-key"),
        );
        config.endpoint = Some("http://127.0.0.1:19000".to_string());
        config.path_style = Some(true);
        let get_client = S3Client::new(config.clone())
            .expect("client")
            .with_transport(Box::new(FlakyTransport {
                attempts: Arc::clone(&get_attempts),
                fail_first_only: true,
            }));
        assert_eq!(get_client.get_object("a").expect("get retry").bytes, b"ok");
        assert_eq!(*get_attempts.lock().expect("attempts"), 2);

        let put_attempts = Arc::new(Mutex::new(0));
        let put_client = S3Client::new(config)
            .expect("client")
            .with_transport(Box::new(FlakyTransport {
                attempts: Arc::clone(&put_attempts),
                fail_first_only: false,
            }));
        assert!(put_client
            .put_object("a", b"data", "application/octet-stream", &[])
            .is_err());
        assert_eq!(*put_attempts.lock().expect("attempts"), 1);
    }

    #[test]
    fn status_error_distinguishes_missing_keys_from_missing_buckets() {
        let missing_key = status_error(
            404,
            b"<Error><Code>NoSuchKey</Code><Message>The specified key does not exist.</Message></Error>",
        );
        assert!(
            matches!(missing_key, ObjectStoreError::NotFound(message) if message.contains("does not exist"))
        );

        let missing_bucket = status_error(
            404,
            b"<Error><Code>NoSuchBucket</Code><Message>The specified bucket does not exist.</Message></Error>",
        );
        assert!(matches!(
            missing_bucket,
            ObjectStoreError::Status { status: 404, code, message }
                if code == "NoSuchBucket" && message.contains("bucket does not exist")
        ));
    }

    #[test]
    fn head_object_treats_404_without_body_as_missing() {
        let (client, _) = recording_client(
            Provider::Compatible,
            Some("http://127.0.0.1:19000"),
            Some(true),
            "",
            b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n".to_vec(),
        );
        assert!(client
            .head_object("missing.lbundle")
            .expect("head object")
            .is_none());
    }

    #[test]
    #[ignore = "requires loopback S3-compatible endpoint and a temporary test bucket"]
    fn live_list_objects_v2_paginates_beyond_one_thousand_objects() {
        let endpoint = std::env::var("LORE_MESH_TEST_S3_ENDPOINT")
            .expect("LORE_MESH_TEST_S3_ENDPOINT");
        let bucket =
            std::env::var("LORE_MESH_TEST_S3_BUCKET").expect("LORE_MESH_TEST_S3_BUCKET");
        let access_key = std::env::var("LORE_MESH_AWS_ACCESS_KEY_ID")
            .expect("LORE_MESH_AWS_ACCESS_KEY_ID");
        let secret_key = std::env::var("LORE_MESH_AWS_SECRET_ACCESS_KEY")
            .expect("LORE_MESH_AWS_SECRET_ACCESS_KEY");
        let mut config =
            S3Config::new(bucket, Credentials::new(access_key, secret_key));
        config.provider = Provider::Compatible;
        config.endpoint = Some(endpoint);
        config.path_style = Some(true);
        config.retry = RetryPolicy {
            max_attempts: 4,
            base_delay_ms: 10,
            max_delay_ms: 100,
        };
        let client = S3Client::new(config).expect("client");
        let prefix = format!(
            "p5-13-list-pagination-{}-{}",
            std::process::id(),
            sigv4::now_epoch_seconds()
        );
        for index in 0..1005 {
            client
                .put_object(
                    &format!("{prefix}/object-{index:04}"),
                    b"x",
                    "application/octet-stream",
                    &[],
                )
                .expect("put pagination fixture");
        }
        let entries = client
            .list_objects(&format!("{prefix}/"))
            .expect("paginated list");
        assert_eq!(entries.len(), 1005);
        assert_eq!(entries[0].key, format!("{prefix}/object-0000"));
        assert_eq!(entries[1004].key, format!("{prefix}/object-1004"));
        eprintln!(
            "listed={} first={} last={}",
            entries.len(),
            entries[0].key,
            entries[1004].key
        );
        for entry in &entries {
            let _ = client.execute("DELETE", &entry.key, &[], &[], None, &[]);
        }
    }
}
