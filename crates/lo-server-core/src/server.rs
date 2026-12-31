use crate::json::{self, Json};
use crate::model::*;
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use lo_api::{
    ApiError as LoApiError, ErrorCategory, HostTaskExecutor, RepositoryAggregateStore, TaskHandle,
    Value,
};
use lo_domain::{
    ApprovalId, Branch, BranchId, BranchState, ConflictDecision, ConflictResolutionSession,
    ConflictSessionState, OperationId, RemoteId, ReplicaId, RepoId, Repository, RevisionId,
    SessionId, SyncPlan, SyncSession, SyncState, TaskId, TaskState, ValidatorStamp,
};
use lo_host::LocalHost;
use lo_remote_objectstore::{
    parse_target, Credentials, IndexLease, IndexLeaseHandle, MultipartUpload, ObjectInfo,
    ObjectStoreError, ObjectStorePeer, PeerLayout, Provider, RepoIndexEntry, RepoIndexHandle,
    UploadedPart, DEFAULT_INDEX_LEASE_TTL_MS,
};
use rustls::{ServerConfig as TlsServerConfig, ServerConnection, StreamOwned};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::net::{IpAddr, SocketAddr, TcpListener};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const CONTRACT_VERSION: &str = "1.0.0";
pub const CONTROL_DB_FILE: &str = "state.db";

/// Consistent, WAL-safe snapshot of the server control-state database.
pub fn backup_control_db(state_dir: &Path, dest: &Path) -> Result<(), String> {
    let db_path = state_dir.join(CONTROL_DB_FILE);
    if !db_path.is_file() {
        return Err(format!(
            "missing {CONTROL_DB_FILE} in {}",
            state_dir.display()
        ));
    }
    let store = lo_state_store::Store::open(&db_path)
        .map_err(|e| format!("open control db for backup: {e}"))?;
    store
        .backup_to(dest)
        .map_err(|e| format!("backup control db: {e}"))
}
pub const MAX_FRAME_PAYLOAD: usize = 1024 * 1024;
pub const MAX_GRPC_FRAME_PAYLOAD: usize = 64 * 1024;
const SSE_MAX_SECONDS: u64 = 30;
const DEFAULT_GATEWAY_PRESIGN_SECONDS: u64 = 900;
const MAX_GATEWAY_PRESIGN_SECONDS: u64 = 3600;
const WASM_BUNDLE_MAGIC: &[u8; 8] = b"LMWB1\0\0\0";
const BROWSER_SESSION_COOKIE: &str = "lore_mesh_session";
const BROWSER_SESSION_HEADER: &str = "x-lore-mesh-session";
const BROWSER_SESSION_TTL_SECONDS: i64 = 7 * 24 * 60 * 60;

#[derive(Clone)]
pub struct ObjectStoreGatewayConfig {
    pub target: String,
    pub provider: String,
    pub region: String,
    pub endpoint: Option<String>,
    pub presign_endpoint: Option<String>,
    pub path_style: Option<bool>,
    pub access_key_id: String,
    pub secret_access_key: String,
    pub session_token: Option<String>,
    pub default_presign_seconds: u64,
    pub max_presign_seconds: u64,
}

impl ObjectStoreGatewayConfig {
    pub fn new(target: impl Into<String>, access_key_id: impl Into<String>, secret_access_key: impl Into<String>) -> Self {
        Self {
            target: target.into(),
            provider: "compatible".to_string(),
            region: "us-east-1".to_string(),
            endpoint: None,
            presign_endpoint: None,
            path_style: None,
            access_key_id: access_key_id.into(),
            secret_access_key: secret_access_key.into(),
            session_token: None,
            default_presign_seconds: DEFAULT_GATEWAY_PRESIGN_SECONDS,
            max_presign_seconds: MAX_GATEWAY_PRESIGN_SECONDS,
        }
    }

    fn validate(&self) -> Result<(), String> {
        parse_target(&self.target)
            .map_err(|error| format!("invalid objectstore gateway target: {error}"))?;
        if Provider::parse(&self.provider).is_none() {
            return Err(format!(
                "invalid objectstore gateway provider {}",
                self.provider
            ));
        }
        if self.region.trim().is_empty() {
            return Err("objectstore gateway region must not be empty".into());
        }
        if self.access_key_id.trim().is_empty() || self.secret_access_key.trim().is_empty() {
            return Err("objectstore gateway credentials must not be empty".into());
        }
        if self.default_presign_seconds == 0
            || self.max_presign_seconds == 0
            || self.default_presign_seconds > self.max_presign_seconds
            || self.max_presign_seconds > 604_800
        {
            return Err(
                "objectstore gateway presign durations must satisfy 1 <= default <= max <= 604800"
                    .into(),
            );
        }
        Ok(())
    }
}

impl fmt::Debug for ObjectStoreGatewayConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ObjectStoreGatewayConfig")
            .field("target", &self.target)
            .field("provider", &self.provider)
            .field("region", &self.region)
            .field("endpoint", &self.endpoint)
            .field("presign_endpoint", &self.presign_endpoint)
            .field("path_style", &self.path_style)
            .field("access_key_id", &"REDACTED")
            .field("secret_access_key", &"REDACTED")
            .field(
                "session_token",
                &self.session_token.as_ref().map(|_| "REDACTED"),
            )
            .field("default_presign_seconds", &self.default_presign_seconds)
            .field("max_presign_seconds", &self.max_presign_seconds)
            .finish()
    }
}

#[derive(Clone, Debug)]
pub struct ServerConfig {
    pub bind: String,
    pub grpc_bind: Option<String>,
    pub state_dir: PathBuf,
    pub allow_public: bool,
    pub trusted_proxies: Vec<String>,
    pub tls_cert: Option<PathBuf>,
    pub tls_key: Option<PathBuf>,
    pub max_body: usize,
    pub max_connections: usize,
    pub audit_anchor: Option<PathBuf>,
    pub audit_worm_url: Option<String>,
    pub audit_worm_retention_secs: Option<u64>,
    pub audit_worm_auth_env: Option<String>,
    pub audit_checkpoint_interval: u64,
    pub audit_retention: usize,
    pub event_retention: usize,
    pub oidc_issuer: Option<String>,
    pub oidc_audience: Option<String>,
    pub oidc_jwks: Option<PathBuf>,
    /// Browser origins allowed to call the HTTP API. Empty keeps the server
    /// browser-hostile by default; `*` allows any origin.
    pub cors_allow_origins: Vec<String>,
    /// Optional S3-compatible object-store gateway for browser bundle sync.
    pub object_store: Option<ObjectStoreGatewayConfig>,
}
impl ServerConfig {
    pub fn loopback(bind: &str, state_dir: PathBuf) -> Self {
        Self {
            bind: bind.to_string(),
            grpc_bind: None,
            state_dir,
            allow_public: false,
            trusted_proxies: vec![],
            tls_cert: None,
            tls_key: None,
            max_body: 8 * 1024 * 1024,
            max_connections: 256,
            audit_anchor: None,
            audit_worm_url: None,
            audit_worm_retention_secs: None,
            audit_worm_auth_env: None,
            audit_checkpoint_interval: 32,
            audit_retention: 100_000,
            event_retention: 100_000,
            oidc_issuer: None,
            oidc_audience: None,
            oidc_jwks: None,
            cors_allow_origins: vec![],
            object_store: None,
        }
    }
    /// Default listen safety: loopback unless public binding is explicit, and a
    /// public listener must terminate TLS or sit behind an explicit trusted proxy.
    pub fn validate(&self) -> Result<(), String> {
        let addr: SocketAddr = self
            .bind
            .parse()
            .map_err(|_| format!("invalid bind address {}", self.bind))?;
        if !addr.ip().is_loopback() {
            if !self.allow_public {
                return Err("non-loopback bind requires explicit --allow-public".into());
            }
            let tls_configured = self.tls_cert.is_some() && self.tls_key.is_some();
            if !tls_configured && self.trusted_proxies.is_empty() {
                return Err(
                    "public bind requires TLS certificate/key or explicit trusted reverse proxies"
                        .into(),
                );
            }
        }
        if self.max_connections == 0 {
            return Err("max_connections must be greater than zero".into());
        }
        for origin in &self.cors_allow_origins {
            if origin == "*" {
                continue;
            }
            let host = origin
                .strip_prefix("https://")
                .or_else(|| origin.strip_prefix("http://"));
            let valid = match host {
                Some(host) => {
                    !host.is_empty()
                        && !host.contains('/')
                        && !origin.chars().any(|c| c.is_whitespace())
                }
                None => false,
            };
            if !valid {
                return Err(format!(
                    "invalid CORS origin {origin}: expected http(s)://host[:port] or *"
                ));
            }
        }
        if let Some(grpc) = &self.grpc_bind {
            let addr: SocketAddr = grpc
                .parse()
                .map_err(|_| format!("invalid grpc_bind address {grpc}"))?;
            if !addr.ip().is_loopback() {
                if !self.allow_public {
                    return Err("non-loopback grpc_bind requires explicit --allow-public".into());
                }
                let tls_configured = self.tls_cert.is_some() && self.tls_key.is_some();
                if !tls_configured && self.trusted_proxies.is_empty() {
                    return Err(
                        "public grpc_bind requires TLS certificate/key or explicit trusted reverse proxies"
                            .into(),
                    );
                }
            }
        }
        if let Some(url) = &self.audit_worm_url {
            validate_external_http_url("audit_worm_url", url)?;
            if matches!(self.audit_worm_retention_secs, Some(0)) {
                return Err("audit_worm_retention_secs must be greater than zero".into());
            }
        }
        if let Some(name) = &self.audit_worm_auth_env {
            if name.trim().is_empty() {
                return Err("audit_worm_auth_env must name an environment variable".into());
            }
        }
        if let Some(object_store) = &self.object_store {
            object_store.validate()?;
        }
        if let Some(issuer) = &self.oidc_issuer {
            validate_external_http_url("oidc_issuer", issuer)?;
        }
        if self.audit_checkpoint_interval == 0 {
            return Err("audit_checkpoint_interval must be greater than zero".into());
        }
        if self.tls_cert.is_some() != self.tls_key.is_some() {
            return Err("--tls-cert and --tls-key must be provided together".into());
        }
        if let (Some(cert), Some(key)) = (&self.tls_cert, &self.tls_key) {
            validate_pem_file(cert, "CERTIFICATE")?;
            validate_pem_file(key, "PRIVATE KEY")?;
        }
        for p in &self.trusted_proxies {
            if p.parse::<IpAddr>().is_err() && !p.contains('/') {
                return Err(format!("invalid trusted proxy address {p}"));
            }
            if let Some(cidr) = p.split('/').nth(1) {
                let n: u8 = cidr
                    .parse()
                    .map_err(|_| format!("invalid trusted proxy CIDR {p}"))?;
                if n > 32 {
                    return Err(format!("invalid trusted proxy CIDR {p}"));
                }
            }
        }
        Ok(())
    }
}
fn load_tls_config(cert_path: &Path, key_path: &Path) -> Result<TlsServerConfig, String> {
    let cert_file = &mut std::io::BufReader::new(
        std::fs::File::open(cert_path).map_err(|e| format!("open TLS cert: {e}"))?,
    );
    let certs: Vec<_> = rustls_pemfile::certs(cert_file)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("parse TLS cert: {e}"))?;
    if certs.is_empty() {
        return Err("TLS certificate file contains no certificates".into());
    }
    let key_file = &mut std::io::BufReader::new(
        std::fs::File::open(key_path).map_err(|e| format!("open TLS key: {e}"))?,
    );
    let key = rustls_pemfile::private_key(key_file)
        .map_err(|e| format!("parse TLS key: {e}"))?
        .ok_or_else(|| "TLS key file contains no private key".to_string())?;
    TlsServerConfig::builder()
        .with_no_client_auth()
        .with_single_cert(certs, key)
        .map_err(|e| format!("build TLS config: {e}"))
}

fn validate_external_http_url(name: &str, url: &str) -> Result<(), String> {
    if url.starts_with("https://") {
        return Ok(());
    }
    let rest = url
        .strip_prefix("http://")
        .ok_or_else(|| format!("{name} must be http(s)"))?;
    let authority = rest.split('/').next().unwrap_or("");
    let host = if let Some(bracketed) = authority.strip_prefix('[') {
        bracketed.split(']').next().unwrap_or("")
    } else {
        authority.split(':').next().unwrap_or("")
    };
    if matches!(
        host.to_ascii_lowercase().as_str(),
        "localhost" | "127.0.0.1" | "::1"
    ) {
        return Ok(());
    }
    Err(format!("{name} must use https outside loopback"))
}

fn validate_pem_file(path: &Path, marker: &str) -> Result<(), String> {
    let data =
        fs::read_to_string(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    if !data.contains(&format!("-----BEGIN {marker}-----"))
        || !data.contains(&format!("-----END {marker}-----"))
    {
        return Err(format!("{} is not a PEM {marker} file", path.display()));
    }
    Ok(())
}

#[derive(Clone, Debug)]
pub struct HttpRequest {
    pub method: String,
    pub path: String,
    pub query: BTreeMap<String, String>,
    pub headers: BTreeMap<String, String>,
    pub body: Vec<u8>,
    pub peer: Option<IpAddr>,
}
impl HttpRequest {
    pub fn new(method: &str, path: &str) -> Self {
        Self {
            method: method.to_string(),
            path: path.to_string(),
            query: BTreeMap::new(),
            headers: BTreeMap::new(),
            body: vec![],
            peer: None,
        }
    }
    pub fn with_header(mut self, k: &str, v: &str) -> Self {
        self.headers.insert(k.to_ascii_lowercase(), v.to_string());
        self
    }
    pub fn with_body(mut self, body: impl Into<Vec<u8>>) -> Self {
        self.body = body.into();
        self
    }
    pub fn bearer(&self) -> Option<&str> {
        let h = self.headers.get("authorization")?;
        h.strip_prefix("Bearer ")
            .or_else(|| h.strip_prefix("bearer "))
    }
    pub fn cookie(&self, name: &str) -> Option<&str> {
        let header = self.headers.get("cookie")?;
        header.split(';').find_map(|pair| {
            let (key, value) = pair.trim().split_once('=')?;
            (key == name && !value.is_empty()).then_some(value)
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HttpResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub sse_since: Option<u64>,
}
impl HttpResponse {
    pub fn json(status: u16, body: Json) -> Self {
        Self {
            status,
            headers: vec![("content-type".into(), "application/json".into())],
            body: body.dump().into_bytes(),
            sse_since: None,
        }
    }
    pub fn text(status: u16, body: &str) -> Self {
        Self {
            status,
            headers: vec![("content-type".into(), "text/plain; charset=utf-8".into())],
            body: body.as_bytes().to_vec(),
            sse_since: None,
        }
    }
    pub fn body_json(&self) -> Json {
        json::parse(std::str::from_utf8(&self.body).unwrap_or("null")).unwrap_or(Json::Null)
    }
}

#[derive(Debug)]
pub struct ApiError {
    pub status: u16,
    pub code: &'static str,
    pub message: String,
    pub retryable: bool,
}
impl ApiError {
    pub fn new(status: u16, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
            retryable: false,
        }
    }
    pub fn retryable(mut self) -> Self {
        self.retryable = true;
        self
    }
    pub fn to_response(&self, operation_id: &str) -> HttpResponse {
        let body = Json::obj(vec![(
            "error",
            Json::obj(vec![
                ("code", Json::Str(self.code.into())),
                (
                    "category",
                    Json::Str(
                        if self.status >= 500 {
                            "SERVER"
                        } else if self.status == 401 {
                            "AUTHENTICATION"
                        } else if self.status == 403 {
                            "AUTHORIZATION"
                        } else if self.status == 409 {
                            "CONFLICT"
                        } else {
                            "VALIDATION"
                        }
                        .into(),
                    ),
                ),
                ("message", Json::Str(self.message.clone())),
                ("retryability", Json::Bool(self.retryable)),
                ("operation_id", Json::Str(operation_id.into())),
                ("correlation_id", Json::Str(operation_id.into())),
            ]),
        )]);
        HttpResponse::json(self.status, body)
    }
}
type ApiResult<T> = Result<T, ApiError>;

#[derive(Clone, Debug)]
pub struct OidcKey {
    pub kid: Option<String>,
    pub alg: String,
    pub public_key: OidcPublicKey,
}
#[derive(Clone, Debug)]
pub enum OidcPublicKey {
    Ed25519([u8; 32]),
    Rsa { n: Vec<u8>, e: Vec<u8> },
}
#[derive(Clone, Debug)]
pub enum OidcSource {
    File(PathBuf),
    Discovery(String),
}
#[derive(Clone, Debug)]
pub struct OidcKeysCache {
    pub keys: Vec<OidcKey>,
    pub last_refresh: Option<Instant>,
}
#[derive(Clone, Debug)]
pub struct OidcConfig {
    pub issuer: String,
    pub audience: Option<String>,
    pub source: OidcSource,
    pub keys: Arc<Mutex<OidcKeysCache>>,
}

#[derive(Clone, Debug)]
pub struct WebState {
    pub identities: BTreeMap<String, Identity>,
    pub tokens: BTreeMap<String, String>, // sha256(token) -> identity_id
    pub browser_sessions: BTreeMap<String, BrowserSession>, // sha256(cookie) -> session
    pub browser_origin_allowlist: Vec<String>, // runtime config, never persisted
    pub devices: BTreeMap<String, Device>,
    pub orgs: BTreeMap<String, Org>,
    pub teams: BTreeMap<String, Team>,
    pub repos: BTreeMap<String, Repo>,
    pub policies: BTreeMap<String, BranchPolicy>, // repo_id\nbranch
    pub approvals: BTreeMap<String, Approval>,
    pub refs: BTreeMap<String, String>, // repo_id\nbranch -> head
    pub capabilities: BTreeMap<String, Capability>,
    pub cap_tokens: BTreeMap<String, String>, // sha256(token) -> cap_id
    pub sessions: BTreeMap<String, TransferSession>,
    pub refresh_tokens: BTreeMap<String, RefreshToken>,
    pub device_auths: BTreeMap<String, DeviceAuthorization>,
    pub auth_codes: BTreeMap<String, AuthorizationCode>,
    pub events: Vec<EventRec>,
    pub audit: Vec<AuditRecord>,
    pub next_id: u64,
    pub next_event_seq: u64,
    pub next_audit_seq: u64,
    pub oidc: Option<OidcConfig>,
}
impl WebState {
    fn new() -> Self {
        Self {
            identities: BTreeMap::new(),
            tokens: BTreeMap::new(),
            browser_sessions: BTreeMap::new(),
            browser_origin_allowlist: Vec::new(),
            devices: BTreeMap::new(),
            orgs: BTreeMap::new(),
            teams: BTreeMap::new(),
            repos: BTreeMap::new(),
            policies: BTreeMap::new(),
            approvals: BTreeMap::new(),
            refs: BTreeMap::new(),
            capabilities: BTreeMap::new(),
            cap_tokens: BTreeMap::new(),
            sessions: BTreeMap::new(),
            refresh_tokens: BTreeMap::new(),
            device_auths: BTreeMap::new(),
            auth_codes: BTreeMap::new(),
            events: Vec::new(),
            audit: Vec::new(),
            next_id: 1,
            next_event_seq: 1,
            next_audit_seq: 1,
            oidc: None,
        }
    }
    fn id(&mut self, prefix: &str) -> String {
        let n = self.next_id;
        self.next_id += 1;
        format!("{prefix}-{n}")
    }
    fn to_json(&self) -> Json {
        let entries =
            |m: &BTreeMap<String, Identity>| Json::Arr(m.values().map(|x| x.to_json()).collect());
        Json::obj(vec![
            ("identities", entries(&self.identities)),
            (
                "tokens",
                Json::Obj(self.tokens.iter().map(|(k, v)| (k.clone(), s(v))).collect()),
            ),
            (
                "browser_sessions",
                Json::Obj(
                    self.browser_sessions
                        .iter()
                        .map(|(hash, session)| (hash.clone(), session.to_json()))
                        .collect(),
                ),
            ),
            (
                "devices",
                Json::Arr(self.devices.values().map(|x| x.to_json()).collect()),
            ),
            (
                "orgs",
                Json::Arr(self.orgs.values().map(|x| x.to_json()).collect()),
            ),
            (
                "teams",
                Json::Arr(self.teams.values().map(|x| x.to_json()).collect()),
            ),
            (
                "repos",
                Json::Arr(self.repos.values().map(|x| x.to_json()).collect()),
            ),
            (
                "policies",
                Json::Arr(self.policies.values().map(|x| x.to_json()).collect()),
            ),
            (
                "approvals",
                Json::Arr(self.approvals.values().map(|x| x.to_json()).collect()),
            ),
            (
                "refs",
                Json::Obj(self.refs.iter().map(|(k, v)| (k.clone(), s(v))).collect()),
            ),
            (
                "capabilities",
                Json::Arr(self.capabilities.values().map(|x| x.to_json()).collect()),
            ),
            (
                "cap_tokens",
                Json::Obj(
                    self.cap_tokens
                        .iter()
                        .map(|(k, v)| (k.clone(), s(v)))
                        .collect(),
                ),
            ),
            (
                "refresh_tokens",
                Json::Arr(self.refresh_tokens.values().map(|x| x.to_json()).collect()),
            ),
            (
                "device_auths",
                Json::Arr(self.device_auths.values().map(|x| x.to_json()).collect()),
            ),
            (
                "auth_codes",
                Json::Arr(self.auth_codes.values().map(|x| x.to_json()).collect()),
            ),
            ("next_id", Json::Num(self.next_id as i64)),
            ("next_event_seq", Json::Num(self.next_event_seq as i64)),
            ("next_audit_seq", Json::Num(self.next_audit_seq as i64)),
        ])
    }
    fn from_json(v: &Json) -> Result<Self, String> {
        let mut st = WebState::new();
        if let Some(arr) = v.get_arr("identities") {
            for x in arr {
                let i = Identity::from_json(x);
                st.identities.insert(i.identity_id.clone(), i);
            }
        }
        if let Some(Json::Obj(o)) = v.get("tokens") {
            for (k, x) in o {
                if let Some(sv) = x.as_str() {
                    st.tokens.insert(k.clone(), sv.to_string());
                }
            }
        }
        if let Some(Json::Obj(o)) = v.get("browser_sessions") {
            for (hash, x) in o {
                let session = BrowserSession::from_json(x);
                if !session.identity_id.is_empty() {
                    st.browser_sessions.insert(hash.clone(), session);
                }
            }
        }
        if let Some(arr) = v.get_arr("devices") {
            for x in arr {
                let d = Device::from_json(x);
                st.devices.insert(d.device_id.clone(), d);
            }
        }
        if let Some(arr) = v.get_arr("orgs") {
            for x in arr {
                let o = Org::from_json(x);
                st.orgs.insert(o.org_id.clone(), o);
            }
        }
        if let Some(arr) = v.get_arr("teams") {
            for x in arr {
                let t = Team::from_json(x);
                st.teams.insert(t.team_id.clone(), t);
            }
        }
        if let Some(arr) = v.get_arr("repos") {
            for x in arr {
                let r = Repo::from_json(x);
                st.repos.insert(r.repo_id.clone(), r);
            }
        }
        if let Some(arr) = v.get_arr("policies") {
            for x in arr {
                let p = BranchPolicy::from_json(x);
                st.policies
                    .insert(format!("{}\n{}", p.repo_id, p.branch), p);
            }
        }
        if let Some(arr) = v.get_arr("approvals") {
            for x in arr {
                let a = Approval::from_json(x);
                st.approvals.insert(a.approval_id.clone(), a);
            }
        }
        if let Some(Json::Obj(o)) = v.get("refs") {
            for (k, x) in o {
                if let Some(sv) = x.as_str() {
                    st.refs.insert(k.clone(), sv.to_string());
                }
            }
        }
        if let Some(arr) = v.get_arr("capabilities") {
            for x in arr {
                let c = Capability::from_json(x);
                st.capabilities.insert(c.cap_id.clone(), c);
            }
        }
        if let Some(Json::Obj(o)) = v.get("cap_tokens") {
            for (k, x) in o {
                if let Some(sv) = x.as_str() {
                    st.cap_tokens.insert(k.clone(), sv.to_string());
                }
            }
        }
        if let Some(arr) = v.get_arr("sessions") {
            for x in arr {
                let s = TransferSession::from_json(x);
                st.sessions.insert(s.session_id.clone(), s);
            }
        }
        if let Some(arr) = v.get_arr("refresh_tokens") {
            for x in arr {
                let t = RefreshToken::from_json(x);
                st.refresh_tokens.insert(t.token_id.clone(), t);
            }
        }
        if let Some(arr) = v.get_arr("device_auths") {
            for x in arr {
                let t = DeviceAuthorization::from_json(x);
                st.device_auths.insert(t.device_code_hash.clone(), t);
            }
        }
        if let Some(arr) = v.get_arr("auth_codes") {
            for x in arr {
                let t = AuthorizationCode::from_json(x);
                st.auth_codes.insert(t.code_hash.clone(), t);
            }
        }
        if let Some(arr) = v.get_arr("events") {
            for x in arr {
                st.events.push(EventRec::from_json(x));
            }
        }
        st.next_id = v.get_i64("next_id").unwrap_or(1).max(1) as u64;
        st.next_event_seq = v.get_i64("next_event_seq").unwrap_or(1).max(1) as u64;
        st.next_audit_seq = v.get_i64("next_audit_seq").unwrap_or(1).max(1) as u64;
        Ok(st)
    }
}

const CONTROL_STATE_FORMAT: &str = "partitioned-v1";
const CONTROL_META_KIND: &str = "control.meta";
const CONTROL_META_ID: &str = "state";

fn control_entries(st: &WebState) -> BTreeMap<(String, String), String> {
    let mut out = BTreeMap::new();
    out.insert(
        (CONTROL_META_KIND.to_string(), CONTROL_META_ID.to_string()),
        Json::s(CONTROL_STATE_FORMAT).dump(),
    );
    for (id, x) in &st.identities {
        out.insert(
            ("control.identity".to_string(), id.clone()),
            x.to_json().dump(),
        );
    }
    for (k, v) in &st.tokens {
        out.insert(("control.token".to_string(), k.clone()), Json::s(v).dump());
    }
    for (hash, session) in &st.browser_sessions {
        out.insert(
            (
                "control.browser_session".to_string(),
                hash.clone(),
            ),
            session.to_json().dump(),
        );
    }
    for (id, x) in &st.devices {
        out.insert(
            ("control.device".to_string(), id.clone()),
            x.to_json().dump(),
        );
    }
    for (id, x) in &st.orgs {
        out.insert(("control.org".to_string(), id.clone()), x.to_json().dump());
    }
    for (id, x) in &st.teams {
        out.insert(("control.team".to_string(), id.clone()), x.to_json().dump());
    }
    for (id, x) in &st.repos {
        out.insert(("control.repo".to_string(), id.clone()), x.to_json().dump());
    }
    for (k, x) in &st.policies {
        out.insert(
            ("control.policy".to_string(), k.clone()),
            x.to_json().dump(),
        );
    }
    for (id, x) in &st.approvals {
        out.insert(
            ("control.approval".to_string(), id.clone()),
            x.to_json().dump(),
        );
    }
    for (k, v) in &st.refs {
        out.insert(("control.ref".to_string(), k.clone()), Json::s(v).dump());
    }
    for (id, x) in &st.capabilities {
        out.insert(
            ("control.capability".to_string(), id.clone()),
            x.to_json().dump(),
        );
    }
    for (k, v) in &st.cap_tokens {
        out.insert(
            ("control.cap_token".to_string(), k.clone()),
            Json::s(v).dump(),
        );
    }
    for (id, x) in &st.refresh_tokens {
        out.insert(
            ("control.refresh_token".to_string(), id.clone()),
            x.to_json().dump(),
        );
    }
    for (id, x) in &st.device_auths {
        out.insert(
            ("control.device_auth".to_string(), id.clone()),
            x.to_json().dump(),
        );
    }
    for (id, x) in &st.auth_codes {
        out.insert(
            ("control.auth_code".to_string(), id.clone()),
            x.to_json().dump(),
        );
    }
    out
}

fn control_meta_json(st: &WebState) -> String {
    Json::obj(vec![
        ("format", Json::s(CONTROL_STATE_FORMAT)),
        ("next_id", Json::Num(st.next_id as i64)),
        ("next_event_seq", Json::Num(st.next_event_seq as i64)),
        ("next_audit_seq", Json::Num(st.next_audit_seq as i64)),
    ])
    .dump()
}

fn load_partitioned_web_state(
    store: &lo_state_store::Store,
    meta_raw: &str,
) -> Result<Option<WebState>, String> {
    match store
        .get_aggregate(CONTROL_META_KIND, CONTROL_META_ID)
        .map_err(|e| format!("load control meta: {e}"))?
    {
        None => return Ok(None),
        Some(rec) => {
            let marker: Json =
                json::parse(&rec.state_json).map_err(|e| format!("parse control meta: {e}"))?;
            if marker.as_str() != Some(CONTROL_STATE_FORMAT) {
                return Err("unsupported control state format".into());
            }
        }
    }
    let meta = json::parse(meta_raw).map_err(|e| format!("parse control state json: {e}"))?;
    let mut st = WebState::new();
    st.next_id = meta.get_i64("next_id").unwrap_or(1).max(1) as u64;
    st.next_event_seq = meta.get_i64("next_event_seq").unwrap_or(1).max(1) as u64;
    st.next_audit_seq = meta.get_i64("next_audit_seq").unwrap_or(1).max(1) as u64;
    for rec in store
        .list_aggregates("control.identity")
        .map_err(|e| format!("load identities: {e}"))?
    {
        let v = json::parse(&rec.state_json).map_err(|e| format!("parse identity: {e}"))?;
        let x = Identity::from_json(&v);
        st.identities.insert(x.identity_id.clone(), x);
    }
    for rec in store
        .list_aggregates("control.token")
        .map_err(|e| format!("load tokens: {e}"))?
    {
        let v = json::parse(&rec.state_json).map_err(|e| format!("parse token: {e}"))?;
        let id = v
            .as_str()
            .ok_or_else(|| "token entry is not a string".to_string())?;
        st.tokens.insert(rec.aggregate_id.clone(), id.to_string());
    }
    for rec in store
        .list_aggregates("control.browser_session")
        .map_err(|e| format!("load browser sessions: {e}"))?
    {
        let v =
            json::parse(&rec.state_json).map_err(|e| format!("parse browser session: {e}"))?;
        let session = BrowserSession::from_json(&v);
        if !session.identity_id.is_empty() {
            st.browser_sessions
                .insert(rec.aggregate_id.clone(), session);
        }
    }
    for rec in store
        .list_aggregates("control.device")
        .map_err(|e| format!("load devices: {e}"))?
    {
        let v = json::parse(&rec.state_json).map_err(|e| format!("parse device: {e}"))?;
        let x = Device::from_json(&v);
        st.devices.insert(x.device_id.clone(), x);
    }
    for rec in store
        .list_aggregates("control.org")
        .map_err(|e| format!("load orgs: {e}"))?
    {
        let v = json::parse(&rec.state_json).map_err(|e| format!("parse org: {e}"))?;
        let x = Org::from_json(&v);
        st.orgs.insert(x.org_id.clone(), x);
    }
    for rec in store
        .list_aggregates("control.team")
        .map_err(|e| format!("load teams: {e}"))?
    {
        let v = json::parse(&rec.state_json).map_err(|e| format!("parse team: {e}"))?;
        let x = Team::from_json(&v);
        st.teams.insert(x.team_id.clone(), x);
    }
    for rec in store
        .list_aggregates("control.repo")
        .map_err(|e| format!("load repos: {e}"))?
    {
        let v = json::parse(&rec.state_json).map_err(|e| format!("parse repo: {e}"))?;
        let x = Repo::from_json(&v);
        st.repos.insert(x.repo_id.clone(), x);
    }
    for rec in store
        .list_aggregates("control.policy")
        .map_err(|e| format!("load policies: {e}"))?
    {
        let v = json::parse(&rec.state_json).map_err(|e| format!("parse policy: {e}"))?;
        let x = BranchPolicy::from_json(&v);
        st.policies.insert(rec.aggregate_id.clone(), x);
    }
    for rec in store
        .list_aggregates("control.approval")
        .map_err(|e| format!("load approvals: {e}"))?
    {
        let v = json::parse(&rec.state_json).map_err(|e| format!("parse approval: {e}"))?;
        let x = Approval::from_json(&v);
        st.approvals.insert(x.approval_id.clone(), x);
    }
    for rec in store
        .list_aggregates("control.ref")
        .map_err(|e| format!("load refs: {e}"))?
    {
        let v = json::parse(&rec.state_json).map_err(|e| format!("parse ref: {e}"))?;
        let id = v
            .as_str()
            .ok_or_else(|| "ref entry is not a string".to_string())?;
        st.refs.insert(rec.aggregate_id.clone(), id.to_string());
    }
    for rec in store
        .list_aggregates("control.capability")
        .map_err(|e| format!("load capabilities: {e}"))?
    {
        let v = json::parse(&rec.state_json).map_err(|e| format!("parse capability: {e}"))?;
        let x = Capability::from_json(&v);
        st.capabilities.insert(x.cap_id.clone(), x);
    }
    for rec in store
        .list_aggregates("control.cap_token")
        .map_err(|e| format!("load capability tokens: {e}"))?
    {
        let v = json::parse(&rec.state_json).map_err(|e| format!("parse capability token: {e}"))?;
        let id = v
            .as_str()
            .ok_or_else(|| "capability token entry is not a string".to_string())?;
        st.cap_tokens
            .insert(rec.aggregate_id.clone(), id.to_string());
    }
    for rec in store
        .list_aggregates("control.refresh_token")
        .map_err(|e| format!("load refresh tokens: {e}"))?
    {
        let v = json::parse(&rec.state_json).map_err(|e| format!("parse refresh token: {e}"))?;
        let x = RefreshToken::from_json(&v);
        st.refresh_tokens.insert(x.token_id.clone(), x);
    }
    for rec in store
        .list_aggregates("control.device_auth")
        .map_err(|e| format!("load device auths: {e}"))?
    {
        let v = json::parse(&rec.state_json).map_err(|e| format!("parse device auth: {e}"))?;
        let x = DeviceAuthorization::from_json(&v);
        st.device_auths.insert(x.device_code_hash.clone(), x);
    }
    for rec in store
        .list_aggregates("control.auth_code")
        .map_err(|e| format!("load auth codes: {e}"))?
    {
        let v = json::parse(&rec.state_json).map_err(|e| format!("parse auth code: {e}"))?;
        let x = AuthorizationCode::from_json(&v);
        st.auth_codes.insert(x.code_hash.clone(), x);
    }
    Ok(Some(st))
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::new();
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(out, "{b:02x}");
    }
    out
}
fn unhex(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 {
        return None;
    }
    let mut out = Vec::new();
    let b = s.as_bytes();
    for i in (0..b.len()).step_by(2) {
        let hi = (b[i] as char).to_digit(16)?;
        let lo = (b[i + 1] as char).to_digit(16)?;
        out.push((hi * 16 + lo) as u8);
    }
    Some(out)
}

const AUDIT_SIGNING_KEY_FILE: &str = "audit-signing.key";
const AUDIT_CHECKPOINT_FILE: &str = "audit-checkpoint.json";
const AUDIT_KEYRING_FILE: &str = "audit-keyring.json";

fn checkpoint_message(seq: u64, hash: &str) -> Vec<u8> {
    format!("lo-audit-checkpoint-v1\n{seq}\n{hash}").into_bytes()
}

fn load_or_create_audit_key(state_dir: &Path) -> Result<SigningKey, String> {
    let path = state_dir.join(AUDIT_SIGNING_KEY_FILE);
    if path.exists() {
        private_file(&path)?;
        let raw = fs::read_to_string(&path).map_err(|e| format!("read audit key: {e}"))?;
        let trimmed = raw.trim();
        let bytes = unhex(trimmed).ok_or_else(|| "audit signing key is not hex".to_string())?;
        if bytes.len() != 32 {
            return Err("audit signing key must be 32 bytes".into());
        }
        let mut seed = [0u8; 32];
        seed.copy_from_slice(&bytes);
        return Ok(SigningKey::from_bytes(&seed));
    }
    let mut seed = [0u8; 32];
    getrandom::getrandom(&mut seed).map_err(|e| format!("audit key RNG unavailable: {e}"))?;
    let key = SigningKey::from_bytes(&seed);
    let mut opts = OpenOptions::new();
    opts.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts
        .open(&path)
        .map_err(|e| format!("create audit key: {e}"))?;
    f.write_all(hex(&seed).as_bytes())
        .map_err(|e| format!("write audit key: {e}"))?;
    f.sync_all().map_err(|e| format!("sync audit key: {e}"))?;
    private_file(&path)?;
    sync_dir(state_dir).map_err(|e| format!("sync state dir: {e}"))?;
    Ok(key)
}

fn generate_audit_key() -> Result<SigningKey, String> {
    let mut seed = [0u8; 32];
    getrandom::getrandom(&mut seed).map_err(|e| format!("audit key RNG unavailable: {e}"))?;
    Ok(SigningKey::from_bytes(&seed))
}

fn write_audit_signing_key(state_dir: &Path, key: &SigningKey) -> Result<(), String> {
    let path = state_dir.join(AUDIT_SIGNING_KEY_FILE);
    atomic_write_private(
        &path,
        "audit key",
        hex(key.to_bytes().as_slice()).as_bytes(),
    )
}

fn load_audit_keyring(
    state_dir: &Path,
    active: &VerifyingKey,
) -> Result<Vec<VerifyingKey>, String> {
    let mut keys = vec![*active];
    let path = state_dir.join(AUDIT_KEYRING_FILE);
    if !path.exists() {
        return Ok(keys);
    }
    let raw = fs::read_to_string(&path).map_err(|e| format!("read audit keyring: {e}"))?;
    let v = json::parse(&raw).map_err(|e| format!("parse audit keyring: {e}"))?;
    let arr = v
        .get_arr("keys")
        .ok_or_else(|| "audit keyring missing keys".to_string())?;
    for item in arr {
        let h = item
            .as_str()
            .ok_or_else(|| "audit keyring key is not a string".to_string())?;
        let bytes = unhex(h).ok_or_else(|| "audit keyring key is not hex".to_string())?;
        if bytes.len() != 32 {
            return Err("audit keyring key must be 32 bytes".into());
        }
        let mut arr_bytes = [0u8; 32];
        arr_bytes.copy_from_slice(&bytes);
        let key = VerifyingKey::from_bytes(&arr_bytes)
            .map_err(|e| format!("audit keyring key invalid: {e}"))?;
        if !keys.iter().any(|k| k.as_bytes() == key.as_bytes()) {
            keys.push(key);
        }
    }
    Ok(keys)
}

fn save_audit_keyring(state_dir: &Path, keys: &[VerifyingKey]) -> Result<(), String> {
    let path = state_dir.join(AUDIT_KEYRING_FILE);
    let obj = Json::obj(vec![(
        "keys",
        Json::Arr(keys.iter().map(|k| Json::s(hex(k.as_bytes()))).collect()),
    )]);
    atomic_write_private(&path, "audit keyring", obj.dump().as_bytes())
}

fn rotate_audit_key(state_dir: &Path, old: &SigningKey) -> Result<SigningKey, String> {
    let old_vk = old.verifying_key();
    let mut keys = load_audit_keyring(state_dir, &old_vk)?;
    if !keys.iter().any(|k| k.as_bytes() == old_vk.as_bytes()) {
        keys.push(old_vk);
    }
    let new_key = generate_audit_key()?;
    // Persist history before switching the active key so a crash keeps old
    // checkpoints verifiable; a crash after saving the keyring is safe.
    save_audit_keyring(state_dir, &keys)?;
    write_audit_signing_key(state_dir, &new_key)?;
    Ok(new_key)
}

fn make_audit_checkpoint(key: &SigningKey, seq: u64, hash: &str) -> Json {
    let signature = key.sign(&checkpoint_message(seq, hash));
    Json::obj(vec![
        ("version", Json::Num(1)),
        ("algorithm", Json::s("ed25519")),
        ("public_key", Json::s(hex(key.verifying_key().as_bytes()))),
        ("seq", Json::Num(seq as i64)),
        ("hash", Json::s(hash)),
        ("signature", Json::s(hex(&signature.to_bytes()))),
    ])
}

fn parse_audit_checkpoint(
    v: &Json,
    verifying_keys: &[VerifyingKey],
) -> Result<(u64, String), String> {
    if v.get_i64("version") != Some(1) || v.get_str("algorithm") != Some("ed25519") {
        return Err("unsupported audit checkpoint format".into());
    }
    let seq = v
        .get_i64("seq")
        .filter(|n| *n >= 0)
        .ok_or_else(|| "audit checkpoint has invalid seq".to_string())? as u64;
    let hash = v
        .get_str("hash")
        .ok_or_else(|| "audit checkpoint missing hash".to_string())?
        .to_string();
    let public_key = v
        .get_str("public_key")
        .ok_or_else(|| "audit checkpoint missing public key".to_string())?;
    let verifying_key = verifying_keys
        .iter()
        .find(|k| hex(k.as_bytes()) == public_key)
        .ok_or_else(|| "audit checkpoint public key is not trusted by keyring".to_string())?;
    let sig_bytes = unhex(
        v.get_str("signature")
            .ok_or_else(|| "audit checkpoint missing signature".to_string())?,
    )
    .ok_or_else(|| "audit checkpoint signature is not hex".to_string())?;
    if sig_bytes.len() != 64 {
        return Err("audit checkpoint signature has wrong length".into());
    }
    let signature = Signature::from_slice(&sig_bytes)
        .map_err(|e| format!("audit checkpoint signature malformed: {e}"))?;
    verifying_key
        .verify(&checkpoint_message(seq, &hash), &signature)
        .map_err(|_| "audit checkpoint signature verification failed".to_string())?;
    Ok((seq, hash))
}
fn checkpoint_matches_audit(seq: u64, hash: &str, audit: &[AuditRecord]) -> Result<(), String> {
    if seq > audit.len() as u64 {
        return Err(format!(
            "audit checkpoint seq {seq} is ahead of audit ledger ({} records)",
            audit.len()
        ));
    }
    let expected = if seq == 0 {
        ""
    } else {
        audit[seq as usize - 1].hash.as_str()
    };
    if expected != hash {
        return Err(format!(
            "audit checkpoint seq {seq} hash does not match audit ledger"
        ));
    }
    Ok(())
}

const AUDIT_ARCHIVE_FILE: &str = "audit-archive.jsonl";

fn parse_audit_records(path: &Path, label: &str) -> Result<Vec<AuditRecord>, String> {
    if !path.exists() {
        return Ok(Vec::new());
    }
    let raw = fs::read_to_string(path).map_err(|e| format!("read {label}: {e}"))?;
    let mut out = Vec::new();
    for (idx, line) in raw.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let v = json::parse(line).map_err(|e| format!("{label} line {}: {e}", idx + 1))?;
        let rec = AuditRecord::from_json(&v);
        if rec.hash != hash_audit(&rec) {
            return Err(format!("{label} hash mismatch at line {}", idx + 1));
        }
        out.push(rec);
    }
    Ok(out)
}
fn verify_audit_sequence(
    records: &[AuditRecord],
    start_seq: u64,
    start_prev: &str,
    label: &str,
) -> Result<(), String> {
    let mut prev = start_prev.to_string();
    let mut seq = start_seq;
    for (idx, rec) in records.iter().enumerate() {
        if rec.seq != seq || rec.prev_hash != prev {
            return Err(format!("{label} chain break at record {}", idx + 1));
        }
        prev = rec.hash.clone();
        seq += 1;
    }
    Ok(())
}
fn read_audit_records(path: &Path, label: &str) -> Result<Vec<AuditRecord>, String> {
    let records = parse_audit_records(path, label)?;
    verify_audit_sequence(&records, 1, "", label)?;
    Ok(records)
}
fn load_full_audit(state_dir: &Path) -> Result<Vec<AuditRecord>, String> {
    let archive = read_audit_records(&state_dir.join(AUDIT_ARCHIVE_FILE), "audit archive")?;
    let log = parse_audit_records(&state_dir.join("audit.jsonl"), "audit")?;
    let archived_len = archive.len() as u64;
    let tail: Vec<AuditRecord> = log.into_iter().filter(|r| r.seq > archived_len).collect();
    let start_prev = archive.last().map(|r| r.hash.clone()).unwrap_or_default();
    verify_audit_sequence(&tail, archived_len + 1, &start_prev, "audit")?;
    let mut full = archive;
    full.extend(tail);
    Ok(full)
}
fn load_audit_archive(state_dir: &Path) -> Result<Vec<AuditRecord>, String> {
    read_audit_records(&state_dir.join(AUDIT_ARCHIVE_FILE), "audit archive")
}
fn write_audit_file_atomic(
    path: &Path,
    label: &str,
    records: &[AuditRecord],
) -> Result<(), String> {
    let mut out = Vec::new();
    for rec in records {
        out.extend_from_slice((rec.to_json().dump() + "\n").as_bytes());
    }
    atomic_write_private(path, label, &out)
}
fn sync_audit_archive(state_dir: &Path, records: &[AuditRecord]) -> Result<(), String> {
    let path = state_dir.join(AUDIT_ARCHIVE_FILE);
    if records.is_empty() {
        if path.exists() {
            fs::remove_file(&path).map_err(|e| format!("remove audit archive: {e}"))?;
            sync_dir(state_dir).map_err(|e| format!("sync state dir: {e}"))?;
        }
        return Ok(());
    }
    write_audit_file_atomic(&path, "audit archive", records)
}
fn write_audit_log_tail(state_dir: &Path, records: &[AuditRecord]) -> Result<(), String> {
    write_audit_file_atomic(&state_dir.join("audit.jsonl"), "audit", records)
}
fn append_audit_archive(state_dir: &Path, records: &[AuditRecord]) -> Result<(), String> {
    if records.is_empty() {
        return Ok(());
    }
    let path = state_dir.join(AUDIT_ARCHIVE_FILE);
    let mut opts = OpenOptions::new();
    opts.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts
        .open(&path)
        .map_err(|e| format!("write audit archive: {e}"))?;
    for rec in records {
        f.write_all((rec.to_json().dump() + "\n").as_bytes())
            .map_err(|e| format!("write audit archive: {e}"))?;
    }
    f.sync_data()
        .map_err(|e| format!("sync audit archive: {e}"))?;
    Ok(())
}

fn verify_checkpoint_file(
    state_dir: &Path,
    verifying_keys: &[VerifyingKey],
    audit: &[AuditRecord],
) -> Result<Option<(u64, String)>, String> {
    let path = state_dir.join(AUDIT_CHECKPOINT_FILE);
    if !path.exists() {
        return Ok(None);
    }
    let raw = fs::read_to_string(&path).map_err(|e| format!("read audit checkpoint: {e}"))?;
    let v = json::parse(&raw)?;
    let (seq, hash) = parse_audit_checkpoint(&v, verifying_keys)?;
    checkpoint_matches_audit(seq, &hash, audit)?;
    Ok(Some((seq, hash)))
}

fn write_checkpoint_file(state_dir: &Path, json: &Json) -> Result<(), String> {
    let path = state_dir.join(AUDIT_CHECKPOINT_FILE);
    atomic_write_private(&path, "audit checkpoint", json.dump().as_bytes())
}

fn append_audit_anchor(anchor: &Path, json: &Json) -> Result<(), String> {
    if let Some(parent) = anchor.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|e| format!("create audit anchor dir: {e}"))?;
        }
    }
    let mut opts = OpenOptions::new();
    opts.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts
        .open(anchor)
        .map_err(|e| format!("audit anchor unavailable: {e}"))?;
    f.write_all((json.dump() + "\n").as_bytes())
        .map_err(|e| format!("audit anchor unavailable: {e}"))?;
    f.sync_data()
        .map_err(|e| format!("audit anchor unavailable: {e}"))?;
    Ok(())
}

