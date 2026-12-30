// Minimal blocking HTTP/1.1 client used by the object-storage peer.
//
// The peer must run in CLI and embedded contexts that have no async runtime,
// so requests are issued over `std::net::TcpStream` with optional rustls.

use crate::error::ObjectStoreError;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::sync::Arc;
use std::time::Duration;

const IO_TIMEOUT: Duration = Duration::from_secs(120);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    pub scheme: String,
    pub host: String,
    pub port: u16,
    pub base_path: String,
}

impl Endpoint {
    pub fn parse(url: &str) -> Result<Self, ObjectStoreError> {
        let url = url.trim();
        let (scheme, rest) = url
            .split_once("://")
            .ok_or_else(|| ObjectStoreError::InvalidConfig(format!("invalid endpoint {url}")))?;
        let scheme = scheme.to_ascii_lowercase();
        if scheme != "http" && scheme != "https" {
            return Err(ObjectStoreError::InvalidConfig(format!(
                "unsupported endpoint scheme {scheme} in {url}"
            )));
        }
        let (authority, path) = match rest.find('/') {
            Some(index) => (&rest[..index], &rest[index..]),
            None => (rest, ""),
        };
        if authority.is_empty() {
            return Err(ObjectStoreError::InvalidConfig(format!(
                "endpoint {url} has no host"
            )));
        }
        let (host, port) = match authority.rsplit_once(':') {
            Some((host, port)) if !port.is_empty() && port.chars().all(|c| c.is_ascii_digit()) => {
                let parsed = port.parse::<u16>().map_err(|_| {
                    ObjectStoreError::InvalidConfig(format!("invalid port in endpoint {url}"))
                })?;
                (host.to_string(), parsed)
            }
            _ => (
                authority.to_string(),
                if scheme == "https" { 443 } else { 80 },
            ),
        };
        Ok(Self {
            scheme,
            host,
            port,
            base_path: path.trim_end_matches('/').to_string(),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

/// A byte-level transport. The default implementation talks HTTP/1.1 over TCP
/// with optional TLS; tests and embedded hosts can substitute their own.
pub trait Transport: Send + Sync {
    /// Send a complete HTTP request and return the complete raw response.
    fn round_trip(&self, request: &[u8]) -> Result<Vec<u8>, ObjectStoreError>;
}

/// The default TCP (and TLS) transport.
pub struct TcpTransport {
    endpoint: Endpoint,
}

impl TcpTransport {
    pub fn new(endpoint: Endpoint) -> Self {
        Self { endpoint }
    }
}

impl Transport for TcpTransport {
    fn round_trip(&self, request: &[u8]) -> Result<Vec<u8>, ObjectStoreError> {
        let endpoint = &self.endpoint;
        let address = format!("{}:{}", endpoint.host, endpoint.port);
        let mut stream = TcpStream::connect(&address).map_err(|e| {
            ObjectStoreError::Transport(format!("connect to {address} failed: {e}"))
        })?;
        let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
        let _ = stream.set_write_timeout(Some(IO_TIMEOUT));

        if endpoint.scheme == "https" {
            let mut roots = rustls::RootCertStore::empty();
            roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
            // The pinned rustls release marks its ring provider as deprecated
            // because it has no post-quantum key exchange; `builder()` selects
            // the only provider compiled into this workspace.
            #[allow(deprecated)]
            let config = rustls::ClientConfig::builder()
                .with_root_certificates(roots)
                .with_no_client_auth();
            let server_name = rustls::pki_types::ServerName::try_from(endpoint.host.clone())
                .map_err(|_| {
                    ObjectStoreError::Transport(format!("invalid TLS host {}", endpoint.host))
                })?;
            let connection = rustls::ClientConnection::new(Arc::new(config), server_name)
                .map_err(|e| ObjectStoreError::Transport(format!("TLS setup failed: {e}")))?;
            let mut tls = rustls::StreamOwned::new(connection, stream);
            tls.write_all(request)
                .map_err(|e| ObjectStoreError::Transport(format!("TLS write failed: {e}")))?;
            let mut out = Vec::new();
            tls.read_to_end(&mut out)
                .map_err(|e| ObjectStoreError::Transport(format!("TLS read failed: {e}")))?;
            Ok(out)
        } else {
            stream
                .write_all(request)
                .map_err(|e| ObjectStoreError::Transport(format!("write failed: {e}")))?;
            let mut out = Vec::new();
            stream
                .read_to_end(&mut out)
                .map_err(|e| ObjectStoreError::Transport(format!("read failed: {e}")))?;
            Ok(out)
        }
    }
}

/// Serialize an HTTP request.
pub fn build_request(
    method: &str,
    path: &str,
    query: &str,
    headers: &[(String, String)],
    body: &[u8],
) -> Vec<u8> {
    let mut request = format!("{method} {path}");
    if !query.is_empty() {
        request.push('?');
        request.push_str(query);
    }
    request.push_str(" HTTP/1.1\r\n");
    for (name, value) in headers {
        request.push_str(name);
        request.push_str(": ");
        request.push_str(value);
        request.push_str("\r\n");
    }
    request.push_str(&format!("content-length: {}\r\n", body.len()));
    request.push_str("connection: close\r\n\r\n");
    let mut bytes = request.into_bytes();
    bytes.extend_from_slice(body);
    bytes
}

/// Parse a raw HTTP response.
pub fn parse_response(raw: &[u8]) -> Result<HttpResponse, ObjectStoreError> {
    parse_response_inner(raw)
}

fn parse_response_inner(raw: &[u8]) -> Result<HttpResponse, ObjectStoreError> {
    let split = raw
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .ok_or_else(|| ObjectStoreError::Transport("malformed HTTP response".to_string()))?;
    let head = String::from_utf8_lossy(&raw[..split]).to_string();
    let rest = &raw[split + 4..];
    let mut lines = head.split("\r\n");
    let status_line = lines
        .next()
        .ok_or_else(|| ObjectStoreError::Transport("empty HTTP response".to_string()))?;
    let status = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse::<u16>().ok())
        .ok_or_else(|| ObjectStoreError::Transport("invalid HTTP status line".to_string()))?;
    let mut headers = Vec::new();
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            headers.push((name.trim().to_string(), value.trim().to_string()));
        }
    }
    let body = if let Some(length) = headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("content-length"))
        .and_then(|(_, value)| value.parse::<usize>().ok())
    {
        rest[..length.min(rest.len())].to_vec()
    } else if headers
        .iter()
        .any(|(name, _)| name.eq_ignore_ascii_case("transfer-encoding"))
    {
        decode_chunked(rest)
    } else {
        rest.to_vec()
    };
    Ok(HttpResponse {
        status,
        headers,
        body,
    })
}

fn decode_chunked(mut input: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    loop {
        let line_end = match input.windows(2).position(|w| w == b"\r\n") {
            Some(index) => index,
            None => break,
        };
        let size_line = String::from_utf8_lossy(&input[..line_end]).to_string();
        let size = usize::from_str_radix(size_line.trim().split(';').next().unwrap_or("0"), 16)
            .unwrap_or(0);
        input = &input[line_end + 2..];
        if size == 0 {
            break;
        }
        if input.len() < size {
            out.extend_from_slice(input);
            break;
        }
        out.extend_from_slice(&input[..size]);
        input = &input[size..];
        if input.len() >= 2 {
            input = &input[2..];
        }
    }
    out
}
