use lo_remote_objectstore::{
    content_sha256_hex, parse_target, Credentials, ObjectStoreError, ObjectStorePeer, PeerLayout,
    Provider, RepoIndexEntry, S3Client, S3Config, Transport, UploadedPart,
};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

/// An in-process S3-compatible store. It speaks just enough HTTP/1.1 for the
/// peer protocol and records every signed request.
#[derive(Clone)]
struct StoredObject {
    bytes: Vec<u8>,
    etag: String,
    last_modified: String,
}

struct FakeMultipart {
    key: String,
    parts: BTreeMap<u32, (Vec<u8>, String)>,
}

struct FakeObjectStore {
    objects: Arc<Mutex<BTreeMap<String, StoredObject>>>,
    uploads: Arc<Mutex<BTreeMap<String, FakeMultipart>>>,
    requests: Arc<Mutex<Vec<String>>>,
    next_version: Arc<Mutex<u64>>,
    next_upload: Arc<Mutex<u64>>,
}

impl FakeObjectStore {
    fn new() -> Self {
        Self {
            objects: Arc::new(Mutex::new(BTreeMap::new())),
            uploads: Arc::new(Mutex::new(BTreeMap::new())),
            requests: Arc::new(Mutex::new(Vec::new())),
            next_version: Arc::new(Mutex::new(1)),
            next_upload: Arc::new(Mutex::new(1)),
        }
    }

    fn transport(self) -> Arc<Self> {
        Arc::new(self)
    }

    fn request_log(&self) -> Vec<String> {
        self.requests.lock().expect("request log").clone()
    }

    fn next_etag(&self) -> String {
        let mut n = self.next_version.lock().expect("etag counter");
        let value = *n;
        *n += 1;
        format!("etag-{value}")
    }

    fn store_object(&self, key: String, bytes: Vec<u8>) -> String {
        let etag = self.next_etag();
        self.objects.lock().expect("objects").insert(
            key,
            StoredObject {
                bytes,
                etag: etag.clone(),
                last_modified: "2026-12-31T00:00:00.000Z".to_string(),
            },
        );
        etag
    }
}