fn verify_audit_anchor(
    anchor: &Path,
    verifying_keys: &[VerifyingKey],
    audit: &[AuditRecord],
) -> Result<Option<(u64, String)>, String> {
    if !anchor.exists() {
        return Ok(None);
    }
    let raw = fs::read_to_string(anchor).map_err(|e| format!("read audit anchor: {e}"))?;
    let mut previous_seq: Option<u64> = None;
    let mut last = None;
    for (idx, line) in raw.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let v = json::parse(line).map_err(|e| format!("audit anchor line {}: {e}", idx + 1))?;
        let (seq, hash) = parse_audit_checkpoint(&v, verifying_keys)
            .map_err(|e| format!("audit anchor line {}: {e}", idx + 1))?;
        if let Some(prev) = previous_seq {
            if seq <= prev {
                return Err("audit anchor sequence is not strictly increasing".into());
            }
        }
        checkpoint_matches_audit(seq, &hash, audit)
            .map_err(|e| format!("audit anchor line {}: {e}", idx + 1))?;
        previous_seq = Some(seq);
        last = Some((seq, hash));
    }
    Ok(last)
}

fn append_anchor_for_config(config: &ServerConfig, cp: &Json) -> Result<(), String> {
    if let Some(anchor) = &config.audit_anchor {
        append_audit_anchor(anchor, cp)?;
    }
    if let Some(url) = &config.audit_worm_url {
        append_audit_anchor_http(
            url,
            config.audit_worm_retention_secs,
            config.audit_worm_auth_env.as_deref(),
            cp,
        )?;
    }
    Ok(())
}

pub struct Server {
    pub config: ServerConfig,
    state: Arc<Mutex<WebState>>,
    store: Arc<Mutex<lo_state_store::Store>>,
    state_revision: Arc<AtomicU64>,
    admin_token: String,
    task_executor: HostTaskExecutor,
    audit_key: Mutex<SigningKey>,
    tls_config: Option<Arc<rustls::ServerConfig>>,
    active_connections: Arc<AtomicUsize>,
    shutdown: Arc<AtomicBool>,
    audit_log_records: Arc<AtomicUsize>,
    event_log_records: Arc<AtomicUsize>,
    dirty_sessions: Mutex<BTreeSet<String>>,
    persisted_entries: Mutex<BTreeMap<(String, String), String>>,
    object_store_gateway: Option<ObjectStoreGatewayState>,
}

struct ObjectStoreGatewayState {
    peer: ObjectStorePeer,
    default_presign_seconds: u64,
    max_presign_seconds: u64,
}

struct ConnectionGuard {
    active: Arc<AtomicUsize>,
}

impl Drop for ConnectionGuard {
    fn drop(&mut self) {
        self.active.fetch_sub(1, Ordering::AcqRel);
    }
}

impl RepositoryAggregateStore for Server {
    fn get_repository_aggregate(&self, repo_id: &str) -> Result<Option<(u64, String)>, LoApiError> {
        let store = self.store.lock().map_err(|_| {
            LoApiError::new(
                "PERSIST_FAILED",
                ErrorCategory::Internal,
                "control db lock poisoned",
            )
        })?;
        let rec = store.get_aggregate("repository", repo_id).map_err(|e| {
            LoApiError::new(
                "PERSIST_FAILED",
                ErrorCategory::Internal,
                format!("read repository aggregate: {e}"),
            )
        })?;
        Ok(rec.map(|r| (r.version, r.state_json)))
    }

    fn list_repository_aggregates(&self) -> Result<Vec<(String, u64, String)>, LoApiError> {
        let store = self.store.lock().map_err(|_| {
            LoApiError::new(
                "PERSIST_FAILED",
                ErrorCategory::Internal,
                "control db lock poisoned",
            )
        })?;
        let recs = store.list_aggregates("repository").map_err(|e| {
            LoApiError::new(
                "PERSIST_FAILED",
                ErrorCategory::Internal,
                format!("list repository aggregates: {e}"),
            )
        })?;
        Ok(recs
            .into_iter()
            .map(|r| (r.aggregate_id, r.version, r.state_json))
            .collect())
    }

    fn save_repository_aggregate(
        &self,
        repo_id: &str,
        expected_version: u64,
        state_json: &str,
    ) -> Result<u64, LoApiError> {
        let mut store = self.store.lock().map_err(|_| {
            LoApiError::new(
                "PERSIST_FAILED",
                ErrorCategory::Internal,
                "control db lock poisoned",
            )
        })?;
        store
            .save_aggregate("repository", repo_id, expected_version, state_json)
            .map_err(|e| match e {
                lo_state_store::StoreError::RevisionConflict { expected, actual } => {
                    LoApiError::new(
                        "CAS_CONFLICT",
                        ErrorCategory::Conflict,
                        format!(
                            "repository aggregate conflict expected={expected} actual={actual}"
                        ),
                    )
                }
                other => LoApiError::new(
                    "PERSIST_FAILED",
                    ErrorCategory::Internal,
                    format!("persist repository aggregate: {other}"),
                ),
            })
    }

    fn get_branch_aggregate(
        &self,
        repo_id: &str,
        branch: &str,
    ) -> Result<Option<(u64, String)>, LoApiError> {
        let store = self.store.lock().map_err(|_| {
            LoApiError::new(
                "PERSIST_FAILED",
                ErrorCategory::Internal,
                "control db lock poisoned",
            )
        })?;
        let key = format!("{repo_id}/{branch}");
        let rec = store.get_aggregate("branch", &key).map_err(|e| {
            LoApiError::new(
                "PERSIST_FAILED",
                ErrorCategory::Internal,
                format!("read branch aggregate: {e}"),
            )
        })?;
        Ok(rec.map(|r| (r.version, r.state_json)))
    }

    fn list_branch_aggregates(
        &self,
        repo_id: &str,
    ) -> Result<Vec<(String, u64, String)>, LoApiError> {
        let store = self.store.lock().map_err(|_| {
            LoApiError::new(
                "PERSIST_FAILED",
                ErrorCategory::Internal,
                "control db lock poisoned",
            )
        })?;
        let recs = store.list_aggregates("branch").map_err(|e| {
            LoApiError::new(
                "PERSIST_FAILED",
                ErrorCategory::Internal,
                format!("list branch aggregates: {e}"),
            )
        })?;
        let prefix = format!("{repo_id}/");
        Ok(recs
            .into_iter()
            .filter(|r| r.aggregate_id.starts_with(&prefix))
            .map(|r| (r.aggregate_id, r.version, r.state_json))
            .collect())
    }

    fn save_branch_aggregate(
        &self,
        repo_id: &str,
        branch: &str,
        expected_version: u64,
        state_json: &str,
    ) -> Result<u64, LoApiError> {
        let mut store = self.store.lock().map_err(|_| {
            LoApiError::new(
                "PERSIST_FAILED",
                ErrorCategory::Internal,
                "control db lock poisoned",
            )
        })?;
        let key = format!("{repo_id}/{branch}");
        store
            .save_aggregate("branch", &key, expected_version, state_json)
            .map_err(|e| match e {
                lo_state_store::StoreError::RevisionConflict { expected, actual } => {
                    LoApiError::new(
                        "CAS_CONFLICT",
                        ErrorCategory::Conflict,
                        format!("branch aggregate conflict expected={expected} actual={actual}"),
                    )
                }
                other => LoApiError::new(
                    "PERSIST_FAILED",
                    ErrorCategory::Internal,
                    format!("persist branch aggregate: {other}"),
                ),
            })
    }
}

impl Server {
    pub fn new(config: ServerConfig) -> Result<Self, String> {
        config.validate()?;
        fs::create_dir_all(&config.state_dir).map_err(|e| format!("create state dir: {e}"))?;
        let state_path = config.state_dir.join("state.json");
        let db_path = config.state_dir.join(CONTROL_DB_FILE);
        let audit_path = config.state_dir.join("audit.jsonl");
        let admin_path = config.state_dir.join("admin.token");
        private_dir(&config.state_dir)?;
        let mut store =
            lo_state_store::Store::open(&db_path).map_err(|e| format!("open control db: {e}"))?;
        let migration = store
            .migrate()
            .map_err(|e| format!("migrate control db: {e}"))?;
        if !migration.integrity_ok {
            return Err("control db integrity check failed".into());
        }
        store
            .reconcile_interrupted_operations()
            .map_err(|e| format!("reconcile interrupted operations: {e}"))?;
        private_file(&db_path)?;
        for side in ["state.db-wal", "state.db-shm"] {
            let p = config.state_dir.join(side);
            if p.exists() {
                private_file(&p)?;
            }
        }
        let stored_state = store
            .load_control_state()
            .map_err(|e| format!("load control state: {e}"))?;
        if stored_state.is_some() && state_path.exists() {
            return Err(
                "ambiguous control state: both state.db and legacy state.json exist; remove legacy state.json"
                    .into(),
            );
        }
        let legacy_state = if stored_state.is_none() && state_path.exists() {
            Some(fs::read_to_string(&state_path).map_err(|e| format!("read legacy state: {e}"))?)
        } else {
            None
        };
        let state_exists = stored_state.is_some() || legacy_state.is_some();
        let initial_revision = stored_state.as_ref().map(|(r, _)| *r).unwrap_or(0);
        let mut loaded_partitioned = false;
        let mut st = if let Some((_, raw)) = &stored_state {
            if let Some(ws) = load_partitioned_web_state(&store, raw)? {
                loaded_partitioned = true;
                ws
            } else {
                WebState::from_json(
                    &json::parse(raw).map_err(|e| format!("parse state db json: {e}"))?,
                )?
            }
        } else if let Some(raw) = &legacy_state {
            WebState::from_json(&json::parse(raw).map_err(|e| format!("parse legacy state: {e}"))?)?
        } else {
            let token = std::env::var("LO_ADMIN_TOKEN")
                .ok()
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| random_token("admin"));
            let mut ws = WebState::new();
            let admin = Identity {
                identity_id: ws.id("id"),
                issuer: "local".into(),
                subject: "admin".into(),
                kind: "user".into(),
                display_name: "bootstrap admin".into(),
                scopes: vec!["admin".into(), "audit:read".into()],
                status: "ACTIVE".into(),
                expires_at: None,
            };
            ws.tokens
                .insert(sha256_hex(token.as_bytes()), admin.identity_id.clone());
            ws.identities.insert(admin.identity_id.clone(), admin);
            ws.next_audit_seq = 1;
            let mut f = OpenOptions::new()
                .create_new(true)
                .write(true)
                .open(&admin_path)
                .map_err(|e| format!("write admin token: {e}"))?;
            f.write_all(token.as_bytes())
                .map_err(|e| format!("write admin token: {e}"))?;
            f.sync_all().map_err(|e| format!("sync admin token: {e}"))?;
            private_file(&admin_path)?;
            sync_dir(&config.state_dir).map_err(|e| format!("sync state dir: {e}"))?;
            ws
        };
        st.browser_origin_allowlist = config.cors_allow_origins.clone();
        if audit_path.exists() {
            private_file(&audit_path)?;
        }
        if admin_path.exists() {
            private_file(&admin_path)?;
        }
        let admin_token = if state_exists {
            fs::read_to_string(&admin_path)
                .map_err(|e| format!("read admin token: {e}"))?
                .trim()
                .to_string()
        } else {
            fs::read_to_string(&admin_path)
                .unwrap_or_default()
                .trim()
                .to_string()
        };
        // Events are persisted outside the control-state JSON snapshot so event
        // appends do not serialize the whole control plane.
        let events_active = config.state_dir.join(EVENTS_ACTIVE_FILE);
        let events_archive = config.state_dir.join(EVENTS_ARCHIVE_FILE);
        let has_event_files = events_active.exists() || events_archive.exists();
        let mut full_events = if has_event_files {
            let archive = parse_events_file(&events_archive, "event archive")?;
            let active = parse_events_file(&events_active, "event log")?;
            let archived_len = archive.len() as u64;
            let mut combined = archive;
            for rec in active.into_iter().filter(|r| r.seq > archived_len) {
                combined.push(rec);
            }
            combined
        } else {
            st.events.clone()
        };
        if has_event_files || !full_events.is_empty() {
            for (idx, rec) in full_events.iter().enumerate() {
                if rec.seq != idx as u64 + 1 {
                    return Err(format!("event ledger sequence break at record {}", idx + 1));
                }
            }
        }
        let keep_from = if config.event_retention > 0 {
            full_events.len().saturating_sub(config.event_retention)
        } else {
            0
        };
        if keep_from > 0 {
            write_events_file_atomic(&events_archive, "event archive", &full_events[..keep_from])?;
        } else if events_archive.exists() {
            fs::remove_file(&events_archive).map_err(|e| format!("remove event archive: {e}"))?;
            sync_dir(&config.state_dir).map_err(|e| format!("sync state dir: {e}"))?;
        }
        st.events = full_events[keep_from..].to_vec();
        write_events_file_atomic(&events_active, "event log", &st.events)?;
        let event_log_records = st.events.len();
        st.next_event_seq = full_events.last().map(|e| e.seq + 1).unwrap_or(1);
        // Transfer sessions live in their own snapshot file so control-state
        // persistence does not rewrite frame/ack state on unrelated requests.
        let sessions_path = config.state_dir.join(SESSIONS_FILE);
        if sessions_path.exists() {
            st.sessions = parse_sessions_file(&sessions_path)?;
        } else if !st.sessions.is_empty() {
            write_sessions_file(&config.state_dir, &st.sessions)?;
        }
        // Load and verify the full audit chain (independent append-only ledger)
        // before validating checkpoints, then bound the in-memory tail.
        let full_audit = load_full_audit(&config.state_dir)?;
        let audit_key = load_or_create_audit_key(&config.state_dir)?;
        let verifying_key = audit_key.verifying_key();
        let audit_keys = load_audit_keyring(&config.state_dir, &verifying_key)?;
        let existing_checkpoint =
            verify_checkpoint_file(&config.state_dir, &audit_keys, &full_audit)?;
        if let Some(anchor) = &config.audit_anchor {
            let _ = verify_audit_anchor(anchor, &audit_keys, &full_audit)?;
        }
        let head_seq = full_audit.len() as u64;
        let head_hash = full_audit
            .last()
            .map(|r| r.hash.clone())
            .unwrap_or_default();
        if existing_checkpoint.as_ref().map(|(s, h)| (*s, h.as_str()))
            != Some((head_seq, head_hash.as_str()))
        {
            let cp = make_audit_checkpoint(&audit_key, head_seq, &head_hash);
            write_checkpoint_file(&config.state_dir, &cp)?;
            append_anchor_for_config(&config, &cp)?;
        } else {
            if let Some(anchor) = &config.audit_anchor {
                let anchor_last = verify_audit_anchor(anchor, &audit_keys, &full_audit)?;
                if anchor_last.as_ref().map(|(s, h)| (*s, h.as_str()))
                    != Some((head_seq, head_hash.as_str()))
                {
                    let cp = make_audit_checkpoint(&audit_key, head_seq, &head_hash);
                    append_anchor_for_config(&config, &cp)?;
                }
            }
        }
        let keep_from = if config.audit_retention > 0 {
            full_audit.len().saturating_sub(config.audit_retention)
        } else {
            0
        };
        sync_audit_archive(&config.state_dir, &full_audit[..keep_from])?;
        st.audit = full_audit[keep_from..].to_vec();
        write_audit_log_tail(&config.state_dir, &st.audit)?;
        let audit_log_records = st.audit.len();
        st.next_audit_seq = head_seq + 1;
        let current_entries = control_entries(&st);
        let meta_json = control_meta_json(&st);
        let needs_partition_write = stored_state.is_none() || !loaded_partitioned;
        let (state_revision, persisted_entries) = if needs_partition_write {
            let expected = if stored_state.is_some() {
                initial_revision
            } else {
                0
            };
            let writes: Vec<lo_state_store::AggregateWrite> = current_entries
                .iter()
                .map(
                    |((kind, id), state_json)| lo_state_store::AggregateWrite::Upsert {
                        kind: kind.clone(),
                        aggregate_id: id.clone(),
                        state_json: state_json.clone(),
                    },
                )
                .collect();
            let rev = store
                .save_partitioned_control_state(expected, &meta_json, &writes)
                .map_err(|e| format!("persist initial control state: {e}"))?;
            if stored_state.is_none() && legacy_state.is_some() {
                fs::remove_file(&state_path)
                    .map_err(|e| format!("remove migrated legacy state.json: {e}"))?;
                let _ = fs::remove_file(config.state_dir.join("state.json.tmp"));
                sync_dir(&config.state_dir).map_err(|e| format!("sync state dir: {e}"))?;
            }
            (rev, current_entries)
        } else {
            (initial_revision, current_entries)
        };
        if let Some(issuer) = &config.oidc_issuer {
            let source = match &config.oidc_jwks {
                Some(path) => OidcSource::File(path.clone()),
                None => OidcSource::Discovery(issuer.clone()),
            };
            let parsed = fetch_oidc_jwks(&source)?;
            let keys = parse_jwks(&parsed)?;
            if keys.is_empty() {
                return Err("OIDC JWKS contains no usable Ed25519/RSA keys".into());
            }
            st.oidc = Some(OidcConfig {
                issuer: issuer.clone(),
                audience: config.oidc_audience.clone(),
                source,
                keys: Arc::new(Mutex::new(OidcKeysCache {
                    keys,
                    last_refresh: None,
                })),
            });
        }
        let tls_config = match (&config.tls_cert, &config.tls_key) {
            (Some(cert_path), Some(key_path)) => {
                Some(Arc::new(load_tls_config(cert_path, key_path)?))
            }
            _ => None,
        };
        let object_store_gateway = match &config.object_store {
            Some(settings) => {
                let target = parse_target(&settings.target)
                    .map_err(|error| format!("objectstore gateway target: {error}"))?;
                let provider = Provider::parse(&settings.provider).ok_or_else(|| {
                    format!("objectstore gateway provider: {}", settings.provider)
                })?;
                let mut credentials =
                    Credentials::new(&settings.access_key_id, &settings.secret_access_key);
                if let Some(token) = &settings.session_token {
                    credentials = credentials.with_session_token(token);
                }
                let mut s3 = lo_remote_objectstore::S3Config::new(
                    target.bucket.clone(),
                    credentials,
                );
                s3.key_prefix = target.prefix.clone();
                s3.provider = provider;
                s3.region = settings.region.clone();
                s3.endpoint = settings.endpoint.clone();
                s3.presign_endpoint = settings.presign_endpoint.clone();
                s3.path_style = settings.path_style;
                let client = lo_remote_objectstore::S3Client::new(s3)
                    .map_err(|error| format!("objectstore gateway client: {error}"))?;
                Some(ObjectStoreGatewayState {
                    peer: ObjectStorePeer::new(client, PeerLayout::default()),
                    default_presign_seconds: settings.default_presign_seconds,
                    max_presign_seconds: settings.max_presign_seconds,
                })
            }
            None => None,
        };
        Ok(Self {
            config,
            state: Arc::new(Mutex::new(st)),
            store: Arc::new(Mutex::new(store)),
            state_revision: Arc::new(AtomicU64::new(state_revision)),
            admin_token,
            task_executor: HostTaskExecutor::new(Arc::new(LocalHost::new())),
            audit_key: Mutex::new(audit_key),
            tls_config,
            active_connections: Arc::new(AtomicUsize::new(0)),
            shutdown: Arc::new(AtomicBool::new(false)),
            audit_log_records: Arc::new(AtomicUsize::new(audit_log_records)),
            dirty_sessions: Mutex::new(BTreeSet::new()),
            event_log_records: Arc::new(AtomicUsize::new(event_log_records)),
            persisted_entries: Mutex::new(persisted_entries),
            object_store_gateway,
        })
    }
    pub fn admin_token(&self) -> &str {
        &self.admin_token
    }

    fn ensure_repository_aggregate(&self, repo: &Repo) -> Result<(), String> {
        let id = RepoId::parse(repo.repo_id.clone())
            .map_err(|e| format!("invalid repository id: {e}"))?;
        let dom = Repository::new(id, repo.name.clone())
            .map_err(|e| format!("invalid repository domain state: {e}"))?;
        let json = Json::obj(vec![
            ("repo_id", Json::s(repo.repo_id.clone())),
            ("name", Json::s(dom.name.clone())),
            ("state", Json::s("ACTIVE")),
            ("generation", Json::Num(dom.generation as i64)),
            ("origin", Json::s("NATIVE")),
        ])
        .dump();
        let mut store = self
            .store
            .lock()
            .map_err(|_| "control db lock poisoned".to_string())?;
        if store
            .get_aggregate("repository", &repo.repo_id)
            .map_err(|e| format!("read repository aggregate: {e}"))?
            .is_none()
        {
            store
                .save_aggregate("repository", &repo.repo_id, 0, &json)
                .map_err(|e| format!("persist repository aggregate: {e}"))?;
        }
        Ok(())
    }

    fn sync_branch_aggregate(
        &self,
        repo_id: &str,
        branch_name: &str,
        current_head: Option<&str>,
        new_head: Option<&str>,
    ) -> Result<(), String> {
        let key = format!("{repo_id}/{branch_name}");
        let mut store = self
            .store
            .lock()
            .map_err(|_| "control db lock poisoned".to_string())?;
        let existing = store
            .get_aggregate("branch", &key)
            .map_err(|e| format!("read branch aggregate: {e}"))?;
        let mut expected = 0u64;
        let safe_branch: String = format!("{repo_id}-{branch_name}")
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':' | '@') {
                    c
                } else {
                    '_'
                }
            })
            .take(120)
            .collect();
        let mut dom = Branch::new(
            BranchId::parse(safe_branch).map_err(|e| format!("invalid branch id: {e}"))?,
            RepoId::parse(repo_id.to_string())
                .map_err(|e| format!("invalid repository id: {e}"))?,
            branch_name.to_string(),
        )
        .map_err(|e| format!("invalid branch domain state: {e}"))?;
        if let Some(rec) = &existing {
            expected = rec.version;
            if let Ok(parsed) = json::parse(&rec.state_json) {
                dom.generation = parsed.get_i64("generation").unwrap_or(1).max(1) as u64;
                dom.head = parsed
                    .get_str("head")
                    .filter(|h| !h.is_empty())
                    .map(|h| RevisionId::parse(h.to_string()))
                    .transpose()
                    .map_err(|e| format!("invalid branch head: {e}"))?;
                dom.state = BranchState::Active;
            }
        }
        if let Some(h) = current_head.filter(|h| !h.is_empty()) {
            if dom.head.as_ref().map(|x| x.as_str()) != Some(h) {
                let head = RevisionId::parse(h.to_string())
                    .map_err(|e| format!("invalid branch head: {e}"))?;
                dom.advance_head(dom.generation, head)
                    .map_err(|e| format!("branch domain advance: {e}"))?;
            }
        }
        if let Some(h) = new_head.filter(|h| !h.is_empty()) {
            if dom.head.as_ref().map(|x| x.as_str()) != Some(h) {
                let head = RevisionId::parse(h.to_string())
                    .map_err(|e| format!("invalid branch head: {e}"))?;
                dom.advance_head(dom.generation, head)
                    .map_err(|e| format!("branch domain advance: {e}"))?;
            }
        }
        let json = Json::obj(vec![
            ("branch_id", Json::s(format!("{repo_id}:{branch_name}"))),
            ("repository_id", Json::s(repo_id)),
            ("name", Json::s(branch_name)),
            ("state", Json::s("ACTIVE")),
            ("generation", Json::Num(dom.generation as i64)),
            (
                "head",
                dom.head
                    .map(|h| Json::s(h.as_str().to_string()))
                    .unwrap_or(Json::Null),
            ),
        ])
        .dump();
        store
            .save_aggregate("branch", &key, expected, &json)
            .map_err(|e| format!("persist branch aggregate: {e}"))?;
        Ok(())
    }

    fn persist(&self, st: &WebState) -> Result<(), String> {
        let current = control_entries(st);
        let meta_json = control_meta_json(st);
        let mut writes: Vec<lo_state_store::AggregateWrite> = Vec::new();
        {
            let persisted = self
                .persisted_entries
                .lock()
                .map_err(|_| "persisted state lock poisoned".to_string())?;
            for ((kind, id), json) in &current {
                if persisted.get(&(kind.clone(), id.clone())) != Some(json) {
                    writes.push(lo_state_store::AggregateWrite::Upsert {
                        kind: kind.clone(),
                        aggregate_id: id.clone(),
                        state_json: json.clone(),
                    });
                }
            }
            for (kind, id) in persisted.keys() {
                if !current.contains_key(&(kind.clone(), id.clone())) {
                    writes.push(lo_state_store::AggregateWrite::Delete {
                        kind: kind.clone(),
                        aggregate_id: id.clone(),
                    });
                }
            }
        }
        let expected = self.state_revision.load(Ordering::SeqCst);
        let mut store = self
            .store
            .lock()
            .map_err(|_| "control db lock poisoned".to_string())?;
        let next = store
            .save_partitioned_control_state(expected, &meta_json, &writes)
            .map_err(|e| format!("persist control state: {e}"))?;
        self.state_revision.store(next, Ordering::SeqCst);
        drop(store);
        {
            let mut persisted = self
                .persisted_entries
                .lock()
                .map_err(|_| "persisted state lock poisoned".to_string())?;
            *persisted = current;
        }
        let dirty: Vec<String> = self
            .dirty_sessions
            .lock()
            .map_err(|_| "session dirty lock poisoned".to_string())?
            .iter()
            .cloned()
            .collect();
        if !dirty.is_empty() {
            write_sessions_file(&self.config.state_dir, &st.sessions)?;
            if let Ok(mut d) = self.dirty_sessions.lock() {
                for id in dirty {
                    d.remove(&id);
                }
            }
        }
        private_file(&self.config.state_dir.join(CONTROL_DB_FILE))?;
        for side in ["state.db-wal", "state.db-shm"] {
            let p = self.config.state_dir.join(side);
            if p.exists() {
                private_file(&p)?;
            }
        }
        Ok(())
    }
    fn append_audit(
        &self,
        st: &mut WebState,
        actor: &str,
        actor_kind: &str,
        device_id: &str,
        operation: &str,
        resource: &str,
        policy_version: Option<u32>,
        result: &str,
        trace_id: &str,
    ) -> Result<AuditRecord, String> {
        let prev = st.audit.last().map(|r| r.hash.clone()).unwrap_or_default();
        let mut rec = AuditRecord {
            seq: st.next_audit_seq,
            timestamp: now_secs(),
            actor: actor.into(),
            actor_kind: actor_kind.into(),
            device_id: device_id.into(),
            operation: operation.into(),
            resource: resource.into(),
            policy_version,
            result: result.into(),
            trace_id: trace_id.into(),
            prev_hash: prev,
            hash: String::new(),
        };
        rec.hash = hash_audit(&rec);
        let path = self.config.state_dir.join("audit.jsonl");
        let line = rec.to_json().dump() + "\n";
        let mut opts = OpenOptions::new();
        opts.create(true).append(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts
            .open(&path)
            .map_err(|e| format!("audit unavailable: {e}"))?;
        f.write_all(line.as_bytes())
            .map_err(|e| format!("audit unavailable: {e}"))?;
        f.flush().map_err(|e| format!("audit unavailable: {e}"))?;
        f.sync_data()
            .map_err(|e| format!("audit unavailable: {e}"))?;
        st.next_audit_seq += 1;
        st.audit.push(rec.clone());
        let log_records = self.audit_log_records.fetch_add(1, Ordering::SeqCst) + 1;
        if self.config.audit_retention > 0 && st.audit.len() > self.config.audit_retention {
            let excess = st.audit.len() - self.config.audit_retention;
            let archived: Vec<AuditRecord> = st.audit.drain(..excess).collect();
            append_audit_archive(&self.config.state_dir, &archived)?;
            let slack = (self.config.audit_retention / 2).max(1);
            if log_records >= self.config.audit_retention + slack {
                write_audit_log_tail(&self.config.state_dir, &st.audit)?;
                self.audit_log_records
                    .store(st.audit.len(), Ordering::SeqCst);
            }
        }
        if rec.seq % self.config.audit_checkpoint_interval == 0 {
            let cp = {
                let key = self.audit_key.lock().unwrap();
                make_audit_checkpoint(&key, rec.seq, &rec.hash)
            };
            write_checkpoint_file(&self.config.state_dir, &cp)?;
            append_anchor_for_config(&self.config, &cp)?;
        }
        Ok(rec)
    }

    fn add_event(
        &self,
        st: &mut WebState,
        event_type: &str,
        operation_id: &str,
        repo_id: Option<&str>,
        session_id: Option<&str>,
        payload: Json,
    ) -> Result<EventRec, String> {
        let seq = st.next_event_seq;
        st.next_event_seq += 1;
        let rec = EventRec {
            seq,
            event_id: format!("evt-{seq}"),
            event_type: event_type.into(),
            operation_id: operation_id.into(),
            repo_id: repo_id.map(str::to_string),
            session_id: session_id.map(str::to_string),
            timestamp: now_secs(),
            payload,
        };
        let active_path = self.config.state_dir.join(EVENTS_ACTIVE_FILE);
        append_event_file(&active_path, "event log", &rec)?;
        st.events.push(rec.clone());
        let log_records = self.event_log_records.fetch_add(1, Ordering::SeqCst) + 1;
        if self.config.event_retention > 0 && st.events.len() > self.config.event_retention {
            let excess = st.events.len() - self.config.event_retention;
            let archived: Vec<EventRec> = st.events.drain(..excess).collect();
            let archive_path = self.config.state_dir.join(EVENTS_ARCHIVE_FILE);
            for ev in &archived {
                append_event_file(&archive_path, "event archive", ev)?;
            }
            let slack = (self.config.event_retention / 2).max(1);
            if log_records >= self.config.event_retention + slack {
                write_events_file_atomic(&active_path, "event log", &st.events)?;
                self.event_log_records
                    .store(st.events.len(), Ordering::SeqCst);
            }
        }
        self.persist(st)?;
        Ok(rec)
    }
}

