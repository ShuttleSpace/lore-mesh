//! V0.1 built-in resolver/validator runtime. Third-party installation is
//! deliberately not implemented in this phase.
use lo_extension_api::*;
use std::collections::BTreeMap;

pub struct BuiltinResolver;
pub struct BuiltinValidator;

impl Resolver for BuiltinResolver {
    fn id(&self) -> &str {
        "builtin.whole-version.v1"
    }
    fn trust_tier(&self) -> TrustTier {
        TrustTier::Builtin
    }
    fn resolve(&self, input: &ResolveInput) -> Result<Vec<Candidate>, String> {
        let mut out = Vec::new();
        if let Some(bytes) = &input.ours_bytes {
            out.push(candidate(
                "ours",
                &input.ours_revision,
                &input.path,
                bytes.clone(),
                &input.asset_group_members,
                true,
            ));
        }
        if let Some(bytes) = &input.theirs_bytes {
            out.push(candidate(
                "theirs",
                &input.theirs_revision,
                &input.path,
                bytes.clone(),
                &input.asset_group_members,
                true,
            ));
        }
        if !input.binary && !input.asset_group_members.is_empty() {
            // Asset group whole-side candidates were emitted above; mixed member
            // choices are only proposed by trusted resolvers/validators.
            return Ok(out);
        }
        if out.is_empty() && !input.binary {
            if let Some(bytes) = &input.base_bytes {
                out.push(candidate(
                    "base",
                    &input.base_revision,
                    &input.path,
                    bytes.clone(),
                    &[],
                    false,
                ));
            }
        }
        Ok(out)
    }
}

fn candidate(
    id: &str,
    rev: &str,
    path: &str,
    bytes: Vec<u8>,
    members: &[String],
    whole: bool,
) -> Candidate {
    let hash = simple_hash(&bytes);
    Candidate {
        id: id.to_string(),
        label: format!("{id} complete version"),
        source_revision: rev.to_string(),
        source_path: path.to_string(),
        content_hash: hash,
        bytes, // placeholder hash replaced by caller? keep deterministic
        asset_group_choices: members
            .iter()
            .map(|m| (m.clone(), id.to_string()))
            .collect::<BTreeMap<_, _>>(),
        whole_version: whole,
    }
}

fn simple_hash(bytes: &[u8]) -> String {
    // Stable non-cryptographic ID for candidate metadata; merge-core recomputes
    // actual SHA-256 when storing validation evidence.
    let mut h: u64 = 0xcbf29ce484222325;
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    format!("{h:016x}")
}

impl Validator for BuiltinValidator {
    fn id(&self) -> &str {
        "builtin.asset-group.v1"
    }
    fn version(&self) -> &str {
        "1"
    }
    fn trust_tier(&self) -> TrustTier {
        TrustTier::Builtin
    }
    fn validate(&self, input: &ValidationInput) -> Result<ValidationReport, String> {
        let mut reasons = Vec::new();
        if input.candidate.bytes.is_empty() && !input.mixed_asset_choice {
            reasons.push("candidate content is empty".to_string());
        }
        if input.mixed_asset_choice {
            if !input.candidate.whole_version {
                reasons.push(
                    "mixed asset choice must still carry complete member mapping".to_string(),
                );
            }
            if input.approvals.is_empty() {
                reasons.push("explicit approval required for mixed asset choice".to_string());
            }
        }
        let ok = reasons.is_empty();
        Ok(ValidationReport {
            validator_id: self.id().to_string(),
            validator_version: self.version().to_string(),
            policy_hash: input.policy_hash.clone(),
            ok,
            reasons,
        })
    }
}

pub struct ExtensionRuntime;
impl ExtensionRuntime {
    pub fn resolver() -> BuiltinResolver {
        BuiltinResolver
    }
    pub fn validator() -> BuiltinValidator {
        BuiltinValidator
    }
    pub fn install_third_party(_plugin_id: &str, _digest: &str) -> Result<(), String> {
        Err("automatic third-party installation is disabled in V0.1".to_string())
    }
}
