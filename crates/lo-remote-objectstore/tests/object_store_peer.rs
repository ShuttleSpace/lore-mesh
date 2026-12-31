use lo_remote_objectstore::{
    content_sha256_hex, parse_target, Credentials, ObjectStoreError, ObjectStorePeer, PeerLayout,
    Provider, S3Client, S3Config, Transport,
};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

/// An in-process S3-compatible store. It speaks just enough HTTP/1.1 for the
/// peer protocol and records every signed request.
struct FakeObjectStore {
    objects: Arc<Mutex<BTreeMap<String, Vec<u8>>>>,
    requests: Arc<Mutex<Vec<String>>>,
}

impl FakeObjectStore {
    fn new() -> Self {
        Self {
            objects: Arc::new(Mutex::new(BTreeMap::new())),
            requests: Arc::new(Mutex::new(Vec::new())),
        }
    }

    fn transport(self) -> Arc<Self> {
        Arc::new(self)
    }

    fn request_log(&self) -> Vec<String> {
        self.requests.lock().expect("request log").clone()
    }
}

impl Transport for FakeObjectStore {
    fn round_trip(&self, request: &[u8]) -> Result<Vec<u8>, ObjectStoreError> {
        let text = String::from_utf8_lossy(request).to_string();
        let mut lines = text.split("\r\n");
        let request_line = lines.next().unwrap_or("").to_string();
        let mut headers: Vec<(String, String)> = Vec::new();
        let mut body = Vec::new();
        let mut in_body = false;
        for line in lines {
            if !in_body {
                if line.is_empty() {
                    in_body = true;
                    continue;
                }
                if let Some((name, value)) = line.split_once(':') {
                    headers.push((name.trim().to_ascii_lowercase(), value.trim().to_string()));
                }
            } else {
                body.extend_from_slice(line.as_bytes());
            }
        }
        let mut parts = request_line.split_whitespace();
        let method = parts.next().unwrap_or("").to_string();
        let target = parts.next().unwrap_or("").to_string();
        let authorization = headers
            .iter()
            .find(|(name, _)| name == "authorization")
            .map(|(_, value)| value.clone())
            .unwrap_or_default();
        self.requests
            .lock()
            .expect("request log")
            .push(format!("{method} {target} auth={authorization}"));

        // The bucket is the first path segment in path-style addressing.
        let path = object_key(target.split('?').next().unwrap_or(""));
        let query = target.split_once('?').map(|(_, query)| query.to_string());

        if method == "PUT" {
            self.objects
                .lock()
                .expect("objects")
                .insert(path.clone(), body);
            return Ok(
                b"HTTP/1.1 200 OK\r\ncontent-length: 0\r\netag: \"fake-etag\"\r\nconnection: close\r\n\r\n"
                    .to_vec(),
            );
        }

        if method == "GET"
            && query
                .as_deref()
                .map(|q| q.contains("list-type=2"))
                .unwrap_or(false)
        {
            let prefix = query
                .as_deref()
                .and_then(|q| {
                    q.split('&')
                        .find_map(|pair| pair.strip_prefix("prefix=").map(percent_decode))
                })
                .unwrap_or_default();
            let objects = self.objects.lock().expect("objects");
            let mut body =
                String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?><ListBucketResult>");
            for (key, value) in objects.iter() {
                if key.starts_with(&prefix) {
                    body.push_str(&format!(
                        "<Contents><Key>{key}</Key><Size>{}</Size><ETag>\"fake-etag\"</ETag><LastModified>2026-12-31T00:00:00.000Z</LastModified></Contents>",
                        value.len()
                    ));
                }
            }
            body.push_str("<IsTruncated>false</IsTruncated></ListBucketResult>");
            return Ok(response_with_body(200, "application/xml", body.as_bytes()));
        }

        if method == "GET" {
            let objects = self.objects.lock().expect("objects");
            return match objects.get(&path) {
                Some(value) => {
                    let mut raw = format!(
                        "HTTP/1.1 200 OK\r\ncontent-length: {}\r\netag: \"fake-etag\"\r\nx-amz-meta-lore-mesh-content-sha256: {}\r\nconnection: close\r\n\r\n",
                        value.len(),
                        content_sha256_hex(value)
                    )
                    .into_bytes();
                    raw.extend_from_slice(value);
                    Ok(raw)
                }
                None => {
                    let body = "<Error><Code>NoSuchKey</Code><Message>missing</Message></Error>";
                    Ok(response_with_body(404, "application/xml", body.as_bytes()))
                }
            };
        }

        Ok(
            b"HTTP/1.1 405 Method Not Allowed\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
                .to_vec(),
        )
    }
}

fn response_with_body(status: u16, content_type: &str, body: &[u8]) -> Vec<u8> {
    let mut raw = format!(
        "HTTP/1.1 {status} OK\r\ncontent-type: {content_type}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n",
        body.len()
    )
    .into_bytes();
    raw.extend_from_slice(body);
    raw
}

fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' && index + 2 < bytes.len() {
            let hex = std::str::from_utf8(&bytes[index + 1..index + 3]).unwrap_or("");
            if let Ok(byte) = u8::from_str_radix(hex, 16) {
                out.push(byte);
                index += 3;
                continue;
            }
        }
        out.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn object_key(path: &str) -> String {
    let trimmed = path.trim_start_matches('/');
    match trimmed.split_once('/') {
        Some((_bucket, rest)) => rest.to_string(),
        None => trimmed.to_string(),
    }
}

fn peer_with(store: Arc<FakeObjectStore>) -> ObjectStorePeer {
    let target = parse_target("s3://lore-mesh-test/replicas").expect("parse target");
    let credentials = Credentials::new("test-access-key-id", "test-secret-access-key");
    let mut config = S3Config::new(target.bucket.clone(), credentials);
    config.key_prefix = target.prefix.clone();
    config.provider = Provider::Compatible;
    config.region = "us-east-1".to_string();
    config.endpoint = Some("http://127.0.0.1:9000".to_string());
    config.path_style = Some(true);
    let client = S3Client::new(config)
        .expect("client config")
        .with_transport(Box::new(FakeTransport(store)));
    ObjectStorePeer::new(client, PeerLayout::default())
}

struct FakeTransport(Arc<FakeObjectStore>);

impl Transport for FakeTransport {
    fn round_trip(&self, request: &[u8]) -> Result<Vec<u8>, ObjectStoreError> {
        self.0.round_trip(request)
    }
}

#[test]
fn publishes_lists_and_fetches_a_bundle() {
    let store = FakeObjectStore::new().transport();
    let peer = peer_with(Arc::clone(&store));
    let payload = b"lore-mesh bundle payload".to_vec();

    let published = peer
        .publish_bundle("repo-1", "replica-a", "bundle-1", &payload)
        .expect("publish bundle");
    assert_eq!(published.size, payload.len() as u64);
    assert_eq!(published.content_sha256.len(), 64);
    assert!(published
        .key
        .ends_with("/repos/repo-1/replicas/replica-a/bundles/bundle-1"));

    let listed = peer
        .list_bundles("repo-1", "replica-a")
        .expect("list bundles");
    assert_eq!(listed.len(), 1);
    assert!(listed[0]
        .key
        .ends_with("/repos/repo-1/replicas/replica-a/bundles/bundle-1"));

    let fetched = peer
        .fetch_bundle("repo-1", "replica-a", "bundle-1")
        .expect("fetch bundle");
    assert_eq!(fetched.bytes, payload);
    assert_eq!(fetched.content_sha256, published.content_sha256);

    let log = store.request_log();
    assert!(!log.is_empty());
    assert!(log
        .iter()
        .all(|entry| entry.contains("auth=AWS4-HMAC-SHA256 Credential=")));
    assert!(log.iter().any(|entry| entry.starts_with("PUT ")));
    assert!(log
        .iter()
        .any(|entry| entry.starts_with("GET /lore-mesh-test?list-type=2&max-keys=1000&prefix=replicas%2Flore-mesh%2Fv1%2Frepos%2Frepo-1%2Freplicas%2Freplica-a%2Fbundles%2F")));
    assert!(log.iter().any(|entry| entry.contains("x-amz-date")));
}

#[test]
fn missing_bundle_is_reported_as_not_found() {
    let store = FakeObjectStore::new().transport();
    let peer = peer_with(store);
    let error = peer
        .fetch_bundle("repo-1", "replica-a", "missing")
        .expect_err("missing bundle must fail");
    assert_eq!(error.code(), "NOT_FOUND");
}

#[test]
fn replica_and_bundle_names_reject_path_traversal() {
    let store = FakeObjectStore::new().transport();
    let peer = peer_with(store);
    assert!(matches!(
        peer.publish_bundle("../escape", "replica-a", "bundle-1", b"x"),
        Err(ObjectStoreError::InvalidName(_))
    ));
    assert!(matches!(
        peer.publish_bundle("repo-1", "replica-a", "a/b", b"x"),
        Err(ObjectStoreError::InvalidName(_))
    ));
    assert!(matches!(
        peer.publish_bundle("repo-1", "../escape", "bundle-1", b"x"),
        Err(ObjectStoreError::InvalidName(_))
    ));
    assert!(matches!(
        peer.publish_bundle(" repo-1", "replica-a", "bundle-1", b"x"),
        Err(ObjectStoreError::InvalidName(_))
    ));
    assert!(matches!(
        peer.publish_bundle("repo-1", "replica-a ", "bundle-1", b"x"),
        Err(ObjectStoreError::InvalidName(_))
    ));
    assert!(matches!(
        peer.publish_bundle("repo-1", "replica-a", " bundle-1 ", b"x"),
        Err(ObjectStoreError::InvalidName(_))
    ));
}