const SESSIONS_FILE: &str = "sessions.json";
fn parse_sessions_file(path: &Path) -> Result<BTreeMap<String, TransferSession>, String> {
    if !path.exists() {
        return Ok(BTreeMap::new());
    }
    let raw = fs::read_to_string(path).map_err(|e| format!("read {SESSIONS_FILE}: {e}"))?;
    let v = json::parse(&raw).map_err(|e| format!("parse {SESSIONS_FILE}: {e}"))?;
    let mut out = BTreeMap::new();
    let arr = v
        .as_arr()
        .ok_or_else(|| format!("{SESSIONS_FILE} must be an array"))?;
    for item in arr {
        let sess = TransferSession::from_json(item);
        out.insert(sess.session_id.clone(), sess);
    }
    Ok(out)
}
fn write_sessions_file(
    state_dir: &Path,
    sessions: &BTreeMap<String, TransferSession>,
) -> Result<(), String> {
    let path = state_dir.join(SESSIONS_FILE);
    let arr = Json::Arr(sessions.values().map(|x| x.to_json()).collect());
    atomic_write_private(&path, SESSIONS_FILE, arr.dump().as_bytes())
}

const EVENTS_ACTIVE_FILE: &str = "events.jsonl";
const EVENTS_ARCHIVE_FILE: &str = "events-archive.jsonl";
fn parse_events_file(path: &Path, label: &str) -> Result<Vec<EventRec>, String> {
    if !path.exists() {
        return Ok(Vec::new());
    }
    let raw = fs::read_to_string(path).map_err(|e| format!("read {label}: {e}"))?;
    let mut out = Vec::new();
    for (idx, line) in raw.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let v = json::parse(line).map_err(|e| format!("{label} line {}: {e}", idx + 1))?;
        out.push(EventRec::from_json(&v));
    }
    Ok(out)
}
fn write_events_file_atomic(path: &Path, label: &str, records: &[EventRec]) -> Result<(), String> {
    let mut out = Vec::new();
    for rec in records {
        out.extend_from_slice((rec.to_json().dump() + "\n").as_bytes());
    }
    atomic_write_private(path, label, &out)
}
fn append_event_file(path: &Path, label: &str, rec: &EventRec) -> Result<(), String> {
    let mut opts = OpenOptions::new();
    opts.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(path).map_err(|e| format!("write {label}: {e}"))?;
    f.write_all((rec.to_json().dump() + "\n").as_bytes())
        .map_err(|e| format!("write {label}: {e}"))?;
    f.sync_data().map_err(|e| format!("sync {label}: {e}"))?;
    Ok(())
}

fn hash_audit(rec: &AuditRecord) -> String {
    sha256_hex(rec.canonical().as_bytes())
}

fn parent_dir(path: &Path) -> &Path {
    path.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
}

fn create_private_tmp(path: &Path, label: &str) -> Result<(PathBuf, File), String> {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("state");
    for _ in 0..8 {
        let mut nonce = [0u8; 16];
        getrandom::getrandom(&mut nonce)
            .map_err(|e| format!("write {label}: RNG unavailable: {e}"))?;
        let tmp = path.with_file_name(format!(".{name}.tmp-{}", hex(&nonce)));
        let mut opts = OpenOptions::new();
        opts.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        match opts.open(&tmp) {
            Ok(file) => return Ok((tmp, file)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("write {label}: {e}")),
        }
    }
    Err(format!(
        "write {label}: could not allocate a unique temporary file"
    ))
}

fn atomic_write_private(path: &Path, label: &str, bytes: &[u8]) -> Result<(), String> {
    let parent = parent_dir(path);
    let (tmp, mut f) = create_private_tmp(path, label)?;
    let result = (|| -> Result<(), String> {
        private_file(&tmp)?;
        f.write_all(bytes)
            .map_err(|e| format!("write {label}: {e}"))?;
        f.sync_all().map_err(|e| format!("sync {label}: {e}"))?;
        drop(f);
        fs::rename(&tmp, path).map_err(|e| format!("commit {label}: {e}"))?;
        sync_dir(parent).map_err(|e| format!("sync state dir: {e}"))?;
        Ok(())
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

fn sync_dir(path: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        // Open the directory read-only so the rename is durable across power loss.
        let f = OpenOptions::new().read(true).custom_flags(0).open(path)?;
        f.sync_all()?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

fn b64url_decode(s: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut buf: u32 = 0;
    let mut bits = 0u8;
    for c in s.bytes() {
        if c == b'=' {
            break;
        }
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'-' => 62,
            b'_' => 63,
            _ => return Err("invalid base64url".into()),
        } as u32;
        buf = (buf << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xff) as u8);
        }
    }
    Ok(out)
}
fn b64url_encode(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::new();
    let mut i = 0;
    while i < bytes.len() {
        let b0 = bytes[i] as u32;
        let b1 = if i + 1 < bytes.len() {
            bytes[i + 1] as u32
        } else {
            0
        };
        let b2 = if i + 2 < bytes.len() {
            bytes[i + 2] as u32
        } else {
            0
        };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(ALPHABET[((n >> 18) & 63) as usize] as char);
        out.push(ALPHABET[((n >> 12) & 63) as usize] as char);
        if i + 1 < bytes.len() {
            out.push(ALPHABET[((n >> 6) & 63) as usize] as char);
        }
        if i + 2 < bytes.len() {
            out.push(ALPHABET[(n & 63) as usize] as char);
        }
        i += 3;
    }
    out
}
fn parse_jwks(v: &Json) -> Result<Vec<OidcKey>, String> {
    let arr = v.get_arr("keys").ok_or("JWKS missing keys array")?;
    let mut keys = Vec::new();
    for jwk in arr {
        let kty = jwk.get_str("kty").unwrap_or("");
        let kid = jwk.get_str("kid").map(str::to_string);
        let alg = jwk
            .get_str("alg")
            .unwrap_or(match kty {
                "OKP" => "EdDSA",
                "RSA" => "RS256",
                _ => "",
            })
            .to_string();
        if kty == "OKP" && jwk.get_str("crv") == Some("Ed25519") {
            if let Some(x) = jwk.get_str("x") {
                let bytes = b64url_decode(x)?;
                if bytes.len() == 32 {
                    let mut k = [0u8; 32];
                    k.copy_from_slice(&bytes);
                    keys.push(OidcKey {
                        kid,
                        alg,
                        public_key: OidcPublicKey::Ed25519(k),
                    });
                }
            }
        } else if kty == "RSA" && alg == "RS256" {
            if let (Some(n), Some(e)) = (jwk.get_str("n"), jwk.get_str("e")) {
                let n = b64url_decode(n)?;
                let e = b64url_decode(e)?;
                if !n.is_empty() && !e.is_empty() {
                    keys.push(OidcKey {
                        kid,
                        alg,
                        public_key: OidcPublicKey::Rsa { n, e },
                    });
                }
            }
        }
    }
    Ok(keys)
}

fn http_json_request(
    method: &str,
    url: &str,
    headers: &[(&str, &str)],
    body: Option<&str>,
) -> Result<(String, String), String> {
    let (scheme, rest) = url
        .split_once("://")
        .ok_or_else(|| format!("invalid HTTP URL {url}"))?;
    let (authority, path) = match rest.split_once('/') {
        Some((a, p)) => (a, format!("/{p}")),
        None => (rest, "/".to_string()),
    };
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) if !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()) => (
            h,
            p.parse::<u16>()
                .map_err(|_| format!("invalid port in {url}"))?,
        ),
        _ => (authority, if scheme == "https" { 443 } else { 80 }),
    };
    let mut tcp = std::net::TcpStream::connect((host, port))
        .map_err(|e| format!("HTTP connect {host}:{port}: {e}"))?;
    tcp.set_read_timeout(Some(Duration::from_secs(15))).ok();
    tcp.set_write_timeout(Some(Duration::from_secs(15))).ok();
    let mut req = format!(
        "{method} {path} HTTP/1.1\r\nHost: {authority}\r\nAccept: application/json\r\nConnection: close\r\n"
    );
    for (k, v) in headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    if let Some(b) = body {
        req.push_str(&format!(
            "Content-Type: application/json\r\nContent-Length: {}\r\n",
            b.len()
        ));
    }
    req.push_str("\r\n");
    if let Some(b) = body {
        req.push_str(b);
    }
    let raw = if scheme == "https" {
        let mut roots = rustls::RootCertStore::empty();
        roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        let cfg = rustls::ClientConfig::builder()
            .with_root_certificates(roots)
            .with_no_client_auth();
        let server_name = rustls::pki_types::ServerName::try_from(host.to_string())
            .map_err(|_| format!("invalid TLS host {host}"))?;
        let conn = rustls::ClientConnection::new(Arc::new(cfg), server_name)
            .map_err(|e| format!("TLS setup: {e}"))?;
        let mut tls = rustls::StreamOwned::new(conn, tcp);
        tls.write_all(req.as_bytes())
            .map_err(|e| format!("HTTP write: {e}"))?;
        let mut out = Vec::new();
        tls.read_to_end(&mut out)
            .map_err(|e| format!("HTTP read: {e}"))?;
        out
    } else if scheme == "http" {
        tcp.write_all(req.as_bytes())
            .map_err(|e| format!("HTTP write: {e}"))?;
        let mut out = Vec::new();
        tcp.read_to_end(&mut out)
            .map_err(|e| format!("HTTP read: {e}"))?;
        out
    } else {
        return Err(format!("unsupported URL scheme in {url}"));
    };
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| format!("malformed HTTP response from {url}"))?;
    let resp_headers = String::from_utf8_lossy(&raw[..split]);
    let status = resp_headers
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .unwrap_or("")
        .to_string();
    let mut decoded = raw[split + 4..].to_vec();
    if resp_headers
        .to_ascii_lowercase()
        .contains("transfer-encoding: chunked")
    {
        let mut out = Vec::new();
        let mut rest = &decoded[..];
        loop {
            let Some(pos) = rest.windows(2).position(|w| w == b"\r\n") else {
                break;
            };
            let size_line = String::from_utf8_lossy(&rest[..pos]);
            let size = usize::from_str_radix(size_line.split(';').next().unwrap_or("").trim(), 16)
                .map_err(|_| format!("bad chunk header from {url}"))?;
            rest = &rest[pos + 2..];
            if size == 0 {
                break;
            }
            if rest.len() < size + 2 {
                return Err(format!("truncated chunk from {url}"));
            }
            out.extend_from_slice(&rest[..size]);
            rest = &rest[size + 2..];
        }
        decoded = out;
    }
    if decoded.len() > 2 * 1024 * 1024 {
        return Err(format!("HTTP response from {url} exceeds 2 MiB"));
    }
    let text =
        String::from_utf8(decoded).map_err(|_| format!("HTTP response from {url} is not UTF-8"))?;
    Ok((status, text))
}

fn http_get_text(url: &str) -> Result<String, String> {
    let (status, body) = http_json_request("GET", url, &[], None)?;
    if status != "200" {
        return Err(format!("HTTP GET {url} returned HTTP {status}"));
    }
    Ok(body)
}

fn append_audit_anchor_http(
    url: &str,
    retention_secs: Option<u64>,
    auth_env: Option<&str>,
    checkpoint: &Json,
) -> Result<(), String> {
    let body = checkpoint.dump();
    let key = sha256_hex(body.as_bytes());
    let mut headers = vec![
        ("X-WORM-Idempotency-Key", key.as_str()),
        ("X-WORM-Mode", "COMPLIANCE"),
    ];
    let retention = retention_secs.map(|s| s.to_string());
    if let Some(r) = &retention {
        headers.push(("X-WORM-Retention-Seconds", r));
    }
    let auth = match auth_env {
        Some(name) => {
            let value = std::env::var(name)
                .ok()
                .filter(|v| !v.trim().is_empty())
                .ok_or_else(|| format!("audit WORM auth env {name} is not set or empty"))?;
            if value.contains(['\r', '\n']) {
                return Err(format!("audit WORM auth env {name} contains newline"));
            }
            Some(value)
        }
        None => None,
    };
    if let Some(value) = &auth {
        headers.push(("Authorization", value.as_str()));
    }
    let (status, _) = http_json_request("POST", url, &headers, Some(&body))
        .map_err(|e| format!("audit WORM anchor unavailable: {e}"))?;
    if !(200..300).contains(&status.parse::<u16>().unwrap_or(0)) {
        return Err(format!("audit WORM anchor unavailable: HTTP {status}"));
    }
    Ok(())
}

/// Fetch the OIDC JWKS from a pinned file or the issuer's discovery document.
fn fetch_oidc_jwks(source: &OidcSource) -> Result<Json, String> {
    let raw = match source {
        OidcSource::File(path) => fs::read_to_string(path)
            .map_err(|e| format!("read OIDC JWKS {}: {e}", path.display()))?,
        OidcSource::Discovery(issuer) => {
            validate_external_http_url("oidc_issuer", issuer)?;
            let base = issuer.trim_end_matches('/');
            let discovery_raw = http_get_text(&format!("{base}/.well-known/openid-configuration"))?;
            let discovery = json::parse(&discovery_raw)
                .map_err(|e| format!("parse OIDC discovery document: {e}"))?;
            if let Some(doc_issuer) = discovery.get_str("issuer") {
                if doc_issuer != issuer {
                    return Err(format!(
                        "OIDC discovery issuer mismatch: configured {issuer}, document {doc_issuer}"
                    ));
                }
            }
            let jwks_uri = discovery
                .get_str("jwks_uri")
                .ok_or_else(|| "OIDC discovery document has no jwks_uri".to_string())?;
            validate_external_http_url("OIDC jwks_uri", jwks_uri)?;
            http_get_text(jwks_uri)?
        }
    };
    json::parse(&raw).map_err(|e| format!("parse OIDC JWKS: {e}"))
}

fn refresh_oidc_keys(oidc: &OidcConfig) -> bool {
    {
        let cache = oidc.keys.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(last) = cache.last_refresh {
            if last.elapsed() < Duration::from_secs(30) {
                return false;
            }
        }
    }
    let Ok(parsed) = fetch_oidc_jwks(&oidc.source) else {
        return false;
    };
    let Ok(keys) = parse_jwks(&parsed) else {
        return false;
    };
    if keys.is_empty() {
        return false;
    }
    let mut cache = oidc.keys.lock().unwrap_or_else(|e| e.into_inner());
    cache.keys = keys;
    cache.last_refresh = Some(Instant::now());
    true
}

fn find_oidc_key(oidc: &OidcConfig, alg: &str, kid: Option<&str>) -> Option<OidcKey> {
    let find = |cache: &OidcKeysCache| {
        cache
            .keys
            .iter()
            .find(|k| k.alg == alg && (kid.is_none() || k.kid.as_deref() == kid))
            .cloned()
    };
    {
        let cache = oidc.keys.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(key) = find(&cache) {
            return Some(key);
        }
    }
    if refresh_oidc_keys(oidc) {
        let cache = oidc.keys.lock().unwrap_or_else(|e| e.into_inner());
        return find(&cache);
    }
    None
}

fn rsa_pkcs1_der(n: &[u8], e: &[u8]) -> Vec<u8> {
    fn len(out: &mut Vec<u8>, n: usize) {
        if n < 128 {
            out.push(n as u8);
        } else if n < 256 {
            out.push(0x81);
            out.push(n as u8);
        } else {
            out.push(0x82);
            out.push((n >> 8) as u8);
            out.push(n as u8);
        }
    }
    fn der_int(v: &[u8]) -> Vec<u8> {
        let mut i = 0;
        while i + 1 < v.len() && v[i] == 0 {
            i += 1;
        }
        let v = &v[i..];
        let pad = if v[0] & 0x80 != 0 { 1 } else { 0 };
        let mut out = vec![0x02];
        len(&mut out, v.len() + pad);
        if pad == 1 {
            out.push(0);
        }
        out.extend_from_slice(v);
        out
    }
    let mut rsa_pub = der_int(n);
    rsa_pub.extend(der_int(e));
    let mut out = vec![0x30];
    len(&mut out, rsa_pub.len());
    out.extend(rsa_pub);
    out
}
fn verify_oidc_token(st: &WebState, oidc: &OidcConfig, token: &str) -> ApiResult<Identity> {
    let parts: Vec<&str> = token.split('.').collect();
    if parts.len() != 3 {
        return Err(ApiError::new(401, "UNAUTHENTICATED", "invalid token"));
    }
    let header_raw = b64url_decode(parts[0])
        .map_err(|_| ApiError::new(401, "UNAUTHENTICATED", "invalid JWT header"))?;
    let claims_raw = b64url_decode(parts[1])
        .map_err(|_| ApiError::new(401, "UNAUTHENTICATED", "invalid JWT claims"))?;
    let sig = b64url_decode(parts[2])
        .map_err(|_| ApiError::new(401, "UNAUTHENTICATED", "invalid JWT signature"))?;
    let header_raw = std::str::from_utf8(&header_raw)
        .map_err(|_| ApiError::new(401, "UNAUTHENTICATED", "invalid JWT header"))?;
    let claims_raw = std::str::from_utf8(&claims_raw)
        .map_err(|_| ApiError::new(401, "UNAUTHENTICATED", "invalid JWT claims"))?;
    let header = json::parse(header_raw)
        .map_err(|_| ApiError::new(401, "UNAUTHENTICATED", "invalid JWT header"))?;
    let claims = json::parse(claims_raw)
        .map_err(|_| ApiError::new(401, "UNAUTHENTICATED", "invalid JWT claims"))?;
    let alg = header.get_str("alg").unwrap_or("");
    let kid = header.get_str("kid");
    let signing_input = format!("{}.{}", parts[0], parts[1]);
    let key = find_oidc_key(oidc, alg, kid)
        .ok_or_else(|| ApiError::new(401, "UNAUTHENTICATED", "unknown OIDC signing key"))?;
    let verified = match &key.public_key {
        OidcPublicKey::Ed25519(pk) => {
            if alg != "EdDSA" {
                false
            } else {
                VerifyingKey::from_bytes(pk)
                    .ok()
                    .and_then(|vk| {
                        Signature::from_slice(&sig)
                            .ok()
                            .map(|s| vk.verify(signing_input.as_bytes(), &s).is_ok())
                    })
                    .unwrap_or(false)
            }
        }
        OidcPublicKey::Rsa { n, e } => {
            if alg != "RS256" {
                false
            } else {
                let der = rsa_pkcs1_der(n, e);
                ring::signature::UnparsedPublicKey::new(
                    &ring::signature::RSA_PKCS1_2048_8192_SHA256,
                    der,
                )
                .verify(signing_input.as_bytes(), &sig)
                .is_ok()
            }
        }
    };
    if !verified {
        return Err(ApiError::new(
            401,
            "UNAUTHENTICATED",
            "invalid OIDC signature",
        ));
    }
    if claims.get_str("iss") != Some(oidc.issuer.as_str()) {
        return Err(ApiError::new(
            401,
            "UNAUTHENTICATED",
            "OIDC issuer mismatch",
        ));
    }
    if let Some(aud) = &oidc.audience {
        let ok = claims.get_str("aud") == Some(aud.as_str())
            || claims
                .get("aud")
                .map(|v| v.str_list().iter().any(|x| x == aud))
                .unwrap_or(false);
        if !ok {
            return Err(ApiError::new(
                401,
                "UNAUTHENTICATED",
                "OIDC audience mismatch",
            ));
        }
    }
    let exp = claims
        .get_i64("exp")
        .ok_or_else(|| ApiError::new(401, "TOKEN_EXPIRED", "OIDC token missing exp"))?;
    if exp <= now_secs() {
        return Err(ApiError::new(401, "TOKEN_EXPIRED", "OIDC token expired"));
    }
    if let Some(nbf) = claims.get_i64("nbf") {
        if nbf > now_secs() {
            return Err(ApiError::new(
                401,
                "UNAUTHENTICATED",
                "OIDC token not yet valid",
            ));
        }
    }
    let sub = claims
        .get_str("sub")
        .ok_or_else(|| ApiError::new(401, "UNAUTHENTICATED", "OIDC token missing sub"))?;
    st.identities
        .values()
        .find(|i| i.issuer == oidc.issuer && i.subject == sub)
        .cloned()
        .ok_or_else(|| ApiError::new(401, "UNAUTHENTICATED", "OIDC identity not provisioned"))
}
fn validate_active_identity(st: &WebState, ident: Identity) -> ApiResult<Identity> {
    if let Some(exp) = ident.expires_at {
        if exp <= now_secs() {
            return Err(ApiError::new(
                401,
                "TOKEN_EXPIRED",
                "identity credential expired",
            ));
        }
    }
    if ident.kind == "device" {
        let did = ident.subject.rsplit('#').next().unwrap_or("");
        match st.devices.get(did) {
            Some(d) if d.status == "ACTIVE" => {}
            _ => return Err(ApiError::new(403, "DEVICE_REVOKED", "device is not active")),
        }
    }
    if ident.status != "ACTIVE" {
        return Err(ApiError::new(
            403,
            "ACCOUNT_REVOKED",
            format!("identity status {}", ident.status),
        ));
    }
    Ok(ident)
}

fn authenticate_bearer(st: &WebState, req: &HttpRequest) -> ApiResult<Identity> {
    let token = req
        .bearer()
        .ok_or_else(|| ApiError::new(401, "UNAUTHENTICATED", "missing bearer token"))?;
    let hash = sha256_hex(token.as_bytes());
    let ident = if let Some(id) = st.tokens.get(&hash) {
        st.identities
            .get(id)
            .ok_or_else(|| ApiError::new(401, "UNAUTHENTICATED", "unknown identity"))?
            .clone()
    } else if let Some(oidc) = &st.oidc {
        verify_oidc_token(st, oidc, token)?
    } else {
        return Err(ApiError::new(401, "UNAUTHENTICATED", "invalid token"));
    };
    validate_active_identity(st, ident)
}

fn browser_origin_allowed(st: &WebState, req: &HttpRequest) -> bool {
    let Some(origin) = req.headers.get("origin") else {
        return false;
    };
    st.browser_origin_allowlist
        .iter()
        .any(|allowed| allowed != "*" && allowed == origin)
}

fn authenticate_browser_session(st: &WebState, req: &HttpRequest) -> ApiResult<Identity> {
    if !browser_origin_allowed(st, req) {
        return Err(ApiError::new(
            403,
            "ORIGIN_NOT_ALLOWED",
            "browser session requires an explicitly allowed origin",
        ));
    }
    if !matches!(req.method.as_str(), "GET" | "HEAD" | "OPTIONS")
        && req
            .headers
            .get(BROWSER_SESSION_HEADER)
            .map(String::as_str)
            != Some("1")
    {
        return Err(ApiError::new(
            403,
            "CSRF_HEADER_REQUIRED",
            "browser session writes require x-lore-mesh-session: 1",
        ));
    }
    let token = req
        .cookie(BROWSER_SESSION_COOKIE)
        .ok_or_else(|| ApiError::new(401, "UNAUTHENTICATED", "missing session cookie"))?;
    let hash = sha256_hex(token.as_bytes());
    let session = st
        .browser_sessions
        .get(&hash)
        .ok_or_else(|| ApiError::new(401, "SESSION_INVALID", "browser session is invalid"))?;
    if session.expires_at <= now_secs() {
        return Err(ApiError::new(
            401,
            "SESSION_EXPIRED",
            "browser session expired",
        ));
    }
    let ident = st
        .identities
        .get(&session.identity_id)
        .cloned()
        .ok_or_else(|| ApiError::new(401, "UNAUTHENTICATED", "unknown identity"))?;
    validate_active_identity(st, ident)
}

fn authenticate(st: &WebState, req: &HttpRequest) -> ApiResult<Identity> {
    if req.bearer().is_some() {
        return authenticate_bearer(st, req);
    }
    if req.cookie(BROWSER_SESSION_COOKIE).is_some() {
        return authenticate_browser_session(st, req);
    }
    Err(ApiError::new(
        401,
        "UNAUTHENTICATED",
        "missing bearer token or browser session",
    ))
}
fn is_admin(i: &Identity) -> bool {
    i.scopes.iter().any(|s| s == "admin" || s == "org:admin")
}
fn has_scope(i: &Identity, scope: &str) -> bool {
    is_admin(i) || i.scopes.iter().any(|s| s == scope)
}
fn can_write_repo(i: &Identity, repo_id: &str) -> bool {
    has_scope(i, &format!("repo:write:{repo_id}"))
}
fn can_read_repo(i: &Identity, repo_id: &str) -> bool {
    has_scope(i, &format!("repo:read:{repo_id}")) || has_scope(i, &format!("repo:write:{repo_id}"))
}

fn gateway_object_json(info: &ObjectInfo, name: &str) -> Json {
    Json::obj(vec![
        ("name", s(name)),
        ("key", s(&info.key)),
        ("size", Json::Num(info.size as i64)),
        (
            "etag",
            info.etag
                .as_ref()
                .map(|value| Json::s(value.clone()))
                .unwrap_or(Json::Null),
        ),
        (
            "last_modified",
            info.last_modified
                .as_ref()
                .map(|value| Json::s(value.clone()))
                .unwrap_or(Json::Null),
        ),
    ])
}

fn gateway_objectstore_error(error: ObjectStoreError) -> ApiError {
    let code = error.code();
    let message = error.message();
    match error {
        ObjectStoreError::NotFound(_) => ApiError::new(404, "BUNDLE_NOT_FOUND", message),
        ObjectStoreError::PreconditionFailed(_) => {
            ApiError::new(409, "OBJECTSTORE_CONFLICT", message).retryable()
        }
        ObjectStoreError::LeaseUnavailable {
            owner,
            expires_at_ms,
        } => ApiError::new(
            409,
            "OBJECTSTORE_LEASE_UNAVAILABLE",
            format!("object-store lease is held by {owner} until {expires_at_ms}"),
        )
        .retryable(),
        ObjectStoreError::LeaseLost(_) => {
            ApiError::new(409, "OBJECTSTORE_LEASE_LOST", message).retryable()
        }
        ObjectStoreError::InvalidName(_) | ObjectStoreError::InvalidConfig(_) => {
            ApiError::new(400, "INVALID_OBJECTSTORE_REQUEST", message)
        }
        ObjectStoreError::MissingCredentials => ApiError::new(
            503,
            "OBJECTSTORE_GATEWAY_UNAVAILABLE",
            "object-store gateway credentials are unavailable",
        ),
        ObjectStoreError::IntegrityMismatch { .. } => {
            ApiError::new(502, "OBJECTSTORE_INTEGRITY_ERROR", message)
        }
        ObjectStoreError::Transport(_) => {
            ApiError::new(503, "OBJECTSTORE_UNAVAILABLE", message).retryable()
        }
        ObjectStoreError::Status {
            status: 404,
            code,
            message,
        } if code == "NoSuchUpload" => {
            ApiError::new(404, "MULTIPART_UPLOAD_NOT_FOUND", message)
        }
        ObjectStoreError::Status { status, .. }
            if status == 429 || status >= 500 =>
        {
            ApiError::new(503, "OBJECTSTORE_UNAVAILABLE", message).retryable()
        }
        ObjectStoreError::Status { .. } => {
            ApiError::new(502, "OBJECTSTORE_ERROR", format!("{code}: {message}"))
        }
    }
}

fn gateway_lease_json(lease: &IndexLease) -> Json {
    Json::obj(vec![
        ("schema_version", Json::Num(lease.schema_version as i64)),
        ("repo_id", s(&lease.repo_id)),
        ("owner", s(&lease.owner)),
        ("fencing_token", Json::Num(lease.fencing_token as i64)),
        ("acquired_at_ms", Json::Num(lease.acquired_at_ms as i64)),
        ("expires_at_ms", Json::Num(lease.expires_at_ms as i64)),
        ("released", Json::Bool(lease.released)),
    ])
}

fn gateway_lease_handle_json(handle: &IndexLeaseHandle) -> Json {
    Json::obj(vec![
        ("lease", gateway_lease_json(&handle.lease)),
        ("etag", s(&handle.etag)),
    ])
}

fn parse_gateway_lease_handle(body: &Json) -> ApiResult<IndexLeaseHandle> {
    let lease_json = body
        .get_obj("lease")
        .ok_or_else(|| ApiError::new(400, "VALIDATION", "field 'lease' is required"))?;
    let schema_version = lease_json
        .get_i64("schema_version")
        .filter(|value| *value > 0)
        .ok_or_else(|| ApiError::new(400, "VALIDATION", "lease.schema_version is required"))?
        as u32;
    let owner = need_str(lease_json, "owner")?.to_string();
    let repo_id = need_str(lease_json, "repo_id")?.to_string();
    let fencing_token = lease_json
        .get_i64("fencing_token")
        .filter(|value| *value > 0)
        .ok_or_else(|| ApiError::new(400, "VALIDATION", "lease.fencing_token is required"))?
        as u64;
    let acquired_at_ms = lease_json
        .get_i64("acquired_at_ms")
        .filter(|value| *value >= 0)
        .ok_or_else(|| ApiError::new(400, "VALIDATION", "lease.acquired_at_ms is required"))?
        as u64;
    let expires_at_ms = lease_json
        .get_i64("expires_at_ms")
        .filter(|value| *value >= 0)
        .ok_or_else(|| ApiError::new(400, "VALIDATION", "lease.expires_at_ms is required"))?
        as u64;
    let released = lease_json.get_bool("released").unwrap_or(false);
    let etag = need_str(body, "etag")?.to_string();
    Ok(IndexLeaseHandle {
        lease: IndexLease {
            schema_version,
            repo_id,
            owner,
            fencing_token,
            acquired_at_ms,
            expires_at_ms,
            released,
        },
        etag,
    })
}

fn gateway_index_entry_json(entry: &RepoIndexEntry) -> Json {
    Json::obj(vec![
        ("name", s(&entry.name)),
        ("key", s(&entry.key)),
        ("size", Json::Num(entry.size as i64)),
        (
            "content_sha256",
            entry
                .content_sha256
                .as_ref()
                .map(|hash| s(hash))
                .unwrap_or(Json::Null),
        ),
        ("updated_at_ms", Json::Num(entry.updated_at_ms as i64)),
    ])
}

fn gateway_index_handle_json(handle: &RepoIndexHandle) -> Json {
    let replicas = handle
        .index
        .replicas
        .iter()
        .map(|(replica, entry)| (replica.clone(), gateway_index_entry_json(entry)))
        .collect();
    Json::obj(vec![
        (
            "index",
            Json::obj(vec![
                (
                    "schema_version",
                    Json::Num(handle.index.schema_version as i64),
                ),
                ("repo_id", s(&handle.index.repo_id)),
                ("revision", Json::Num(handle.index.revision as i64)),
                (
                    "updated_at_ms",
                    Json::Num(handle.index.updated_at_ms as i64),
                ),
                ("replicas", Json::Obj(replicas)),
            ]),
        ),
        (
            "etag",
            handle
                .etag
                .as_ref()
                .map(|etag| s(etag))
                .unwrap_or(Json::Null),
        ),
    ])
}

fn gateway_multipart_parts(body: &Json) -> ApiResult<Vec<UploadedPart>> {
    let items = body
        .get_arr("parts")
        .ok_or_else(|| ApiError::new(400, "VALIDATION", "field 'parts' is required"))?;
    if items.is_empty() || items.len() > 10_000 {
        return Err(ApiError::new(
            400,
            "VALIDATION",
            "field 'parts' must contain 1..10000 entries",
        ));
    }
    let mut parts = Vec::with_capacity(items.len());
    for item in items {
        let part_number = item
            .get_i64("part_number")
            .filter(|value| (1..=10_000).contains(value))
            .ok_or_else(|| {
                ApiError::new(400, "VALIDATION", "part_number must be in 1..10000")
            })? as u32;
        let etag = need_str(item, "etag")?.to_string();
        let size = item
            .get_i64("size")
            .filter(|value| *value >= 0)
            .ok_or_else(|| ApiError::new(400, "VALIDATION", "part size must be non-negative"))?
            as u64;
        parts.push(UploadedPart {
            part_number,
            etag,
            size,
        });
    }
    parts.sort_by_key(|part| part.part_number);
    if parts
        .windows(2)
        .any(|pair| pair[0].part_number == pair[1].part_number)
    {
        return Err(ApiError::new(
            400,
            "VALIDATION",
            "duplicate multipart part number",
        ));
    }
    Ok(parts)
}

fn batch_item_error(code: &str, category: &str, message: impl Into<String>) -> Json {
    let retryable = matches!(category, "TRANSIENT" | "UNAVAILABLE");
    let recovery = match category {
        "VALIDATION" => "fix_input",
        "CONFLICT" => "refresh_and_retry",
        _ => "report_error",
    };
    Json::obj(vec![
        ("kind", s("error")),
        (
            "value",
            Json::obj(vec![
                ("code", s(code)),
                ("category", s(category)),
                ("message", s(message.into())),
                ("retryable", Json::Bool(retryable)),
                ("recovery", s(recovery)),
                ("correlation_id", Json::Null),
            ]),
        ),
    ])
}

