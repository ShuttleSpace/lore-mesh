use crate::json::Json;
use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

pub fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub fn s(v: impl Into<String>) -> Json {
    Json::Str(v.into())
}
pub fn slist(v: &[String]) -> Json {
    Json::Arr(v.iter().cloned().map(Json::Str).collect())
}

fn get_str(v: &Json, k: &str) -> String {
    v.get_str(k).unwrap_or("").to_string()
}
fn get_opt_i64(v: &Json, k: &str) -> Option<i64> {
    v.get_i64(k)
}

#[derive(Clone, Debug)]
pub struct Identity {
    pub identity_id: String,
    pub issuer: String,
    pub subject: String,
    pub kind: String, // user | service_account | device
    pub display_name: String,
    pub scopes: Vec<String>,
    pub status: String, // ACTIVE | PENDING | REVOKED | COMPROMISED
    pub expires_at: Option<i64>,
}
impl Identity {
    pub fn to_json(&self) -> Json {
        Json::obj(vec![
            ("identity_id", s(&self.identity_id)),
            ("issuer", s(&self.issuer)),
            ("subject", s(&self.subject)),
            ("kind", s(&self.kind)),
            ("display_name", s(&self.display_name)),
            ("scopes", slist(&self.scopes)),
            ("status", s(&self.status)),
            (
                "expires_at",
                self.expires_at.map(Json::Num).unwrap_or(Json::Null),
            ),
        ])
    }
    pub fn from_json(v: &Json) -> Self {
        Self {
            identity_id: get_str(v, "identity_id"),
            issuer: get_str(v, "issuer"),
            subject: get_str(v, "subject"),
            kind: get_str(v, "kind"),
            display_name: get_str(v, "display_name"),
            scopes: v.get("scopes").map(|x| x.str_list()).unwrap_or_default(),
            status: get_str(v, "status"),
            expires_at: get_opt_i64(v, "expires_at"),
        }
    }
}