#[test]
fn repositories_are_isolated_namespaces_in_one_bucket() {
    let store = FakeObjectStore::new().transport();
    let peer = peer_with(Arc::clone(&store));
    peer.publish_bundle("repo-1", "replica-a", "bundle-1", b"one")
        .expect("publish repo-1");
    peer.publish_bundle("repo-2", "replica-a", "bundle-1", b"two")
        .expect("publish repo-2");

    let repo_one = peer
        .list_bundles("repo-1", "replica-a")
        .expect("list repo-1");
    let repo_two = peer
        .list_bundles("repo-2", "replica-a")
        .expect("list repo-2");
    assert_eq!(repo_one.len(), 1);
    assert_eq!(repo_two.len(), 1);
    assert!(repo_one[0].key.contains("/repos/repo-1/"));
    assert!(repo_two[0].key.contains("/repos/repo-2/"));
    assert_eq!(
        peer.fetch_bundle("repo-1", "replica-a", "bundle-1")
            .expect("fetch repo-1")
            .bytes,
        b"one"
    );
    assert_eq!(
        peer.fetch_bundle("repo-2", "replica-a", "bundle-1")
            .expect("fetch repo-2")
            .bytes,
        b"two"
    );
}

#[test]
fn target_parsing_requires_bucket() {
    assert!(parse_target("s3://").is_err());
    assert!(parse_target("https://example.invalid/bucket").is_err());
    let target = parse_target("s3://bucket/prefix/nested").expect("parse target");
    assert_eq!(target.bucket, "bucket");
    assert_eq!(target.prefix, "prefix/nested");
}

#[test]
fn wasm_bundles_use_separate_multi_repo_namespace() {
    let layout = PeerLayout::default();
    let key = layout
        .wasm_bundle_key("repo-1", "replica-a", "snap.lmb")
        .expect("wasm bundle key");
    assert_eq!(
        key,
        "lore-mesh/v1/wasm-repos/repo-1/replicas/replica-a/bundles/snap.lmb"
    );
    assert_ne!(
        key,
        layout
            .bundle_key("repo-1", "replica-a", "snap.lmb")
            .expect("lore bundle key")
    );
    assert!(layout
        .wasm_bundle_key("../escape", "replica-a", "snap.lmb")
        .is_err());
    assert!(layout
        .wasm_bundle_key("repo-1", "replica-a", "a/b")
        .is_err());
}

#[test]
fn presigned_wasm_bundle_url_uses_peer_namespace() {
    let mut config = S3Config::new(
        "lore-mesh-test",
        Credentials::new("test-access-key-id", "test-secret-access-key"),
    );
    config.key_prefix = "offline".to_string();
    config.region = "us-east-1".to_string();
    config.endpoint = Some("http://127.0.0.1:9000".to_string());
    config.path_style = Some(true);
    let client = S3Client::new(config).expect("client config");
    let key = PeerLayout::default()
        .wasm_bundle_key("repo-1", "replica-a", "snap.lmb")
        .expect("wasm bundle key");
    let url = client
        .presign_object_url("PUT", &key, 900)
        .expect("presign wasm bundle");
    assert!(url.starts_with(
        "http://127.0.0.1:9000/lore-mesh-test/offline/lore-mesh/v1/wasm-repos/repo-1/replicas/replica-a/bundles/snap.lmb?"
    ));
    assert!(url.contains("X-Amz-Expires=900"));
    assert!(url.contains("X-Amz-SignedHeaders=host"));
    assert!(url.contains("&X-Amz-Signature="));
}

#[test]
fn publishes_lists_fetches_and_discovers_latest_wasm_bundle() {
    let store = FakeObjectStore::new().transport();
    let peer = peer_with(Arc::clone(&store));
    let first = peer
        .publish_wasm_bundle("repo-1", "replica-a", "bundle-1.lmb", b"first")
        .expect("publish first wasm bundle");
    peer.publish_wasm_bundle("repo-1", "replica-a", "bundle-2.lmb", b"second")
        .expect("publish second wasm bundle");
    assert!(first.key.ends_with(
        "/wasm-repos/repo-1/replicas/replica-a/bundles/bundle-1.lmb"
    ));

    let listed = peer
        .list_wasm_bundles("repo-1", "replica-a")
        .expect("list wasm bundles");
    assert_eq!(listed.len(), 2);

    let latest = peer
        .latest_wasm_bundle("repo-1", "replica-a")
        .expect("latest wasm bundle")
        .expect("latest exists");
    assert!(latest.key.ends_with("/bundle-2.lmb"));

    let fetched = peer
        .fetch_wasm_bundle("repo-1", "replica-a", "bundle-1.lmb")
        .expect("fetch wasm bundle");
    assert_eq!(fetched.bytes, b"first");
    assert_eq!(fetched.content_sha256, content_sha256_hex(b"first"));
}