fn apply_batch_item(store: &mut lo_state_store::Store, item: &Json) -> Json {
    let key = item.get_str("key").unwrap_or("");
    if key.trim().is_empty() {
        return batch_item_error("INVALID_BATCH_ITEM", "VALIDATION", "empty item key");
    }
    let payload = item.get_str("payload").unwrap_or("");
    let task_id = match TaskId::parse(key) {
        Ok(id) => id,
        Err(e) => {
            return batch_item_error(
                "INVALID_TASK_ID",
                "VALIDATION",
                format!("invalid task id: {e}"),
            )
        }
    };
    let to = match TaskState::parse(payload) {
        Some(state) => state,
        None => {
            return batch_item_error(
                "INVALID_TASK_STATE",
                "VALIDATION",
                format!("unknown task state: {payload}"),
            )
        }
    };
    let record = match store.get_task(task_id.as_str()) {
        Ok(record) => record,
        Err(e) => return batch_item_error("STORE_FAILED", "INTERNAL", e.to_string()),
    };
    let from = match record.as_ref() {
        Some(row) => match TaskState::parse(&row.state) {
            Some(state) => state,
            None => {
                return batch_item_error(
                    "CORRUPT_TASK_STATE",
                    "INTERNAL",
                    "unknown persisted task state",
                )
            }
        },
        None => TaskState::Created,
    };
    let mut task = lo_domain::Task {
        id: task_id,
        state: from,
    };
    if let Err(e) = task.apply(to) {
        return batch_item_error("INVALID_TRANSITION", "VALIDATION", e.to_string());
    }
    let result_json = record.as_ref().and_then(|r| r.result_json.as_deref());
    let correlation_id = record.as_ref().and_then(|r| r.correlation_id.as_deref());
    if let Err(e) = store.put_task(
        task.id.as_str(),
        task.state.as_str(),
        result_json,
        correlation_id,
    ) {
        return batch_item_error("STORE_FAILED", "INTERNAL", e.to_string());
    }
    Json::obj(vec![
        ("kind", s("applied")),
        ("value", s(task.state.as_str())),
    ])
}

fn domain_api_error(e: lo_domain::DomainError) -> ApiError {
    use lo_domain::DomainError as D;
    let msg = e.to_string();
    match e {
        D::StaleVersion { .. } => ApiError::new(409, "STALE_VERSION", msg),
        D::StaleSyncPlan => ApiError::new(409, "STALE_SYNC_PLAN", msg),
        D::ApprovalRequired => ApiError::new(409, "APPROVAL_REQUIRED", msg),
        D::InvalidConflictState { .. }
        | D::InvalidConflictTransition { .. }
        | D::InvalidSyncTransition { .. } => ApiError::new(409, "INVALID_STATE", msg),
        _ => ApiError::new(400, "VALIDATION", msg),
    }
}

fn store_api_error(e: lo_state_store::StoreError) -> ApiError {
    let msg = e.to_string();
    match e {
        lo_state_store::StoreError::RevisionConflict { .. } => {
            ApiError::new(409, "STALE_VERSION", msg)
        }
        _ => ApiError::new(500, "PERSIST_FAILED", msg),
    }
}

fn need_version(body: &Json) -> ApiResult<u64> {
    match body.get_i64("expected_version") {
        Some(v) if v >= 0 => Ok(v as u64),
        _ => Err(ApiError::new(
            400,
            "VALIDATION",
            "field 'expected_version' is required",
        )),
    }
}

fn optional_revision(body: &Json, key: &str) -> ApiResult<Option<RevisionId>> {
    match body.get(key) {
        None | Some(Json::Null) => Ok(None),
        Some(Json::Str(v)) if v.is_empty() => Ok(None),
        Some(Json::Str(v)) => RevisionId::parse(v.clone())
            .map(Some)
            .map_err(|e| ApiError::new(400, "VALIDATION", e.to_string())),
        Some(_) => Err(ApiError::new(
            400,
            "VALIDATION",
            format!("field '{key}' must be a string or null"),
        )),
    }
}

fn parse_conflict_decision(v: &Json) -> Result<ConflictDecision, String> {
    let kind = v
        .get_str("kind")
        .ok_or_else(|| "decision.kind is required".to_string())?;
    let revision = RevisionId::parse(
        v.get_str("revision")
            .ok_or_else(|| "decision.revision is required".to_string())?,
    )
    .map_err(|e| e.to_string())?;
    match kind.to_ascii_uppercase().as_str() {
        "KEEP_LOCAL" => Ok(ConflictDecision::KeepLocal { revision }),
        "KEEP_REMOTE" => Ok(ConflictDecision::KeepRemote { revision }),
        "MERGED" => Ok(ConflictDecision::Merged { revision }),
        _ => Err(format!("unknown conflict decision kind: {kind}")),
    }
}

fn parse_validator(v: &Json) -> Result<ValidatorStamp, String> {
    let name = v
        .get_str("name")
        .ok_or_else(|| "validator.name is required".to_string())?;
    let version = v
        .get_str("version")
        .ok_or_else(|| "validator.version is required".to_string())?;
    let config_hash = v
        .get_str("config_hash")
        .ok_or_else(|| "validator.config_hash is required".to_string())?;
    ValidatorStamp::new(name, version, config_hash).map_err(|e| e.to_string())
}

fn parse_conflict_state(s: &str) -> Result<ConflictSessionState, String> {
    match s {
        "OPEN" => Ok(ConflictSessionState::Open),
        "RESOLVED" => Ok(ConflictSessionState::Resolved),
        "PUBLISHED" => Ok(ConflictSessionState::Published),
        "CANCELLED" => Ok(ConflictSessionState::Cancelled),
        _ => Err(format!("unknown conflict session state: {s}")),
    }
}

fn parse_sync_state(s: &str) -> Result<SyncState, String> {
    match s.to_ascii_uppercase().as_str() {
        "PLANNED" => Ok(SyncState::Planned),
        "TRANSFERRING" => Ok(SyncState::Transferring),
        "VERIFYING" => Ok(SyncState::Verifying),
        "APPLYING" => Ok(SyncState::Applying),
        "COMPLETED" => Ok(SyncState::Completed),
        "PARTIAL_SUCCESS" => Ok(SyncState::PartialSuccess),
        "FAILED" => Ok(SyncState::Failed),
        "CANCELLED" => Ok(SyncState::Cancelled),
        "OUTCOME_UNKNOWN" => Ok(SyncState::OutcomeUnknown),
        _ => Err(format!("unknown sync session state: {s}")),
    }
}

fn conflict_decision_json(d: &ConflictDecision) -> Json {
    let (kind, revision) = match d {
        ConflictDecision::KeepLocal { revision } => ("KEEP_LOCAL", revision),
        ConflictDecision::KeepRemote { revision } => ("KEEP_REMOTE", revision),
        ConflictDecision::Merged { revision } => ("MERGED", revision),
    };
    Json::obj(vec![("kind", s(kind)), ("revision", s(revision.as_str()))])
}

fn conflict_session_json(x: &ConflictResolutionSession) -> Json {
    Json::obj(vec![
        ("session_id", s(x.id.as_str())),
        ("repository_id", s(x.repository_id.as_str())),
        ("branch_id", s(x.branch_id.as_str())),
        (
            "base",
            x.base.as_ref().map(|v| s(v.as_str())).unwrap_or(Json::Null),
        ),
        ("local", s(x.local.as_str())),
        ("remote", s(x.remote.as_str())),
        ("version", Json::Num(x.version as i64)),
        ("state", s(x.state.as_str())),
        (
            "decision",
            x.decision
                .as_ref()
                .map(conflict_decision_json)
                .unwrap_or(Json::Null),
        ),
        (
            "rule_hash",
            x.rule_hash
                .as_ref()
                .map(|v| s(v.as_str()))
                .unwrap_or(Json::Null),
        ),
        (
            "validator",
            x.validator
                .as_ref()
                .map(|v| {
                    Json::obj(vec![
                        ("name", s(v.name.as_str())),
                        ("version", s(v.version.as_str())),
                        ("config_hash", s(v.config_hash.as_str())),
                    ])
                })
                .unwrap_or(Json::Null),
        ),
        (
            "approval",
            x.approval
                .as_ref()
                .map(|v| s(v.as_str()))
                .unwrap_or(Json::Null),
        ),
        (
            "published_revision",
            x.published_revision
                .as_ref()
                .map(|v| s(v.as_str()))
                .unwrap_or(Json::Null),
        ),
    ])
}

fn conflict_session_from_json(v: &Json) -> Result<ConflictResolutionSession, String> {
    let req = |k: &str| {
        v.get_str(k)
            .ok_or_else(|| format!("conflict session missing {k}"))
    };
    let revision = |k: &str| -> Result<RevisionId, String> {
        RevisionId::parse(req(k)?).map_err(|e| e.to_string())
    };
    let base = match v.get("base") {
        Some(Json::Str(x)) if !x.is_empty() => {
            Some(RevisionId::parse(x.clone()).map_err(|e| e.to_string())?)
        }
        _ => None,
    };
    let decision = match v.get("decision") {
        Some(Json::Null) | None => None,
        Some(d) => Some(parse_conflict_decision(d)?),
    };
    let validator = match v.get("validator") {
        Some(Json::Null) | None => None,
        Some(x) => Some(parse_validator(x)?),
    };
    let approval = match v.get("approval") {
        Some(Json::Str(x)) if !x.is_empty() => {
            Some(ApprovalId::parse(x.clone()).map_err(|e| e.to_string())?)
        }
        _ => None,
    };
    let published_revision = match v.get("published_revision") {
        Some(Json::Str(x)) if !x.is_empty() => {
            Some(RevisionId::parse(x.clone()).map_err(|e| e.to_string())?)
        }
        _ => None,
    };
    Ok(ConflictResolutionSession {
        id: SessionId::parse(req("session_id")?).map_err(|e| e.to_string())?,
        repository_id: RepoId::parse(req("repository_id")?).map_err(|e| e.to_string())?,
        branch_id: BranchId::parse(req("branch_id")?).map_err(|e| e.to_string())?,
        base,
        local: revision("local")?,
        remote: revision("remote")?,
        version: v
            .get_i64("version")
            .filter(|n| *n >= 0)
            .ok_or_else(|| "conflict session missing version".to_string())? as u64,
        state: parse_conflict_state(req("state")?)?,
        decision,
        rule_hash: v.get_str("rule_hash").map(str::to_string),
        validator,
        approval,
        published_revision,
    })
}

fn sync_session_json(x: &SyncSession) -> Json {
    Json::obj(vec![
        ("session_id", s(x.plan.id.as_str())),
        ("repository_id", s(x.plan.repository_id.as_str())),
        ("branch_id", s(x.plan.branch_id.as_str())),
        ("remote_id", s(x.plan.remote_id.as_str())),
        ("replica_id", s(x.plan.replica_id.as_str())),
        (
            "local_head",
            x.plan
                .local_head
                .as_ref()
                .map(|v| s(v.as_str()))
                .unwrap_or(Json::Null),
        ),
        (
            "remote_head",
            x.plan
                .remote_head
                .as_ref()
                .map(|v| s(v.as_str()))
                .unwrap_or(Json::Null),
        ),
        ("capabilities_hash", s(x.plan.capabilities_hash.as_str())),
        ("policy_hash", s(x.plan.policy_hash.as_str())),
        (
            "dependency_snapshot",
            s(x.plan.dependency_snapshot.as_str()),
        ),
        ("state", s(x.state.as_str())),
        ("version", Json::Num(x.version as i64)),
    ])
}

fn sync_session_from_json(v: &Json) -> Result<SyncSession, String> {
    let req = |k: &str| {
        v.get_str(k)
            .ok_or_else(|| format!("sync session missing {k}"))
    };
    let opt_rev = |k: &str| -> Result<Option<RevisionId>, String> {
        match v.get(k) {
            Some(Json::Str(x)) if !x.is_empty() => Ok(Some(
                RevisionId::parse(x.clone()).map_err(|e| e.to_string())?,
            )),
            _ => Ok(None),
        }
    };
    let version = v
        .get_i64("version")
        .filter(|n| *n >= 0)
        .ok_or_else(|| "sync session missing version".to_string())? as u64;
    let plan = SyncPlan::new(
        SessionId::parse(req("session_id")?).map_err(|e| e.to_string())?,
        RepoId::parse(req("repository_id")?).map_err(|e| e.to_string())?,
        BranchId::parse(req("branch_id")?).map_err(|e| e.to_string())?,
        RemoteId::parse(req("remote_id")?).map_err(|e| e.to_string())?,
        ReplicaId::parse(req("replica_id")?).map_err(|e| e.to_string())?,
        opt_rev("local_head")?,
        opt_rev("remote_head")?,
        req("capabilities_hash")?,
        req("policy_hash")?,
        req("dependency_snapshot")?,
    )
    .map_err(|e| e.to_string())?;
    Ok(SyncSession {
        plan,
        state: parse_sync_state(req("state")?)?,
        version,
    })
}

fn body_json(req: &HttpRequest) -> ApiResult<Json> {
    if req.body.is_empty() {
        return Ok(Json::Obj(vec![]));
    }
    let raw = std::str::from_utf8(&req.body)
        .map_err(|_| ApiError::new(400, "INVALID_JSON", "body is not utf-8"))?;
    let v = json::parse(raw).map_err(|e| ApiError::new(400, "INVALID_JSON", e))?;
    if v.as_obj().is_none() {
        return Err(ApiError::new(
            400,
            "INVALID_JSON",
            "body must be a JSON object",
        ));
    }
    Ok(v)
}
fn need_str<'a>(v: &'a Json, key: &str) -> ApiResult<&'a str> {
    v.get_str(key)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ApiError::new(400, "VALIDATION", format!("field '{key}' is required")))
}
fn optional_str(v: &Json, key: &str) -> Option<String> {
    v.get_str(key).map(str::to_string)
}
fn now() -> i64 {
    now_secs()
}
fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis().min(u64::MAX as u128) as u64)
        .unwrap_or(0)
}
fn ref_key(repo: &str, branch: &str) -> String {
    format!("{repo}\n{branch}")
}
fn random_token(prefix: &str) -> String {
    let mut bytes = [0u8; 24];
    if getrandom::getrandom(&mut bytes).is_err() {
        // getrandom failure is fatal for security-relevant credentials; fail closed.
        std::process::exit(1);
    }
    format!("lo_{prefix}_{}", &hex(&bytes)[..32])
}

fn new_token(st: &mut WebState, prefix: &str) -> String {
    let _ = st.id("tok");
    random_token(prefix)
}

fn private_file(path: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))
            .map_err(|e| format!("chmod {}: {e}", path.display()))?;
    }
    Ok(())
}

fn private_dir(path: &Path) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))
            .map_err(|e| format!("chmod {}: {e}", path.display()))?;
    }
    Ok(())
}

impl Server {
    fn require_admin(i: &Identity) -> ApiResult<()> {
        if is_admin(i) {
            Ok(())
        } else {
            Err(ApiError::new(403, "FORBIDDEN", "admin scope required"))
        }
    }

    pub fn handle(&self, req: &HttpRequest) -> HttpResponse {
        let op = req
            .headers
            .get("x-operation-id")
            .cloned()
            .unwrap_or_default();
        let op = if op.is_empty() { "".to_string() } else { op };
        if req.method == "OPTIONS" {
            if let Some(preflight) = self.cors_preflight(req) {
                return preflight;
            }
        }
        let mut resp = match self.route(req) {
            Ok(r) => r,
            Err(e) => e.to_response(&op),
        };
        self.apply_cors(req, &mut resp);
        resp
    }

    fn cors_origin(&self, req: &HttpRequest) -> Option<String> {
        let origin = req.headers.get("origin")?;
        let allowed = self
            .config
            .cors_allow_origins
            .iter()
            .any(|entry| entry == "*" || entry == origin);
        if allowed {
            Some(origin.clone())
        } else {
            None
        }
    }

    fn apply_cors(&self, req: &HttpRequest, resp: &mut HttpResponse) {
        if self.config.cors_allow_origins.is_empty() {
            return;
        }
        resp.headers.push(("vary".into(), "Origin".into()));
        if let Some(origin) = self.cors_origin(req) {
            resp.headers
                .push(("access-control-allow-origin".into(), origin));
            if self
                .config
                .cors_allow_origins
                .iter()
                .any(|entry| entry != "*" && Some(entry.as_str()) == req.headers.get("origin").map(String::as_str))
            {
                resp.headers
                    .push(("access-control-allow-credentials".into(), "true".into()));
            }
            resp.headers.push((
                "access-control-expose-headers".into(),
                "x-operation-id, etag, x-lore-mesh-content-sha256, retry-after".into(),
            ));
        }
    }

    fn cors_preflight(&self, req: &HttpRequest) -> Option<HttpResponse> {
        if self.config.cors_allow_origins.is_empty()
            || !req.headers.contains_key("access-control-request-method")
        {
            return None;
        }
        let origin = self.cors_origin(req)?;
        let allow_headers = req
            .headers
            .get("access-control-request-headers")
            .cloned()
            .unwrap_or_else(|| {
                "authorization, content-type, x-operation-id, x-lore-mesh-session".to_string()
            });
        let explicit_origin = self
            .config
            .cors_allow_origins
            .iter()
            .any(|entry| entry != "*" && entry == &origin);
        let mut headers = vec![
            ("access-control-allow-origin".into(), origin),
            (
                "access-control-allow-methods".into(),
                "GET, POST, PUT, PATCH, DELETE, OPTIONS".into(),
            ),
            ("access-control-allow-headers".into(), allow_headers),
            ("access-control-max-age".into(), "600".into()),
            (
                "vary".into(),
                "Origin, Access-Control-Request-Method, Access-Control-Request-Headers".into(),
            ),
        ];
        if explicit_origin {
            headers.push(("access-control-allow-credentials".into(), "true".into()));
        }
        Some(HttpResponse {
            status: 204,
            headers,
            body: vec![],
            sse_since: None,
        })
    }

    fn route(&self, req: &HttpRequest) -> ApiResult<HttpResponse> {
        let path = req.path.split('?').next().unwrap_or(&req.path);
        let decoded_segs: Vec<String> = path
            .split('/')
            .filter(|segment| !segment.is_empty())
            .map(percent_decode)
            .collect();
        let segs: Vec<&str> = decoded_segs.iter().map(String::as_str).collect();
        let method = req.method.as_str();
        match (method, segs.as_slice()) {
            ("GET", ["health"]) => Ok(HttpResponse::json(
                200,
                Json::obj(vec![
                    ("status", s("ok")),
                    ("contract_version", s(CONTRACT_VERSION)),
                ]),
            )),
            ("GET", ["version"]) => Ok(HttpResponse::json(
                200,
                Json::obj(vec![
                    ("name", s("lo-server")),
                    ("version", s(env!("CARGO_PKG_VERSION"))),
                    ("contract_version", s(CONTRACT_VERSION)),
                ]),
            )),
            ("GET", ["openapi.json"]) | ("GET", ["v1", "openapi.json"]) => {
                fn op(methods: &[&str]) -> Json {
                    Json::obj(methods.iter().map(|m| (*m, Json::obj(vec![]))).collect())
                }
                Ok(HttpResponse::json(
                    200,
                    Json::obj(vec![
                        ("openapi", s("3.0.3")),
                        (
                            "info",
                            Json::obj(vec![
                                ("title", s("Lo Control Plane API")),
                                ("version", s(CONTRACT_VERSION)),
                            ]),
                        ),
                        (
                            "paths",
                            Json::obj(vec![
                                ("/health", op(&["get"])),
                                ("/version", op(&["get"])),
                                ("/openapi.json", op(&["get"])),
                                ("/v1/openapi.json", op(&["get"])),
                                ("/v1/browser-sessions", op(&["post"])),
                                (
                                    "/v1/browser-sessions/current",
                                    op(&["get", "delete"]),
                                ),
                                ("/v1/identities", op(&["get", "post"])),
                                ("/v1/identities/{id}/revoke", op(&["post"])),
                                ("/v1/whoami", op(&["get"])),
                                ("/v1/devices", op(&["get", "post"])),
                                ("/v1/devices/{id}/revoke", op(&["post"])),
                                ("/v1/orgs", op(&["get", "post"])),
                                ("/v1/teams", op(&["get", "post"])),
                                ("/v1/repositories", op(&["get", "post"])),
                                ("/v1/repositories/{repo_id}", op(&["get"])),
                                ("/v1/repositories/{repo_id}/branches", op(&["get", "post"])),
                                (
                                    "/v1/repositories/{repo_id}/policies/{branch}",
                                    op(&["get", "put"]),
                                ),
                                ("/v1/repositories/{repo_id}/approvals", op(&["post"])),
                                ("/v1/approvals/{id}/revoke", op(&["post"])),
                                ("/v1/repositories/{repo_id}/publish", op(&["post"])),
                                ("/v1/repositories/{repo_id}/capabilities", op(&["post"])),
                                (
                                    "/v1/repositories/{repo_id}/object-bundles/capabilities",
                                    op(&["get"]),
                                ),
                                (
                                    "/v1/repositories/{repo_id}/object-bundles/index",
                                    op(&["get"]),
                                ),
                                (
                                    "/v1/repositories/{repo_id}/object-bundles/latest",
                                    op(&["get"]),
                                ),
                                (
                                    "/v1/repositories/{repo_id}/object-bundles/lease",
                                    op(&["get"]),
                                ),
                                (
                                    "/v1/repositories/{repo_id}/object-bundles/lease/acquire",
                                    op(&["post"]),
                                ),
                                (
                                    "/v1/repositories/{repo_id}/object-bundles/lease/renew",
                                    op(&["post"]),
                                ),
                                (
                                    "/v1/repositories/{repo_id}/object-bundles/lease/release",
                                    op(&["post"]),
                                ),
                                (
                                    "/v1/repositories/{repo_id}/object-bundles/{replica_id}/latest",
                                    op(&["get"]),
                                ),
                                (
                                    "/v1/repositories/{repo_id}/object-bundles/{replica_id}/presign",
                                    op(&["post"]),
                                ),
                                (
                                    "/v1/repositories/{repo_id}/object-bundles/{replica_id}/objects",
                                    op(&["get"]),
                                ),
                                (
                                    "/v1/repositories/{repo_id}/object-bundles/{replica_id}/objects/{name}",
                                    op(&["get", "put"]),
                                ),
                                (
                                    "/v1/repositories/{repo_id}/object-bundles/{replica_id}/objects/{name}/index",
                                    op(&["post"]),
                                ),
                                (
                                    "/v1/repositories/{repo_id}/object-bundles/{replica_id}/uploads",
                                    op(&["post"]),
                                ),
                                (
                                    "/v1/repositories/{repo_id}/object-bundles/{replica_id}/uploads/{upload_id}",
                                    op(&["delete"]),
                                ),
                                (
                                    "/v1/repositories/{repo_id}/object-bundles/{replica_id}/uploads/{upload_id}/parts",
                                    op(&["get"]),
                                ),
                                (
                                    "/v1/repositories/{repo_id}/object-bundles/{replica_id}/uploads/{upload_id}/parts/{part_number}/presign",
                                    op(&["post"]),
                                ),
                                (
                                    "/v1/repositories/{repo_id}/object-bundles/{replica_id}/uploads/{upload_id}/complete",
                                    op(&["post"]),
                                ),
                                ("/v1/conflict-sessions", op(&["post"])),
                                ("/v1/conflict-sessions/{session_id}", op(&["get"])),
                                ("/v1/conflict-sessions/{session_id}/resolve", op(&["post"])),
                                ("/v1/conflict-sessions/{session_id}/approve", op(&["post"])),
                                ("/v1/conflict-sessions/{session_id}/publish", op(&["post"])),
                                ("/v1/conflict-sessions/{session_id}/cancel", op(&["post"])),
                                ("/v1/sync-sessions", op(&["post"])),
                                ("/v1/sync-sessions/{session_id}", op(&["get"])),
                                ("/v1/sync-sessions/{session_id}/start", op(&["post"])),
                                ("/v1/sync-sessions/{session_id}/transition", op(&["post"])),
                                ("/v1/transfer/sessions", op(&["post"])),
                                ("/v1/transfer/sessions/{id}", op(&["get"])),
                                ("/v1/transfer/sessions/{id}/frames", op(&["post"])),
                                ("/v1/transfer/sessions/{id}/complete", op(&["post"])),
                                ("/v1/events", op(&["get"])),
                                ("/v1/events/stream", op(&["get"])),
                                ("/v1/audit/events", op(&["get"])),
                                ("/v1/audit/verify", op(&["get"])),
                                ("/v1/audit/rotate-key", op(&["post"])),
                                ("/v1/oauth/device_authorization", op(&["post"])),
                                ("/v1/oauth/device/approve", op(&["post"])),
                                ("/v1/oauth/authorize", op(&["post"])),
                                ("/v1/oauth/token", op(&["post"])),
                                ("/v1/orgs/{org_id}/recovery/rotate", op(&["post"])),
                                ("/v1/orgs/{org_id}/recovery", op(&["post"])),
                                ("/v1/batch", op(&["post"])),
                                ("/v1/tasks", op(&["post"])),
                                ("/v1/tasks/{task_id}", op(&["get"])),
                                ("/v1/tasks/{task_id}/run", op(&["post"])),
                                ("/v1/operations/{operation_id}", op(&["get"])),
                            ]),
                        ),
                    ]),
                ))
            }
            ("POST", ["v1", "identities"]) => self.create_identity(req),
            ("POST", ["v1", "browser-sessions"]) => self.create_browser_session(req),
            ("GET", ["v1", "browser-sessions", "current"]) => {
                self.current_browser_session(req)
            }
            ("DELETE", ["v1", "browser-sessions", "current"]) => {
                self.delete_browser_session(req)
            }
            ("GET", ["v1", "identities"]) => {
                let st = self.state.lock().unwrap();
                let who = authenticate(&st, req)?;
                Self::require_admin(&who)?;
                Ok(HttpResponse::json(
                    200,
                    Json::obj(vec![(
                        "items",
                        Json::Arr(st.identities.values().map(|i| i.to_json()).collect()),
                    )]),
                ))
            }
            ("POST", ["v1", "identities", id, "revoke"]) if segs.len() == 4 => {
                self.revoke_identity(req, id)
            }
            ("GET", ["v1", "whoami"]) => {
                let st = self.state.lock().unwrap();
                let who = authenticate(&st, req)?;
                Ok(HttpResponse::json(200, who.to_json()))
            }
            ("POST", ["v1", "devices"]) => self.create_device(req),
            ("GET", ["v1", "devices"]) => {
                let st = self.state.lock().unwrap();
                let who = authenticate(&st, req)?;
                Self::require_admin(&who)?;
                Ok(HttpResponse::json(
                    200,
                    Json::obj(vec![(
                        "items",
                        Json::Arr(st.devices.values().map(|d| d.to_json()).collect()),
                    )]),
                ))
            }
            ("POST", ["v1", "devices", id, "revoke"]) if segs.len() == 4 => {
                self.revoke_device(req, id)
            }
            ("POST", ["v1", "orgs"]) => self.create_org(req),
            ("GET", ["v1", "orgs"]) => {
                let st = self.state.lock().unwrap();
                let who = authenticate(&st, req)?;
                Self::require_admin(&who)?;
                Ok(HttpResponse::json(
                    200,
                    Json::obj(vec![(
                        "items",
                        Json::Arr(st.orgs.values().map(|o| o.to_json()).collect()),
                    )]),
                ))
            }
            ("POST", ["v1", "teams"]) => self.create_team(req),
            ("GET", ["v1", "teams"]) => {
                let st = self.state.lock().unwrap();
                let who = authenticate(&st, req)?;
                Self::require_admin(&who)?;
                Ok(HttpResponse::json(
                    200,
                    Json::obj(vec![(
                        "items",
                        Json::Arr(st.teams.values().map(|t| t.to_json()).collect()),
                    )]),
                ))
            }
            ("POST", ["v1", "repositories"]) => self.create_repo(req),
            ("GET", ["v1", "repositories"]) => self.list_repos(req),
            ("GET", ["v1", "repositories", id]) if segs.len() == 3 => self.get_repo(req, id),
            ("GET", ["v1", "repositories", id, "object-bundles", "capabilities"])
                if segs.len() == 5 =>
            {
                self.gateway_capabilities(req, id)
            }
            ("GET", ["v1", "repositories", id, "object-bundles", "index"])
                if segs.len() == 5 =>
            {
                self.gateway_repo_index(req, id)
            }
            ("GET", ["v1", "repositories", id, "object-bundles", "latest"])
                if segs.len() == 5 =>
            {
                self.gateway_repo_latest(req, id)
            }
            ("GET", ["v1", "repositories", id, "object-bundles", "lease"])
                if segs.len() == 5 =>
            {
                self.gateway_read_lease(req, id)
            }
            ("POST", ["v1", "repositories", id, "object-bundles", "lease", "acquire"])
                if segs.len() == 6 =>
            {
                self.gateway_acquire_lease_endpoint(req, id)
            }
            ("POST", ["v1", "repositories", id, "object-bundles", "lease", "renew"])
                if segs.len() == 6 =>
            {
                self.gateway_renew_lease_endpoint(req, id)
            }
            ("POST", ["v1", "repositories", id, "object-bundles", "lease", "release"])
                if segs.len() == 6 =>
            {
                self.gateway_release_lease_endpoint(req, id)
            }
            ("GET", ["v1", "repositories", id, "object-bundles", replica, "latest"])
                if segs.len() == 6 =>
            {
                self.gateway_latest(req, id, replica)
            }
            ("POST", ["v1", "repositories", id, "object-bundles", replica, "presign"])
                if segs.len() == 6 =>
            {
                self.gateway_presign(req, id, replica)
            }
            ("GET", ["v1", "repositories", id, "object-bundles", replica, "objects"])
                if segs.len() == 6 =>
            {
                self.gateway_list(req, id, replica)
            }
            ("PUT", ["v1", "repositories", id, "object-bundles", replica, "objects", name])
                if segs.len() == 7 =>
            {
                self.gateway_upload(req, id, replica, name)
            }
            ("GET", ["v1", "repositories", id, "object-bundles", replica, "objects", name])
                if segs.len() == 7 =>
            {
                self.gateway_download(req, id, replica, name)
            }
            (
                "POST",
                ["v1", "repositories", id, "object-bundles", replica, "objects", name, "index"],
            ) if segs.len() == 8 => self.gateway_index_object(req, id, replica, name),
            (
                "POST",
                ["v1", "repositories", id, "object-bundles", replica, "uploads"],
            ) if segs.len() == 6 => self.gateway_multipart_start(req, id, replica),
            (
                "DELETE",
                ["v1", "repositories", id, "object-bundles", replica, "uploads", upload_id],
            ) if segs.len() == 7 => self.gateway_multipart_abort(req, id, replica, upload_id),
            (
                "GET",
                [
                    "v1",
                    "repositories",
                    id,
                    "object-bundles",
                    replica,
                    "uploads",
                    upload_id,
                    "parts",
                ],
            ) if segs.len() == 8 => self.gateway_multipart_parts(req, id, replica, upload_id),
            (
                "POST",
                [
                    "v1",
                    "repositories",
                    id,
                    "object-bundles",
                    replica,
                    "uploads",
                    upload_id,
                    "parts",
                    part_number,
                    "presign",
                ],
            ) if segs.len() == 10 => {
                let part_number = part_number.parse::<u32>().map_err(|_| {
                    ApiError::new(400, "VALIDATION", "part_number must be an integer")
                })?;
                self.gateway_multipart_presign_part(req, id, replica, upload_id, part_number)
            }
            (
                "POST",
                [
                    "v1",
                    "repositories",
                    id,
                    "object-bundles",
                    replica,
                    "uploads",
                    upload_id,
                    "complete",
                ],
            ) if segs.len() == 8 => {
                self.gateway_multipart_complete(req, id, replica, upload_id)
            }
            ("GET", ["v1", "repositories", id, "branches"]) if segs.len() == 4 => {
                self.list_branches(req, id)
            }
            ("POST", ["v1", "repositories", id, "branches"]) if segs.len() == 4 => {
                self.create_branch(req, id)
            }
            ("PUT", ["v1", "repositories", id, "policies", branch]) if segs.len() == 5 => {
                self.put_policy(req, id, branch)
            }
            ("GET", ["v1", "repositories", id, "policies", branch]) if segs.len() == 5 => {
                self.get_policy(req, id, branch)
            }
            ("POST", ["v1", "repositories", id, "approvals"]) if segs.len() == 4 => {
                self.create_approval(req, id)
            }
            ("POST", ["v1", "approvals", id, "revoke"]) if segs.len() == 4 => {
                self.revoke_approval(req, id)
            }
            ("POST", ["v1", "repositories", id, "publish"]) if segs.len() == 4 => {
                self.publish(req, id)
            }
            ("POST", ["v1", "repositories", id, "capabilities"]) if segs.len() == 4 => {
                self.create_capability(req, id)
            }
            ("POST", ["v1", "conflict-sessions"]) => self.create_conflict_session(req),
            ("GET", ["v1", "conflict-sessions", id]) if segs.len() == 3 => {
                self.get_conflict_session(req, id)
            }
            ("POST", ["v1", "conflict-sessions", id, "resolve"]) if segs.len() == 4 => {
                self.resolve_conflict_session(req, id)
            }
            ("POST", ["v1", "conflict-sessions", id, "approve"]) if segs.len() == 4 => {
                self.approve_conflict_session(req, id)
            }
            ("POST", ["v1", "conflict-sessions", id, "publish"]) if segs.len() == 4 => {
                self.publish_conflict_session(req, id)
            }
            ("POST", ["v1", "conflict-sessions", id, "cancel"]) if segs.len() == 4 => {
                self.cancel_conflict_session(req, id)
            }
            ("POST", ["v1", "sync-sessions"]) => self.create_sync_session(req),
            ("GET", ["v1", "sync-sessions", id]) if segs.len() == 3 => {
                self.get_sync_session(req, id)
            }
            ("POST", ["v1", "sync-sessions", id, "start"]) if segs.len() == 4 => {
                self.start_sync_session(req, id)
            }
            ("POST", ["v1", "sync-sessions", id, "transition"]) if segs.len() == 4 => {
                self.transition_sync_session(req, id)
            }
            ("POST", ["v1", "transfer", "sessions"]) => self.create_transfer_session(req),
            ("GET", ["v1", "transfer", "sessions", id]) if segs.len() == 4 => {
                self.get_transfer_session(req, id)
            }
            ("POST", ["v1", "transfer", "sessions", id, "frames"]) if segs.len() == 5 => {
                self.post_frame(req, id)
            }
            ("POST", ["v1", "transfer", "sessions", id, "complete"]) if segs.len() == 5 => {
                self.complete_transfer(req, id)
            }
            ("GET", ["v1", "events"]) => self.list_events(req),
            ("GET", ["v1", "events", "stream"]) => self.sse_ticket(req),
            ("GET", ["v1", "audit", "events"]) => self.list_audit(req),
            ("GET", ["v1", "audit", "verify"]) => self.verify_audit(req),
            ("POST", ["v1", "audit", "rotate-key"]) => self.rotate_audit_key_endpoint(req),
            ("POST", ["v1", "oauth", "device_authorization"]) => {
                self.oauth_device_authorization(req)
            }
            ("POST", ["v1", "oauth", "device", "approve"]) => self.oauth_device_approve(req),
            ("POST", ["v1", "oauth", "authorize"]) => self.oauth_authorize(req),
            ("POST", ["v1", "oauth", "token"]) => self.oauth_token(req),
            ("POST", ["v1", "orgs", id, "recovery", "rotate"]) if segs.len() == 5 => {
                self.rotate_org_recovery(req, id)
            }
            ("POST", ["v1", "orgs", id, "recovery"]) if segs.len() == 4 => {
                self.recover_org(req, id)
            }
            ("POST", ["v1", "batch"]) => self.batch_tasks(req),
            ("POST", ["v1", "tasks"]) => self.create_task(req),
            ("POST", ["v1", "tasks", id, "run"]) if segs.len() == 4 => self.run_task(req, id),
            ("GET", ["v1", "tasks", id]) if segs.len() == 3 => self.get_task(req, id),
            ("GET", ["v1", "operations", id]) if segs.len() == 3 => self.get_operation(req, id),
            _ => Err(ApiError::new(
                404,
                "NOT_FOUND",
                format!("{} {}", method, path),
            )),
        }
    }
}

impl Server {
    fn create_identity(&self, req: &HttpRequest) -> ApiResult<HttpResponse> {
        let body = body_json(req)?;
        let mut st = self.state.lock().unwrap();
        let who = authenticate(&st, req)?;
        Self::require_admin(&who)?;
        let issuer = need_str(&body, "issuer")?.to_string();
        let subject = need_str(&body, "subject")?.to_string();
        let kind = optional_str(&body, "kind").unwrap_or_else(|| "user".into());
        if !["user", "service_account", "device"].contains(&kind.as_str()) {
            return Err(ApiError::new(400, "VALIDATION", "invalid identity kind"));
        }
        if st
            .identities
            .values()
            .any(|i| i.issuer == issuer && i.subject == subject)
        {
            return Err(ApiError::new(
                409,
                "DUPLICATE_IDENTITY",
                "issuer+subject already exists",
            ));
        }
        let display = optional_str(&body, "display_name").unwrap_or_else(|| subject.clone());
        let scopes = body.get("scopes").map(|v| v.str_list()).unwrap_or_default();
        let expires_at = body.get_i64("expires_at");
        if let Some(e) = expires_at {
            if e <= now() {
                return Err(ApiError::new(
                    400,
                    "VALIDATION",
                    "expires_at must be in the future",
                ));
            }
        }
        let id = st.id("id");
        let token = new_token(&mut st, "id");
        let ident = Identity {
            identity_id: id.clone(),
            issuer,
            subject,
            kind,
            display_name: display,
            scopes,
            status: "ACTIVE".into(),
            expires_at,
        };
        let trace = optional_str(&body, "operation_id")
            .or_else(|| req.headers.get("x-operation-id").cloned())
            .unwrap_or_else(|| id.clone());
        self.append_audit(
            &mut st,
            &who.subject,
            &who.kind,
            "",
            "identity.create",
            &id,
            None,
            "OK",
            &trace,
        )
        .map_err(|e| ApiError::new(503, "AUDIT_UNAVAILABLE", e))?;
        st.tokens.insert(sha256_hex(token.as_bytes()), id.clone());
        st.identities.insert(id.clone(), ident.clone());
        self.persist(&st)
            .map_err(|e| ApiError::new(500, "PERSIST_FAILED", e))?;
        Ok(HttpResponse::json(
            201,
            Json::obj(vec![("identity", ident.to_json()), ("token", s(token))]),
        ))
    }