impl Transport for FakeObjectStore {
    fn round_trip(&self, request: &[u8]) -> Result<Vec<u8>, ObjectStoreError> {
        let split = request
            .windows(4)
            .position(|window| window == b"\r\n\r\n")
            .unwrap_or(request.len());
        let header_text = String::from_utf8_lossy(&request[..split]).to_string();
        let body = request.get(split + 4..).unwrap_or_default().to_vec();
        let mut lines = header_text.split("\r\n");
        let request_line = lines.next().unwrap_or("").to_string();
        let mut headers: Vec<(String, String)> = Vec::new();
        for line in lines {
            if let Some((name, value)) = line.split_once(':') {
                headers.push((name.trim().to_ascii_lowercase(), value.trim().to_string()));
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
        let query = target
            .split_once('?')
            .map(|(_, query)| query.to_string())
            .unwrap_or_default();
        let query_pairs: BTreeMap<String, String> = query
            .split('&')
            .filter(|pair| !pair.is_empty())
            .map(|pair| {
                let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
                (percent_decode(name), percent_decode(value))
            })
            .collect();
        let header = |name: &str| -> Option<String> {
            headers
                .iter()
                .find(|(key, _)| key == name)
                .map(|(_, value)| value.clone())
        };

        if method == "PUT" {
            if let (Some(upload_id), Some(part_number)) =
                (query_pairs.get("uploadId"), query_pairs.get("partNumber"))
            {
                let part_number = part_number.parse::<u32>().unwrap_or(0);
                let etag = self.next_etag();
                let mut uploads = self.uploads.lock().expect("uploads");
                let Some(upload) = uploads.get_mut(upload_id) else {
                    return Ok(error_response(
                        404,
                        "NoSuchUpload",
                        "multipart upload was not found",
                    ));
                };
                upload
                    .parts
                    .insert(part_number, (body.clone(), etag.clone()));
                return Ok(response_with_headers(
                    200,
                    "application/octet-stream",
                    &[],
                    &[("etag", &format!("\"{etag}\""))],
                ));
            }
            if header("if-none-match").as_deref() == Some("*")
                && self.objects.lock().expect("objects").contains_key(&path)
            {
                return Ok(error_response(
                    412,
                    "PreconditionFailed",
                    "object already exists",
                ));
            }
            if let Some(expected) = header("if-match") {
                let current = self
                    .objects
                    .lock()
                    .expect("objects")
                    .get(&path)
                    .map(|object| format!("\"{}\"", object.etag));
                if current.as_deref() != Some(expected.as_str()) {
                    return Ok(error_response(
                        412,
                        "PreconditionFailed",
                        "etag does not match",
                    ));
                }
            }
            let etag = self.store_object(path.clone(), body);
            return Ok(response_with_headers(
                200,
                "application/octet-stream",
                &[],
                &[("etag", &format!("\"{etag}\""))],
            ));
        }

        if method == "POST" && query_pairs.contains_key("uploads") {
            let mut next = self.next_upload.lock().expect("upload id");
            let upload_id = format!("upload-{}", *next);
            *next += 1;
            self.uploads
                .lock()
                .expect("uploads")
                .insert(
                    upload_id.clone(),
                    FakeMultipart {
                        key: path,
                        parts: BTreeMap::new(),
                    },
                );
            let xml = format!(
                "<InitiateMultipartUploadResult><UploadId>{upload_id}</UploadId></InitiateMultipartUploadResult>"
            );
            return Ok(response_with_body(200, "application/xml", xml.as_bytes()));
        }

        if method == "POST" && query_pairs.contains_key("uploadId") {
            let upload_id = query_pairs.get("uploadId").expect("upload id");
            let mut uploads = self.uploads.lock().expect("uploads");
            let Some(upload) = uploads.get(upload_id) else {
                return Ok(error_response(
                    404,
                    "NoSuchUpload",
                    "multipart upload was not found",
                ));
            };
            let body_text = String::from_utf8_lossy(&body);
            let mut complete = Vec::new();
            let mut part_number = 1u32;
            while let Some(part_number_text) = xml_value(&body_text, &format!("PartNumber")) {
                let number = part_number_text.parse::<u32>().unwrap_or(0);
                if number != 0 {
                    part_number = number;
                }
                let Some((bytes, _)) = upload.parts.get(&part_number) else {
                    return Ok(error_response(
                        400,
                        "InvalidPart",
                        "multipart part is missing",
                    ));
                };
                complete.extend_from_slice(bytes);
                break;
            }
            // Parse all `<Part>` blocks to preserve the complete ordering.
            complete.clear();
            for block in body_text.split("<Part>").skip(1) {
                let block = block.split("</Part>").next().unwrap_or(block);
                let number = block
                    .split("<PartNumber>")
                    .nth(1)
                    .and_then(|text| text.split("</PartNumber>").next())
                    .and_then(|text| text.parse::<u32>().ok())
                    .unwrap_or(0);
                let Some((bytes, _)) = upload.parts.get(&number) else {
                    return Ok(error_response(
                        400,
                        "InvalidPart",
                        "multipart part is missing",
                    ));
                };
                complete.extend_from_slice(bytes);
            }
            let key = upload.key.clone();
            uploads.remove(upload_id);
            drop(uploads);
            let etag = self.store_object(key, complete);
            let xml = format!(
                "<CompleteMultipartUploadResult><ETag>\"{etag}\"</ETag></CompleteMultipartUploadResult>"
            );
            return Ok(response_with_headers(
                200,
                "application/xml",
                xml.as_bytes(),
                &[("etag", &format!("\"{etag}\""))],
            ));
        }

        if method == "DELETE" {
            if let Some(upload_id) = query_pairs.get("uploadId") {
                self.uploads.lock().expect("uploads").remove(upload_id);
                return Ok(response_with_headers(204, "text/plain", &[], &[]));
            }
            self.objects.lock().expect("objects").remove(&path);
            return Ok(response_with_headers(204, "text/plain", &[], &[]));
        }

        if method == "GET"
            && query_pairs.get("list-type").map(String::as_str) == Some("2")
        {
            let prefix = query_pairs.get("prefix").cloned().unwrap_or_default();
            let objects = self.objects.lock().expect("objects");
            let mut body =
                String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?><ListBucketResult>");
            for (key, value) in objects.iter() {
                if key.starts_with(&prefix) {
                    body.push_str(&format!(
                        "<Contents><Key>{key}</Key><Size>{}</Size><ETag>\"{}\"</ETag><LastModified>{}</LastModified></Contents>",
                        value.bytes.len(),
                        value.etag,
                        value.last_modified
                    ));
                }
            }
            body.push_str("<IsTruncated>false</IsTruncated></ListBucketResult>");
            return Ok(response_with_body(200, "application/xml", body.as_bytes()));
        }

        if method == "GET" && query_pairs.contains_key("uploadId") {
            let upload_id = query_pairs.get("uploadId").expect("upload id");
            let uploads = self.uploads.lock().expect("uploads");
            let Some(upload) = uploads.get(upload_id) else {
                return Ok(error_response(
                    404,
                    "NoSuchUpload",
                    "multipart upload was not found",
                ));
            };
            let mut xml = String::from("<ListPartsResult><IsTruncated>false</IsTruncated>");
            for (number, (bytes, etag)) in &upload.parts {
                xml.push_str(&format!(
                    "<Part><PartNumber>{number}</PartNumber><ETag>\"{etag}\"</ETag><Size>{}</Size></Part>",
                    bytes.len()
                ));
            }
            xml.push_str("</ListPartsResult>");
            return Ok(response_with_body(200, "application/xml", xml.as_bytes()));
        }

        if method == "GET" {
            let objects = self.objects.lock().expect("objects");
            return match objects.get(&path) {
                Some(value) => {
                    let mut raw = format!(
                        "HTTP/1.1 200 OK\r\ncontent-length: {}\r\netag: \"{}\"\r\nx-amz-meta-lore-mesh-content-sha256: {}\r\nconnection: close\r\n\r\n",
                        value.bytes.len(),
                        value.etag,
                        content_sha256_hex(&value.bytes)
                    )
                    .into_bytes();
                    raw.extend_from_slice(&value.bytes);
                    Ok(raw)
                }
                None => {
                    let body = "<Error><Code>NoSuchKey</Code><Message>missing</Message></Error>";
                    Ok(response_with_body(404, "application/xml", body.as_bytes()))
                }
            };
        }

        if method == "HEAD" {
            let objects = self.objects.lock().expect("objects");
            return match objects.get(&path) {
                Some(value) => Ok(format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/octet-stream\r\ncontent-length: {}\r\netag: \"{}\"\r\nx-amz-meta-lore-mesh-content-sha256: {}\r\nconnection: close\r\n\r\n",
                    value.bytes.len(),
                    value.etag,
                    content_sha256_hex(&value.bytes)
                )
                .into_bytes()),
                None => Ok(
                    b"HTTP/1.1 404 Not Found\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
                        .to_vec(),
                ),
            };
        }

        Ok(
            b"HTTP/1.1 405 Method Not Allowed\r\ncontent-length: 0\r\nconnection: close\r\n\r\n"
                .to_vec(),
        )
    }
}

fn response_with_headers(
    status: u16,
    content_type: &str,
    body: &[u8],
    extra: &[(&str, &str)],
) -> Vec<u8> {
    let mut head = format!(
        "HTTP/1.1 {status} OK\r\ncontent-type: {content_type}\r\ncontent-length: {}\r\n",
        body.len()
    );
    for (name, value) in extra {
        head.push_str(&format!("{name}: {value}\r\n"));
    }
    head.push_str("connection: close\r\n\r\n");
    let mut raw = head.into_bytes();
    raw.extend_from_slice(body);
    raw
}

fn error_response(status: u16, code: &str, message: &str) -> Vec<u8> {
    let body = format!("<Error><Code>{code}</Code><Message>{message}</Message></Error>");
    response_with_body(status, "application/xml", body.as_bytes())
}

fn response_with_body(status: u16, content_type: &str, body: &[u8]) -> Vec<u8> {
    response_with_headers(status, content_type, body, &[])
}

fn xml_value(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find(&close)? + start;
    Some(xml[start..end].trim().to_string())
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

#[test]
fn index_lease_renews_fences_takeover_and_rejects_stale_writers() {
    let store = FakeObjectStore::new().transport();
    let peer = peer_with(Arc::clone(&store));

    let first = peer
        .acquire_index_lease_at("repo-1", "replica-a", 500, 1_000)
        .expect("acquire lease");
    assert_eq!(first.lease.fencing_token, 1);
    assert_eq!(first.lease.expires_at_ms, 1_500);

    let renewed = peer
        .renew_index_lease_at(&first, 500, 1_200)
        .expect("renew lease");
    assert_eq!(renewed.lease.fencing_token, 1);
    assert_eq!(renewed.lease.expires_at_ms, 1_700);
    assert_ne!(renewed.etag, first.etag);

    let unavailable = peer
        .acquire_index_lease_at("repo-1", "replica-b", 500, 1_600)
        .expect_err("active lease must not be stolen");
    assert!(matches!(
        unavailable,
        ObjectStoreError::LeaseUnavailable {
            owner,
            expires_at_ms: 1_700
        } if owner == "replica-a"
    ));

    let indexed = peer
        .update_wasm_repo_index_at(&renewed, 1_650, |index| {
            index.replicas.insert(
                "replica-a".to_string(),
                RepoIndexEntry {
                    name: "a.lmb".to_string(),
                    key: peer
                        .layout()
                        .wasm_bundle_key("repo-1", "replica-a", "a.lmb")
                        .expect("key"),
                    size: 10,
                    content_sha256: Some(content_sha256_hex(b"0123456789")),
                    updated_at_ms: 1_650,
                },
            );
        })
        .expect("update index under lease");
    assert_eq!(indexed.index.revision, 1);

    let second = peer
        .acquire_index_lease_at("repo-1", "replica-b", 500, 1_800)
        .expect("take over expired lease");
    assert_eq!(second.lease.fencing_token, 2);

    let stale = peer
        .update_wasm_repo_index_at(&renewed, 1_850, |index| {
            index.replicas.clear();
        })
        .expect_err("stale fencing token must fail");
    assert!(matches!(stale, ObjectStoreError::LeaseLost(_)));

    let expired_renew = peer
        .renew_index_lease_at(&renewed, 500, 1_850)
        .expect_err("expired lease must not renew");
    assert!(matches!(expired_renew, ObjectStoreError::LeaseLost(_)));

    peer.release_index_lease_at(&second, 1_900)
        .expect("release lease");
    let third = peer
        .acquire_index_lease_at("repo-1", "replica-c", 500, 1_950)
        .expect("acquire released lease");
    assert_eq!(third.lease.fencing_token, 3);
}

#[test]
fn index_cas_prevents_lost_updates_and_discovers_across_replicas() {
    let store = FakeObjectStore::new().transport();
    let peer = peer_with(Arc::clone(&store));
    let initial = peer.read_wasm_repo_index("repo-1").expect("read empty index");
    assert_eq!(initial.etag, None);
    assert_eq!(initial.index.revision, 0);

    let mut index = initial.index.clone();
    index.revision = 1;
    index.updated_at_ms = 2_000;
    index.replicas.insert(
        "replica-a".to_string(),
        RepoIndexEntry {
            name: "a.lmb".to_string(),
            key: peer
                .layout()
                .wasm_bundle_key("repo-1", "replica-a", "a.lmb")
                .expect("key"),
            size: 11,
            content_sha256: Some(content_sha256_hex(b"replica-a!!")),
            updated_at_ms: 2_000,
        },
    );
    let first = peer
        .write_wasm_repo_index_cas("repo-1", &index, None)
        .expect("create index");
    assert_eq!(first.index.revision, 1);

    let conflict = peer
        .write_wasm_repo_index_cas("repo-1", &index, None)
        .expect_err("second create must fail the CAS");
    assert!(matches!(conflict, ObjectStoreError::PreconditionFailed(_)));

    let mut second = first.index.clone();
    second.revision = 2;
    second.updated_at_ms = 3_000;
    second.replicas.insert(
        "replica-b".to_string(),
        RepoIndexEntry {
            name: "b.lmb".to_string(),
            key: peer
                .layout()
                .wasm_bundle_key("repo-1", "replica-b", "b.lmb")
                .expect("key"),
            size: 11,
            content_sha256: Some(content_sha256_hex(b"replica-b!!")),
            updated_at_ms: 3_000,
        },
    );
    let stale = peer
        .write_wasm_repo_index_cas("repo-1", &second, first.etag.as_deref().map(|_| "stale"))
        .expect_err("stale etag must fail");
    assert!(matches!(stale, ObjectStoreError::PreconditionFailed(_)));

    let updated = peer
        .write_wasm_repo_index_cas("repo-1", &second, first.etag.as_deref())
        .expect("update index with current etag");
    assert_eq!(updated.index.revision, 2);

    let latest = peer
        .latest_wasm_bundle_across_replicas("repo-1")
        .expect("discover latest")
        .expect("latest exists");
    assert_eq!(latest.replica, "replica-b");
    assert!(latest.object.key.ends_with("/replica-b/bundles/b.lmb"));

    peer.publish_wasm_bundle("repo-fallback", "replica-x", "first.lmb", b"first")
        .expect("publish first fallback bundle");
    peer.publish_wasm_bundle("repo-fallback", "replica-y", "second.lmb", b"second")
        .expect("publish second fallback bundle");
    let fallback = peer
        .latest_wasm_bundle_across_replicas("repo-fallback")
        .expect("fallback discovery")
        .expect("fallback bundle exists");
    assert!(fallback.replica == "replica-x" || fallback.replica == "replica-y");
    assert!(fallback.object.key.contains("/wasm-repos/repo-fallback/replicas/"));
}

#[test]
fn multipart_upload_resumes_verifies_completes_and_aborts() {
    let store = FakeObjectStore::new().transport();
    let peer = peer_with(Arc::clone(&store));
    let part_one = b"LMWB1\0\0\0multipart-part-one-".to_vec();
    let part_two = b"multipart-part-two".to_vec();
    let mut whole = part_one.clone();
    whole.extend_from_slice(&part_two);
    let hash = content_sha256_hex(&whole);

    let upload = peer
        .start_wasm_multipart_upload("repo-1", "replica-a", "multi.lmb", &hash)
        .expect("start multipart");
    assert!(upload.upload_id.starts_with("upload-"));
    assert!(peer
        .list_wasm_multipart_parts(&upload)
        .expect("list empty parts")
        .is_empty());
    let uploaded_one = peer
        .upload_wasm_multipart_part(&upload, 1, &part_one)
        .expect("upload part one");
    let uploaded_two = peer
        .upload_wasm_multipart_part(&upload, 2, &part_two)
        .expect("upload part two");
    assert_eq!(uploaded_one.size, part_one.len() as u64);
    assert_eq!(uploaded_two.part_number, 2);

    let restarted = peer_with(Arc::clone(&store));
    let parts = restarted
        .list_wasm_multipart_parts(&upload)
        .expect("resume by listing parts");
    assert_eq!(parts.len(), 2);
    assert_eq!(parts[0].part_number, 1);
    assert_eq!(parts[1].part_number, 2);
    let presigned = restarted
        .presign_wasm_multipart_part_url(&upload, 2, 60)
        .expect("presign part");
    assert!(presigned.contains("partNumber=2"));
    assert!(presigned.contains("uploadId=upload-1"));
    assert!(presigned.contains("X-Amz-Signature="));

    let completed = restarted
        .complete_wasm_multipart_upload(&upload, &parts)
        .expect("complete multipart");
    assert_eq!(completed.size, whole.len() as u64);
    assert_eq!(completed.content_sha256, hash);
    let fetched = restarted
        .fetch_wasm_bundle("repo-1", "replica-a", "multi.lmb")
        .expect("fetch completed bundle");
    assert_eq!(fetched.bytes, whole);

    let aborted = restarted
        .start_wasm_multipart_upload("repo-1", "replica-a", "aborted.lmb", &hash)
        .expect("start second multipart");
    restarted
        .upload_wasm_multipart_part(&aborted, 1, &part_one)
        .expect("upload aborted part");
    restarted
        .abort_wasm_multipart_upload(&aborted)
        .expect("abort multipart");
    assert!(restarted
        .complete_wasm_multipart_upload(
            &aborted,
            &[UploadedPart {
                part_number: 1,
                etag: "gone".to_string(),
                size: part_one.len() as u64,
            }]
        )
        .is_err());
    assert!(matches!(
        restarted.fetch_wasm_bundle("repo-1", "replica-a", "aborted.lmb"),
        Err(ObjectStoreError::NotFound(_))
    ));
}