#[derive(Clone, Debug)]
pub struct BrowserSession {
    pub identity_id: String,
    pub created_at: i64,
    pub expires_at: i64,
}
impl BrowserSession {
    pub fn to_json(&self) -> Json {
        Json::obj(vec![
            ("identity_id", s(&self.identity_id)),
            ("created_at", Json::Num(self.created_at)),
            ("expires_at", Json::Num(self.expires_at)),
        ])
    }
    pub fn from_json(v: &Json) -> Self {
        Self {
            identity_id: get_str(v, "identity_id"),
            created_at: v.get_i64("created_at").unwrap_or(0),
            expires_at: v.get_i64("expires_at").unwrap_or(0),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Device {
    pub device_id: String,
    pub subject: String,
    pub status: String,
    pub created_at: i64,
}
impl Device {
    pub fn to_json(&self) -> Json {
        Json::obj(vec![
            ("device_id", s(&self.device_id)),
            ("subject", s(&self.subject)),
            ("status", s(&self.status)),
            ("created_at", Json::Num(self.created_at)),
        ])
    }
    pub fn from_json(v: &Json) -> Self {
        Self {
            device_id: get_str(v, "device_id"),
            subject: get_str(v, "subject"),
            status: get_str(v, "status"),
            created_at: v.get_i64("created_at").unwrap_or(0),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Org {
    pub org_id: String,
    pub name: String,
    pub key_generation: u32,
    pub recovery_key_hash: String,
}
impl Org {
    pub fn to_json(&self) -> Json {
        Json::obj(vec![
            ("org_id", s(&self.org_id)),
            ("name", s(&self.name)),
            ("key_generation", Json::Num(self.key_generation as i64)),
            ("recovery_key_hash", s(&self.recovery_key_hash)),
        ])
    }
    pub fn from_json(v: &Json) -> Self {
        Self {
            org_id: get_str(v, "org_id"),
            name: get_str(v, "name"),
            key_generation: v.get_i64("key_generation").unwrap_or(0) as u32,
            recovery_key_hash: get_str(v, "recovery_key_hash"),
        }
    }
}

#[derive(Clone, Debug)]
pub struct RefreshToken {
    pub token_id: String,
    pub family_id: String,
    pub identity_id: String,
    pub device_id: String,
    pub generation: u64,
    pub status: String, // ACTIVE | USED | REVOKED
    pub expires_at: i64,
}
impl RefreshToken {
    pub fn to_json(&self) -> Json {
        Json::obj(vec![
            ("token_id", s(&self.token_id)),
            ("family_id", s(&self.family_id)),
            ("identity_id", s(&self.identity_id)),
            ("device_id", s(&self.device_id)),
            ("generation", Json::Num(self.generation as i64)),
            ("status", s(&self.status)),
            ("expires_at", Json::Num(self.expires_at)),
        ])
    }
    pub fn from_json(v: &Json) -> Self {
        Self {
            token_id: get_str(v, "token_id"),
            family_id: get_str(v, "family_id"),
            identity_id: get_str(v, "identity_id"),
            device_id: get_str(v, "device_id"),
            generation: v.get_i64("generation").unwrap_or(0) as u64,
            status: get_str(v, "status"),
            expires_at: v.get_i64("expires_at").unwrap_or(0),
        }
    }
}

#[derive(Clone, Debug)]
pub struct DeviceAuthorization {
    pub device_code_hash: String,
    pub user_code: String,
    pub client_id: String,
    pub scopes: Vec<String>,
    pub status: String, // PENDING | APPROVED | CONSUMED | DENIED
    pub expires_at: i64,
    pub identity_id: String,
}
impl DeviceAuthorization {
    pub fn to_json(&self) -> Json {
        Json::obj(vec![
            ("device_code_hash", s(&self.device_code_hash)),
            ("user_code", s(&self.user_code)),
            ("client_id", s(&self.client_id)),
            ("scopes", slist(&self.scopes)),
            ("status", s(&self.status)),
            ("expires_at", Json::Num(self.expires_at)),
            ("identity_id", s(&self.identity_id)),
        ])
    }
    pub fn from_json(v: &Json) -> Self {
        Self {
            device_code_hash: get_str(v, "device_code_hash"),
            user_code: get_str(v, "user_code"),
            client_id: get_str(v, "client_id"),
            scopes: v.get("scopes").map(|x| x.str_list()).unwrap_or_default(),
            status: get_str(v, "status"),
            expires_at: v.get_i64("expires_at").unwrap_or(0),
            identity_id: get_str(v, "identity_id"),
        }
    }
}
#[derive(Clone, Debug)]
pub struct AuthorizationCode {
    pub code_hash: String,
    pub client_id: String,
    pub identity_id: String,
    pub redirect_uri: String,
    pub scope: String,
    pub code_challenge: String,
    pub status: String,
    pub expires_at: i64,
}
impl AuthorizationCode {
    pub fn to_json(&self) -> Json {
        Json::obj(vec![
            ("code_hash", s(&self.code_hash)),
            ("client_id", s(&self.client_id)),
            ("identity_id", s(&self.identity_id)),
            ("redirect_uri", s(&self.redirect_uri)),
            ("scope", s(&self.scope)),
            ("code_challenge", s(&self.code_challenge)),
            ("status", s(&self.status)),
            ("expires_at", Json::Num(self.expires_at)),
        ])
    }
    pub fn from_json(v: &Json) -> Self {
        Self {
            code_hash: get_str(v, "code_hash"),
            client_id: get_str(v, "client_id"),
            identity_id: get_str(v, "identity_id"),
            redirect_uri: get_str(v, "redirect_uri"),
            scope: get_str(v, "scope"),
            code_challenge: get_str(v, "code_challenge"),
            status: get_str(v, "status"),
            expires_at: v.get_i64("expires_at").unwrap_or(0),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Team {
    pub team_id: String,
    pub org_id: String,
    pub name: String,
}
impl Team {
    pub fn to_json(&self) -> Json {
        Json::obj(vec![
            ("team_id", s(&self.team_id)),
            ("org_id", s(&self.org_id)),
            ("name", s(&self.name)),
        ])
    }
    pub fn from_json(v: &Json) -> Self {
        Self {
            team_id: get_str(v, "team_id"),
            org_id: get_str(v, "org_id"),
            name: get_str(v, "name"),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Repo {
    pub repo_id: String,
    pub name: String,
    pub org_id: String,
    pub owner_subject: String,
    pub created_at: i64,
}
impl Repo {
    pub fn to_json(&self) -> Json {
        Json::obj(vec![
            ("repo_id", s(&self.repo_id)),
            ("name", s(&self.name)),
            ("org_id", s(&self.org_id)),
            ("owner_subject", s(&self.owner_subject)),
            ("created_at", Json::Num(self.created_at)),
        ])
    }
    pub fn from_json(v: &Json) -> Self {
        Self {
            repo_id: get_str(v, "repo_id"),
            name: get_str(v, "name"),
            org_id: get_str(v, "org_id"),
            owner_subject: get_str(v, "owner_subject"),
            created_at: v.get_i64("created_at").unwrap_or(0),
        }
    }
}

#[derive(Clone, Debug)]
pub struct BranchPolicy {
    pub repo_id: String,
    pub branch: String,
    pub required_approvals: u32,
    pub allowed_scopes: Vec<String>,
    pub policy_version: u32,
    pub require_cas: bool,
}
impl BranchPolicy {
    pub fn to_json(&self) -> Json {
        Json::obj(vec![
            ("repo_id", s(&self.repo_id)),
            ("branch", s(&self.branch)),
            (
                "required_approvals",
                Json::Num(self.required_approvals as i64),
            ),
            ("allowed_scopes", slist(&self.allowed_scopes)),
            ("policy_version", Json::Num(self.policy_version as i64)),
            ("require_cas", Json::Bool(self.require_cas)),
        ])
    }
    pub fn from_json(v: &Json) -> Self {
        Self {
            repo_id: get_str(v, "repo_id"),
            branch: get_str(v, "branch"),
            required_approvals: v.get_i64("required_approvals").unwrap_or(0) as u32,
            allowed_scopes: v
                .get("allowed_scopes")
                .map(|x| x.str_list())
                .unwrap_or_default(),
            policy_version: v.get_i64("policy_version").unwrap_or(1) as u32,
            require_cas: v.get_bool("require_cas").unwrap_or(true),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Approval {
    pub approval_id: String,
    pub repo_id: String,
    pub branch: String,
    pub revision: String,
    pub policy_version: u32,
    pub actor: String,
    pub expires_at: i64,
    pub state: String,
}
impl Approval {
    pub fn to_json(&self) -> Json {
        Json::obj(vec![
            ("approval_id", s(&self.approval_id)),
            ("repo_id", s(&self.repo_id)),
            ("branch", s(&self.branch)),
            ("revision", s(&self.revision)),
            ("policy_version", Json::Num(self.policy_version as i64)),
            ("actor", s(&self.actor)),
            ("expires_at", Json::Num(self.expires_at)),
            ("state", s(&self.state)),
        ])
    }
    pub fn from_json(v: &Json) -> Self {
        Self {
            approval_id: get_str(v, "approval_id"),
            repo_id: get_str(v, "repo_id"),
            branch: get_str(v, "branch"),
            revision: get_str(v, "revision"),
            policy_version: v.get_i64("policy_version").unwrap_or(0) as u32,
            actor: get_str(v, "actor"),
            expires_at: v.get_i64("expires_at").unwrap_or(0),
            state: get_str(v, "state"),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Capability {
    pub cap_id: String,
    pub token_hash: String,
    pub subject: String,
    pub repo_id: String,
    pub direction: String,
    pub objects: Vec<String>,
    pub max_bytes: u64,
    pub operation_id: String,
    pub issued_at: i64,
    pub expires_at: i64,
}
impl Capability {
    pub fn to_json(&self) -> Json {
        Json::obj(vec![
            ("cap_id", s(&self.cap_id)),
            ("token_hash", s(&self.token_hash)),
            ("subject", s(&self.subject)),
            ("repo_id", s(&self.repo_id)),
            ("direction", s(&self.direction)),
            ("objects", slist(&self.objects)),
            ("max_bytes", Json::Num(self.max_bytes as i64)),
            ("operation_id", s(&self.operation_id)),
            ("issued_at", Json::Num(self.issued_at)),
            ("expires_at", Json::Num(self.expires_at)),
        ])
    }
    pub fn from_json(v: &Json) -> Self {
        Self {
            cap_id: get_str(v, "cap_id"),
            token_hash: get_str(v, "token_hash"),
            subject: get_str(v, "subject"),
            repo_id: get_str(v, "repo_id"),
            direction: get_str(v, "direction"),
            objects: v.get("objects").map(|x| x.str_list()).unwrap_or_default(),
            max_bytes: v.get_i64("max_bytes").unwrap_or(0) as u64,
            operation_id: get_str(v, "operation_id"),
            issued_at: v.get_i64("issued_at").unwrap_or(0),
            expires_at: v.get_i64("expires_at").unwrap_or(0),
        }
    }
}

#[derive(Clone, Debug)]
pub struct FrameRecord {
    pub frame_id: String,
    pub sequence_no: u64,
    pub object_id: String,
    pub expected_hash: String,
    pub content_hash: String,
    pub length: u64,
    pub ack_received_bytes: u64,
    pub ack_state: String,
}
impl FrameRecord {
    pub fn to_json(&self) -> Json {
        Json::obj(vec![
            ("frame_id", s(&self.frame_id)),
            ("sequence_no", Json::Num(self.sequence_no as i64)),
            ("object_id", s(&self.object_id)),
            ("expected_hash", s(&self.expected_hash)),
            ("content_hash", s(&self.content_hash)),
            ("length", Json::Num(self.length as i64)),
            (
                "ack_received_bytes",
                Json::Num(self.ack_received_bytes as i64),
            ),
            ("ack_state", s(&self.ack_state)),
        ])
    }
    pub fn from_json(frame_id: &str, v: &Json) -> Self {
        Self {
            frame_id: v.get_str("frame_id").unwrap_or(frame_id).to_string(),
            sequence_no: v.get_i64("sequence_no").unwrap_or(0) as u64,
            object_id: get_str(v, "object_id"),
            expected_hash: get_str(v, "expected_hash"),
            content_hash: get_str(v, "content_hash"),
            length: v.get_i64("length").unwrap_or(0) as u64,
            ack_received_bytes: v.get_i64("ack_received_bytes").unwrap_or(0) as u64,
            ack_state: get_str(v, "ack_state"),
        }
    }
}

#[derive(Clone, Debug)]
pub struct TransferSession {
    pub session_id: String,
    pub cap_id: String,
    pub subject: String,
    pub repo_id: String,
    pub state: String,
    pub window: u64,
    pub total_bytes: u64,
    pub received_bytes: u64,
    pub frame_ids: BTreeMap<String, u64>,
    pub frames: BTreeMap<String, FrameRecord>,
    pub objects_verified: BTreeMap<String, String>,
}
impl TransferSession {
    pub fn to_json(&self) -> Json {
        Json::obj(vec![
            ("session_id", s(&self.session_id)),
            ("cap_id", s(&self.cap_id)),
            ("subject", s(&self.subject)),
            ("repo_id", s(&self.repo_id)),
            ("state", s(&self.state)),
            ("window", Json::Num(self.window as i64)),
            ("total_bytes", Json::Num(self.total_bytes as i64)),
            ("received_bytes", Json::Num(self.received_bytes as i64)),
            (
                "frame_ids",
                Json::Obj(
                    self.frame_ids
                        .iter()
                        .map(|(k, v)| (k.clone(), Json::Num(*v as i64)))
                        .collect(),
                ),
            ),
            (
                "frames",
                Json::Obj(
                    self.frames
                        .iter()
                        .map(|(k, v)| (k.clone(), v.to_json()))
                        .collect(),
                ),
            ),
            (
                "objects_verified",
                Json::Obj(
                    self.objects_verified
                        .iter()
                        .map(|(k, v)| (k.clone(), s(v)))
                        .collect(),
                ),
            ),
        ])
    }
    pub fn from_json(v: &Json) -> Self {
        let frame_ids = match v.get("frame_ids") {
            Some(Json::Obj(o)) => o
                .iter()
                .filter_map(|(k, x)| x.as_i64().map(|n| (k.clone(), n as u64)))
                .collect(),
            _ => BTreeMap::new(),
        };
        let frames = match v.get("frames") {
            Some(Json::Obj(o)) => o
                .iter()
                .map(|(k, x)| (k.clone(), FrameRecord::from_json(k, x)))
                .collect(),
            _ => BTreeMap::new(),
        };
        let objects_verified = match v.get("objects_verified") {
            Some(Json::Obj(o)) => o
                .iter()
                .filter_map(|(k, x)| x.as_str().map(|s| (k.clone(), s.to_string())))
                .collect(),
            _ => BTreeMap::new(),
        };
        Self {
            session_id: get_str(v, "session_id"),
            cap_id: get_str(v, "cap_id"),
            subject: get_str(v, "subject"),
            repo_id: get_str(v, "repo_id"),
            state: get_str(v, "state"),
            window: v.get_i64("window").unwrap_or(8) as u64,
            total_bytes: v.get_i64("total_bytes").unwrap_or(0) as u64,
            received_bytes: v.get_i64("received_bytes").unwrap_or(0) as u64,
            frame_ids,
            frames,
            objects_verified,
        }
    }
}

#[derive(Clone, Debug)]
pub struct EventRec {
    pub seq: u64,
    pub event_id: String,
    pub event_type: String,
    pub operation_id: String,
    pub repo_id: Option<String>,
    pub session_id: Option<String>,
    pub timestamp: i64,
    pub payload: Json,
}
impl EventRec {
    pub fn to_json(&self) -> Json {
        Json::obj(vec![
            ("seq", Json::Num(self.seq as i64)),
            ("event_id", s(&self.event_id)),
            ("event_type", s(&self.event_type)),
            ("operation_id", s(&self.operation_id)),
            (
                "repo_id",
                self.repo_id.clone().map(Json::Str).unwrap_or(Json::Null),
            ),
            (
                "session_id",
                self.session_id.clone().map(Json::Str).unwrap_or(Json::Null),
            ),
            ("timestamp", Json::Num(self.timestamp)),
            ("payload", self.payload.clone()),
        ])
    }
    pub fn from_json(v: &Json) -> Self {
        Self {
            seq: v.get_i64("seq").unwrap_or(0) as u64,
            event_id: get_str(v, "event_id"),
            event_type: get_str(v, "event_type"),
            operation_id: get_str(v, "operation_id"),
            repo_id: v.get_str("repo_id").map(str::to_string),
            session_id: v.get_str("session_id").map(str::to_string),
            timestamp: v.get_i64("timestamp").unwrap_or(0),
            payload: v.get("payload").cloned().unwrap_or(Json::Null),
        }
    }
    /// SSE wire representation with stable id/type/sequence/operation.
    pub fn sse(&self) -> String {
        format!(
            "id: {}\nevent: {}\ndata: {}\n\n",
            self.event_id,
            self.event_type,
            self.to_json().dump()
        )
    }
}

#[derive(Clone, Debug)]
pub struct AuditRecord {
    pub seq: u64,
    pub timestamp: i64,
    pub actor: String,
    pub actor_kind: String,
    pub device_id: String,
    pub operation: String,
    pub resource: String,
    pub policy_version: Option<u32>,
    pub result: String,
    pub trace_id: String,
    pub prev_hash: String,
    pub hash: String,
}
impl AuditRecord {
    pub fn to_json(&self) -> Json {
        Json::obj(vec![
            ("seq", Json::Num(self.seq as i64)),
            ("timestamp", Json::Num(self.timestamp)),
            ("actor", s(&self.actor)),
            ("actor_kind", s(&self.actor_kind)),
            ("device_id", s(&self.device_id)),
            ("operation", s(&self.operation)),
            ("resource", s(&self.resource)),
            (
                "policy_version",
                self.policy_version
                    .map(|v| Json::Num(v as i64))
                    .unwrap_or(Json::Null),
            ),
            ("result", s(&self.result)),
            ("trace_id", s(&self.trace_id)),
            ("prev_hash", s(&self.prev_hash)),
            ("hash", s(&self.hash)),
        ])
    }
    pub fn from_json(v: &Json) -> Self {
        Self {
            seq: v.get_i64("seq").unwrap_or(0) as u64,
            timestamp: v.get_i64("timestamp").unwrap_or(0),
            actor: get_str(v, "actor"),
            actor_kind: get_str(v, "actor_kind"),
            device_id: get_str(v, "device_id"),
            operation: get_str(v, "operation"),
            resource: get_str(v, "resource"),
            policy_version: v.get_i64("policy_version").map(|n| n as u32),
            result: get_str(v, "result"),
            trace_id: get_str(v, "trace_id"),
            prev_hash: get_str(v, "prev_hash"),
            hash: get_str(v, "hash"),
        }
    }
    pub fn canonical(&self) -> String {
        format!(
            "{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
            self.prev_hash,
            self.seq,
            self.timestamp,
            self.actor,
            self.actor_kind,
            self.device_id,
            self.operation,
            self.resource,
            self.policy_version
                .map(|v| v.to_string())
                .unwrap_or_default(),
            self.result,
            self.trace_id
        )
    }
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(out, "{b:02x}");
    }
    out
}