    fn revoke_identity(&self, req: &HttpRequest, id: &str) -> ApiResult<HttpResponse> {
        let mut st = self.state.lock().unwrap();
        let who = authenticate(&st, req)?;
        Self::require_admin(&who)?;
        let Some(ident) = st.identities.get(id).cloned() else {
            return Err(ApiError::new(404, "NOT_FOUND", "identity not found"));
        };
        if ident.identity_id == who.identity_id {
            return Err(ApiError::new(
                400,
                "VALIDATION",
                "cannot revoke own identity",
            ));
        }
        if ident.scopes.iter().any(|s| s == "admin")
            && st
                .identities
                .values()
                .filter(|i| i.status == "ACTIVE" && i.scopes.iter().any(|s| s == "admin"))
                .count()
                <= 1
        {
            return Err(ApiError::new(
                409,
                "LAST_ADMIN",
                "cannot revoke last active admin",
            ));
        }
        self.append_audit(
            &mut st,
            &who.subject,
            &who.kind,
            "",
            "identity.revoke",
            id,
            None,
            "OK",
            id,
        )
        .map_err(|e| ApiError::new(503, "AUDIT_UNAVAILABLE", e))?;
        if let Some(x) = st.identities.get_mut(id) {
            x.status = "REVOKED".into();
        }
        self.persist(&st)
            .map_err(|e| ApiError::new(500, "PERSIST_FAILED", e))?;
        Ok(HttpResponse::json(
            200,
            Json::obj(vec![("identity_id", s(id)), ("status", s("REVOKED"))]),
        ))
    }

    fn create_device(&self, req: &HttpRequest) -> ApiResult<HttpResponse> {
        let body = body_json(req)?;
        let mut st = self.state.lock().unwrap();
        let who = authenticate(&st, req)?;
        let subject = need_str(&body, "subject")?.to_string();
        if !is_admin(&who) && who.subject != subject {
            return Err(ApiError::new(
                403,
                "FORBIDDEN",
                "cannot pair device for another subject",
            ));
        }
        let base_scopes: Vec<String> = st
            .identities
            .values()
            .filter(|i| i.status == "ACTIVE" && i.subject == subject && i.kind != "device")
            .flat_map(|i| i.scopes.clone())
            .collect();
        let device_id = optional_str(&body, "device_id").unwrap_or_else(|| st.id("dev"));
        if st.devices.contains_key(&device_id) {
            return Err(ApiError::new(409, "DUPLICATE_DEVICE", "device exists"));
        }
        let device = Device {
            device_id: device_id.clone(),
            subject: subject.clone(),
            status: "ACTIVE".into(),
            created_at: now(),
        };
        let id = st.id("id");
        let token = new_token(&mut st, "dev");
        let ident = Identity {
            identity_id: id.clone(),
            issuer: "device".into(),
            subject: format!("{subject}#{device_id}"),
            kind: "device".into(),
            display_name: device_id.clone(),
            scopes: base_scopes,
            status: "ACTIVE".into(),
            expires_at: None,
        };
        self.append_audit(
            &mut st,
            &who.subject,
            &who.kind,
            &device_id,
            "device.pair",
            &device_id,
            None,
            "OK",
            &device_id,
        )
        .map_err(|e| ApiError::new(503, "AUDIT_UNAVAILABLE", e))?;
        st.tokens.insert(sha256_hex(token.as_bytes()), id.clone());
        st.identities.insert(id, ident);
        st.devices.insert(device_id.clone(), device.clone());
        self.persist(&st)
            .map_err(|e| ApiError::new(500, "PERSIST_FAILED", e))?;
        Ok(HttpResponse::json(
            201,
            Json::obj(vec![
                ("device", device.to_json()),
                ("device_token", s(token)),
            ]),
        ))
    }

    fn revoke_device(&self, req: &HttpRequest, id: &str) -> ApiResult<HttpResponse> {
        let mut st = self.state.lock().unwrap();
        let who = authenticate(&st, req)?;
        let Some(dev) = st.devices.get(id).cloned() else {
            return Err(ApiError::new(404, "NOT_FOUND", "device not found"));
        };
        if !is_admin(&who) && who.subject != dev.subject {
            return Err(ApiError::new(
                403,
                "FORBIDDEN",
                "cannot revoke another subject's device",
            ));
        }
        self.append_audit(
            &mut st,
            &who.subject,
            &who.kind,
            id,
            "device.revoke",
            id,
            None,
            "OK",
            id,
        )
        .map_err(|e| ApiError::new(503, "AUDIT_UNAVAILABLE", e))?;
        if let Some(d) = st.devices.get_mut(id) {
            d.status = "REVOKED".into();
        }
        let suffix = format!("#{id}");
        for i in st.identities.values_mut() {
            if i.kind == "device" && i.subject.ends_with(&suffix) {
                i.status = "REVOKED".into();
            }
        }
        self.persist(&st)
            .map_err(|e| ApiError::new(500, "PERSIST_FAILED", e))?;
        Ok(HttpResponse::json(
            200,
            Json::obj(vec![("device_id", s(id)), ("status", s("REVOKED"))]),
        ))
    }

    fn create_org(&self, req: &HttpRequest) -> ApiResult<HttpResponse> {
        let body = body_json(req)?;
        let mut st = self.state.lock().unwrap();
        let who = authenticate(&st, req)?;
        Self::require_admin(&who)?;
        let name = need_str(&body, "name")?.to_string();
        let org_id = optional_str(&body, "org_id").unwrap_or_else(|| st.id("org"));
        if st.orgs.contains_key(&org_id) {
            return Err(ApiError::new(409, "DUPLICATE_ORG", "org exists"));
        }
        self.append_audit(
            &mut st,
            &who.subject,
            &who.kind,
            "",
            "org.create",
            &org_id,
            None,
            "OK",
            &org_id,
        )
        .map_err(|e| ApiError::new(503, "AUDIT_UNAVAILABLE", e))?;
        let org = Org {
            org_id: org_id.clone(),
            name,
            key_generation: 0,
            recovery_key_hash: String::new(),
        };
        st.orgs.insert(org_id.clone(), org.clone());
        self.add_event(&mut st, "org.created", &org_id, None, None, org.to_json())
            .map_err(|e| ApiError::new(500, "PERSIST_FAILED", e))?;
        Ok(HttpResponse::json(201, org.to_json()))
    }

    fn create_team(&self, req: &HttpRequest) -> ApiResult<HttpResponse> {
        let body = body_json(req)?;
        let mut st = self.state.lock().unwrap();
        let who = authenticate(&st, req)?;
        Self::require_admin(&who)?;
        let name = need_str(&body, "name")?.to_string();
        let org_id = need_str(&body, "org_id")?.to_string();
        if !st.orgs.contains_key(&org_id) {
            return Err(ApiError::new(404, "NOT_FOUND", "org not found"));
        }
        let team_id = st.id("team");
        self.append_audit(
            &mut st,
            &who.subject,
            &who.kind,
            "",
            "team.create",
            &team_id,
            None,
            "OK",
            &team_id,
        )
        .map_err(|e| ApiError::new(503, "AUDIT_UNAVAILABLE", e))?;
        let team = Team {
            team_id: team_id.clone(),
            org_id,
            name,
        };
        st.teams.insert(team_id, team.clone());
        self.persist(&st)
            .map_err(|e| ApiError::new(500, "PERSIST_FAILED", e))?;
        Ok(HttpResponse::json(201, team.to_json()))
    }

    fn create_repo(&self, req: &HttpRequest) -> ApiResult<HttpResponse> {
        let body = body_json(req)?;
        let mut st = self.state.lock().unwrap();
        let who = authenticate(&st, req)?;
        if !has_scope(&who, "repo:create") {
            return Err(ApiError::new(
                403,
                "FORBIDDEN",
                "repo:create scope required",
            ));
        }
        let name = need_str(&body, "name")?.to_string();
        let aggregate_names: Vec<String> = {
            let store = self
                .store
                .lock()
                .map_err(|_| ApiError::new(500, "PERSIST_FAILED", "control db lock poisoned"))?;
            store
                .list_aggregates("repository")
                .map_err(|e| {
                    ApiError::new(
                        500,
                        "PERSIST_FAILED",
                        format!("list repository aggregates: {e}"),
                    )
                })?
                .into_iter()
                .filter_map(|r| json::parse(&r.state_json).ok())
                .filter_map(|v| v.get_str("name").map(str::to_string))
                .collect()
        };
        if aggregate_names.iter().any(|n| n == &name) || st.repos.values().any(|r| r.name == name) {
            return Err(ApiError::new(
                409,
                "DUPLICATE_REPO",
                "repository name exists",
            ));
        }
        let org_id = optional_str(&body, "org_id").unwrap_or_else(|| "org-default".into());
        let repo_id = st.id("repo");
        let repo = Repo {
            repo_id: repo_id.clone(),
            name,
            org_id,
            owner_subject: who.subject.clone(),
            created_at: now(),
        };
        let repo_json = Self::repo_aggregate_json(&repo)
            .map_err(|e| ApiError::new(500, "PERSIST_FAILED", e))?;
        self.append_audit(
            &mut st,
            &who.subject,
            &who.kind,
            "",
            "repository.create",
            &repo_id,
            None,
            "OK",
            &repo_id,
        )
        .map_err(|e| ApiError::new(503, "AUDIT_UNAVAILABLE", e))?;
        RepositoryAggregateStore::save_repository_aggregate(self, &repo_id, 0, &repo_json)
            .map_err(|e| ApiError::new(500, "PERSIST_FAILED", e.message))?;
        // Keep legacy in-memory/control-state projection for migration/read compat.
        st.repos.insert(repo_id.clone(), repo.clone());
        self.add_event(
            &mut st,
            "repository.created",
            &repo_id,
            Some(&repo_id),
            None,
            repo.to_json(),
        )
        .map_err(|e| {
            st.repos.remove(&repo_id);
            ApiError::new(500, "PERSIST_FAILED", e)
        })?;
        Ok(HttpResponse::json(201, repo.to_json()))
    }

    fn repo_from_store_or_legacy(&self, st: &WebState, id: &str) -> ApiResult<Repo> {
        if let Some((_v, json)) = RepositoryAggregateStore::get_repository_aggregate(self, id)
            .map_err(|e| ApiError::new(500, "PERSIST_FAILED", e.message))?
        {
            return Self::repo_from_aggregate_json(&json)
                .map_err(|e| ApiError::new(500, "PERSIST_FAILED", e));
        }
        st.repos
            .get(id)
            .cloned()
            .ok_or_else(|| ApiError::new(404, "NOT_FOUND", "repository not found"))
    }

    fn repo_access(
        &self,
        st: &WebState,
        who: &Identity,
        repo_id: &str,
        write: bool,
    ) -> ApiResult<()> {
        let repo = self.repo_from_store_or_legacy(st, repo_id)?;
        let allowed = is_admin(who)
            || repo.owner_subject == who.subject
            || if write {
                can_write_repo(who, &repo.repo_id)
            } else {
                can_read_repo(who, &repo.repo_id)
            };
        if !allowed {
            return Err(ApiError::new(403, "FORBIDDEN", "repository access denied"));
        }
        Ok(())
    }

    fn list_repos(&self, req: &HttpRequest) -> ApiResult<HttpResponse> {
        let st = self.state.lock().unwrap();
        let who = authenticate(&st, req)?;
        let mut by_id: BTreeMap<String, Repo> = st.repos.clone();
        let aggregates = RepositoryAggregateStore::list_repository_aggregates(self)
            .map_err(|e| ApiError::new(500, "PERSIST_FAILED", e.message))?;
        for (_, _ver, json) in aggregates {
            if let Ok(repo) = Self::repo_from_aggregate_json(&json) {
                by_id.insert(repo.repo_id.clone(), repo);
            }
        }
        let items: Vec<Json> = by_id
            .values()
            .filter(|r| {
                is_admin(&who) || r.owner_subject == who.subject || can_read_repo(&who, &r.repo_id)
            })
            .map(|r| r.to_json())
            .collect();
        Ok(HttpResponse::json(
            200,
            Json::obj(vec![("items", Json::Arr(items))]),
        ))
    }

    fn get_repo(&self, req: &HttpRequest, id: &str) -> ApiResult<HttpResponse> {
        let st = self.state.lock().unwrap();
        let who = authenticate(&st, req)?;
        let repo = self.repo_from_store_or_legacy(&st, id)?;
        if !(is_admin(&who) || repo.owner_subject == who.subject || can_read_repo(&who, id)) {
            return Err(ApiError::new(403, "FORBIDDEN", "repository read denied"));
        }
        Ok(HttpResponse::json(200, repo.to_json()))
    }

    fn gateway_auth(&self, req: &HttpRequest, repo_id: &str, write: bool) -> ApiResult<Identity> {
        let st = self.state.lock().unwrap();
        let who = authenticate(&st, req)?;
        self.repo_access(&st, &who, repo_id, write)?;
        Ok(who)
    }

    fn gateway_state(&self) -> ApiResult<&ObjectStoreGatewayState> {
        self.object_store_gateway.as_ref().ok_or_else(|| {
            ApiError::new(
                503,
                "OBJECTSTORE_GATEWAY_UNAVAILABLE",
                "object-store bundle gateway is not configured",
            )
        })
    }

    fn create_browser_session(&self, req: &HttpRequest) -> ApiResult<HttpResponse> {
        let _ = body_json(req)?;
        let mut st = self.state.lock().unwrap();
        let who = authenticate_bearer(&st, req)?;
        if !browser_origin_allowed(&st, req) {
            return Err(ApiError::new(
                403,
                "ORIGIN_NOT_ALLOWED",
                "browser sessions require an explicitly allowed CORS origin",
            ));
        }
        let token = random_token("browser");
        let created_at = now_secs();
        let expires_at = created_at.saturating_add(BROWSER_SESSION_TTL_SECONDS);
        let hash = sha256_hex(token.as_bytes());
        st.browser_sessions.insert(
            hash,
            BrowserSession {
                identity_id: who.identity_id.clone(),
                created_at,
                expires_at,
            },
        );
        self.append_audit(
            &mut st,
            &who.subject,
            &who.kind,
            "",
            "browser.session.create",
            &who.identity_id,
            None,
            "OK",
            &who.identity_id,
        )
        .map_err(|error| ApiError::new(503, "AUDIT_UNAVAILABLE", error))?;
        self.persist(&st)
            .map_err(|error| ApiError::new(500, "PERSIST_FAILED", error))?;
        let mut response = HttpResponse::json(
            201,
            Json::obj(vec![
                ("authenticated", Json::Bool(true)),
                ("credential", s("cookie")),
                ("expires_at", Json::Num(expires_at)),
            ]),
        );
        response
            .headers
            .push(("cache-control".into(), "no-store".into()));
        response.headers.push((
            "set-cookie".into(),
            format!(
                "{BROWSER_SESSION_COOKIE}={token}; Path=/; HttpOnly; Secure; SameSite=None; Max-Age={BROWSER_SESSION_TTL_SECONDS}"
            ),
        ));
        Ok(response)
    }

    fn current_browser_session(&self, req: &HttpRequest) -> ApiResult<HttpResponse> {
        let st = self.state.lock().unwrap();
        let who = authenticate(&st, req)?;
        let mut credential = "bearer";
        let mut expires_at = None;
        if let Some(token) = req.cookie(BROWSER_SESSION_COOKIE) {
            let hash = sha256_hex(token.as_bytes());
            if let Some(session) = st.browser_sessions.get(&hash) {
                credential = "cookie";
                expires_at = Some(session.expires_at);
            }
        }
        Ok(Self::gateway_json(
            200,
            Json::obj(vec![
                ("authenticated", Json::Bool(true)),
                ("credential", s(credential)),
                ("identity_id", s(&who.identity_id)),
                (
                    "expires_at",
                    expires_at.map(Json::Num).unwrap_or(Json::Null),
                ),
            ]),
        ))
    }

    fn delete_browser_session(&self, req: &HttpRequest) -> ApiResult<HttpResponse> {
        let mut st = self.state.lock().unwrap();
        let who = if req.bearer().is_some() {
            authenticate_bearer(&st, req)?
        } else {
            authenticate_browser_session(&st, req)?
        };
        let removed = if let Some(token) = req.cookie(BROWSER_SESSION_COOKIE) {
            let hash = sha256_hex(token.as_bytes());
            if let Some(session) = st.browser_sessions.get(&hash) {
                if req.bearer().is_some() && session.identity_id != who.identity_id {
                    return Err(ApiError::new(
                        403,
                        "FORBIDDEN",
                        "cannot revoke another identity's browser session",
                    ));
                }
            }
            st.browser_sessions.remove(&hash).is_some()
        } else {
            false
        };
        if removed {
            self.append_audit(
                &mut st,
                &who.subject,
                &who.kind,
                "",
                "browser.session.revoke",
                &who.identity_id,
                None,
                "OK",
                &who.identity_id,
            )
            .map_err(|error| ApiError::new(503, "AUDIT_UNAVAILABLE", error))?;
            self.persist(&st)
                .map_err(|error| ApiError::new(500, "PERSIST_FAILED", error))?;
        }
        let mut response = HttpResponse::json(
            200,
            Json::obj(vec![
                ("authenticated", Json::Bool(false)),
                ("revoked", Json::Bool(removed)),
            ]),
        );
        response
            .headers
            .push(("cache-control".into(), "no-store".into()));
        response.headers.push((
            "set-cookie".into(),
            format!(
                "{BROWSER_SESSION_COOKIE}=; Path=/; HttpOnly; Secure; SameSite=None; Max-Age=0"
            ),
        ));
        Ok(response)
    }

    fn gateway_json(status: u16, body: Json) -> HttpResponse {
        let mut response = HttpResponse::json(status, body);
        response
            .headers
            .push(("cache-control".into(), "no-store".into()));
        response
    }

    fn gateway_expires(
        &self,
        body: &Json,
        gateway: &ObjectStoreGatewayState,
    ) -> ApiResult<u64> {
        let expires = match body.get_i64("expires_seconds") {
            Some(value) if value > 0 => value as u64,
            Some(_) => {
                return Err(ApiError::new(
                    400,
                    "VALIDATION",
                    "field 'expires_seconds' must be greater than zero",
                ))
            }
            None => gateway.default_presign_seconds,
        };
        if expires > gateway.max_presign_seconds {
            return Err(ApiError::new(
                400,
                "VALIDATION",
                format!(
                    "field 'expires_seconds' exceeds maximum {}",
                    gateway.max_presign_seconds
                ),
            ));
        }
        Ok(expires)
    }

    fn gateway_multipart_upload(
        gateway: &ObjectStoreGatewayState,
        repo_id: &str,
        replica: &str,
        upload_id: &str,
        name: &str,
        content_sha256: &str,
    ) -> ApiResult<MultipartUpload> {
        let key = gateway
            .peer
            .layout()
            .wasm_bundle_key(repo_id, replica, name)
            .map_err(gateway_objectstore_error)?;
        Ok(MultipartUpload {
            repository: repo_id.to_string(),
            replica: replica.to_string(),
            name: name.to_string(),
            key,
            upload_id: upload_id.to_string(),
            content_sha256: content_sha256.to_string(),
        })
    }

    fn gateway_multipart_from_query(
        req: &HttpRequest,
        gateway: &ObjectStoreGatewayState,
        repo_id: &str,
        replica: &str,
        upload_id: &str,
    ) -> ApiResult<MultipartUpload> {
        let name = req
            .query
            .get("name")
            .filter(|value| !value.is_empty())
            .ok_or_else(|| ApiError::new(400, "VALIDATION", "query field 'name' is required"))?;
        let sha = req
            .query
            .get("content_sha256")
            .filter(|value| !value.is_empty())
            .ok_or_else(|| {
                ApiError::new(
                    400,
                    "VALIDATION",
                    "query field 'content_sha256' is required",
                )
            })?;
        Self::gateway_multipart_upload(gateway, repo_id, replica, upload_id, name, sha)
    }

    fn gateway_acquire_lease(
        gateway: &ObjectStoreGatewayState,
        repo_id: &str,
        owner: &str,
    ) -> ApiResult<IndexLeaseHandle> {
        gateway
            .peer
            .acquire_index_lease(repo_id, owner, DEFAULT_INDEX_LEASE_TTL_MS)
            .map_err(gateway_objectstore_error)
    }

    fn gateway_release_lease(gateway: &ObjectStoreGatewayState, lease: &IndexLeaseHandle) {
        let _ = gateway.peer.release_index_lease(lease);
    }

    fn gateway_index_bundle(
        gateway: &ObjectStoreGatewayState,
        lease: &IndexLeaseHandle,
        repo_id: &str,
        replica: &str,
        name: &str,
        bundle: &lo_remote_objectstore::PublishedBundle,
    ) -> ApiResult<RepoIndexHandle> {
        let key = gateway
            .peer
            .layout()
            .wasm_bundle_key(repo_id, replica, name)
            .map_err(gateway_objectstore_error)?;
        let size = bundle.size;
        let content_sha256 = bundle.content_sha256.clone();
        let updated_at_ms = now_ms();
        gateway
            .peer
            .update_wasm_repo_index(lease, |index| {
                index.replicas.insert(
                    replica.to_string(),
                    RepoIndexEntry {
                        name: name.to_string(),
                        key: key.clone(),
                        size,
                        content_sha256: Some(content_sha256.clone()),
                        updated_at_ms,
                    },
                );
            })
            .map_err(gateway_objectstore_error)
    }

    fn gateway_record_event(
        &self,
        who: &Identity,
        repo_id: &str,
        operation: &str,
        resource: &str,
        event_type: &str,
        payload: Json,
        req: &HttpRequest,
    ) -> ApiResult<()> {
        let operation_id = req
            .headers
            .get("x-operation-id")
            .cloned()
            .unwrap_or_default();
        let mut st = self.state.lock().unwrap();
        self.append_audit(
            &mut st,
            &who.subject,
            &who.kind,
            "",
            operation,
            resource,
            Some(1),
            "OK",
            &operation_id,
        )
        .map_err(|error| ApiError::new(503, "AUDIT_UNAVAILABLE", error))?;
        self.add_event(
            &mut st,
            event_type,
            &operation_id,
            Some(repo_id),
            None,
            payload,
        )
        .map_err(|error| ApiError::new(500, "PERSIST_FAILED", error))?;
        Ok(())
    }

    fn gateway_capabilities(&self, req: &HttpRequest, repo_id: &str) -> ApiResult<HttpResponse> {
        self.gateway_auth(req, repo_id, false)?;
        let body = match self.object_store_gateway.as_ref() {
            None => Json::obj(vec![("configured", Json::Bool(false))]),
            Some(gateway) => Json::obj(vec![
                ("configured", Json::Bool(true)),
                ("provider", s(gateway.peer.client().provider().as_str())),
                ("multi_repository", Json::Bool(true)),
                (
                    "namespace",
                    s("lore-mesh/v1/wasm-repos/{repo_id}/replicas/{replica_id}/bundles/{name}"),
                ),
                (
                    "default_presign_seconds",
                    Json::Num(gateway.default_presign_seconds as i64),
                ),
                (
                    "max_presign_seconds",
                    Json::Num(gateway.max_presign_seconds as i64),
                ),
                ("multipart", Json::Bool(true)),
                ("resumable", Json::Bool(true)),
                ("mutable_index", Json::Bool(true)),
                ("cross_replica_latest", Json::Bool(true)),
                (
                    "index_lease_ttl_ms",
                    Json::Num(DEFAULT_INDEX_LEASE_TTL_MS as i64),
                ),
                (
                    "browser_session_credentials",
                    Json::Bool(!self.config.cors_allow_origins.is_empty()),
                ),
                ("max_bundle_bytes", Json::Num(self.config.max_body as i64)),
            ]),
        };
        Ok(Self::gateway_json(200, body))
    }

    fn gateway_latest(
        &self,
        req: &HttpRequest,
        repo_id: &str,
        replica: &str,
    ) -> ApiResult<HttpResponse> {
        self.gateway_auth(req, repo_id, false)?;
        let gateway = self.gateway_state()?;
        let latest = gateway
            .peer
            .latest_wasm_bundle(repo_id, replica)
            .map_err(gateway_objectstore_error)?;
        let Some(info) = latest else {
            return Ok(Self::gateway_json(
                200,
                Json::obj(vec![("object", Json::Null), ("url", Json::Null)]),
            ));
        };
        let name = info.key.rsplit('/').next().unwrap_or_default().to_string();
        let key = gateway
            .peer
            .layout()
            .wasm_bundle_key(repo_id, replica, &name)
            .map_err(gateway_objectstore_error)?;
        let expires = gateway.default_presign_seconds;
        let url = gateway
            .peer
            .client()
            .presign_object_url("GET", &key, expires)
            .map_err(gateway_objectstore_error)?;
        Ok(Self::gateway_json(
            200,
            Json::obj(vec![
                ("object", gateway_object_json(&info, &name)),
                ("url", s(url)),
                ("expires_in", Json::Num(expires as i64)),
                (
                    "expires_at",
                    Json::Num(now_secs().saturating_add(expires as i64)),
                ),
            ]),
        ))
    }

    fn gateway_list(
        &self,
        req: &HttpRequest,
        repo_id: &str,
        replica: &str,
    ) -> ApiResult<HttpResponse> {
        self.gateway_auth(req, repo_id, false)?;
        let gateway = self.gateway_state()?;
        let objects = gateway
            .peer
            .list_wasm_bundles(repo_id, replica)
            .map_err(gateway_objectstore_error)?;
        let items = objects
            .iter()
            .map(|info| {
                let name = info.key.rsplit('/').next().unwrap_or_default();
                gateway_object_json(info, name)
            })
            .collect();
        Ok(Self::gateway_json(
            200,
            Json::obj(vec![("items", Json::Arr(items))]),
        ))
    }

    fn gateway_presign(
        &self,
        req: &HttpRequest,
        repo_id: &str,
        replica: &str,
    ) -> ApiResult<HttpResponse> {
        let body = body_json(req)?;
        let method = need_str(&body, "method")?.trim().to_ascii_uppercase();
        if method != "GET" && method != "PUT" {
            return Err(ApiError::new(
                400,
                "VALIDATION",
                "field 'method' must be GET or PUT",
            ));
        }
        self.gateway_auth(req, repo_id, method == "PUT")?;
        let gateway = self.gateway_state()?;
        let name = need_str(&body, "name")?;
        let key = gateway
            .peer
            .layout()
            .wasm_bundle_key(repo_id, replica, name)
            .map_err(gateway_objectstore_error)?;
        let expires = match body.get_i64("expires_seconds") {
            Some(value) if value > 0 => value as u64,
            Some(_) => {
                return Err(ApiError::new(
                    400,
                    "VALIDATION",
                    "field 'expires_seconds' must be greater than zero",
                ))
            }
            None => gateway.default_presign_seconds,
        };
        if expires > gateway.max_presign_seconds {
            return Err(ApiError::new(
                400,
                "VALIDATION",
                format!(
                    "field 'expires_seconds' exceeds maximum {}",
                    gateway.max_presign_seconds
                ),
            ));
        }
        let url = gateway
            .peer
            .client()
            .presign_object_url(&method, &key, expires)
            .map_err(gateway_objectstore_error)?;
        Ok(Self::gateway_json(
            200,
            Json::obj(vec![
                ("method", s(method)),
                ("repo_id", s(repo_id)),
                ("replica", s(replica)),
                ("name", s(name)),
                ("key", s(key)),
                ("expires_in", Json::Num(expires as i64)),
                (
                    "expires_at",
                    Json::Num(now_secs().saturating_add(expires as i64)),
                ),
                ("url", s(url)),
            ]),
        ))
    }

    fn gateway_upload(
        &self,
        req: &HttpRequest,
        repo_id: &str,
        replica: &str,
        name: &str,
    ) -> ApiResult<HttpResponse> {
        let who = self.gateway_auth(req, repo_id, true)?;
        if req.body.len() > self.config.max_body {
            return Err(ApiError::new(
                413,
                "PAYLOAD_TOO_LARGE",
                "bundle exceeds max_body",
            ));
        }
        if req.body.len() < WASM_BUNDLE_MAGIC.len()
            || &req.body[..WASM_BUNDLE_MAGIC.len()] != WASM_BUNDLE_MAGIC
        {
            return Err(ApiError::new(
                400,
                "INVALID_BUNDLE",
                "bundle must start with the LMWB1 magic header",
            ));
        }
        let gateway = self.gateway_state()?;
        gateway
            .peer
            .layout()
            .wasm_bundle_key(repo_id, replica, name)
            .map_err(gateway_objectstore_error)?;
        let lease = Self::gateway_acquire_lease(gateway, repo_id, replica)?;
        let indexed = gateway
            .peer
            .publish_indexed_wasm_bundle(repo_id, replica, name, &req.body, &lease);
        Self::gateway_release_lease(gateway, &lease);
        let published = indexed.map_err(gateway_objectstore_error)?.bundle;
        let payload = Json::obj(vec![
            ("repo_id", s(repo_id)),
            ("replica", s(replica)),
            ("name", s(name)),
            ("key", s(&published.key)),
            ("size", Json::Num(published.size as i64)),
            ("content_sha256", s(&published.content_sha256)),
        ]);
        self.gateway_record_event(
            &who,
            repo_id,
            "objectstore.bundle.upload",
            &published.key,
            "objectstore.bundle.uploaded",
            payload.clone(),
            req,
        )?;
        Ok(Self::gateway_json(
            201,
            Json::obj(vec![
            ("published", Json::Bool(true)),
            ("repo_id", s(repo_id)),
            ("replica", s(replica)),
            ("name", s(name)),
            ("key", s(&published.key)),
            ("size", Json::Num(published.size as i64)),
            ("content_sha256", s(&published.content_sha256)),
            ]),
        ))
    }

    fn gateway_download(
        &self,
        req: &HttpRequest,
        repo_id: &str,
        replica: &str,
        name: &str,
    ) -> ApiResult<HttpResponse> {
        self.gateway_auth(req, repo_id, false)?;
        let gateway = self.gateway_state()?;
        gateway
            .peer
            .layout()
            .wasm_bundle_key(repo_id, replica, name)
            .map_err(gateway_objectstore_error)?;
        let fetched = gateway
            .peer
            .fetch_wasm_bundle(repo_id, replica, name)
            .map_err(gateway_objectstore_error)?;
        if fetched.bytes.len() < WASM_BUNDLE_MAGIC.len()
            || &fetched.bytes[..WASM_BUNDLE_MAGIC.len()] != WASM_BUNDLE_MAGIC
        {
            return Err(ApiError::new(
                502,
                "OBJECTSTORE_INVALID_BUNDLE",
                "stored object is not an LMWB1 bundle",
            ));
        }
        Ok(HttpResponse {
            status: 200,
            headers: vec![
                ("content-type".into(), "application/octet-stream".into()),
                ("cache-control".into(), "no-store".into()),
                (
                    "x-lore-mesh-content-sha256".into(),
                    fetched.content_sha256,
                ),
            ],
            body: fetched.bytes,
            sse_since: None,
        })
    }

    fn gateway_repo_index(&self, req: &HttpRequest, repo_id: &str) -> ApiResult<HttpResponse> {
        self.gateway_auth(req, repo_id, false)?;
        let gateway = self.gateway_state()?;
        let handle = gateway
            .peer
            .read_wasm_repo_index(repo_id)
            .map_err(gateway_objectstore_error)?;
        Ok(Self::gateway_json(200, gateway_index_handle_json(&handle)))
    }

    fn gateway_repo_latest(&self, req: &HttpRequest, repo_id: &str) -> ApiResult<HttpResponse> {
        self.gateway_auth(req, repo_id, false)?;
        let gateway = self.gateway_state()?;
        let latest = gateway
            .peer
            .latest_wasm_bundle_across_replicas(repo_id)
            .map_err(gateway_objectstore_error)?;
        let Some(bundle) = latest else {
            return Ok(Self::gateway_json(
                200,
                Json::obj(vec![
                    ("object", Json::Null),
                    ("replica", Json::Null),
                    ("url", Json::Null),
                ]),
            ));
        };
        let name = bundle
            .object
            .key
            .rsplit('/')
            .next()
            .unwrap_or_default()
            .to_string();
        let expires = gateway.default_presign_seconds;
        let url = gateway
            .peer
            .client()
            .presign_object_url("GET", &bundle.object.key, expires)
            .map_err(gateway_objectstore_error)?;
        Ok(Self::gateway_json(
            200,
            Json::obj(vec![
                ("object", gateway_object_json(&bundle.object, &name)),
                ("replica", s(&bundle.replica)),
                ("url", s(url)),
                ("expires_in", Json::Num(expires as i64)),
                (
                    "expires_at",
                    Json::Num(now_secs().saturating_add(expires as i64)),
                ),
            ]),
        ))
    }

    fn gateway_read_lease(&self, req: &HttpRequest, repo_id: &str) -> ApiResult<HttpResponse> {
        self.gateway_auth(req, repo_id, false)?;
        let gateway = self.gateway_state()?;
        let current = gateway
            .peer
            .read_index_lease(repo_id)
            .map_err(gateway_objectstore_error)?;
        let body = match current {
            Some(handle) => gateway_lease_handle_json(&handle),
            None => Json::obj(vec![
                ("lease", Json::Null),
                ("etag", Json::Null),
            ]),
        };
        Ok(Self::gateway_json(200, body))
    }

    fn gateway_acquire_lease_endpoint(
        &self,
        req: &HttpRequest,
        repo_id: &str,
    ) -> ApiResult<HttpResponse> {
        self.gateway_auth(req, repo_id, true)?;
        let body = body_json(req)?;
        let owner = need_str(&body, "owner")?;
        let ttl_ms = body
            .get_i64("ttl_ms")
            .map(|value| {
                if value <= 0 {
                    Err(ApiError::new(
                        400,
                        "VALIDATION",
                        "field 'ttl_ms' must be positive",
                    ))
                } else {
                    Ok(value as u64)
                }
            })
            .transpose()?
            .unwrap_or(DEFAULT_INDEX_LEASE_TTL_MS);
        let gateway = self.gateway_state()?;
        let handle = gateway
            .peer
            .acquire_index_lease(repo_id, owner, ttl_ms)
            .map_err(gateway_objectstore_error)?;
        Ok(Self::gateway_json(200, gateway_lease_handle_json(&handle)))
    }

    fn gateway_renew_lease_endpoint(
        &self,
        req: &HttpRequest,
        repo_id: &str,
    ) -> ApiResult<HttpResponse> {
        self.gateway_auth(req, repo_id, true)?;
        let body = body_json(req)?;
        let handle = parse_gateway_lease_handle(&body)?;
        if handle.lease.repo_id != repo_id {
            return Err(ApiError::new(
                400,
                "VALIDATION",
                "lease repo_id does not match the request path",
            ));
        }
        let ttl_ms = body
            .get_i64("ttl_ms")
            .map(|value| {
                if value <= 0 {
                    Err(ApiError::new(
                        400,
                        "VALIDATION",
                        "field 'ttl_ms' must be positive",
                    ))
                } else {
                    Ok(value as u64)
                }
            })
            .transpose()?
            .unwrap_or(DEFAULT_INDEX_LEASE_TTL_MS);
        let gateway = self.gateway_state()?;
        let renewed = gateway
            .peer
            .renew_index_lease(&handle, ttl_ms)
            .map_err(gateway_objectstore_error)?;
        Ok(Self::gateway_json(200, gateway_lease_handle_json(&renewed)))
    }

    fn gateway_release_lease_endpoint(
        &self,
        req: &HttpRequest,
        repo_id: &str,
    ) -> ApiResult<HttpResponse> {
        self.gateway_auth(req, repo_id, true)?;
        let body = body_json(req)?;
        let handle = parse_gateway_lease_handle(&body)?;
        if handle.lease.repo_id != repo_id {
            return Err(ApiError::new(
                400,
                "VALIDATION",
                "lease repo_id does not match the request path",
            ));
        }
        let gateway = self.gateway_state()?;
        let released = gateway
            .peer
            .release_index_lease(&handle)
            .map_err(gateway_objectstore_error)?;
        Ok(Self::gateway_json(
            200,
            gateway_lease_handle_json(&released),
        ))
    }

