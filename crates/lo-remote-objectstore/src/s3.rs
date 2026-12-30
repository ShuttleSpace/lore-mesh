// S3-compatible object store client.
//
// Only the object operations the peer protocol needs are implemented:
// put, get, head and list. Every request is signed with AWS SigV4, which is
// what S3, Cloudflare R2, Alibaba OSS and Tencent COS all accept.

use crate::error::ObjectStoreError;
use crate::http::{self, Endpoint, Transport};
use crate::sigv4::{self, SignableRequest, Timestamp};

const SERVICE: &str = "s3";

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
            "r2" | "cloudflare" | "cloudflarer2" => Some(Provider::R2),
            "oss" | "aliyun" => Some(Provider::Oss),
            "cos" | "tencent" => Some(Provider::Cos),
            "compatible" | "s3-compatible" | "custom" => Some(Provider::Compatible),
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
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObjectData {
    pub key: String,
    pub bytes: Vec<u8>,
    pub etag: Option<String>,
    pub content_sha256: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct S3Config {
    pub bucket: String,
    pub key_prefix: String,
    pub provider: Provider,
    pub region: String,
    pub endpoint: Option<String>,
    pub path_style: Option<bool>,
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
            path_style: None,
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
    path_style: bool,
    credentials: Credentials,
    transport: Box<dyn Transport>,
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
        let path_style = config
            .path_style
            .unwrap_or_else(|| config.provider.default_path_style());
        Ok(Self {
            bucket: config.bucket,
            key_prefix: config.key_prefix.trim_matches('/').to_string(),
            provider: config.provider,
            region: config.region,
            endpoint: endpoint.clone(),
            path_style,
            credentials: config.credentials,
            transport: Box::new(http::TcpTransport::new(endpoint)),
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
        self.presign_object_url_at(method, key, expires_seconds, Timestamp::now())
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
        if expires_seconds == 0 || expires_seconds > 604_800 {
            return Err(ObjectStoreError::InvalidConfig(
                "presign expiry must be between 1 and 604800 seconds".to_string(),
            ));
        }
        let host = self.host();
        let authority = if self.endpoint.port == 80 || self.endpoint.port == 443 {
            host.clone()
        } else {
            format!("{host}:{}", self.endpoint.port)
        };
        let path = self.object_path(key);
        let scope = sigv4::credential_scope(&timestamp, &self.region, SERVICE);
        let mut query: Vec<(String, String)> = vec![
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
        ];
        if let Some(token) = &self.credentials.session_token {
            query.push(("X-Amz-Security-Token".to_string(), token.clone()));
        }
        let canonical_query = sigv4::canonical_query(&query);
        let signable = SignableRequest {
            method,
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
            self.endpoint.scheme, authority, path, canonical_query, signature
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

    fn host(&self) -> String {
        if self.path_style {
            self.endpoint.host.clone()
        } else {
            format!("{}.{}", self.bucket, self.endpoint.host)
        }
    }

    fn object_path(&self, key: &str) -> String {
        let encoded = sigv4::encode_key_path(&self.full_key(key));
        let mut path = self.endpoint.base_path.clone();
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

    fn bucket_path(&self) -> String {
        let mut path = self.endpoint.base_path.clone();
        if self.path_style {
            path.push('/');
            path.push_str(&self.bucket);
        }
        if path.is_empty() {
            path.push('/');
        }
        path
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
        let path = self.object_path(key);
        self.send_signed(method, &path, query, body, content_type, metadata)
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
        let host = self.host();
        let authority = if self.endpoint.port == 80 || self.endpoint.port == 443 {
            host.clone()
        } else {
            format!("{host}:{}", self.endpoint.port)
        };
        let canonical_query = sigv4::canonical_query(query);
        let payload_hash = sigv4::sha256_hex(body);
        let timestamp = Timestamp::now();

        let mut headers: Vec<(String, String)> = vec![
            ("host".to_string(), authority),
            ("x-amz-content-sha256".to_string(), payload_hash.clone()),
            ("x-amz-date".to_string(), timestamp.amz_date.clone()),
        ];
        if let Some(content_type) = content_type {
            headers.push(("content-type".to_string(), content_type.to_string()));
        }
        for (name, value) in metadata {
            headers.push((format!("x-amz-meta-{name}"), value.clone()));
        }
        if let Some(token) = &self.credentials.session_token {
            headers.push(("x-amz-security-token".to_string(), token.clone()));
        }

        let signable = SignableRequest {
            method: method.to_string(),
            canonical_uri: path.to_string(),
            canonical_query: canonical_query.clone(),
            headers: headers.clone(),
            payload_hash,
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
        let raw = self.transport.round_trip(&request)?;
        let response = http::parse_response(&raw)?;
        if response.status >= 400 {
            return Err(status_error(response.status, &response.body));
        }
        Ok(response)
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
        }))
    }

    pub fn list_objects(&self, prefix: &str) -> Result<Vec<ObjectInfo>, ObjectStoreError> {
        let mut out = Vec::new();
        let mut continuation: Option<String> = None;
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
                Some(token) => continuation = Some(token),
                None => break,
            }
        }
        Ok(out)
    }
}

fn header_value(headers: &[(String, String)], name: &str) -> Option<String> {
    headers
        .iter()
        .find(|(key, _)| key.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.trim_matches('"').to_string())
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
            });
        }
        cursor = end;
    }
    out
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
}
