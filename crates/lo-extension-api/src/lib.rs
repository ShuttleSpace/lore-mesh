//! Extension boundary: Resolvers only produce candidates and Validators only
//! validate; neither can accept, authorize, or publish a change.
use std::collections::BTreeMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrustTier {
    Builtin,
    Trusted,
    Untrusted,
}

impl TrustTier {
    pub fn as_str(&self) -> &'static str {
        match self {
            TrustTier::Builtin => "builtin",
            TrustTier::Trusted => "trusted",
            TrustTier::Untrusted => "untrusted",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub id: String,
    pub label: String,
    pub source_revision: String,
    pub source_path: String,
    pub content_hash: String,
    pub bytes: Vec<u8>,
    pub asset_group_choices: BTreeMap<String, String>,
    pub whole_version: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolveInput {
    pub path: String,
    pub base_revision: String,
    pub ours_revision: String,
    pub theirs_revision: String,
    pub base_bytes: Option<Vec<u8>>,
    pub ours_bytes: Option<Vec<u8>>,
    pub theirs_bytes: Option<Vec<u8>>,
    pub binary: bool,
    pub asset_group_members: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidationInput {
    pub candidate: Candidate,
    pub policy_hash: String,
    pub config: String,
    pub mixed_asset_choice: bool,
    pub approvals: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidationReport {
    pub validator_id: String,
    pub validator_version: String,
    pub policy_hash: String,
    pub ok: bool,
    pub reasons: Vec<String>,
}

pub trait Resolver {
    fn id(&self) -> &str;
    fn trust_tier(&self) -> TrustTier {
        TrustTier::Builtin
    }
    fn resolve(&self, input: &ResolveInput) -> Result<Vec<Candidate>, String>;
}

pub trait Validator {
    fn id(&self) -> &str;
    fn version(&self) -> &str;
    fn trust_tier(&self) -> TrustTier {
        TrustTier::Builtin
    }
    fn validate(&self, input: &ValidationInput) -> Result<ValidationReport, String>;
}