    fn gateway_index_object(
        &self,
        req: &HttpRequest,
        repo_id: &str,
        replica: &str,
        name: &str,
    ) -> ApiResult<HttpResponse> {
        let who = self.gateway_auth(req, repo_id, true)?;
        let gateway = self.gateway_state()?;
        let fetched = gateway
            .peer
            .fetch_wasm_bundle(repo_id, replica, name)
            .map_err(gateway_objectstore_error)?;
        if fetched.bytes.len() < WASM_BUNDLE_MAGIC.len()
            || &fetched.bytes[..WASM_BUNDLE_MAGIC.len()] != WASM_BUNDLE_MAGIC
        {
            return Err(ApiError::new(
                502,
                "OBJECTSTORE_INVALID_BUNDLE",
                "stored object is not an LMWB1 bundle",
            ));
        }
        let bundle = lo_remote_objectstore::PublishedBundle {
            key: fetched.key,
            size: fetched.bytes.len() as u64,
            content_sha256: fetched.content_sha256,
        };
        let lease = Self::gateway_acquire_lease(gateway, repo_id, replica)?;
        let indexed = Self::gateway_index_bundle(
            gateway, &lease, repo_id, replica, name, &bundle,
        );
        Self::gateway_release_lease(gateway, &lease);
        let index = indexed?;
        let payload = Json::obj(vec![
            ("repo_id", s(repo_id)),
            ("replica", s(replica)),
            ("name", s(name)),
            ("key", s(&bundle.key)),
            ("size", Json::Num(bundle.size as i64)),
            ("content_sha256", s(&bundle.content_sha256)),
        ]);
        self.gateway_record_event(
            &who,
            repo_id,
            "objectstore.bundle.index",
            &bundle.key,
            "objectstore.bundle.indexed",
            payload.clone(),
            req,
        )?;
        Ok(Self::gateway_json(
            200,
            Json::obj(vec![
                ("indexed", Json::Bool(true)),
                ("object", payload),
                ("revision", Json::Num(index.index.revision as i64)),
            ]),
        ))
    }

    fn gateway_multipart_start(
        &self,
        req: &HttpRequest,
        repo_id: &str,
        replica: &str,
    ) -> ApiResult<HttpResponse> {
        let who = self.gateway_auth(req, repo_id, true)?;
        let body = body_json(req)?;
        let name = need_str(&body, "name")?;
        let content_sha256 = need_str(&body, "content_sha256")?;
        let gateway = self.gateway_state()?;
        let upload = gateway
            .peer
            .start_wasm_multipart_upload(repo_id, replica, name, content_sha256)
            .map_err(gateway_objectstore_error)?;
        let payload = Json::obj(vec![
            ("repo_id", s(repo_id)),
            ("replica", s(replica)),
            ("name", s(name)),
            ("key", s(&upload.key)),
            ("upload_id", s(&upload.upload_id)),
            ("content_sha256", s(&upload.content_sha256)),
        ]);
        self.gateway_record_event(
            &who,
            repo_id,
            "objectstore.multipart.start",
            &upload.key,
            "objectstore.multipart.started",
            payload.clone(),
            req,
        )?;
        Ok(Self::gateway_json(
            201,
            Json::obj(vec![
                ("started", Json::Bool(true)),
                ("repo_id", s(repo_id)),
                ("replica", s(replica)),
                ("name", s(name)),
                ("key", s(&upload.key)),
                ("upload_id", s(&upload.upload_id)),
                ("content_sha256", s(&upload.content_sha256)),
            ]),
        ))
    }

    fn gateway_multipart_parts(
        &self,
        req: &HttpRequest,
        repo_id: &str,
        replica: &str,
        upload_id: &str,
    ) -> ApiResult<HttpResponse> {
        self.gateway_auth(req, repo_id, false)?;
        let gateway = self.gateway_state()?;
        let upload = Self::gateway_multipart_from_query(
            req, gateway, repo_id, replica, upload_id,
        )?;
        let parts = gateway
            .peer
            .list_wasm_multipart_parts(&upload)
            .map_err(gateway_objectstore_error)?;
        let items = parts
            .iter()
            .map(|part| {
                Json::obj(vec![
                    ("part_number", Json::Num(part.part_number as i64)),
                    ("etag", s(&part.etag)),
                    ("size", Json::Num(part.size as i64)),
                ])
            })
            .collect();
        Ok(Self::gateway_json(
            200,
            Json::obj(vec![
                ("upload_id", s(upload_id)),
                ("name", s(&upload.name)),
                ("content_sha256", s(&upload.content_sha256)),
                ("parts", Json::Arr(items)),
            ]),
        ))
    }

    fn gateway_multipart_presign_part(
        &self,
        req: &HttpRequest,
        repo_id: &str,
        replica: &str,
        upload_id: &str,
        part_number: u32,
    ) -> ApiResult<HttpResponse> {
        self.gateway_auth(req, repo_id, true)?;
        let body = body_json(req)?;
        let name = need_str(&body, "name")?;
        let content_sha256 = need_str(&body, "content_sha256")?;
        let gateway = self.gateway_state()?;
        let upload = Self::gateway_multipart_upload(
            gateway,
            repo_id,
            replica,
            upload_id,
            name,
            content_sha256,
        )?;
        let expires = self.gateway_expires(&body, gateway)?;
        let url = gateway
            .peer
            .presign_wasm_multipart_part_url(&upload, part_number, expires)
            .map_err(gateway_objectstore_error)?;
        Ok(Self::gateway_json(
            200,
            Json::obj(vec![
                ("method", s("PUT")),
                ("repo_id", s(repo_id)),
                ("replica", s(replica)),
                ("name", s(name)),
                ("upload_id", s(upload_id)),
                ("part_number", Json::Num(part_number as i64)),
                ("url", s(url)),
                ("expires_in", Json::Num(expires as i64)),
                (
                    "expires_at",
                    Json::Num(now_secs().saturating_add(expires as i64)),
                ),
            ]),
        ))
    }

    fn gateway_multipart_complete(
        &self,
        req: &HttpRequest,
        repo_id: &str,
        replica: &str,
        upload_id: &str,
    ) -> ApiResult<HttpResponse> {
        let who = self.gateway_auth(req, repo_id, true)?;
        let body = body_json(req)?;
        let name = need_str(&body, "name")?;
        let content_sha256 = need_str(&body, "content_sha256")?;
        let parts = gateway_multipart_parts(&body)?;
        let gateway = self.gateway_state()?;
        let upload = Self::gateway_multipart_upload(
            gateway,
            repo_id,
            replica,
            upload_id,
            name,
            content_sha256,
        )?;
        let lease = Self::gateway_acquire_lease(gateway, repo_id, replica)?;
        let mut reconciled = false;
        let completed = match gateway
            .peer
            .complete_wasm_multipart_upload(&upload, &parts)
        {
            Ok(published) => published,
            Err(ObjectStoreError::Status {
                status: 404,
                code,
                ..
            }) if code == "NoSuchUpload" => {
                reconciled = true;
                match gateway
                    .peer
                    .fetch_wasm_bundle(repo_id, replica, name)
                {
                    Ok(fetched) if fetched.content_sha256 == upload.content_sha256 => {
                        lo_remote_objectstore::PublishedBundle {
                            key: fetched.key,
                            size: fetched.bytes.len() as u64,
                            content_sha256: fetched.content_sha256,
                        }
                    }
                    Ok(_) => {
                        Self::gateway_release_lease(gateway, &lease);
                        return Err(ApiError::new(
                            409,
                            "MULTIPART_INTEGRITY_MISMATCH",
                            "completed multipart object does not match the requested SHA-256",
                        ));
                    }
                    Err(error) => {
                        Self::gateway_release_lease(gateway, &lease);
                        return Err(gateway_objectstore_error(error));
                    }
                }
            }
            Err(error) => {
                Self::gateway_release_lease(gateway, &lease);
                return Err(gateway_objectstore_error(error));
            }
        };
        let header = gateway
            .peer
            .client()
            .get_object_range(&completed.key, 0, (WASM_BUNDLE_MAGIC.len() - 1) as u64);
        match header {
            Ok(header) if header.bytes == WASM_BUNDLE_MAGIC => {}
            Ok(_) => {
                Self::gateway_release_lease(gateway, &lease);
                return Err(ApiError::new(
                    502,
                    "OBJECTSTORE_INVALID_BUNDLE",
                    "completed object is not an LMWB1 bundle",
                ));
            }
            Err(error) => {
                Self::gateway_release_lease(gateway, &lease);
                return Err(gateway_objectstore_error(error));
            }
        }
        let indexed =
            Self::gateway_index_bundle(gateway, &lease, repo_id, replica, name, &completed);
        Self::gateway_release_lease(gateway, &lease);
        let index = indexed?;
        let payload = Json::obj(vec![
            ("repo_id", s(repo_id)),
            ("replica", s(replica)),
            ("name", s(name)),
            ("key", s(&completed.key)),
            ("size", Json::Num(completed.size as i64)),
            ("content_sha256", s(&completed.content_sha256)),
            ("reconciled", Json::Bool(reconciled)),
        ]);
        self.gateway_record_event(
            &who,
            repo_id,
            "objectstore.multipart.complete",
            &completed.key,
            "objectstore.bundle.uploaded",
            payload.clone(),
            req,
        )?;
        Ok(Self::gateway_json(
            200,
            Json::obj(vec![
                ("completed", Json::Bool(true)),
                ("reconciled", Json::Bool(reconciled)),
                ("repo_id", s(repo_id)),
                ("replica", s(replica)),
                ("name", s(name)),
                ("key", s(&completed.key)),
                ("size", Json::Num(completed.size as i64)),
                ("content_sha256", s(&completed.content_sha256)),
                ("index_revision", Json::Num(index.index.revision as i64)),
            ]),
        ))
    }

    fn gateway_multipart_abort(
        &self,
        req: &HttpRequest,
        repo_id: &str,
        replica: &str,
        upload_id: &str,
    ) -> ApiResult<HttpResponse> {
        self.gateway_auth(req, repo_id, true)?;
        let gateway = self.gateway_state()?;
        let upload = Self::gateway_multipart_from_query(
            req, gateway, repo_id, replica, upload_id,
        )?;
        gateway
            .peer
            .abort_wasm_multipart_upload(&upload)
            .map_err(gateway_objectstore_error)?;
        Ok(Self::gateway_json(
            200,
            Json::obj(vec![
                ("aborted", Json::Bool(true)),
                ("upload_id", s(upload_id)),
            ]),
        ))
    }

    fn list_branches(&self, req: &HttpRequest, id: &str) -> ApiResult<HttpResponse> {
        let st = self.state.lock().unwrap();
        let who = authenticate(&st, req)?;
        self.repo_access(&st, &who, id, false)?;
        let prefix = format!("{id}\n");
        let mut branches: BTreeMap<String, (String, String)> = st
            .refs
            .iter()
            .filter_map(|(k, head)| {
                k.strip_prefix(&prefix)
                    .map(|branch| (branch.to_string(), (head.clone(), "ACTIVE".to_string())))
            })
            .collect();
        let aggregates = RepositoryAggregateStore::list_branch_aggregates(self, id)
            .map_err(|e| ApiError::new(500, "PERSIST_FAILED", e.message))?;
        for (agg_id, _version, state_json) in aggregates {
            let Some(raw_branch) = agg_id.strip_prefix(&format!("{id}/")) else {
                continue;
            };
            let Some(parsed) = json::parse(&state_json).ok() else {
                continue;
            };
            if parsed
                .get_str("repository_id")
                .is_some_and(|repo| repo != id)
            {
                continue;
            }
            let branch = parsed
                .get_str("name")
                .filter(|name| !name.is_empty())
                .unwrap_or(raw_branch)
                .to_string();
            let head = parsed
                .get_str("head")
                .filter(|h| !h.is_empty())
                .map(|h| h.to_string())
                .or_else(|| branches.get(&branch).map(|(head, _)| head.clone()))
                .unwrap_or_default();
            let state = parsed
                .get_str("state")
                .filter(|state| !state.is_empty())
                .unwrap_or("ACTIVE")
                .to_string();
            branches.insert(branch, (head, state));
        }
        let items: Vec<Json> = branches
            .into_iter()
            .map(|(branch, (head, state))| {
                Json::obj(vec![
                    ("branch_id", s(format!("{id}:{branch}"))),
                    ("name", s(branch)),
                    ("state", s(state)),
                    ("head", s(head)),
                ])
            })
            .collect();
        Ok(HttpResponse::json(
            200,
            Json::obj(vec![("items", Json::Arr(items))]),
        ))
    }

    fn create_branch(&self, req: &HttpRequest, id: &str) -> ApiResult<HttpResponse> {
        let body = body_json(req)?;
        let mut st = self.state.lock().unwrap();
        let who = authenticate(&st, req)?;
        self.repo_access(&st, &who, id, true)?;
        let name = need_str(&body, "name")?.to_string();
        if name.trim().is_empty() || name.len() > 256 || name.contains(['\n', '\r']) {
            return Err(ApiError::new(
                400,
                "VALIDATION",
                "branch name must be non-empty, <=256 bytes and single-line",
            ));
        }
        let head = optional_str(&body, "head").unwrap_or_default().to_string();
        if head.contains(['\n', '\r']) {
            return Err(ApiError::new(400, "VALIDATION", "head must be single-line"));
        }
        let key = ref_key(id, &name);
        let existing = RepositoryAggregateStore::get_branch_aggregate(self, id, &name)
            .map_err(|e| ApiError::new(500, "PERSIST_FAILED", e.message))?
            .and_then(|(_v, state_json)| json::parse(&state_json).ok());
        let existing_state = existing
            .as_ref()
            .and_then(|v| v.get_str("state").map(str::to_string));
        let active_aggregate_exists = existing_state
            .as_ref()
            .is_some_and(|s| !matches!(s.as_str(), "TOMBSTONED" | "PURGED"));
        let legacy_ref_exists = st.refs.contains_key(&key);
        // Aggregate is source of truth; legacy ref blocks recreate for backward compat.
        if active_aggregate_exists || legacy_ref_exists {
            return Err(ApiError::new(409, "BRANCH_EXISTS", "branch already exists"));
        }
        self.append_audit(
            &mut st,
            &who.subject,
            &who.kind,
            "",
            "branch.create",
            &format!("{id}/{name}"),
            None,
            "OK",
            &key,
        )
        .map_err(|e| ApiError::new(503, "AUDIT_UNAVAILABLE", e))?;
        st.refs.insert(key, head.clone());
        self.sync_branch_aggregate(id, &name, None, Some(&head))
            .map_err(|e| ApiError::new(500, "PERSIST_FAILED", e))?;
        let branch_json = Json::obj(vec![
            ("branch_id", s(format!("{id}:{name}"))),
            ("name", s(&name)),
            ("state", s("ACTIVE")),
            ("head", s(&head)),
        ]);
        self.add_event(
            &mut st,
            "branch.created",
            "",
            Some(id),
            None,
            branch_json.clone(),
        )
        .map_err(|e| ApiError::new(500, "PERSIST_FAILED", e))?;
        Ok(HttpResponse::json(201, branch_json))
    }

    fn put_policy(&self, req: &HttpRequest, id: &str, branch: &str) -> ApiResult<HttpResponse> {
        let body = body_json(req)?;
        let mut st = self.state.lock().unwrap();
        let who = authenticate(&st, req)?;
        if !st.repos.contains_key(id) {
            return Err(ApiError::new(404, "NOT_FOUND", "repository not found"));
        }
        self.repo_access(&st, &who, id, true)?;
        let required = body.get_i64("required_approvals").unwrap_or(1);
        if !(0..=10).contains(&required) {
            return Err(ApiError::new(
                400,
                "VALIDATION",
                "required_approvals must be 0..=10",
            ));
        }
        let allowed = body
            .get("allowed_scopes")
            .map(|v| v.str_list())
            .unwrap_or_default();
        let require_cas = body.get_bool("require_cas").unwrap_or(true);
        let key = ref_key(id, branch);
        let old_ver = st.policies.get(&key).map(|p| p.policy_version).unwrap_or(0);
        let policy = BranchPolicy {
            repo_id: id.to_string(),
            branch: branch.to_string(),
            required_approvals: required as u32,
            allowed_scopes: allowed,
            policy_version: old_ver + 1,
            require_cas,
        };
        self.append_audit(
            &mut st,
            &who.subject,
            &who.kind,
            "",
            "policy.update",
            &format!("{id}/{branch}"),
            Some(policy.policy_version),
            "OK",
            &key,
        )
        .map_err(|e| ApiError::new(503, "AUDIT_UNAVAILABLE", e))?;
        st.policies.insert(key.clone(), policy.clone());
        self.add_event(
            &mut st,
            "policy.updated",
            &key,
            Some(id),
            None,
            policy.to_json(),
        )
        .map_err(|e| ApiError::new(500, "PERSIST_FAILED", e))?;
        Ok(HttpResponse::json(200, policy.to_json()))
    }

    fn get_policy(&self, req: &HttpRequest, id: &str, branch: &str) -> ApiResult<HttpResponse> {
        let st = self.state.lock().unwrap();
        let who = authenticate(&st, req)?;
        if !(is_admin(&who) || can_read_repo(&who, id)) {
            return Err(ApiError::new(403, "FORBIDDEN", "repository read denied"));
        }
        let p = st
            .policies
            .get(&ref_key(id, branch))
            .ok_or_else(|| ApiError::new(404, "NOT_FOUND", "policy not found"))?;
        Ok(HttpResponse::json(200, p.to_json()))
    }

    fn create_approval(&self, req: &HttpRequest, id: &str) -> ApiResult<HttpResponse> {
        let body = body_json(req)?;
        let mut st = self.state.lock().unwrap();
        let who = authenticate(&st, req)?;
        self.repo_access(&st, &who, id, true)?;
        let branch = need_str(&body, "branch")?.to_string();
        let revision = need_str(&body, "revision")?.to_string();
        let expires_at = body
            .get_i64("expires_at")
            .ok_or_else(|| ApiError::new(400, "VALIDATION", "field 'expires_at' is required"))?;
        if expires_at <= now() {
            return Err(ApiError::new(
                400,
                "VALIDATION",
                "approval expires_at must be in the future",
            ));
        }
        let policy = st
            .policies
            .get(&ref_key(id, &branch))
            .cloned()
            .ok_or_else(|| {
                ApiError::new(
                    409,
                    "POLICY_REQUIRED",
                    "branch policy must exist before approval",
                )
            })?;
        let approval_id = st.id("apr");
        let approval = Approval {
            approval_id: approval_id.clone(),
            repo_id: id.to_string(),
            branch,
            revision,
            policy_version: policy.policy_version,
            actor: who.identity_id.clone(),
            expires_at,
            state: "ACTIVE".into(),
        };
        self.append_audit(
            &mut st,
            &who.subject,
            &who.kind,
            "",
            "approval.create",
            &approval_id,
            Some(policy.policy_version),
            "OK",
            &approval_id,
        )
        .map_err(|e| ApiError::new(503, "AUDIT_UNAVAILABLE", e))?;
        st.approvals.insert(approval_id, approval.clone());
        self.persist(&st)
            .map_err(|e| ApiError::new(500, "PERSIST_FAILED", e))?;
        Ok(HttpResponse::json(201, approval.to_json()))
    }

    fn revoke_approval(&self, req: &HttpRequest, id: &str) -> ApiResult<HttpResponse> {
        let mut st = self.state.lock().unwrap();
        let who = authenticate(&st, req)?;
        let Some(apr) = st.approvals.get(id).cloned() else {
            return Err(ApiError::new(404, "NOT_FOUND", "approval not found"));
        };
        if !(is_admin(&who) || apr.actor == who.identity_id) {
            return Err(ApiError::new(
                403,
                "FORBIDDEN",
                "only approver or admin may revoke",
            ));
        }
        self.append_audit(
            &mut st,
            &who.subject,
            &who.kind,
            "",
            "approval.revoke",
            id,
            Some(apr.policy_version),
            "OK",
            id,
        )
        .map_err(|e| ApiError::new(503, "AUDIT_UNAVAILABLE", e))?;
        if let Some(a) = st.approvals.get_mut(id) {
            a.state = "REVOKED".into();
        }
        self.persist(&st)
            .map_err(|e| ApiError::new(500, "PERSIST_FAILED", e))?;
        Ok(HttpResponse::json(
            200,
            Json::obj(vec![("approval_id", s(id)), ("state", s("REVOKED"))]),
        ))
    }

    fn publish(&self, req: &HttpRequest, id: &str) -> ApiResult<HttpResponse> {
        let body = body_json(req)?;
        let mut st = self.state.lock().unwrap();
        let who = authenticate(&st, req)?;
        let repo = st
            .repos
            .get(id)
            .cloned()
            .ok_or_else(|| ApiError::new(404, "NOT_FOUND", "repository not found"))?;
        if !(is_admin(&who) || repo.owner_subject == who.subject || can_write_repo(&who, id)) {
            return Err(ApiError::new(403, "FORBIDDEN", "repository write denied"));
        }
        let branch = need_str(&body, "branch")?.to_string();
        let new_head = need_str(&body, "new_head")?.to_string();
        let key = ref_key(id, &branch);
        let policy = st.policies.get(&key).cloned();
        let current = {
            let store = self
                .store
                .lock()
                .map_err(|_| ApiError::new(500, "PERSIST_FAILED", "control db lock poisoned"))?;
            store
                .get_aggregate("branch", &key)
                .map_err(|e| {
                    ApiError::new(500, "PERSIST_FAILED", format!("read branch aggregate: {e}"))
                })?
                .and_then(|rec| json::parse(&rec.state_json).ok())
                .and_then(|v| v.get_str("head").map(|h| h.to_string()))
                .unwrap_or_else(|| st.refs.get(&key).cloned().unwrap_or_default())
        };
        let pre_op = body
            .get_str("operation_id")
            .or_else(|| req.headers.get("x-operation-id").map(|x| x.as_str()))
            .filter(|v| !v.is_empty())
            .map(str::to_string);
        if let Some(op_id) = &pre_op {
            let exists = self
                .store
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .operation_status(op_id)
                .map_err(|e| ApiError::new(500, "STORE_FAILED", e.to_string()))?
                .is_some();
            if exists {
                let req_hash = sha256_hex(format!("{id}:{}", body.dump()).as_bytes());
                let outcome = self
                    .store
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .begin_operation(op_id, &req_hash)
                    .map_err(|e| ApiError::new(500, "STORE_FAILED", e.to_string()))?;
                match outcome {
                    lo_state_store::BeginOutcome::Existing {
                        status,
                        result_json,
                    } => {
                        if status == "COMPLETED" {
                            let saved = result_json
                                .and_then(|raw| json::parse(&raw).ok())
                                .unwrap_or(Json::Null);
                            return Ok(HttpResponse::json(200, saved));
                        }
                        if status == "OUTCOME_UNKNOWN" && current == new_head {
                        } else {
                            return Err(ApiError::new(
                                409,
                                if status == "RUNNING" {
                                    "OPERATION_IN_PROGRESS"
                                } else {
                                    "OUTCOME_UNKNOWN"
                                },
                                format!("operation {op_id} is {status}"),
                            ));
                        }
                    }
                    lo_state_store::BeginOutcome::Conflict => {
                        return Err(ApiError::new(
                            409,
                            "IDEMPOTENCY_CONFLICT",
                            "operation_id was reused with a different request",
                        ));
                    }
                    lo_state_store::BeginOutcome::Started => {}
                }
            }
        }
        let expected_present = body.get("expected_head").is_some();
        if !expected_present {
            return Err(ApiError::new(
                428,
                "CAS_REQUIRED",
                "expected_head is required for CAS publish",
            ));
        }
        let expected = body.get_str("expected_head").unwrap_or("").to_string();
        if expected != current {
            return Err(ApiError::new(
                409,
                "CAS_CONFLICT",
                format!("expected head '{expected}' does not match current '{current}'"),
            ));
        }
        let mut policy_version = None;
        if let Some(p) = &policy {
            policy_version = Some(p.policy_version);
            if let Some(v) = body.get_i64("policy_version") {
                if v as u32 != p.policy_version {
                    return Err(ApiError::new(
                        409,
                        "STALE_POLICY",
                        "policy_version is stale",
                    ));
                }
            }
            if !p.allowed_scopes.is_empty()
                && !is_admin(&who)
                && !p.allowed_scopes.iter().any(|s| who.scopes.contains(s))
            {
                return Err(ApiError::new(
                    403,
                    "FORBIDDEN",
                    "actor scope not allowed by branch policy",
                ));
            }
            let ids = body
                .get("approval_ids")
                .map(|v| v.str_list())
                .unwrap_or_default();
            let mut valid_actors = Vec::new();
            for aid in &ids {
                let Some(a) = st.approvals.get(aid) else {
                    return Err(ApiError::new(
                        409,
                        "APPROVAL_INVALID",
                        format!("approval {aid} not found"),
                    ));
                };
                if a.repo_id != id || a.branch != branch || a.revision != new_head {
                    return Err(ApiError::new(
                        409,
                        "APPROVAL_INVALID",
                        format!("approval {aid} is not bound to this revision/ref"),
                    ));
                }
                if a.policy_version != p.policy_version {
                    return Err(ApiError::new(
                        409,
                        "APPROVAL_INVALID",
                        format!("approval {aid} bound to stale policy version"),
                    ));
                }
                if a.state != "ACTIVE" || a.expires_at <= now() {
                    return Err(ApiError::new(
                        409,
                        "APPROVAL_INVALID",
                        format!("approval {aid} is not active or expired"),
                    ));
                }
                let actor = st.identities.get(&a.actor).ok_or_else(|| {
                    ApiError::new(
                        409,
                        "APPROVAL_INVALID",
                        format!("approval {aid} actor missing"),
                    )
                })?;
                if actor.status != "ACTIVE" {
                    return Err(ApiError::new(
                        409,
                        "APPROVAL_INVALID",
                        format!("approval {aid} actor is not active"),
                    ));
                }
                if actor.kind == "device" {
                    let did = actor.subject.rsplit('#').next().unwrap_or("");
                    match st.devices.get(did) {
                        Some(d) if d.status == "ACTIVE" => {}
                        _ => {
                            return Err(ApiError::new(
                                409,
                                "APPROVAL_INVALID",
                                format!("approval {aid} device revoked"),
                            ))
                        }
                    }
                }
                if !valid_actors.contains(&a.actor) {
                    valid_actors.push(a.actor.clone());
                }
            }
            if valid_actors.len() < p.required_approvals as usize {
                return Err(ApiError::new(
                    403,
                    "APPROVAL_REQUIRED",
                    format!(
                        "requires {} distinct valid approvals, got {}",
                        p.required_approvals,
                        valid_actors.len()
                    ),
                ));
            }
        } else if body
            .get("approval_ids")
            .map(|v| !v.str_list().is_empty())
            .unwrap_or(false)
        {
            return Err(ApiError::new(
                409,
                "POLICY_REQUIRED",
                "approvals provided but no branch policy exists",
            ));
        }
        let explicit_op = body
            .get_str("operation_id")
            .or_else(|| req.headers.get("x-operation-id").map(|x| x.as_str()))
            .filter(|v| !v.is_empty())
            .map(str::to_string);
        if let Some(op_id) = &explicit_op {
            let req_hash = sha256_hex(format!("{id}:{}", body.dump()).as_bytes());
            let outcome = self
                .store
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .begin_operation(op_id, &req_hash)
                .map_err(|e| ApiError::new(500, "STORE_FAILED", e.to_string()))?;
            match outcome {
                lo_state_store::BeginOutcome::Existing {
                    status,
                    result_json,
                } => {
                    if status == "COMPLETED" {
                        let saved = result_json
                            .and_then(|raw| json::parse(&raw).ok())
                            .unwrap_or(Json::Null);
                        return Ok(HttpResponse::json(200, saved));
                    }
                    let aggregate_head = self
                        .store
                        .lock()
                        .map_err(|_| {
                            ApiError::new(500, "PERSIST_FAILED", "control db lock poisoned")
                        })?
                        .get_aggregate("branch", &key)
                        .map_err(|e| {
                            ApiError::new(
                                500,
                                "PERSIST_FAILED",
                                format!("read branch aggregate: {e}"),
                            )
                        })?
                        .and_then(|rec| json::parse(&rec.state_json).ok())
                        .and_then(|v| v.get_str("head").map(|h| h.to_string()));
                    let ref_head = st.refs.get(&key).cloned();
                    let observed_head = aggregate_head.or(ref_head);
                    if status == "OUTCOME_UNKNOWN"
                        && observed_head.as_deref() == Some(new_head.as_str())
                    {
                        // Reconcile-by-probe: the ref/aggregate already reflects the publish.
                    } else {
                        return Err(ApiError::new(
                            409,
                            if status == "RUNNING" {
                                "OPERATION_IN_PROGRESS"
                            } else {
                                "OUTCOME_UNKNOWN"
                            },
                            format!("operation {op_id} is {status}"),
                        ));
                    }
                }
                lo_state_store::BeginOutcome::Conflict => {
                    return Err(ApiError::new(
                        409,
                        "IDEMPOTENCY_CONFLICT",
                        "operation_id was reused with a different request",
                    ));
                }
                lo_state_store::BeginOutcome::Started => {}
            }
        }
        let trace = explicit_op.clone().unwrap_or_else(|| new_head.clone());
        self.append_audit(
            &mut st,
            &who.subject,
            &who.kind,
            "",
            "ref.publish",
            &format!("{id}/{branch}"),
            policy_version,
            "OK",
            &trace,
        )
        .map_err(|e| ApiError::new(503, "AUDIT_UNAVAILABLE", e))?;
        st.refs.insert(key.clone(), new_head.clone());
        self.sync_branch_aggregate(id, &branch, Some(&current), Some(&new_head))
            .map_err(|e| ApiError::new(500, "PERSIST_FAILED", e))?;
        self.add_event(
            &mut st,
            "ref.updated",
            &trace,
            Some(id),
            None,
            Json::obj(vec![
                ("repo_id", s(id)),
                ("branch", s(&branch)),
                ("old_head", s(&current)),
                ("new_head", s(&new_head)),
                (
                    "policy_version",
                    policy_version
                        .map(|v| Json::Num(v as i64))
                        .unwrap_or(Json::Null),
                ),
            ]),
        )
        .map_err(|e| ApiError::new(500, "PERSIST_FAILED", e))?;
        let result = Json::obj(vec![
            ("repo_id", s(id)),
            ("branch", s(&branch)),
            ("head", s(&new_head)),
            ("previous_head", s(&current)),
            (
                "policy_version",
                policy_version
                    .map(|v| Json::Num(v as i64))
                    .unwrap_or(Json::Null),
            ),
        ]);
        if let Some(op_id) = &explicit_op {
            self.store
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .complete_operation(op_id, &result.dump())
                .map_err(|e| ApiError::new(500, "STORE_FAILED", e.to_string()))?;
        }
        Ok(HttpResponse::json(200, result))
    }

    fn create_capability(&self, req: &HttpRequest, id: &str) -> ApiResult<HttpResponse> {
        let body = body_json(req)?;
        let mut st = self.state.lock().unwrap();
        let who = authenticate(&st, req)?;
        let repo = st
            .repos
            .get(id)
            .cloned()
            .ok_or_else(|| ApiError::new(404, "NOT_FOUND", "repository not found"))?;
        if !(is_admin(&who) || repo.owner_subject == who.subject || can_write_repo(&who, id)) {
            return Err(ApiError::new(403, "FORBIDDEN", "capability issue denied"));
        }
        let direction = optional_str(&body, "direction").unwrap_or_else(|| "upload".into());
        if !["upload", "download"].contains(&direction.as_str()) {
            return Err(ApiError::new(
                400,
                "VALIDATION",
                "direction must be upload or download",
            ));
        }
        let objects = body
            .get("objects")
            .map(|v| v.str_list())
            .unwrap_or_default();
        if objects.is_empty() {
            return Err(ApiError::new(
                400,
                "VALIDATION",
                "objects must not be empty",
            ));
        }
        let max_bytes = body.get_i64("max_bytes").unwrap_or(1024 * 1024);
        if max_bytes <= 0 || max_bytes > 1024 * 1024 * 1024 {
            return Err(ApiError::new(
                400,
                "VALIDATION",
                "max_bytes must be 1..=1GiB",
            ));
        }
        let ttl = body.get_i64("ttl_seconds").unwrap_or(60);
        if !(1..=3600).contains(&ttl) {
            return Err(ApiError::new(
                400,
                "VALIDATION",
                "ttl_seconds must be 1..=3600",
            ));
        }
        let operation_id = need_str(&body, "operation_id")?.to_string();
        let cap_id = st.id("cap");
        let token = new_token(&mut st, "cap");
        let cap = Capability {
            cap_id: cap_id.clone(),
            token_hash: sha256_hex(token.as_bytes()),
            subject: who.subject.clone(),
            repo_id: id.to_string(),
            direction,
            objects,
            max_bytes: max_bytes as u64,
            operation_id: operation_id.clone(),
            issued_at: now(),
            expires_at: now() + ttl,
        };
        self.append_audit(
            &mut st,
            &who.subject,
            &who.kind,
            "",
            "capability.issue",
            &cap_id,
            None,
            "OK",
            &operation_id,
        )
        .map_err(|e| ApiError::new(503, "AUDIT_UNAVAILABLE", e))?;
        st.cap_tokens
            .insert(sha256_hex(token.as_bytes()), cap_id.clone());
        st.capabilities.insert(cap_id.clone(), cap.clone());
        self.persist(&st)
            .map_err(|e| ApiError::new(500, "PERSIST_FAILED", e))?;
        let mut out = cap.to_json();
        if let Json::Obj(pairs) = &mut out {
            pairs.retain(|(k, _)| k != "token_hash");
            pairs.push(("capability_token".into(), Json::Str(token)));
        }
        Ok(HttpResponse::json(201, out))
    }

    fn load_aggregate_state(&self, kind: &str, id: &str) -> ApiResult<Option<(Json, u64)>> {
        let store = self
            .store
            .lock()
            .map_err(|_| ApiError::new(500, "PERSIST_FAILED", "control db lock poisoned"))?;
        let rec = store.get_aggregate(kind, id).map_err(store_api_error)?;
        match rec {
            None => Ok(None),
            Some(rec) => {
                let v = json::parse(&rec.state_json)
                    .map_err(|e| ApiError::new(500, "PERSIST_FAILED", e))?;
                Ok(Some((v, rec.version)))
            }
        }
    }

    fn save_aggregate_state(
        &self,
        kind: &str,
        id: &str,
        expected: u64,
        state: &Json,
    ) -> ApiResult<()> {
        let mut store = self
            .store
            .lock()
            .map_err(|_| ApiError::new(500, "PERSIST_FAILED", "control db lock poisoned"))?;
        store
            .save_aggregate(kind, id, expected, &state.dump())
            .map_err(store_api_error)?;
        Ok(())
    }

    fn repo_aggregate_json(repo: &Repo) -> Result<String, String> {
        let id = RepoId::parse(repo.repo_id.clone())
            .map_err(|e| format!("invalid repository id: {e}"))?;
        let dom = Repository::new(id, repo.name.clone())
            .map_err(|e| format!("invalid repository domain state: {e}"))?;
        Ok(Json::obj(vec![
            ("repo_id", Json::s(repo.repo_id.clone())),
            ("name", Json::s(dom.name.clone())),
            ("state", Json::s("ACTIVE")),
            ("generation", Json::Num(dom.generation as i64)),
            ("origin", Json::s("NATIVE")),
            ("org_id", Json::s(repo.org_id.clone())),
            ("owner_subject", Json::s(repo.owner_subject.clone())),
            ("created_at", Json::Num(repo.created_at)),
        ])
        .dump())
    }

    fn repo_from_aggregate_json(state_json: &str) -> Result<Repo, String> {
        let parsed =
            json::parse(state_json).map_err(|e| format!("parse repository aggregate: {e}"))?;
        let repo_id = parsed
            .get_str("repo_id")
            .ok_or("repository aggregate missing repo_id")?
            .to_string();
        let name = parsed
            .get_str("name")
            .ok_or("repository aggregate missing name")?
            .to_string();
        let org_id = parsed
            .get_str("org_id")
            .unwrap_or("org-default")
            .to_string();
        let owner_subject = parsed.get_str("owner_subject").unwrap_or("").to_string();
        let created_at = parsed.get_i64("created_at").unwrap_or(0);
        let id =
            RepoId::parse(repo_id.clone()).map_err(|e| format!("invalid repository id: {e}"))?;
        let _ = Repository::new(id, name.clone())
            .map_err(|e| format!("invalid repository domain state: {e}"))?;
        Ok(Repo {
            repo_id,
            name,
            org_id,
            owner_subject,
            created_at,
        })
    }

    fn load_conflict_session(&self, id: &str) -> ApiResult<(ConflictResolutionSession, u64)> {
        let (v, rev) = self
            .load_aggregate_state("conflict_session", id)?
            .ok_or_else(|| ApiError::new(404, "NOT_FOUND", "conflict session not found"))?;
        let session =
            conflict_session_from_json(&v).map_err(|e| ApiError::new(500, "PERSIST_FAILED", e))?;
        Ok((session, rev))
    }

    fn save_conflict_session(
        &self,
        session: &ConflictResolutionSession,
        expected: u64,
    ) -> ApiResult<()> {
        self.save_aggregate_state(
            "conflict_session",
            session.id.as_str(),
            expected,
            &conflict_session_json(session),
        )
    }

    fn load_sync_session(&self, id: &str) -> ApiResult<(SyncSession, u64)> {
        let (v, rev) = self
            .load_aggregate_state("sync_session", id)?
            .ok_or_else(|| ApiError::new(404, "NOT_FOUND", "sync session not found"))?;
        let session =
            sync_session_from_json(&v).map_err(|e| ApiError::new(500, "PERSIST_FAILED", e))?;
        Ok((session, rev))
    }

    fn save_sync_session(&self, session: &SyncSession, expected: u64) -> ApiResult<()> {
        self.save_aggregate_state(
            "sync_session",
            session.plan.id.as_str(),
            expected,
            &sync_session_json(session),
        )
    }

    fn create_conflict_session(&self, req: &HttpRequest) -> ApiResult<HttpResponse> {
        let body = body_json(req)?;
        let mut st = self.state.lock().unwrap();
        let who = authenticate(&st, req)?;
        let repo_id = need_str(&body, "repository_id")?.to_string();
        self.repo_access(&st, &who, &repo_id, true)?;
        let branch_id = BranchId::parse(need_str(&body, "branch_id")?)
            .map_err(|e| ApiError::new(400, "VALIDATION", e.to_string()))?;
        let local = RevisionId::parse(need_str(&body, "local")?)
            .map_err(|e| ApiError::new(400, "VALIDATION", e.to_string()))?;
        let remote = RevisionId::parse(need_str(&body, "remote")?)
            .map_err(|e| ApiError::new(400, "VALIDATION", e.to_string()))?;
        let base = optional_revision(&body, "base")?;
        let session_id = st.id("cfs");
        let session = ConflictResolutionSession::new(
            SessionId::parse(&session_id)
                .map_err(|e| ApiError::new(400, "VALIDATION", e.to_string()))?,
            RepoId::parse(repo_id).map_err(|e| ApiError::new(400, "VALIDATION", e.to_string()))?,
            branch_id,
            base,
            local,
            remote,
        )
        .map_err(domain_api_error)?;
        self.save_conflict_session(&session, 0)?;
        self.append_audit(
            &mut st,
            &who.subject,
            &who.kind,
            "",
            "conflict.create",
            &session_id,
            None,
            "OK",
            &session_id,
        )
        .map_err(|e| ApiError::new(503, "AUDIT_UNAVAILABLE", e))?;
        self.persist(&st)
            .map_err(|e| ApiError::new(500, "PERSIST_FAILED", e))?;
        Ok(HttpResponse::json(201, conflict_session_json(&session)))
    }

    fn get_conflict_session(&self, req: &HttpRequest, id: &str) -> ApiResult<HttpResponse> {
        let st = self.state.lock().unwrap();
        let who = authenticate(&st, req)?;
        let (session, _) = self.load_conflict_session(id)?;
        self.repo_access(&st, &who, session.repository_id.as_str(), false)?;
        Ok(HttpResponse::json(200, conflict_session_json(&session)))
    }

    fn resolve_conflict_session(&self, req: &HttpRequest, id: &str) -> ApiResult<HttpResponse> {
        let body = body_json(req)?;
        let mut st = self.state.lock().unwrap();
        let who = authenticate(&st, req)?;
        let (mut session, agg_version) = self.load_conflict_session(id)?;
        self.repo_access(&st, &who, session.repository_id.as_str(), true)?;
        let expected = need_version(&body)?;
        let decision_v = body
            .get("decision")
            .ok_or_else(|| ApiError::new(400, "VALIDATION", "field 'decision' is required"))?;
        let decision =
            parse_conflict_decision(decision_v).map_err(|e| ApiError::new(400, "VALIDATION", e))?;
        let rule_hash = need_str(&body, "rule_hash")?.to_string();
        let validator_v = body
            .get("validator")
            .ok_or_else(|| ApiError::new(400, "VALIDATION", "field 'validator' is required"))?;
        let validator =
            parse_validator(validator_v).map_err(|e| ApiError::new(400, "VALIDATION", e))?;
        session
            .resolve(expected, decision, rule_hash, validator)
            .map_err(domain_api_error)?;
        self.save_conflict_session(&session, agg_version)?;
        self.append_audit(
            &mut st,
            &who.subject,
            &who.kind,
            "",
            "conflict.resolve",
            id,
            None,
            "OK",
            id,
        )
        .map_err(|e| ApiError::new(503, "AUDIT_UNAVAILABLE", e))?;
        self.persist(&st)
            .map_err(|e| ApiError::new(500, "PERSIST_FAILED", e))?;
        Ok(HttpResponse::json(200, conflict_session_json(&session)))
    }

    fn approve_conflict_session(&self, req: &HttpRequest, id: &str) -> ApiResult<HttpResponse> {
        let body = body_json(req)?;
        let mut st = self.state.lock().unwrap();
        let who = authenticate(&st, req)?;
        let (mut session, agg_version) = self.load_conflict_session(id)?;
        self.repo_access(&st, &who, session.repository_id.as_str(), true)?;
        let expected = need_version(&body)?;
        let approval = ApprovalId::parse(need_str(&body, "approval")?)
            .map_err(|e| ApiError::new(400, "VALIDATION", e.to_string()))?;
        session
            .approve(expected, approval)
            .map_err(domain_api_error)?;
        self.save_conflict_session(&session, agg_version)?;
        self.append_audit(
            &mut st,
            &who.subject,
            &who.kind,
            "",
            "conflict.approve",
            id,
            None,
            "OK",
            id,
        )
        .map_err(|e| ApiError::new(503, "AUDIT_UNAVAILABLE", e))?;
        self.persist(&st)
            .map_err(|e| ApiError::new(500, "PERSIST_FAILED", e))?;
        Ok(HttpResponse::json(200, conflict_session_json(&session)))
    }

    fn publish_conflict_session(&self, req: &HttpRequest, id: &str) -> ApiResult<HttpResponse> {
        let body = body_json(req)?;
        let mut st = self.state.lock().unwrap();
        let who = authenticate(&st, req)?;
        let (mut session, agg_version) = self.load_conflict_session(id)?;
        self.repo_access(&st, &who, session.repository_id.as_str(), true)?;
        let expected = need_version(&body)?;
        session.publish(expected).map_err(domain_api_error)?;
        self.save_conflict_session(&session, agg_version)?;
        self.append_audit(
            &mut st,
            &who.subject,
            &who.kind,
            "",
            "conflict.publish",
            id,
            None,
            "OK",
            id,
        )
        .map_err(|e| ApiError::new(503, "AUDIT_UNAVAILABLE", e))?;
        self.persist(&st)
            .map_err(|e| ApiError::new(500, "PERSIST_FAILED", e))?;
        Ok(HttpResponse::json(200, conflict_session_json(&session)))
    }

    fn cancel_conflict_session(&self, req: &HttpRequest, id: &str) -> ApiResult<HttpResponse> {
        let body = body_json(req)?;
        let mut st = self.state.lock().unwrap();
        let who = authenticate(&st, req)?;
        let (mut session, agg_version) = self.load_conflict_session(id)?;
        self.repo_access(&st, &who, session.repository_id.as_str(), true)?;
        let expected = need_version(&body)?;
        session.cancel(expected).map_err(domain_api_error)?;
        self.save_conflict_session(&session, agg_version)?;
        self.append_audit(
            &mut st,
            &who.subject,
            &who.kind,
            "",
            "conflict.cancel",
            id,
            None,
            "OK",
            id,
        )
        .map_err(|e| ApiError::new(503, "AUDIT_UNAVAILABLE", e))?;
        self.persist(&st)
            .map_err(|e| ApiError::new(500, "PERSIST_FAILED", e))?;
        Ok(HttpResponse::json(200, conflict_session_json(&session)))
    }

    fn create_sync_session(&self, req: &HttpRequest) -> ApiResult<HttpResponse> {
        let body = body_json(req)?;
        let mut st = self.state.lock().unwrap();
        let who = authenticate(&st, req)?;
        let repo_id = need_str(&body, "repository_id")?.to_string();
        self.repo_access(&st, &who, &repo_id, true)?;
        let branch_id = BranchId::parse(need_str(&body, "branch_id")?)
            .map_err(|e| ApiError::new(400, "VALIDATION", e.to_string()))?;
        let remote_id = RemoteId::parse(need_str(&body, "remote_id")?)
            .map_err(|e| ApiError::new(400, "VALIDATION", e.to_string()))?;
        let replica_id = ReplicaId::parse(need_str(&body, "replica_id")?)
            .map_err(|e| ApiError::new(400, "VALIDATION", e.to_string()))?;
        let local_head = optional_revision(&body, "local_head")?;
        let remote_head = optional_revision(&body, "remote_head")?;
        let caps = need_str(&body, "capabilities_hash")?;
        let policy = need_str(&body, "policy_hash")?;
        let deps = need_str(&body, "dependency_snapshot")?;
        let session_id = st.id("sync");
        let plan = SyncPlan::new(
            SessionId::parse(&session_id)
                .map_err(|e| ApiError::new(400, "VALIDATION", e.to_string()))?,
            RepoId::parse(repo_id).map_err(|e| ApiError::new(400, "VALIDATION", e.to_string()))?,
            branch_id,
            remote_id,
            replica_id,
            local_head,
            remote_head,
            caps,
            policy,
            deps,
        )
        .map_err(domain_api_error)?;
        let session = SyncSession::new(plan);
        self.save_sync_session(&session, 0)?;
        self.append_audit(
            &mut st,
            &who.subject,
            &who.kind,
            "",
            "sync.create",
            &session_id,
            None,
            "OK",
            &session_id,
        )
        .map_err(|e| ApiError::new(503, "AUDIT_UNAVAILABLE", e))?;
        self.persist(&st)
            .map_err(|e| ApiError::new(500, "PERSIST_FAILED", e))?;
        Ok(HttpResponse::json(201, sync_session_json(&session)))
    }

    fn get_sync_session(&self, req: &HttpRequest, id: &str) -> ApiResult<HttpResponse> {
        let st = self.state.lock().unwrap();
        let who = authenticate(&st, req)?;
        let (session, _) = self.load_sync_session(id)?;
        self.repo_access(&st, &who, session.plan.repository_id.as_str(), false)?;
        Ok(HttpResponse::json(200, sync_session_json(&session)))
    }

    fn start_sync_session(&self, req: &HttpRequest, id: &str) -> ApiResult<HttpResponse> {
        let body = body_json(req)?;
        let mut st = self.state.lock().unwrap();
        let who = authenticate(&st, req)?;
        let (mut session, agg_version) = self.load_sync_session(id)?;
        self.repo_access(&st, &who, session.plan.repository_id.as_str(), true)?;
        let expected = need_version(&body)?;
        let local_head = optional_revision(&body, "local_head")?;
        let remote_head = optional_revision(&body, "remote_head")?;
        let caps = need_str(&body, "capabilities_hash")?;
        let policy = need_str(&body, "policy_hash")?;
        let deps = need_str(&body, "dependency_snapshot")?;
        session
            .start(
                expected,
                local_head.as_ref(),
                remote_head.as_ref(),
                caps,
                policy,
                deps,
            )
            .map_err(domain_api_error)?;
        self.save_sync_session(&session, agg_version)?;
        self.append_audit(
            &mut st,
            &who.subject,
            &who.kind,
            "",
            "sync.start",
            id,
            None,
            "OK",
            id,
        )
        .map_err(|e| ApiError::new(503, "AUDIT_UNAVAILABLE", e))?;
        self.persist(&st)
            .map_err(|e| ApiError::new(500, "PERSIST_FAILED", e))?;
        Ok(HttpResponse::json(200, sync_session_json(&session)))
    }

    fn transition_sync_session(&self, req: &HttpRequest, id: &str) -> ApiResult<HttpResponse> {
        let body = body_json(req)?;
        let mut st = self.state.lock().unwrap();
        let who = authenticate(&st, req)?;
        let (mut session, agg_version) = self.load_sync_session(id)?;
        self.repo_access(&st, &who, session.plan.repository_id.as_str(), true)?;
        let expected = need_version(&body)?;
        let to = parse_sync_state(need_str(&body, "state")?)
            .map_err(|e| ApiError::new(400, "VALIDATION", e))?;
        session.transition(expected, to).map_err(domain_api_error)?;
        self.save_sync_session(&session, agg_version)?;
        self.append_audit(
            &mut st,
            &who.subject,
            &who.kind,
            "",
            "sync.transition",
            id,
            None,
            "OK",
            id,
        )
        .map_err(|e| ApiError::new(503, "AUDIT_UNAVAILABLE", e))?;
        self.persist(&st)
            .map_err(|e| ApiError::new(500, "PERSIST_FAILED", e))?;
        Ok(HttpResponse::json(200, sync_session_json(&session)))
    }

    fn create_transfer_session(&self, req: &HttpRequest) -> ApiResult<HttpResponse> {
        let body = body_json(req)?;
        let mut st = self.state.lock().unwrap();
        let who = authenticate(&st, req)?;
        let token = need_str(&body, "capability_token")?;
        let cap_id = st
            .cap_tokens
            .get(&sha256_hex(token.as_bytes()))
            .cloned()
            .ok_or_else(|| ApiError::new(403, "CAPABILITY_DENIED", "invalid capability token"))?;
        let cap = st
            .capabilities
            .get(&cap_id)
            .cloned()
            .ok_or_else(|| ApiError::new(403, "CAPABILITY_DENIED", "capability not found"))?;
        if cap.subject != who.subject {
            return Err(ApiError::new(
                403,
                "CAPABILITY_DENIED",
                "capability is bound to another subject",
            ));
        }
        if cap.expires_at <= now() {
            return Err(ApiError::new(
                403,
                "CAPABILITY_EXPIRED",
                "capability expired",
            ));
        }
        if let Some(x) = body.get_str("repo_id") {
            if x != cap.repo_id {
                return Err(ApiError::new(
                    403,
                    "CAPABILITY_DENIED",
                    "capability is bound to another repository",
                ));
            }
        }
        if let Some(d) = body.get_str("direction") {
            if d != cap.direction {
                return Err(ApiError::new(
                    403,
                    "CAPABILITY_DENIED",
                    "capability is bound to another direction",
                ));
            }
        }
        let sid = st.id("ts");
        let session = TransferSession {
            session_id: sid.clone(),
            cap_id: cap.cap_id.clone(),
            subject: cap.subject.clone(),
            repo_id: cap.repo_id.clone(),
            state: "QUEUED".into(),
            window: 8,
            total_bytes: cap.max_bytes,
            received_bytes: 0,
            frame_ids: BTreeMap::new(),
            frames: BTreeMap::new(),
            objects_verified: BTreeMap::new(),
        };
        self.append_audit(
            &mut st,
            &who.subject,
            &who.kind,
            "",
            "transfer.session.create",
            &sid,
            None,
            "OK",
            &cap.operation_id,
        )
        .map_err(|e| ApiError::new(503, "AUDIT_UNAVAILABLE", e))?;
        st.sessions.insert(sid.clone(), session.clone());
        if let Ok(mut d) = self.dirty_sessions.lock() {
            d.insert(sid.clone());
        }
        self.add_event(
            &mut st,
            "transfer.session.created",
            &cap.operation_id,
            Some(&cap.repo_id),
            Some(&sid),
            session.to_json(),
        )
        .map_err(|e| ApiError::new(500, "PERSIST_FAILED", e))?;
        Ok(HttpResponse::json(201, session.to_json()))
    }

    pub(crate) fn get_transfer_session(
        &self,
        req: &HttpRequest,
        id: &str,
    ) -> ApiResult<HttpResponse> {
        let st = self.state.lock().unwrap();
        let who = authenticate(&st, req)?;
        let s = st
            .sessions
            .get(id)
            .ok_or_else(|| ApiError::new(404, "NOT_FOUND", "session not found"))?;
        if !is_admin(&who) && who.subject != s.subject {
            return Err(ApiError::new(
                403,
                "FORBIDDEN",
                "session belongs to another subject",
            ));
        }
        Ok(HttpResponse::json(200, s.to_json()))
    }

    pub(crate) fn post_frame(&self, req: &HttpRequest, id: &str) -> ApiResult<HttpResponse> {
        let mut st = self.state.lock().unwrap();
        let who = authenticate(&st, req)?;
        let session = st
            .sessions
            .get(id)
            .cloned()
            .ok_or_else(|| ApiError::new(404, "NOT_FOUND", "session not found"))?;
        if session.subject != who.subject {
            return Err(ApiError::new(
                403,
                "CAPABILITY_DENIED",
                "session belongs to another subject",
            ));
        }
        let cap = st
            .capabilities
            .get(&session.cap_id)
            .cloned()
            .ok_or_else(|| ApiError::new(403, "CAPABILITY_DENIED", "capability missing"))?;
        if cap.direction != "upload" {
            return Err(ApiError::new(
                403,
                "CAPABILITY_DENIED",
                "capability is not upload",
            ));
        }
        if cap.expires_at <= now() {
            return Err(ApiError::new(
                403,
                "CAPABILITY_EXPIRED",
                "capability expired",
            ));
        }
        if session.state == "REGISTERED" || session.state == "REMOTE_CONFIRMED" {
            return Err(ApiError::new(
                409,
                "SESSION_COMPLETE",
                "session already complete",
            ));
        }
        if req.body.len() > MAX_FRAME_PAYLOAD {
            return Err(ApiError::new(
                413,
                "PAYLOAD_TOO_LARGE",
                "frame payload exceeds maximum",
            ));
        }
        let object_id = req
            .headers
            .get("x-object-id")
            .cloned()
            .ok_or_else(|| ApiError::new(400, "VALIDATION", "x-object-id header required"))?;
        if !cap.objects.iter().any(|o| o == &object_id) {
            return Err(ApiError::new(
                403,
                "CAPABILITY_DENIED",
                "object outside capability scope",
            ));
        }
        let expected_hash = req
            .headers
            .get("x-sha256")
            .cloned()
            .ok_or_else(|| ApiError::new(400, "VALIDATION", "x-sha256 header required"))?;
        let frame_id = req
            .headers
            .get("x-frame-id")
            .cloned()
            .ok_or_else(|| ApiError::new(400, "VALIDATION", "x-frame-id header required"))?;
        let seq: u64 = req
            .headers
            .get("x-sequence-no")
            .and_then(|v| v.parse().ok())
            .ok_or_else(|| ApiError::new(400, "VALIDATION", "x-sequence-no header required"))?;
        if seq == 0 {
            return Err(ApiError::new(
                400,
                "VALIDATION",
                "x-sequence-no must be >= 1",
            ));
        }
        let actual_hash = sha256_hex(&req.body);
        if actual_hash != expected_hash {
            return Err(ApiError::new(
                400,
                "HASH_MISMATCH",
                "frame content hash does not match",
            ));
        }
        if let Some(existing) = session.frames.get(&frame_id) {
            let same = existing.sequence_no == seq
                && existing.object_id == object_id
                && existing.expected_hash == expected_hash
                && existing.content_hash == actual_hash
                && existing.length == req.body.len() as u64;
            if !same {
                return Err(ApiError::new(
                    409,
                    "IDEMPOTENCY_CONFLICT",
                    "frame id was already committed with different content or metadata",
                ));
            }
            return Ok(HttpResponse::json(
                200,
                Json::obj(vec![
                    ("accepted", Json::Bool(true)),
                    ("duplicate", Json::Bool(true)),
                    ("sequence_no", Json::Num(existing.sequence_no as i64)),
                    ("frame_id", s(&frame_id)),
                    ("object_id", s(&existing.object_id)),
                    ("hash", s(&existing.content_hash)),
                    (
                        "received_bytes",
                        Json::Num(existing.ack_received_bytes as i64),
                    ),
                    ("state", s(&existing.ack_state)),
                ]),
            ));
        }
        if let Some(existing_seq) = session.frame_ids.get(&frame_id) {
            // Legacy persisted session without frame metadata: reject conflicting
            // metadata rather than silently accepting a replay.
            if *existing_seq != seq {
                return Err(ApiError::new(
                    409,
                    "IDEMPOTENCY_CONFLICT",
                    "frame id already committed with a different sequence",
                ));
            }
            return Err(ApiError::new(
                409,
                "IDEMPOTENCY_CONFLICT",
                "legacy frame record lacks metadata; cannot verify idempotent replay",
            ));
        }
        let highest = session.frame_ids.values().copied().max().unwrap_or(0);
        if seq > highest + session.window {
            return Err(ApiError::new(
                429,
                "BACKPRESSURE",
                format!(
                    "sequence {seq} exceeds credit window (highest {highest}, window {})",
                    session.window
                ),
            )
            .retryable());
        }
        if session.received_bytes + req.body.len() as u64 > session.total_bytes {
            return Err(ApiError::new(
                413,
                "BYTE_LIMIT",
                "transfer exceeds capability max_bytes",
            ));
        }
        let before = st.sessions.get(id).unwrap().clone();
        let sess = st.sessions.get_mut(id).unwrap();
        sess.received_bytes += req.body.len() as u64;
        let ack_bytes = sess.received_bytes;
        sess.frame_ids.insert(frame_id.clone(), seq);
        sess.frames.insert(
            frame_id.clone(),
            FrameRecord {
                frame_id: frame_id.clone(),
                sequence_no: seq,
                object_id: object_id.clone(),
                expected_hash: expected_hash.clone(),
                content_hash: actual_hash.clone(),
                length: req.body.len() as u64,
                ack_received_bytes: ack_bytes,
                ack_state: "HASH_VERIFIED".into(),
            },
        );
        sess.objects_verified
            .insert(object_id.clone(), actual_hash.clone());
        sess.state = "HASH_VERIFIED".into();
        if let Ok(mut d) = self.dirty_sessions.lock() {
            d.insert(id.to_string());
        }
        let out = Json::obj(vec![
            ("accepted", Json::Bool(true)),
            ("duplicate", Json::Bool(false)),
            ("sequence_no", Json::Num(seq as i64)),
            ("frame_id", s(&frame_id)),
            ("object_id", s(&object_id)),
            ("hash", s(&actual_hash)),
            ("received_bytes", Json::Num(ack_bytes as i64)),
            ("state", s("HASH_VERIFIED")),
        ]);
        if let Err(e) = self.persist(&st) {
            st.sessions.insert(id.to_string(), before);
            return Err(ApiError::new(500, "PERSIST_FAILED", e));
        }
        Ok(HttpResponse::json(200, out))
    }

    pub(crate) fn grpc_check_operation(
        &self,
        token: &str,
        session_id: &str,
        operation_id: &str,
    ) -> ApiResult<()> {
        let st = self.state.lock().unwrap();
        let auth = format!("Bearer {token}");
        let req = HttpRequest::new("GET", "/").with_header("authorization", &auth);
        let who = authenticate(&st, &req)?;
        let session = st
            .sessions
            .get(session_id)
            .ok_or_else(|| ApiError::new(404, "NOT_FOUND", "session not found"))?;
        if session.subject != who.subject && !is_admin(&who) {
            return Err(ApiError::new(
                403,
                "CAPABILITY_DENIED",
                "session belongs to another subject",
            ));
        }
        let cap = st
            .capabilities
            .get(&session.cap_id)
            .ok_or_else(|| ApiError::new(403, "CAPABILITY_DENIED", "capability missing"))?;
        if cap.operation_id != operation_id {
            return Err(ApiError::new(
                409,
                "OPERATION_MISMATCH",
                "frame operation_id does not match capability operation",
            ));
        }
        Ok(())
    }

    pub(crate) fn complete_transfer(&self, req: &HttpRequest, id: &str) -> ApiResult<HttpResponse> {
        let mut st = self.state.lock().unwrap();
        let who = authenticate(&st, req)?;
        let session = st
            .sessions
            .get(id)
            .cloned()
            .ok_or_else(|| ApiError::new(404, "NOT_FOUND", "session not found"))?;
        if session.subject != who.subject {
            return Err(ApiError::new(
                403,
                "CAPABILITY_DENIED",
                "session belongs to another subject",
            ));
        }
        let cap = st
            .capabilities
            .get(&session.cap_id)
            .cloned()
            .ok_or_else(|| ApiError::new(403, "CAPABILITY_DENIED", "capability missing"))?;
        let missing: Vec<&String> = cap
            .objects
            .iter()
            .filter(|o| !session.objects_verified.contains_key(*o))
            .collect();
        if !missing.is_empty() {
            return Err(ApiError::new(
                409,
                "TRANSFER_INCOMPLETE",
                format!("objects not verified: {missing:?}"),
            ));
        }
        self.append_audit(
            &mut st,
            &who.subject,
            &who.kind,
            "",
            "transfer.session.complete",
            id,
            None,
            "OK",
            &cap.operation_id,
        )
        .map_err(|e| ApiError::new(503, "AUDIT_UNAVAILABLE", e))?;
        if let Some(s) = st.sessions.get_mut(id) {
            s.state = "REGISTERED".into();
        }
        if let Ok(mut d) = self.dirty_sessions.lock() {
            d.insert(id.to_string());
        }
        let updated = st.sessions.get(id).unwrap().clone();
        self.add_event(
            &mut st,
            "transfer.session.completed",
            &cap.operation_id,
            Some(&cap.repo_id),
            Some(id),
            updated.to_json(),
        )
        .map_err(|e| ApiError::new(500, "PERSIST_FAILED", e))?;
        Ok(HttpResponse::json(200, updated.to_json()))
    }

    fn list_events(&self, req: &HttpRequest) -> ApiResult<HttpResponse> {
        let st = self.state.lock().unwrap();
        let who = authenticate(&st, req)?;
        if !has_scope(&who, "events:read") {
            return Err(ApiError::new(
                403,
                "FORBIDDEN",
                "events:read scope required",
            ));
        }
        let since: u64 = req
            .query
            .get("since")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        let cursor: u64 = req
            .query
            .get("cursor")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        let start = since.max(cursor);
        let limit: usize = req
            .query
            .get("limit")
            .and_then(|v| v.parse().ok())
            .unwrap_or(100)
            .clamp(1, 1000);
        let mut matching: Vec<EventRec> = Vec::new();
        let first_retained = st.events.first().map(|e| e.seq).unwrap_or(u64::MAX);
        let archive_path = self.config.state_dir.join("events-archive.jsonl");
        if start + 1 < first_retained && archive_path.exists() {
            let raw = fs::read_to_string(&archive_path)
                .map_err(|e| ApiError::new(500, "ARCHIVE_UNAVAILABLE", e.to_string()))?;
            for line in raw.lines() {
                if line.trim().is_empty() {
                    continue;
                }
                let v = json::parse(line)
                    .map_err(|e| ApiError::new(500, "ARCHIVE_UNAVAILABLE", e.to_string()))?;
                let ev = EventRec::from_json(&v);
                if ev.seq > start && ev.seq < first_retained {
                    matching.push(ev);
                }
            }
        }
        matching.extend(st.events.iter().filter(|e| e.seq > start).cloned());
        matching.sort_by_key(|e| e.seq);
        let has_more = matching.len() > limit;
        let items: Vec<Json> = matching.iter().take(limit).map(|e| e.to_json()).collect();
        let next_cursor = if has_more {
            let last_seq = matching.get(limit - 1).map(|e| e.seq).unwrap_or(start);
            Json::s(&last_seq.to_string())
        } else {
            Json::Null
        };
        Ok(HttpResponse::json(
            200,
            Json::obj(vec![
                ("items", Json::Arr(items)),
                ("has_more", Json::Bool(has_more)),
                ("next_cursor", next_cursor),
            ]),
        ))
    }

    fn sse_ticket(&self, req: &HttpRequest) -> ApiResult<HttpResponse> {
        let st = self.state.lock().unwrap();
        let who = authenticate(&st, req)?;
        if !has_scope(&who, "events:read") {
            return Err(ApiError::new(
                403,
                "FORBIDDEN",
                "events:read scope required",
            ));
        }
        let header_since = req
            .headers
            .get("last-event-id")
            .and_then(|value| {
                let value = value.trim();
                value.parse::<u64>().ok().or_else(|| {
                    st.events
                        .iter()
                        .find(|event| event.event_id == value)
                        .map(|event| event.seq)
                        .or_else(|| {
                            value
                                .strip_prefix("evt-")
                                .and_then(|seq| seq.parse::<u64>().ok())
                        })
                })
            });
        let query_since = req.query.get("since").and_then(|v| v.parse::<u64>().ok());
        let since = header_since.or(query_since).unwrap_or(0);
        Ok(HttpResponse {
            status: 200,
            headers: vec![
                ("content-type".into(), "text/event-stream".into()),
                ("cache-control".into(), "no-cache".into()),
                ("x-accel-buffering".into(), "no".into()),
            ],
            body: vec![],
            sse_since: Some(since),
        })
    }

    fn list_audit(&self, req: &HttpRequest) -> ApiResult<HttpResponse> {
        let st = self.state.lock().unwrap();
        let who = authenticate(&st, req)?;
        if !has_scope(&who, "audit:read") {
            return Err(ApiError::new(403, "FORBIDDEN", "audit:read scope required"));
        }
        let since_seq: u64 = req
            .query
            .get("since_seq")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        let cursor: u64 = req
            .query
            .get("cursor")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        let start = since_seq.max(cursor);
        let limit: usize = req
            .query
            .get("limit")
            .and_then(|v| v.parse().ok())
            .unwrap_or(100)
            .clamp(1, 1000);
        let mut all = load_audit_archive(&self.config.state_dir).unwrap_or_default();
        for a in st.audit.iter() {
            if all.last().map(|x| a.seq > x.seq).unwrap_or(true) {
                all.push(a.clone());
            }
        }
        let matching: Vec<_> = all.iter().filter(|a| a.seq > start).collect();
        let has_more = matching.len() > limit;
        let next_cursor = if has_more {
            Json::s(&matching[limit - 1].seq.to_string())
        } else {
            Json::Null
        };
        let items: Vec<Json> = matching
            .into_iter()
            .take(limit)
            .map(|a| a.to_json())
            .collect();
        Ok(HttpResponse::json(
            200,
            Json::obj(vec![
                ("items", Json::Arr(items)),
                ("has_more", Json::Bool(has_more)),
                ("next_cursor", next_cursor),
            ]),
        ))
    }

    fn verify_audit(&self, req: &HttpRequest) -> ApiResult<HttpResponse> {
        let st = self.state.lock().unwrap();
        let who = authenticate(&st, req)?;
        if !has_scope(&who, "audit:read") {
            return Err(ApiError::new(403, "FORBIDDEN", "audit:read scope required"));
        }
        let full_audit = match load_full_audit(&self.config.state_dir) {
            Ok(v) => v,
            Err(_) => Vec::new(),
        };
        let mut valid =
            !full_audit.is_empty() || !self.config.state_dir.join("audit.jsonl").exists();
        let mut prev = String::new();
        for (i, rec) in full_audit.iter().enumerate() {
            if rec.seq != (i as u64 + 1) || rec.prev_hash != prev || rec.hash != hash_audit(rec) {
                valid = false;
                break;
            }
            prev = rec.hash.clone();
        }
        let verifying_key = self.audit_key.lock().unwrap().verifying_key();
        let audit_keys = load_audit_keyring(&self.config.state_dir, &verifying_key)
            .unwrap_or_else(|_| vec![verifying_key]);
        let checkpoint_valid =
            match verify_checkpoint_file(&self.config.state_dir, &audit_keys, &full_audit) {
                Ok(Some(_)) => true,
                Ok(None) => false,
                Err(_) => false,
            };
        let mut anchor_valid = true;
        if let Some(anchor) = &self.config.audit_anchor {
            anchor_valid = matches!(
                verify_audit_anchor(anchor, &audit_keys, &full_audit),
                Ok(Some(_))
            );
        }
        valid = valid && checkpoint_valid && anchor_valid;
        Ok(HttpResponse::json(
            200,
            Json::obj(vec![
                ("valid", Json::Bool(valid)),
                ("count", Json::Num(full_audit.len() as i64)),
                ("head", s(prev)),
                ("checkpoint_valid", Json::Bool(checkpoint_valid)),
                (
                    "anchor_configured",
                    Json::Bool(self.config.audit_anchor.is_some()),
                ),
                ("anchor_valid", Json::Bool(anchor_valid)),
            ]),
        ))
    }

    fn rotate_audit_key_endpoint(&self, req: &HttpRequest) -> ApiResult<HttpResponse> {
        let mut st = self.state.lock().unwrap();
        let who = authenticate(&st, req)?;
        Self::require_admin(&who)?;
        let new_key = {
            let old = self.audit_key.lock().unwrap();
            rotate_audit_key(&self.config.state_dir, &old)
                .map_err(|e| ApiError::new(500, "AUDIT_ROTATION_FAILED", e))?
        };
        let public_key = hex(new_key.verifying_key().as_bytes());
        *self.audit_key.lock().unwrap() = new_key;
        // Sign the current head with the new key immediately so a restart
        // verifies through the keyring instead of waiting for the next event.
        let full_audit = load_full_audit(&self.config.state_dir)
            .map_err(|e| ApiError::new(500, "AUDIT_ROTATION_FAILED", e))?;
        let head_seq = full_audit.len() as u64;
        let head_hash = full_audit
            .last()
            .map(|r| r.hash.clone())
            .unwrap_or_default();
        let cp = {
            let key = self.audit_key.lock().unwrap();
            make_audit_checkpoint(&key, head_seq, &head_hash)
        };
        write_checkpoint_file(&self.config.state_dir, &cp)
            .map_err(|e| ApiError::new(500, "AUDIT_ROTATION_FAILED", e))?;
        if let Some(anchor) = &self.config.audit_anchor {
            let new_vk = self.audit_key.lock().unwrap().verifying_key();
            let keys = load_audit_keyring(&self.config.state_dir, &new_vk)
                .map_err(|e| ApiError::new(500, "AUDIT_ROTATION_FAILED", e))?;
            let anchor_last = verify_audit_anchor(anchor, &keys, &full_audit)
                .map_err(|e| ApiError::new(503, "AUDIT_ANCHOR_UNAVAILABLE", e))?;
            if anchor_last.as_ref().map(|(s, h)| (*s, h.as_str()))
                != Some((head_seq, head_hash.as_str()))
                || self.config.audit_worm_url.is_some()
            {
                append_anchor_for_config(&self.config, &cp)
                    .map_err(|e| ApiError::new(503, "AUDIT_ANCHOR_UNAVAILABLE", e))?;
            }
        } else if self.config.audit_worm_url.is_some() {
            append_anchor_for_config(&self.config, &cp)
                .map_err(|e| ApiError::new(503, "AUDIT_ANCHOR_UNAVAILABLE", e))?;
        }
        self.append_audit(
            &mut st,
            &who.subject,
            &who.kind,
            "",
            "audit.key.rotate",
            "audit",
            None,
            "OK",
            &public_key,
        )
        .map_err(|e| ApiError::new(503, "AUDIT_UNAVAILABLE", e))?;
        self.persist(&st)
            .map_err(|e| ApiError::new(500, "PERSIST_FAILED", e))?;
        Ok(HttpResponse::json(
            200,
            Json::obj(vec![
                ("public_key", s(public_key)),
                ("seq", Json::Num(head_seq as i64)),
                ("rotated", Json::Bool(true)),
            ]),
        ))
    }

    fn oauth_authorize(&self, req: &HttpRequest) -> ApiResult<HttpResponse> {
        let body = body_json(req)?;
        let mut st = self.state.lock().unwrap();
        let who = authenticate(&st, req)?;
        let client_id = need_str(&body, "client_id")?.to_string();
        let redirect_uri = need_str(&body, "redirect_uri")?.to_string();
        let code_challenge = need_str(&body, "code_challenge")?.to_string();
        let method = body.get_str("code_challenge_method").unwrap_or("S256");
        if method != "S256" {
            return Err(ApiError::new(
                400,
                "VALIDATION",
                "code_challenge_method must be S256",
            ));
        }
        if code_challenge.len() < 43
            || code_challenge.len() > 128
            || !code_challenge
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
        {
            return Err(ApiError::new(400, "VALIDATION", "invalid code_challenge"));
        }
        let scope = body.get_str("scope").unwrap_or("repo:read").to_string();
        let code = random_token("ac");
        let rec = AuthorizationCode {
            code_hash: sha256_hex(code.as_bytes()),
            client_id,
            identity_id: who.identity_id.clone(),
            redirect_uri: redirect_uri.clone(),
            scope,
            code_challenge,
            status: "ACTIVE".into(),
            expires_at: now() + 300,
        };
        st.auth_codes.insert(rec.code_hash.clone(), rec);
        self.append_audit(
            &mut st,
            &who.subject,
            &who.kind,
            "",
            "oauth.authorize",
            &redirect_uri,
            None,
            "OK",
            &who.identity_id,
        )
        .map_err(|e| ApiError::new(503, "AUDIT_UNAVAILABLE", e))?;
        self.persist(&st)
            .map_err(|e| ApiError::new(500, "PERSIST_FAILED", e))?;
        let state = body.get_str("state").map(str::to_string);
        let mut obj = vec![
            ("code", s(code)),
            ("redirect_uri", s(redirect_uri)),
            ("expires_in", Json::Num(300)),
            ("token_type", s("Bearer")),
        ];
        if let Some(stv) = state {
            obj.push(("state", s(stv)));
        }
        Ok(HttpResponse::json(200, Json::obj(obj)))
    }

    fn oauth_device_authorization(&self, req: &HttpRequest) -> ApiResult<HttpResponse> {
        let body = body_json(req)?;
        let client_id = need_str(&body, "client_id")?.to_string();
        let scope = body.get_str("scope").unwrap_or("repo:read");
        let scopes: Vec<String> = scope
            .split_whitespace()
            .filter(|x| {
                *x == "repo:read"
                    || *x == "repo:write"
                    || *x == "audit:read"
                    || *x == "admin"
                    || *x == "org:admin"
            })
            .map(str::to_string)
            .collect();
        if scopes.is_empty() {
            return Err(ApiError::new(
                400,
                "VALIDATION",
                "scope has no supported values",
            ));
        }
        let mut st = self.state.lock().unwrap();
        let device_code = random_token("dc");
        let user_code = random_token("uc");
        let auth = DeviceAuthorization {
            device_code_hash: sha256_hex(device_code.as_bytes()),
            user_code: user_code.clone(),
            client_id,
            scopes,
            status: "PENDING".into(),
            expires_at: now() + 600,
            identity_id: String::new(),
        };
        st.device_auths.insert(auth.device_code_hash.clone(), auth);
        self.persist(&st)
            .map_err(|e| ApiError::new(500, "PERSIST_FAILED", e))?;
        Ok(HttpResponse::json(
            200,
            Json::obj(vec![
                ("device_code", s(device_code)),
                ("user_code", s(user_code)),
                ("verification_uri", s("https://example.invalid/activate")),
                ("expires_in", Json::Num(600)),
                ("interval", Json::Num(5)),
            ]),
        ))
    }

    fn oauth_device_approve(&self, req: &HttpRequest) -> ApiResult<HttpResponse> {
        let body = body_json(req)?;
        let mut st = self.state.lock().unwrap();
        let who = authenticate(&st, req)?;
        Self::require_admin(&who)?;
        let user_code = need_str(&body, "user_code")?.to_string();
        let now_ts = now();
        let Some((hash, mut auth)) = st
            .device_auths
            .iter()
            .find(|(_, a)| a.user_code == user_code)
            .map(|(k, a)| (k.clone(), a.clone()))
        else {
            return Err(ApiError::new(
                404,
                "NOT_FOUND",
                "device authorization not found",
            ));
        };
        if auth.expires_at <= now_ts {
            return Err(ApiError::new(
                400,
                "EXPIRED",
                "device authorization expired",
            ));
        }
        if auth.status != "PENDING" {
            return Err(ApiError::new(
                409,
                "INVALID_STATE",
                "device authorization already handled",
            ));
        }
        auth.status = "APPROVED".into();
        auth.identity_id = who.identity_id.clone();
        st.device_auths.insert(hash, auth.clone());
        self.append_audit(
            &mut st,
            &who.subject,
            &who.kind,
            "",
            "oauth.device.approve",
            &auth.client_id,
            None,
            "OK",
            &auth.client_id,
        )
        .map_err(|e| ApiError::new(503, "AUDIT_UNAVAILABLE", e))?;
        self.persist(&st)
            .map_err(|e| ApiError::new(500, "PERSIST_FAILED", e))?;
        Ok(HttpResponse::json(
            200,
            Json::obj(vec![
                ("status", s("APPROVED")),
                ("client_id", s(auth.client_id)),
            ]),
        ))
    }

    fn oauth_token(&self, req: &HttpRequest) -> ApiResult<HttpResponse> {
        let body = body_json(req)?;
        let grant_type = need_str(&body, "grant_type")?.to_string();
        let mut st = self.state.lock().unwrap();
        match grant_type.as_str() {
            "urn:ietf:params:oauth:grant-type:device_code" => {
                let device_code = need_str(&body, "device_code")?.to_string();
                let hash = sha256_hex(device_code.as_bytes());
                let Some(auth) = st.device_auths.get(&hash).cloned() else {
                    return Err(ApiError::new(400, "INVALID_GRANT", "unknown device_code"));
                };
                if auth.expires_at <= now() {
                    return Err(ApiError::new(400, "EXPIRED_TOKEN", "device_code expired"));
                }
                match auth.status.as_str() {
                    "PENDING" => {
                        return Err(ApiError::new(
                            400,
                            "AUTHORIZATION_PENDING",
                            "approval pending",
                        ))
                    }
                    "APPROVED" => {}
                    _ => {
                        return Err(ApiError::new(
                            400,
                            "INVALID_GRANT",
                            "device_code already used",
                        ))
                    }
                }
                let device_id = st.id("dev");
                let identity_id = st.id("id");
                let subject = format!("{}#{}", auth.client_id, device_id);
                let identity = Identity {
                    identity_id: identity_id.clone(),
                    issuer: format!("oidc:{}", auth.client_id),
                    subject: subject.clone(),
                    kind: "device".into(),
                    display_name: auth.client_id.clone(),
                    scopes: auth.scopes.clone(),
                    status: "ACTIVE".into(),
                    expires_at: None,
                };
                let device = Device {
                    device_id: device_id.clone(),
                    subject: subject.clone(),
                    status: "ACTIVE".into(),
                    created_at: now(),
                };
                st.identities.insert(identity_id.clone(), identity);
                st.devices.insert(device_id.clone(), device);
                if let Some(a) = st.device_auths.get_mut(&hash) {
                    a.status = "CONSUMED".into();
                    a.identity_id = identity_id.clone();
                }
                let access_token = new_token(&mut st, "at");
                st.tokens
                    .insert(sha256_hex(access_token.as_bytes()), identity_id.clone());
                let (refresh_token, family_id) = self
                    .issue_refresh_token(&mut st, &identity_id, &device_id, None, 1)
                    .map_err(|e| ApiError::new(500, "PERSIST_FAILED", e))?;
                self.append_audit(
                    &mut st,
                    &subject,
                    "device",
                    &device_id,
                    "oauth.token.issue",
                    &identity_id,
                    None,
                    "OK",
                    &family_id,
                )
                .map_err(|e| ApiError::new(503, "AUDIT_UNAVAILABLE", e))?;
                self.persist(&st)
                    .map_err(|e| ApiError::new(500, "PERSIST_FAILED", e))?;
                Ok(HttpResponse::json(
                    200,
                    Json::obj(vec![
                        ("access_token", s(access_token)),
                        ("refresh_token", s(refresh_token)),
                        ("token_type", s("Bearer")),
                        ("expires_in", Json::Num(3600)),
                        ("identity_id", s(identity_id)),
                        ("device_id", s(device_id)),
                        ("family_id", s(family_id)),
                    ]),
                ))
            }
            "authorization_code" => {
                let code = need_str(&body, "code")?.to_string();
                let client_id = need_str(&body, "client_id")?.to_string();
                let verifier = need_str(&body, "code_verifier")?.to_string();
                if verifier.len() < 43
                    || verifier.len() > 128
                    || !verifier
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
                {
                    return Err(ApiError::new(400, "INVALID_GRANT", "invalid code_verifier"));
                }
                let hash = sha256_hex(code.as_bytes());
                let Some(mut auth) = st.auth_codes.get(&hash).cloned() else {
                    return Err(ApiError::new(
                        400,
                        "INVALID_GRANT",
                        "unknown authorization code",
                    ));
                };
                if auth.status != "ACTIVE" {
                    return Err(ApiError::new(
                        400,
                        "INVALID_GRANT",
                        "authorization code already used",
                    ));
                }
                if auth.expires_at <= now() {
                    return Err(ApiError::new(
                        400,
                        "EXPIRED_TOKEN",
                        "authorization code expired",
                    ));
                }
                if auth.client_id != client_id {
                    return Err(ApiError::new(400, "INVALID_GRANT", "client_id mismatch"));
                }
                let computed =
                    b64url_encode(&unhex(&sha256_hex(verifier.as_bytes())).unwrap_or_default());
                if computed != auth.code_challenge {
                    return Err(ApiError::new(
                        400,
                        "INVALID_GRANT",
                        "PKCE verification failed",
                    ));
                }
                let Some(identity) = st.identities.get(&auth.identity_id).cloned() else {
                    return Err(ApiError::new(400, "INVALID_GRANT", "identity missing"));
                };
                if identity.status != "ACTIVE" {
                    return Err(ApiError::new(403, "FORBIDDEN", "identity inactive"));
                }
                auth.status = "CONSUMED".into();
                st.auth_codes.insert(hash, auth.clone());
                let device_id = if let Some(d) = st
                    .devices
                    .values()
                    .find(|d| d.subject == identity.subject && d.status == "ACTIVE")
                    .cloned()
                {
                    d.device_id
                } else {
                    let id = st.id("dev");
                    st.devices.insert(
                        id.clone(),
                        Device {
                            device_id: id.clone(),
                            subject: identity.subject.clone(),
                            status: "ACTIVE".into(),
                            created_at: now(),
                        },
                    );
                    id
                };
                let access_token = new_token(&mut st, "at");
                st.tokens.insert(
                    sha256_hex(access_token.as_bytes()),
                    identity.identity_id.clone(),
                );
                let (refresh_token, family_id) = self
                    .issue_refresh_token(&mut st, &identity.identity_id, &device_id, None, 1)
                    .map_err(|e| ApiError::new(500, "PERSIST_FAILED", e))?;
                self.append_audit(
                    &mut st,
                    &identity.subject,
                    &identity.kind,
                    &device_id,
                    "oauth.token.issue",
                    &identity.identity_id,
                    None,
                    "OK",
                    &family_id,
                )
                .map_err(|e| ApiError::new(503, "AUDIT_UNAVAILABLE", e))?;
                self.persist(&st)
                    .map_err(|e| ApiError::new(500, "PERSIST_FAILED", e))?;
                Ok(HttpResponse::json(
                    200,
                    Json::obj(vec![
                        ("access_token", s(access_token)),
                        ("refresh_token", s(refresh_token)),
                        ("token_type", s("Bearer")),
                        ("expires_in", Json::Num(3600)),
                        ("identity_id", s(identity.identity_id)),
                        ("device_id", s(device_id)),
                        ("family_id", s(family_id)),
                        ("scope", s(auth.scope)),
                    ]),
                ))
            }
            "refresh_token" => {
                let raw = need_str(&body, "refresh_token")?.to_string();
                let hash = sha256_hex(raw.as_bytes());
                let Some(rec) = st.refresh_tokens.get(&hash).cloned() else {
                    return Err(ApiError::new(
                        401,
                        "INVALID_REFRESH_TOKEN",
                        "unknown refresh token",
                    ));
                };
                if rec.status != "ACTIVE" {
                    // Reuse of a rotated token compromises the whole family.
                    for (_, t) in st.refresh_tokens.iter_mut() {
                        if t.family_id == rec.family_id {
                            t.status = "REVOKED".into();
                        }
                    }
                    if let Some(d) = st.devices.get_mut(&rec.device_id) {
                        d.status = "REVOKED".into();
                    }
                    let _ = self.persist(&st);
                    return Err(ApiError::new(
                        401,
                        "REFRESH_REPLAY",
                        "refresh token reuse detected; token family revoked",
                    ));
                }
                if rec.expires_at <= now() {
                    return Err(ApiError::new(401, "EXPIRED_TOKEN", "refresh token expired"));
                }
                let active_device = st
                    .devices
                    .get(&rec.device_id)
                    .map(|d| d.status == "ACTIVE")
                    .unwrap_or(false);
                let active_identity = st
                    .identities
                    .get(&rec.identity_id)
                    .map(|i| i.status == "ACTIVE")
                    .unwrap_or(false);
                if !active_device || !active_identity {
                    return Err(ApiError::new(
                        403,
                        "DEVICE_REVOKED",
                        "identity or device revoked",
                    ));
                }
                let next_gen = rec.generation + 1;
                if let Some(t) = st.refresh_tokens.get_mut(&hash) {
                    t.status = "USED".into();
                }
                let (new_refresh, family_id) = self
                    .issue_refresh_token(
                        &mut st,
                        &rec.identity_id,
                        &rec.device_id,
                        Some(rec.family_id.clone()),
                        next_gen,
                    )
                    .map_err(|e| ApiError::new(500, "PERSIST_FAILED", e))?;
                let access_token = new_token(&mut st, "at");
                st.tokens
                    .insert(sha256_hex(access_token.as_bytes()), rec.identity_id.clone());
                self.append_audit(
                    &mut st,
                    &rec.identity_id,
                    "device",
                    &rec.device_id,
                    "oauth.token.refresh",
                    &rec.identity_id,
                    None,
                    "OK",
                    &family_id,
                )
                .map_err(|e| ApiError::new(503, "AUDIT_UNAVAILABLE", e))?;
                self.persist(&st)
                    .map_err(|e| ApiError::new(500, "PERSIST_FAILED", e))?;
                Ok(HttpResponse::json(
                    200,
                    Json::obj(vec![
                        ("access_token", s(access_token)),
                        ("refresh_token", s(new_refresh)),
                        ("token_type", s("Bearer")),
                        ("expires_in", Json::Num(3600)),
                        ("identity_id", s(rec.identity_id)),
                        ("device_id", s(rec.device_id)),
                        ("family_id", s(family_id)),
                        ("generation", Json::Num(next_gen as i64)),
                    ]),
                ))
            }
            _ => Err(ApiError::new(
                400,
                "UNSUPPORTED_GRANT_TYPE",
                "unsupported grant_type",
            )),
        }
    }

    fn issue_refresh_token(
        &self,
        st: &mut WebState,
        identity_id: &str,
        device_id: &str,
        family_id: Option<String>,
        generation: u64,
    ) -> Result<(String, String), String> {
        let raw = random_token("rt");
        let hash = sha256_hex(raw.as_bytes());
        let family = family_id.unwrap_or_else(|| st.id("fam"));
        let rec = RefreshToken {
            token_id: hash,
            family_id: family.clone(),
            identity_id: identity_id.to_string(),
            device_id: device_id.to_string(),
            generation,
            status: "ACTIVE".into(),
            expires_at: now() + 30 * 24 * 3600,
        };
        st.refresh_tokens.insert(rec.token_id.clone(), rec);
        Ok((raw, family))
    }

    fn rotate_org_recovery(&self, req: &HttpRequest, id: &str) -> ApiResult<HttpResponse> {
        let mut st = self.state.lock().unwrap();
        let who = authenticate(&st, req)?;
        Self::require_admin(&who)?;
        let Some(org) = st.orgs.get(id).cloned() else {
            return Err(ApiError::new(404, "NOT_FOUND", "org not found"));
        };
        let recovery_key = random_token("recovery");
        let hash = sha256_hex(recovery_key.as_bytes());
        let generation = org.key_generation + 1;
        if let Some(o) = st.orgs.get_mut(id) {
            o.key_generation = generation;
            o.recovery_key_hash = hash;
        }
        self.append_audit(
            &mut st,
            &who.subject,
            &who.kind,
            "",
            "org.recovery.rotate",
            id,
            None,
            "OK",
            id,
        )
        .map_err(|e| ApiError::new(503, "AUDIT_UNAVAILABLE", e))?;
        self.persist(&st)
            .map_err(|e| ApiError::new(500, "PERSIST_FAILED", e))?;
        Ok(HttpResponse::json(
            200,
            Json::obj(vec![
                ("org_id", s(id)),
                ("recovery_key", s(recovery_key)),
                ("key_generation", Json::Num(generation as i64)),
            ]),
        ))
    }

    fn recover_org(&self, req: &HttpRequest, id: &str) -> ApiResult<HttpResponse> {
        let body = body_json(req)?;
        let recovery_key = need_str(&body, "recovery_key")?.to_string();
        let subject = body
            .get_str("subject")
            .filter(|x| !x.is_empty())
            .unwrap_or("recovered-admin")
            .to_string();
        let mut st = self.state.lock().unwrap();
        let Some(org) = st.orgs.get(id).cloned() else {
            return Err(ApiError::new(404, "NOT_FOUND", "org not found"));
        };
        if org.recovery_key_hash.is_empty()
            || org.recovery_key_hash != sha256_hex(recovery_key.as_bytes())
        {
            return Err(ApiError::new(
                403,
                "INVALID_RECOVERY_KEY",
                "invalid recovery key",
            ));
        }
        let identity_id = st.id("id");
        let token = new_token(&mut st, "id");
        let ident = Identity {
            identity_id: identity_id.clone(),
            issuer: format!("recovery:{id}"),
            subject,
            kind: "user".into(),
            display_name: "organization recovery admin".into(),
            scopes: vec!["admin".into(), "audit:read".into(), "org:admin".into()],
            status: "ACTIVE".into(),
            expires_at: None,
        };
        st.tokens
            .insert(sha256_hex(token.as_bytes()), identity_id.clone());
        st.identities.insert(identity_id.clone(), ident);
        let next_key = random_token("recovery");
        let generation = org.key_generation + 1;
        if let Some(o) = st.orgs.get_mut(id) {
            o.key_generation = generation;
            o.recovery_key_hash = sha256_hex(next_key.as_bytes());
        }
        self.append_audit(
            &mut st,
            &identity_id,
            "user",
            "",
            "org.recovery.use",
            id,
            None,
            "OK",
            id,
        )
        .map_err(|e| ApiError::new(503, "AUDIT_UNAVAILABLE", e))?;
        self.persist(&st)
            .map_err(|e| ApiError::new(500, "PERSIST_FAILED", e))?;
        Ok(HttpResponse::json(
            200,
            Json::obj(vec![
                ("org_id", s(id)),
                ("identity_id", s(identity_id)),
                ("access_token", s(token)),
                ("recovery_key", s(next_key)),
                ("key_generation", Json::Num(generation as i64)),
            ]),
        ))
    }

    fn batch_tasks(&self, req: &HttpRequest) -> ApiResult<HttpResponse> {
        {
            let st = self.state.lock().unwrap();
            let who = authenticate(&st, req)?;
            Self::require_admin(&who)?;
        }
        let body = body_json(req)?;
        let operation_raw = need_str(&body, "operation_id")?;
        let operation_id = OperationId::parse(operation_raw)
            .map_err(|e| ApiError::new(400, "INVALID_OPERATION_ID", e.to_string()))?;
        let request_hash = need_str(&body, "request_hash")?;
        if request_hash.trim().is_empty() {
            return Err(ApiError::new(
                400,
                "INVALID_REQUEST_HASH",
                "request_hash is required",
            ));
        }
        let allow_partial = body.get_bool("allow_partial").unwrap_or(false);
        let items = body.get_arr("items").ok_or_else(|| {
            ApiError::new(400, "INVALID_BATCH_REQUEST", "items array is required")
        })?;
        if !allow_partial
            && items
                .iter()
                .any(|item| item.get_str("key").unwrap_or("").trim().is_empty())
        {
            return Err(ApiError::new(
                400,
                "INVALID_BATCH_ITEM",
                "empty batch item key",
            ));
        }
        let mut store = self.store.lock().unwrap_or_else(|e| e.into_inner());
        match store
            .begin_operation(operation_id.as_str(), request_hash)
            .map_err(|e| ApiError::new(500, "STORE_FAILED", e.to_string()))?
        {
            lo_state_store::BeginOutcome::Existing {
                status,
                result_json,
            } => {
                return match (status.as_str(), result_json) {
                    ("COMPLETED", Some(raw)) => json::parse(&raw)
                        .map(|value| HttpResponse::json(200, value))
                        .map_err(|e| ApiError::new(500, "CORRUPT_OPERATION_RESULT", e)),
                    ("RUNNING", _) => Err(ApiError::new(
                        409,
                        "OPERATION_IN_PROGRESS",
                        "operation is still running",
                    )),
                    ("OUTCOME_UNKNOWN", _) => Err(ApiError::new(
                        409,
                        "QUERY_REQUIRED",
                        "query operation outcome before retry",
                    )),
                    ("FAILED", _) => Err(ApiError::new(
                        409,
                        "OPERATION_FAILED",
                        "operation previously failed",
                    )),
                    _ => Err(ApiError::new(
                        500,
                        "CORRUPT_OPERATION_RESULT",
                        "completed operation is missing result_json",
                    )),
                };
            }
            lo_state_store::BeginOutcome::Conflict => {
                return Err(ApiError::new(
                    409,
                    "IDEMPOTENCY_CONFLICT",
                    "operation_id reused with a different request_hash",
                ));
            }
            lo_state_store::BeginOutcome::Started => {}
        }
        let results: Vec<Json> = items
            .iter()
            .map(|item| apply_batch_item(&mut store, item))
            .collect();
        let errors = results
            .iter()
            .filter(|r| r.get_str("kind") == Some("error"))
            .count();
        let partial = errors > 0 && errors < results.len();
        let result = Json::obj(vec![
            ("operation_id", s(operation_id.as_str())),
            ("partial", Json::Bool(partial)),
            ("results", Json::Arr(results)),
        ]);
        store
            .complete_operation(operation_id.as_str(), &result.dump())
            .map_err(|e| ApiError::new(500, "STORE_FAILED", e.to_string()))?;
        Ok(HttpResponse::json(200, result))
    }

    fn create_task(&self, req: &HttpRequest) -> ApiResult<HttpResponse> {
        let body = body_json(req)?;
        let correlation_id = body.get_str("correlation_id").map(str::to_string);
        let id = {
            let mut st = self.state.lock().unwrap();
            let who = authenticate(&st, req)?;
            Self::require_admin(&who)?;
            st.id("task")
        };
        let mut store = self.store.lock().unwrap_or_else(|e| e.into_inner());
        store
            .put_task(
                &id,
                TaskState::Created.as_str(),
                None,
                correlation_id.as_deref(),
            )
            .map_err(|e| ApiError::new(500, "PERSIST_FAILED", e.to_string()))?;
        drop(store);
        Ok(HttpResponse::json(
            201,
            Json::obj(vec![
                ("task_id", s(&id)),
                ("state", s(TaskState::Created.as_str())),
                ("correlation_id", s(correlation_id.as_deref().unwrap_or(""))),
            ]),
        ))
    }

    fn task_json(&self, id: &str) -> ApiResult<HttpResponse> {
        let store = self.store.lock().unwrap_or_else(|e| e.into_inner());
        let record = store
            .get_task(id)
            .map_err(|e| ApiError::new(500, "STORE_FAILED", e.to_string()))?
            .ok_or_else(|| ApiError::new(404, "NOT_FOUND", "task not found"))?;
        let state = TaskState::parse(&record.state).ok_or_else(|| {
            ApiError::new(500, "CORRUPT_TASK_STATE", "unknown persisted task state")
        })?;
        Ok(HttpResponse::json(
            200,
            Json::obj(vec![
                ("task_id", s(id)),
                ("state", s(state.as_str())),
                (
                    "correlation_id",
                    s(record.correlation_id.as_deref().unwrap_or("")),
                ),
            ]),
        ))
    }

    fn run_task(&self, req: &HttpRequest, id: &str) -> ApiResult<HttpResponse> {
        let body = body_json(req)?;
        let kind = body.get_str("job").unwrap_or("echo");
        let background = body.get_bool("background").unwrap_or(false);
        if !matches!(kind, "echo" | "fail" | "unknown") {
            return Err(ApiError::new(
                400,
                "VALIDATION",
                "job must be echo, fail or unknown",
            ));
        }
        let task_id = TaskId::parse(id.to_string())
            .map_err(|e| ApiError::new(400, "INVALID_TASK_ID", format!("invalid task id: {e}")))?;
        {
            let st = self.state.lock().unwrap();
            let who = authenticate(&st, req)?;
            Self::require_admin(&who)?;
        }
        let handle = {
            let store = self.store.clone();
            TaskHandle::open(task_id, store).map_err(|e| {
                ApiError::new(
                    409,
                    "TASK_OPEN_FAILED",
                    format!("{}: {}", e.code, e.message),
                )
            })?
        };
        let result = match kind {
            "fail" => Err(lo_api::ApiError::new(
                "TASK_JOB_FAILED",
                lo_api::ErrorCategory::Internal,
                "task job failed",
            )),
            "unknown" => Err(lo_api::ApiError::new(
                "TASK_JOB_OUTCOME_UNKNOWN",
                lo_api::ErrorCategory::OutcomeUnknown,
                "task job outcome unknown",
            )),
            _ => Ok(Value::String("ok".into())),
        };
        handle
            .run_in_background(&self.task_executor, move || result)
            .map_err(|e| {
                ApiError::new(
                    409,
                    "TASK_START_FAILED",
                    format!("{}: {}", e.code, e.message),
                )
            })?;
        if background {
            return self.task_json(id);
        }
        let started = Instant::now();
        loop {
            let snapshot = handle.snapshot();
            if snapshot.state.is_terminal() || snapshot.state.must_query_before_retry() {
                return Ok(HttpResponse::json(
                    200,
                    Json::obj(vec![
                        ("task_id", s(snapshot.task_id.as_str())),
                        ("state", s(snapshot.state.as_str())),
                        (
                            "correlation_id",
                            s(snapshot.correlation_id.as_deref().unwrap_or("")),
                        ),
                    ]),
                ));
            }
            if started.elapsed() >= Duration::from_secs(10) {
                return Err(ApiError::new(
                    503,
                    "TASK_WAIT_TIMEOUT",
                    "task did not finish within 10s",
                ));
            }
            thread::sleep(Duration::from_millis(5));
        }
    }

    fn get_task(&self, req: &HttpRequest, id: &str) -> ApiResult<HttpResponse> {
        {
            let st = self.state.lock().unwrap();
            let who = authenticate(&st, req)?;
            Self::require_admin(&who)?;
        }
        self.task_json(id)
    }

    fn get_operation(&self, req: &HttpRequest, id: &str) -> ApiResult<HttpResponse> {
        {
            let st = self.state.lock().unwrap();
            let who = authenticate(&st, req)?;
            Self::require_admin(&who)?;
        }
        let store = self.store.lock().unwrap_or_else(|e| e.into_inner());
        let (status, result_json) = store
            .operation_status(id)
            .map_err(|e| ApiError::new(500, "STORE_FAILED", e.to_string()))?
            .ok_or_else(|| ApiError::new(404, "NOT_FOUND", "operation not found"))?;
        Ok(HttpResponse::json(
            200,
            Json::obj(vec![
                ("operation_id", s(id)),
                ("status", s(&status)),
                (
                    "result",
                    result_json
                        .and_then(|raw| json::parse(&raw).ok())
                        .unwrap_or(Json::Null),
                ),
            ]),
        ))
    }
}

impl Server {
    pub fn bind(&self) -> Result<TcpListener, String> {
        TcpListener::bind(&self.config.bind).map_err(|e| format!("bind {}: {e}", self.config.bind))
    }
    pub fn bind_grpc(&self) -> Result<TcpListener, String> {
        let addr = self
            .config
            .grpc_bind
            .as_deref()
            .ok_or_else(|| "grpc_bind not configured".to_string())?;
        TcpListener::bind(addr).map_err(|e| format!("bind gRPC {addr}: {e}"))
    }
    pub fn serve_grpc(self: Arc<Self>, listener: TcpListener) {
        if let Err(e) = self.serve_grpc_inner(listener) {
            eprintln!("lo-server gRPC server stopped: {e}");
        }
    }
    /// Request graceful shutdown: stop accepting new HTTP/gRPC connections and
    /// wait (bounded) for active HTTP connection handlers to finish.
    pub fn shutdown(&self) {
        self.shutdown.store(true, Ordering::SeqCst);
    }
    fn serve_grpc_inner(self: Arc<Self>, listener: TcpListener) -> Result<(), String> {
        listener
            .set_nonblocking(true)
            .map_err(|e| format!("set gRPC listener nonblocking: {e}"))?;
        let shutdown = Arc::clone(&self.shutdown);
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .map_err(|e| format!("build gRPC runtime: {e}"))?;
        runtime.block_on(async move {
            let listener = tokio::net::TcpListener::from_std(listener)
                .map_err(|e| format!("adopt gRPC listener: {e}"))?;
            let incoming = tokio_stream::wrappers::TcpListenerStream::new(listener);
            let mut builder = tonic::transport::Server::builder()
                .initial_stream_window_size(Some(256 * 1024))
                .initial_connection_window_size(Some(512 * 1024))
                .max_concurrent_streams(Some(64));
            if let (Some(cert), Some(key)) = (&self.config.tls_cert, &self.config.tls_key) {
                let cert_pem = fs::read(cert).map_err(|e| format!("read TLS cert: {e}"))?;
                let key_pem = fs::read(key).map_err(|e| format!("read TLS key: {e}"))?;
                let identity = tonic::transport::Identity::from_pem(cert_pem, key_pem);
                builder = builder
                    .tls_config(tonic::transport::ServerTlsConfig::new().identity(identity))
                    .map_err(|e| format!("configure gRPC TLS: {e}"))?;
            }
            let service = crate::grpc::GrpcDataPlane::new(Arc::clone(&self));
            let signal = async move {
                while !shutdown.load(Ordering::SeqCst) {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            };
            builder
                .add_service(crate::grpc::LoDataPlaneServer::new(service))
                .serve_with_incoming_shutdown(incoming, signal)
                .await
                .map_err(|e| format!("serve gRPC: {e}"))
        })
    }
    pub fn serve(self: Arc<Self>, listener: TcpListener) {
        if let Err(e) = listener.set_nonblocking(true) {
            eprintln!("lo-server HTTP listener nonblocking failed: {e}");
            return;
        }
        while !self.shutdown.load(Ordering::SeqCst) {
            match listener.accept() {
                Ok((mut s, _)) => {
                    let active = self.active_connections.fetch_add(1, Ordering::AcqRel);
                    if active >= self.config.max_connections {
                        self.active_connections.fetch_sub(1, Ordering::AcqRel);
                        let _ = s.set_nonblocking(false);
                        let _ = write_response(
                            &mut s,
                            &ApiError::new(
                                503,
                                "MAX_CONNECTIONS",
                                "server connection limit reached; retry later",
                            )
                            .to_response(""),
                        );
                        continue;
                    }
                    let guard = ConnectionGuard {
                        active: Arc::clone(&self.active_connections),
                    };
                    let srv = Arc::clone(&self);
                    let tls = self.tls_config.clone();
                    thread::spawn(move || {
                        let _guard = guard;
                        let _ = s.set_nonblocking(false);
                        let _ = s.set_read_timeout(Some(Duration::from_secs(5)));
                        let _ = s.set_write_timeout(Some(Duration::from_secs(2)));
                        let peer_ip = s.peer_addr().ok().map(|a| a.ip());
                        match tls {
                            Some(cfg) => match ServerConnection::new(cfg) {
                                Ok(conn) => {
                                    let mut stream = StreamOwned::new(conn, s);
                                    let _ = handle_connection(srv, &mut stream, peer_ip);
                                    stream.conn.send_close_notify();
                                    let _ = stream.conn.write_tls(&mut stream.sock);
                                    let _ = stream.sock.flush();
                                }
                                Err(_) => {}
                            },
                            None => {
                                let mut stream = s;
                                let _ = handle_connection(srv, &mut stream, peer_ip);
                            }
                        }
                    });
                }
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(10));
                }
                Err(_) => thread::sleep(Duration::from_millis(10)),
            }
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        while self.active_connections.load(Ordering::SeqCst) > 0 && Instant::now() < deadline {
            thread::sleep(Duration::from_millis(10));
        }
    }
    pub fn serve_blocking(self: Arc<Self>) -> Result<(), String> {
        let l = self.bind()?;
        if self.config.grpc_bind.is_some() {
            let gl = self.bind_grpc()?;
            let s = Arc::clone(&self);
            thread::spawn(move || s.serve_grpc(gl));
        }
        self.serve(l);
        Ok(())
    }
}

fn status_text(code: u16) -> &'static str {
    match code {
        200 => "OK",
        201 => "Created",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        409 => "Conflict",
        413 => "Payload Too Large",
        428 => "Precondition Required",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        503 => "Service Unavailable",
        _ => "Status",
    }
}

fn handle_connection<S: Read + Write>(
    server: Arc<Server>,
    stream: &mut S,
    peer_ip: Option<IpAddr>,
) -> std::io::Result<()> {
    let mut stream: &mut S = stream;
    let mut buf: Vec<u8> = Vec::new();
    let mut chunk = [0u8; 4096];
    let header_end = loop {
        if let Some(pos) = find_headers_end(&buf) {
            break pos;
        }
        if buf.len() > 16 * 1024 {
            write_response(
                &mut stream,
                &ApiError::new(400, "HEADER_TOO_LARGE", "request headers too large")
                    .to_response(""),
            )?;
            return Ok(());
        }
        let n = stream.read(&mut chunk)?;
        if n == 0 {
            return Ok(());
        }
        buf.extend_from_slice(&chunk[..n]);
    };
    let head = String::from_utf8_lossy(&buf[..header_end]).to_string();
    let mut lines = head.split("\r\n");
    let first = lines.next().unwrap_or("");
    let mut parts = first.split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    let raw_target = parts.next().unwrap_or("/").to_string();
    let mut headers = BTreeMap::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            headers.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }
    let content_len: usize = headers
        .get("content-length")
        .and_then(|v| v.parse().ok())
        .unwrap_or(0);
    if content_len > server.config.max_body {
        write_response(
            &mut stream,
            &ApiError::new(413, "PAYLOAD_TOO_LARGE", "request body exceeds max_body")
                .to_response(""),
        )?;
        return Ok(());
    }
    let body_start = header_end + 4;
    let mut body = buf[body_start..].to_vec();
    while body.len() < content_len {
        let n = stream.read(&mut chunk)?;
        if n == 0 {
            break;
        }
        body.extend_from_slice(&chunk[..n]);
    }
    body.truncate(content_len);
    let (path, query) = split_target(&raw_target);
    let req = HttpRequest {
        method,
        path,
        query,
        headers,
        body,
        peer: peer_ip,
    };
    let resp = server.handle(&req);
    if let Some(since) = resp.sse_since {
        let mut head = format!("HTTP/1.1 200 OK\r\n");
        for (k, v) in &resp.headers {
            head.push_str(&format!("{k}: {v}\r\n"));
        }
        head.push_str("connection: close\r\n\r\n");
        stream.write_all(head.as_bytes())?;
        stream.flush()?;
        return stream_sse(&server, &mut stream, since);
    }
    write_response(&mut stream, &resp)
}

fn write_response<S: Write>(stream: &mut S, resp: &HttpResponse) -> std::io::Result<()> {
    let mut head = format!("HTTP/1.1 {} {}\r\n", resp.status, status_text(resp.status));
    for (k, v) in &resp.headers {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str(&format!(
        "content-length: {}\r\nconnection: close\r\n\r\n",
        resp.body.len()
    ));
    stream.write_all(head.as_bytes())?;
    stream.write_all(&resp.body)?;
    stream.flush()
}

fn stream_sse<S: Write>(server: &Server, stream: &mut S, since: u64) -> std::io::Result<()> {
    let mut last = since;
    let started = std::time::Instant::now();
    let mut last_beat = std::time::Instant::now();
    loop {
        if started.elapsed() > Duration::from_secs(SSE_MAX_SECONDS) {
            return Ok(());
        }
        let pending: Vec<EventRec> = {
            let st = server.state.lock().unwrap();
            st.events.iter().filter(|e| e.seq > last).cloned().collect()
        };
        for e in pending {
            stream.write_all(e.sse().as_bytes())?;
            last = e.seq;
        }
        stream.flush()?;
        if last_beat.elapsed() >= Duration::from_secs(1) {
            stream.write_all(b": heartbeat\n\n")?;
            stream.flush()?;
            last_beat = std::time::Instant::now();
        }
        thread::sleep(Duration::from_millis(25));
    }
}

fn find_headers_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

fn split_target(target: &str) -> (String, BTreeMap<String, String>) {
    let mut it = target.splitn(2, '?');
    let path = it.next().unwrap_or("/").to_string();
    let mut query = BTreeMap::new();
    if let Some(q) = it.next() {
        for pair in q.split('&') {
            if pair.is_empty() {
                continue;
            }
            let mut kv = pair.splitn(2, '=');
            let k = kv.next().unwrap_or("").to_string();
            let v = kv.next().unwrap_or("").to_string();
            query.insert(k, percent_decode(&v));
        }
    }
    (path, query)
}
fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' && i + 2 < b.len() {
            if let Ok(v) = u8::from_str_radix(&s[i + 1..i + 3], 16) {
                out.push(v);
                i += 3;
                continue;
            }
        }
        if b[i] == b'+' {
            out.push(b' ');
        } else {
            out.push(b[i]);
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

#[cfg(test)]
mod atomic_file_tests {
    use super::*;

    #[test]
    fn private_atomic_write_replaces_and_cleans_failed_temp() {
        let dir = std::env::temp_dir().join(format!(
            "lo-server-atomic-write-test-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("state.json");
        fs::write(&path, b"old").unwrap();
        atomic_write_private(&path, "written", b"new").unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"new");
        let leftovers = || {
            fs::read_dir(&dir)
                .unwrap()
                .filter_map(Result::ok)
                .filter(|e| e.file_name().to_string_lossy().contains(".tmp-"))
                .count()
        };
        assert_eq!(leftovers(), 0);
        let blocked = dir.join("blocked");
        fs::create_dir(&blocked).unwrap();
        assert!(atomic_write_private(&blocked, "written", b"x").is_err());
        assert_eq!(leftovers(), 0);
        assert_eq!(parent_dir(Path::new("state.json")), Path::new("."));
        sync_dir(parent_dir(Path::new("state.json"))).unwrap();
        let _ = fs::remove_dir_all(&dir);
    }
}
