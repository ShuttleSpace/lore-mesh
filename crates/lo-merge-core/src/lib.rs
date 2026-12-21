//! Resumable conflict resolution sessions with versioned decisions and explicit
//! separation between validation, acceptance, authorization and publication.
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use lo_diff_core::{AssetMember, Conflict, ConflictKind, Entry};
use lo_extension_api::*;
use lo_extension_runtime::{BuiltinResolver, BuiltinValidator, ExtensionRuntime};
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionError {
    NotFound(String),
    VersionConflict { expected: u64, actual: u64 },
    ValidationRequired,
    ValidatorUntrusted,
    ValidatorVersionMismatch,
    ApprovalRequired,
    ApprovalExpired,
    ApprovalMismatch,
    AuthorizationRequired,
    AlreadyPublished,
    PublishRequired,
    Invalid(String),
}
impl std::fmt::Display for SessionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SessionError::NotFound(s) => write!(f, "not found: {s}"),
            SessionError::VersionConflict { expected, actual } => {
                write!(f, "version conflict: expected {expected}, actual {actual}")
            }
            SessionError::ValidationRequired => write!(f, "candidate validation is required"),
            SessionError::ValidatorUntrusted => write!(f, "validator is not trusted"),
            SessionError::ValidatorVersionMismatch => {
                write!(f, "validator version does not match session policy")
            }
            SessionError::ApprovalRequired => write!(f, "explicit approval is required"),
            SessionError::ApprovalExpired => write!(f, "approval has expired"),
            SessionError::ApprovalMismatch => write!(
                f,
                "approval does not bind this revision/ref/policy/candidate"
            ),
            SessionError::AuthorizationRequired => write!(
                f,
                "candidate must be accepted and authorized before publish"
            ),
            SessionError::AlreadyPublished => write!(f, "session already published"),
            SessionError::PublishRequired => write!(f, "publish plan has not been built"),
            SessionError::Invalid(s) => write!(f, "invalid: {s}"),
        }
    }
}
impl std::error::Error for SessionError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionState {
    Open,
    Accepted,
    Authorized,
    PublishPlanned,
    Published,
}
impl SessionState {
    fn as_str(&self) -> &'static str {
        match self {
            SessionState::Open => "open",
            SessionState::Accepted => "accepted",
            SessionState::Authorized => "authorized",
            SessionState::PublishPlanned => "publish_planned",
            SessionState::Published => "published",
        }
    }
    fn parse(s: &str) -> Self {
        match s {
            "accepted" => Self::Accepted,
            "authorized" => Self::Authorized,
            "publish_planned" => Self::PublishPlanned,
            "published" => Self::Published,
            _ => Self::Open,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CandidateRecord {
    pub candidate: Candidate,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidationRecord {
    pub candidate_id: String,
    pub report: ValidationReport,
    pub trusted: bool,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecisionRecord {
    pub expected_version: u64,
    pub version: u64,
    pub candidate_id: String,
    pub actor: String,
    pub accepted: bool,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Approval {
    pub approval_id: String,
    pub approver: String,
    pub candidate_id: String,
    pub content_hash: String,
    pub policy_hash: String,
    pub validator_version: String,
    pub expires_at_seq: u64,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublishPlan {
    pub session_id: String,
    pub path: String,
    pub candidate_id: String,
    pub content_hash: String,
    pub source_revision: String,
    pub policy_hash: String,
    pub validator_version: String,
    pub approval_id: String,
    pub session_version: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConflictSession {
    pub schema_version: String,
    pub session_id: String,
    pub version: u64,
    pub state: SessionState,
    pub conflict: Conflict,
    pub policy_hash: String,
    pub validator_version: String,
    pub config: String,
    pub candidates: Vec<CandidateRecord>,
    pub validations: Vec<ValidationRecord>,
    pub decisions: Vec<DecisionRecord>,
    pub approvals: Vec<Approval>,
    pub publish_plan: Option<PublishPlan>,
    pub published_ref: Option<String>,
    pub clock_seq: u64,
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    format!("{:x}", h.finalize())
}
fn entry_bytes(e: &Entry) -> Option<Vec<u8>> {
    match e {
        Entry::File { bytes, .. } => Some(bytes.clone()),
        Entry::AssetGroup { members } => {
            let mut out = Vec::new();
            for m in members {
                out.extend_from_slice(m.name.as_bytes());
                out.push(0);
                out.extend_from_slice(&m.bytes);
                out.push(0);
            }
            Some(out)
        }
        _ => None,
    }
}
fn asset_members(e: &Entry) -> Vec<String> {
    match e {
        Entry::AssetGroup { members } => members.iter().map(|m| m.name.clone()).collect(),
        _ => Vec::new(),
    }
}

impl ConflictSession {
    pub fn open(
        session_id: &str,
        conflict: Conflict,
        policy_hash: &str,
        validator_version: &str,
        config: &str,
    ) -> Result<Self, SessionError> {
        if policy_hash.is_empty() || validator_version.is_empty() {
            return Err(SessionError::Invalid(
                "policy_hash and validator_version are required".into(),
            ));
        }
        let resolver = BuiltinResolver;
        let mut candidates = Vec::new();
        let members = asset_members(&conflict.ours);
        let input = ResolveInput {
            path: conflict.path.clone(),
            base_revision: "base".to_string(),
            ours_revision: "ours".to_string(),
            theirs_revision: "theirs".to_string(),
            base_bytes: entry_bytes(&conflict.base),
            ours_bytes: entry_bytes(&conflict.ours),
            theirs_bytes: entry_bytes(&conflict.theirs),
            binary: conflict.binary,
            asset_group_members: members,
        };
        for mut c in resolver.resolve(&input).map_err(SessionError::Invalid)? {
            c.content_hash = sha256_hex(&c.bytes);
            candidates.push(CandidateRecord { candidate: c });
        }
        if conflict.kind == ConflictKind::AssetGroup {
            // no synthesized mixed candidate exists by default; mixed resolution
            // may only be added through trusted validator plus approval path.
            for rec in &mut candidates {
                if let Entry::AssetGroup { members } = &conflict.ours {
                    for m in members {
                        if rec.candidate.id == "ours" {
                            rec.candidate
                                .asset_group_choices
                                .insert(m.name.clone(), "ours".into());
                        }
                    }
                }
                if let Entry::AssetGroup { members } = &conflict.theirs {
                    for m in members {
                        if rec.candidate.id == "theirs" {
                            rec.candidate
                                .asset_group_choices
                                .insert(m.name.clone(), "theirs".into());
                        }
                    }
                }
            }
        }
        Ok(Self {
            schema_version: "1.0".into(),
            session_id: session_id.to_string(),
            version: 1,
            state: SessionState::Open,
            conflict,
            policy_hash: policy_hash.to_string(),
            validator_version: validator_version.to_string(),
            config: config.to_string(),
            candidates,
            validations: Vec::new(),
            decisions: Vec::new(),
            approvals: Vec::new(),
            publish_plan: None,
            published_ref: None,
            clock_seq: 1,
        })
    }

    fn require_version(&self, expected: u64) -> Result<(), SessionError> {
        if self.version != expected {
            Err(SessionError::VersionConflict {
                expected,
                actual: self.version,
            })
        } else {
            Ok(())
        }
    }
    fn bump(&mut self) {
        self.version += 1;
        self.clock_seq += 1;
    }
    pub fn candidate(&self, id: &str) -> Option<&CandidateRecord> {
        self.candidates.iter().find(|c| c.candidate.id == id)
    }

    /// A trusted resolver may propose a mixed asset candidate. Untrusted
    /// resolvers are rejected; proposal alone never accepts/publishes.
    pub fn add_candidate(
        &mut self,
        candidate: Candidate,
        resolver_trust: TrustTier,
        expected_version: u64,
    ) -> Result<(), SessionError> {
        self.require_version(expected_version)?;
        if !matches!(resolver_trust, TrustTier::Builtin | TrustTier::Trusted) {
            return Err(SessionError::ValidatorUntrusted);
        }
        if candidate.id.is_empty() || candidate.source_revision.is_empty() {
            return Err(SessionError::Invalid(
                "candidate id and source_revision are required".into(),
            ));
        }
        if !candidate.asset_group_choices.is_empty() && candidate.bytes.len() > 64 * 1024 * 1024 {
            return Err(SessionError::Invalid(
                "candidate exceeds resource limit".into(),
            ));
        }
        let mut c = candidate;
        c.content_hash = sha256_hex(&c.bytes);
        self.candidates.push(CandidateRecord { candidate: c });
        self.bump();
        Ok(())
    }

    pub fn validate_candidate(
        &mut self,
        candidate_id: &str,
        validator: &dyn Validator,
        explicit_approval_ids: &[String],
        expected_version: u64,
    ) -> Result<ValidationReport, SessionError> {
        self.require_version(expected_version)?;
        let cand = self
            .candidate(candidate_id)
            .ok_or_else(|| SessionError::NotFound(candidate_id.into()))?
            .candidate
            .clone();
        if validator.version() != self.validator_version {
            return Err(SessionError::ValidatorVersionMismatch);
        }
        let trusted = matches!(
            validator.trust_tier(),
            TrustTier::Builtin | TrustTier::Trusted
        );
        if !trusted {
            return Err(SessionError::ValidatorUntrusted);
        }
        let mixed = self.conflict.kind == ConflictKind::AssetGroup && {
            let values: Vec<&String> = cand.asset_group_choices.values().collect();
            values.len() > 1 && values.iter().any(|v| *v != values[0])
        };
        if mixed && explicit_approval_ids.is_empty() {
            return Err(SessionError::ApprovalRequired);
        }
        let report = validator
            .validate(&ValidationInput {
                candidate: cand,
                policy_hash: self.policy_hash.clone(),
                config: self.config.clone(),
                mixed_asset_choice: mixed,
                approvals: explicit_approval_ids.to_vec(),
            })
            .map_err(SessionError::Invalid)?;
        if report.policy_hash != self.policy_hash {
            return Err(SessionError::Invalid(
                "validator returned mismatched policy hash".into(),
            ));
        }
        self.validations.push(ValidationRecord {
            candidate_id: candidate_id.to_string(),
            report: report.clone(),
            trusted,
        });
        self.bump();
        Ok(report)
    }

    pub fn accept_candidate(
        &mut self,
        candidate_id: &str,
        actor: &str,
        expected_version: u64,
    ) -> Result<(), SessionError> {
        self.require_version(expected_version)?;
        if actor.trim().is_empty() {
            return Err(SessionError::AuthorizationRequired);
        }
        if self.candidate(candidate_id).is_none() {
            return Err(SessionError::NotFound(candidate_id.into()));
        }
        let valid = self.validations.iter().any(|v| {
            v.candidate_id == candidate_id
                && v.trusted
                && v.report.ok
                && v.report.policy_hash == self.policy_hash
                && v.report.validator_version == self.validator_version
        });
        if !valid {
            return Err(SessionError::ValidationRequired);
        }
        if self.conflict.binary {
            let c = &self.candidate(candidate_id).unwrap().candidate;
            if !c.whole_version {
                return Err(SessionError::Invalid(
                    "binary conflicts require a complete version candidate".into(),
                ));
            }
        }
        let new_ver = self.version + 1;
        self.decisions.push(DecisionRecord {
            expected_version,
            version: new_ver,
            candidate_id: candidate_id.into(),
            actor: actor.into(),
            accepted: true,
        });
        self.version = new_ver;
        self.clock_seq += 1;
        self.state = SessionState::Accepted;
        Ok(())
    }

    pub fn authorize(
        &mut self,
        candidate_id: &str,
        approver: &str,
        approval_id: &str,
        ttl_seq: u64,
        expected_version: u64,
    ) -> Result<Approval, SessionError> {
        self.require_version(expected_version)?;
        if approver.trim().is_empty() || approval_id.trim().is_empty() {
            return Err(SessionError::ApprovalRequired);
        }
        if matches!(self.state, SessionState::Published) {
            return Err(SessionError::AlreadyPublished);
        }
        let accepted = self
            .decisions
            .last()
            .map(|d| d.candidate_id == candidate_id && d.accepted)
            .unwrap_or(false);
        if !accepted {
            return Err(SessionError::AuthorizationRequired);
        }
        let valid = self
            .validations
            .iter()
            .any(|v| v.candidate_id == candidate_id && v.trusted && v.report.ok);
        if !valid {
            return Err(SessionError::ValidationRequired);
        }
        let cand = self.candidate(candidate_id).unwrap().candidate.clone();
        let approval = Approval {
            approval_id: approval_id.into(),
            approver: approver.into(),
            candidate_id: candidate_id.into(),
            content_hash: cand.content_hash.clone(),
            policy_hash: self.policy_hash.clone(),
            validator_version: self.validator_version.clone(),
            expires_at_seq: self.clock_seq + ttl_seq,
        };
        self.approvals.push(approval.clone());
        self.bump();
        self.state = SessionState::Authorized;
        Ok(approval)
    }

    fn valid_approval(&self, candidate_id: &str) -> Result<Approval, SessionError> {
        let cand = self
            .candidate(candidate_id)
            .ok_or_else(|| SessionError::NotFound(candidate_id.into()))?
            .candidate
            .clone();
        let some = self
            .approvals
            .iter()
            .rev()
            .find(|a| a.candidate_id == candidate_id);
        let a = some.ok_or(SessionError::ApprovalRequired)?;
        if a.expires_at_seq <= self.clock_seq {
            return Err(SessionError::ApprovalExpired);
        }
        if a.content_hash != cand.content_hash
            || a.policy_hash != self.policy_hash
            || a.validator_version != self.validator_version
        {
            return Err(SessionError::ApprovalMismatch);
        }
        Ok(a.clone())
    }

    /// Build a host publish plan only after independent acceptance + valid
    /// approval. Building never mutates a Lore ref or publishes anything.
    pub fn build_publish_plan(
        &mut self,
        candidate_id: &str,
        expected_version: u64,
    ) -> Result<PublishPlan, SessionError> {
        self.require_version(expected_version)?;
        if matches!(self.state, SessionState::Published) {
            return Err(SessionError::AlreadyPublished);
        }
        let accepted = self
            .decisions
            .last()
            .map(|d| d.candidate_id == candidate_id && d.accepted)
            .unwrap_or(false);
        if !accepted {
            return Err(SessionError::AuthorizationRequired);
        }
        let valid = self
            .validations
            .iter()
            .any(|v| v.candidate_id == candidate_id && v.trusted && v.report.ok);
        if !valid {
            return Err(SessionError::ValidationRequired);
        }
        let approval = self.valid_approval(candidate_id)?;
        let cand = self.candidate(candidate_id).unwrap().candidate.clone();
        let plan = PublishPlan {
            session_id: self.session_id.clone(),
            path: self.conflict.path.clone(),
            candidate_id: candidate_id.into(),
            content_hash: cand.content_hash,
            source_revision: cand.source_revision,
            policy_hash: self.policy_hash.clone(),
            validator_version: self.validator_version.clone(),
            approval_id: approval.approval_id,
            session_version: self.version,
        };
        self.publish_plan = Some(plan.clone());
        self.bump();
        self.state = SessionState::PublishPlanned;
        Ok(plan)
    }

    /// Host confirms the CAS publish result after build_publish_plan. This is a
    /// separate step so a conflict session never writes Lore state itself.
    pub fn mark_published(
        &mut self,
        published_ref: &str,
        expected_version: u64,
    ) -> Result<(), SessionError> {
        self.require_version(expected_version)?;
        if self.publish_plan.is_none() {
            return Err(SessionError::PublishRequired);
        }
        if matches!(self.state, SessionState::Published) {
            return Err(SessionError::AlreadyPublished);
        }
        self.published_ref = Some(published_ref.into());
        self.bump();
        self.state = SessionState::Published;
        Ok(())
    }

    pub fn bump_clock(&mut self) {
        self.clock_seq += 1;
    }

    // --- durable record format (line-oriented, hex-encoded payloads) ---
    pub fn save(&self, path: &Path) -> Result<(), SessionError> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| SessionError::Invalid(e.to_string()))?;
        }
        let mut lines = vec![
            "schema\t1".to_string(),
            format!(
                "session\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                esc(&self.session_id),
                self.version,
                self.state.as_str(),
                esc(&self.policy_hash),
                esc(&self.validator_version),
                esc(&self.config),
                self.clock_seq
            ),
            format!(
                "conflict\t{}\t{}\t{}\t{}\t{}\t{}",
                self.conflict.kind.as_str(),
                esc(&self.conflict.path),
                self.conflict.binary,
                enc_entry(&self.conflict.base),
                enc_entry(&self.conflict.ours),
                enc_entry(&self.conflict.theirs)
            ),
            format!(
                "published\t{}",
                self.published_ref.as_deref().map(esc).unwrap_or_default()
            ),
        ];
        for c in &self.candidates {
            let choices = c
                .candidate
                .asset_group_choices
                .iter()
                .map(|(k, v)| format!("{}:{}", esc(k), esc(v)))
                .collect::<Vec<_>>()
                .join(",");
            lines.push(format!(
                "candidate\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                esc(&c.candidate.id),
                esc(&c.candidate.label),
                esc(&c.candidate.source_revision),
                esc(&c.candidate.source_path),
                c.candidate.content_hash,
                hex(&c.candidate.bytes),
                c.candidate.whole_version,
                choices
            ));
        }
        for v in &self.validations {
            lines.push(format!(
                "validation\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                esc(&v.candidate_id),
                esc(&v.report.validator_id),
                esc(&v.report.validator_version),
                esc(&v.report.policy_hash),
                v.report.ok,
                v.trusted,
                esc(&v.report.reasons.join("|"))
            ));
        }
        for d in &self.decisions {
            lines.push(format!(
                "decision\t{}\t{}\t{}\t{}\t{}",
                d.expected_version,
                d.version,
                esc(&d.candidate_id),
                esc(&d.actor),
                d.accepted
            ));
        }
        for a in &self.approvals {
            lines.push(format!(
                "approval\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                esc(&a.approval_id),
                esc(&a.approver),
                esc(&a.candidate_id),
                a.content_hash,
                esc(&a.policy_hash),
                esc(&a.validator_version),
                a.expires_at_seq
            ));
        }
        if let Some(p) = &self.publish_plan {
            lines.push(format!(
                "plan\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}",
                esc(&p.session_id),
                esc(&p.path),
                esc(&p.candidate_id),
                esc(&p.content_hash),
                esc(&p.source_revision),
                esc(&p.policy_hash),
                esc(&p.validator_version),
                esc(&p.approval_id),
                p.session_version
            ));
        }
        fs::write(path, lines.join("\n") + "\n").map_err(|e| SessionError::Invalid(e.to_string()))
    }

    pub fn load(path: &Path) -> Result<Self, SessionError> {
        let text = fs::read_to_string(path).map_err(|e| SessionError::Invalid(e.to_string()))?;
        let mut session: Option<Self> = None;
        let mut published: Option<String> = None;
        for line in text.lines() {
            let p: Vec<&str> = line.split('\t').collect();
            match p.first().copied() {
                Some("session") => {
                    if p.len() < 8 {
                        return Err(SessionError::Invalid("truncated session line".into()));
                    }
                    let state = SessionState::parse(p[3]);
                    let conflict = Conflict {
                        path: String::new(),
                        kind: ConflictKind::Content,
                        base: Entry::Deleted,
                        ours: Entry::Deleted,
                        theirs: Entry::Deleted,
                        binary: false,
                    };
                    session = Some(ConflictSession {
                        schema_version: "1.0".into(),
                        session_id: unesc(p[1]),
                        version: p[2]
                            .parse()
                            .map_err(|_| SessionError::Invalid("bad version".into()))?,
                        state,
                        conflict,
                        policy_hash: unesc(p[4]),
                        validator_version: unesc(p[5]),
                        config: unesc(p[6]),
                        candidates: vec![],
                        validations: vec![],
                        decisions: vec![],
                        approvals: vec![],
                        publish_plan: None,
                        published_ref: None,
                        clock_seq: p[7].parse().unwrap_or(1),
                    });
                }
                Some("conflict") => {
                    let s = session
                        .as_mut()
                        .ok_or_else(|| SessionError::Invalid("conflict before session".into()))?;
                    if p.len() < 7 {
                        return Err(SessionError::Invalid("truncated conflict line".into()));
                    }
                    s.conflict = Conflict {
                        kind: parse_kind(p[1]),
                        path: unesc(p[2]),
                        binary: p[3] == "true",
                        base: dec_entry(p[4])?,
                        ours: dec_entry(p[5])?,
                        theirs: dec_entry(p[6])?,
                    };
                }
                Some("published") => {
                    published = Some(if p.len() > 1 {
                        unesc(p[1])
                    } else {
                        String::new()
                    });
                }
                Some("candidate") => {
                    let s = session.as_mut().unwrap();
                    if p.len() < 9 {
                        return Err(SessionError::Invalid("truncated candidate line".into()));
                    }
                    let choices = parse_choices(p[8]);
                    s.candidates.push(CandidateRecord {
                        candidate: Candidate {
                            id: unesc(p[1]),
                            label: unesc(p[2]),
                            source_revision: unesc(p[3]),
                            source_path: unesc(p[4]),
                            content_hash: p[5].to_string(),
                            bytes: dehex(p[6])?,
                            asset_group_choices: choices,
                            whole_version: p[7] == "true",
                        },
                    });
                }
                Some("validation") => {
                    let s = session.as_mut().unwrap();
                    if p.len() < 8 {
                        return Err(SessionError::Invalid("truncated validation line".into()));
                    }
                    s.validations.push(ValidationRecord {
                        candidate_id: unesc(p[1]),
                        trusted: p[6] == "true",
                        report: ValidationReport {
                            validator_id: unesc(p[2]),
                            validator_version: unesc(p[3]),
                            policy_hash: unesc(p[4]),
                            ok: p[5] == "true",
                            reasons: if p[7].is_empty() {
                                vec![]
                            } else {
                                p[7].split('|').map(unesc).collect()
                            },
                        },
                    });
                }
                Some("decision") => {
                    let s = session.as_mut().unwrap();
                    if p.len() < 6 {
                        return Err(SessionError::Invalid("truncated decision line".into()));
                    }
                    s.decisions.push(DecisionRecord {
                        expected_version: p[1]
                            .parse()
                            .map_err(|_| SessionError::Invalid("bad decision expected".into()))?,
                        version: p[2]
                            .parse()
                            .map_err(|_| SessionError::Invalid("bad decision version".into()))?,
                        candidate_id: unesc(p[3]),
                        actor: unesc(p[4]),
                        accepted: p[5] == "true",
                    });
                }
                Some("approval") => {
                    let s = session.as_mut().unwrap();
                    if p.len() < 8 {
                        return Err(SessionError::Invalid("truncated approval line".into()));
                    }
                    s.approvals.push(Approval {
                        approval_id: unesc(p[1]),
                        approver: unesc(p[2]),
                        candidate_id: unesc(p[3]),
                        content_hash: p[4].to_string(),
                        policy_hash: unesc(p[5]),
                        validator_version: unesc(p[6]),
                        expires_at_seq: p[7]
                            .parse()
                            .map_err(|_| SessionError::Invalid("bad approval expiry".into()))?,
                    });
                }
                Some("plan") => {
                    let s = session.as_mut().unwrap();
                    if p.len() < 10 {
                        return Err(SessionError::Invalid("truncated plan line".into()));
                    }
                    s.publish_plan = Some(PublishPlan {
                        session_id: unesc(p[1]),
                        path: unesc(p[2]),
                        candidate_id: unesc(p[3]),
                        content_hash: p[4].into(),
                        source_revision: unesc(p[5]),
                        policy_hash: unesc(p[6]),
                        validator_version: unesc(p[7]),
                        approval_id: unesc(p[8]),
                        session_version: p[9]
                            .parse()
                            .map_err(|_| SessionError::Invalid("bad plan version".into()))?,
                    });
                }
                Some("schema") | None => {}
                Some(other) => {
                    return Err(SessionError::Invalid(format!("unknown record {other}")))
                }
            }
        }
        let mut s =
            session.ok_or_else(|| SessionError::Invalid("missing session record".into()))?;
        if let Some(pubref) = published {
            if !pubref.is_empty() {
                s.published_ref = Some(pubref);
            }
        }
        Ok(s)
    }
}

fn esc(s: &str) -> String {
    s.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-._:@/".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}
fn unesc(s: &str) -> String {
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
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
fn dehex(s: &str) -> Result<Vec<u8>, SessionError> {
    let b = s.as_bytes();
    if b.len() % 2 != 0 {
        return Err(SessionError::Invalid("odd hex".into()));
    }
    let mut out = Vec::with_capacity(b.len() / 2);
    for i in (0..b.len()).step_by(2) {
        out.push(
            u8::from_str_radix(&s[i..i + 2], 16)
                .map_err(|_| SessionError::Invalid("bad hex".into()))?,
        );
    }
    Ok(out)
}
fn parse_kind(s: &str) -> ConflictKind {
    match s {
        "delete_modify" => ConflictKind::DeleteModify,
        "path_collision" => ConflictKind::PathCollision,
        "link" => ConflictKind::Link,
        "asset_group" => ConflictKind::AssetGroup,
        _ => ConflictKind::Content,
    }
}
fn parse_choices(s: &str) -> BTreeMap<String, String> {
    let mut m = BTreeMap::new();
    if s.is_empty() {
        return m;
    }
    for pair in s.split(',') {
        if let Some((k, v)) = pair.split_once(':') {
            m.insert(unesc(k), unesc(v));
        }
    }
    m
}
fn enc_entry(e: &Entry) -> String {
    match e {
        Entry::File { hash, bytes } => format!("F:{}:{}", esc(hash), hex(bytes)),
        Entry::Deleted => "D".into(),
        Entry::Symlink(t) => format!("L:{}", esc(t)),
        Entry::Directory => "R".into(),
        Entry::AssetGroup { members } => format!(
            "A:{}",
            members
                .iter()
                .map(|m| format!("{}~{}~{}", esc(&m.name), esc(&m.hash), hex(&m.bytes)))
                .collect::<Vec<_>>()
                .join("::")
        ),
    }
}
fn dec_entry(s: &str) -> Result<Entry, SessionError> {
    if s == "D" {
        return Ok(Entry::Deleted);
    }
    if s == "R" {
        return Ok(Entry::Directory);
    }
    if let Some(rest) = s.strip_prefix("F:") {
        let (hash, bytes) = rest
            .split_once(':')
            .ok_or_else(|| SessionError::Invalid("bad file entry".into()))?;
        return Ok(Entry::File {
            hash: unesc(hash),
            bytes: dehex(bytes)?,
        });
    }
    if let Some(rest) = s.strip_prefix("L:") {
        return Ok(Entry::Symlink(unesc(rest)));
    }
    if let Some(rest) = s.strip_prefix("A:") {
        let mut members = Vec::new();
        if !rest.is_empty() {
            for item in rest.split("::") {
                let mut it = item.split('~');
                let name = it.next().unwrap_or("");
                let hash = it.next().unwrap_or("");
                let bytes = it.next().unwrap_or("");
                members.push(AssetMember {
                    name: unesc(name),
                    hash: unesc(hash),
                    bytes: dehex(bytes)?,
                });
            }
        }
        return Ok(Entry::AssetGroup { members });
    }
    Err(SessionError::Invalid("bad entry".into()))
}

pub fn builtin_validator() -> BuiltinValidator {
    ExtensionRuntime::validator()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session() -> ConflictSession {
        let conflict = Conflict {
            path: "bin.dat".into(),
            kind: ConflictKind::Content,
            base: Entry::File {
                hash: "b".into(),
                bytes: vec![0, 1],
            },
            ours: Entry::File {
                hash: "o".into(),
                bytes: vec![0, 2],
            },
            theirs: Entry::File {
                hash: "t".into(),
                bytes: vec![0, 3],
            },
            binary: true,
        };
        ConflictSession::open("s1", conflict, "p1", "1", "{}").unwrap()
    }
    #[test]
    fn separates_validate_accept_authorize_publish_and_resumes() {
        let mut s = session();
        let validator = builtin_validator();
        assert_eq!(
            s.accept_candidate("ours", "alice", 1),
            Err(SessionError::ValidationRequired)
        );
        let v = s
            .validate_candidate("ours", &validator, &[], s.version)
            .unwrap();
        assert!(v.ok);
        s.accept_candidate("ours", "alice", s.version).unwrap();
        let a = s.authorize("ours", "bob", "ap1", 2, s.version).unwrap();
        assert_eq!(a.candidate_id, "ours");
        let plan = s.build_publish_plan("ours", s.version).unwrap();
        assert_eq!(plan.path, "bin.dat");
        s.mark_published("refs/heads/main@1", s.version).unwrap();
        let path = std::env::temp_dir().join(format!("lo-merge-test-{}.txt", std::process::id()));
        s.save(&path).unwrap();
        let loaded = ConflictSession::load(&path).unwrap();
        assert_eq!(loaded.state, SessionState::Published);
        assert_eq!(loaded.version, s.version);
        let _ = fs::remove_file(path);
    }
    #[test]
    fn concurrent_decision_version_conflict_and_binary_whole_version() {
        let mut a = session();
        let mut b = session();
        let validator = builtin_validator();
        for s in [&mut a, &mut b] {
            let v = s
                .validate_candidate("theirs", &validator, &[], s.version)
                .unwrap();
            assert!(v.ok);
        }
        let ver = a.version;
        a.accept_candidate("theirs", "alice", ver).unwrap();
        assert_eq!(
            a.accept_candidate("ours", "bob", ver),
            Err(SessionError::VersionConflict {
                expected: ver,
                actual: a.version
            })
        );
        assert_eq!(
            b.accept_candidate("ours", "bob", ver),
            Err(SessionError::ValidationRequired)
        );
    }
    #[test]
    fn validator_failure_untrusted_version_and_cas_revalidation_boundaries() {
        struct Failing;
        impl Validator for Failing {
            fn id(&self) -> &str {
                "failing.v1"
            }
            fn version(&self) -> &str {
                "1"
            }
            fn validate(&self, input: &ValidationInput) -> Result<ValidationReport, String> {
                Ok(ValidationReport {
                    validator_id: "failing.v1".into(),
                    validator_version: "1".into(),
                    policy_hash: input.policy_hash.clone(),
                    ok: false,
                    reasons: vec!["rejected".into()],
                })
            }
        }
        struct Untrusted;
        impl Validator for Untrusted {
            fn id(&self) -> &str {
                "untrusted.v1"
            }
            fn version(&self) -> &str {
                "1"
            }
            fn trust_tier(&self) -> TrustTier {
                TrustTier::Untrusted
            }
            fn validate(&self, input: &ValidationInput) -> Result<ValidationReport, String> {
                Failing.validate(input)
            }
        }
        struct WrongVersion;
        impl Validator for WrongVersion {
            fn id(&self) -> &str {
                "wrong-version.v1"
            }
            fn version(&self) -> &str {
                "2"
            }
            fn validate(&self, input: &ValidationInput) -> Result<ValidationReport, String> {
                Failing.validate(input)
            }
        }
        let mut s = session();
        assert_eq!(
            s.validate_candidate("ours", &WrongVersion, &[], s.version),
            Err(SessionError::ValidatorVersionMismatch)
        );
        assert_eq!(
            s.validate_candidate("ours", &Untrusted, &[], s.version),
            Err(SessionError::ValidatorUntrusted)
        );
        let report = s
            .validate_candidate("ours", &Failing, &[], s.version)
            .unwrap();
        assert!(!report.ok);
        assert_eq!(
            s.accept_candidate("ours", "alice", s.version),
            Err(SessionError::ValidationRequired)
        );
        assert_eq!(
            s.authorize("ours", "bob", "ap1", 2, s.version),
            Err(SessionError::AuthorizationRequired)
        );
        let builtin = builtin_validator();
        assert!(
            s.validate_candidate("ours", &builtin, &[], s.version)
                .unwrap()
                .ok
        );
        s.accept_candidate("ours", "alice", s.version).unwrap();
        s.authorize("ours", "bob", "ap1", 2, s.version).unwrap();
        let stale = s.version;
        s.build_publish_plan("ours", s.version).unwrap();
        assert_eq!(
            s.mark_published("refs/heads/main@1", stale),
            Err(SessionError::VersionConflict {
                expected: stale,
                actual: s.version
            })
        );
    }
    #[test]
    fn mixed_asset_requires_trusted_validator_and_explicit_approval() {
        let conflict = Conflict {
            path: "assets".into(),
            kind: ConflictKind::AssetGroup,
            base: Entry::AssetGroup { members: vec![] },
            ours: Entry::AssetGroup {
                members: vec![
                    AssetMember {
                        name: "a".into(),
                        hash: "1".into(),
                        bytes: vec![1],
                    },
                    AssetMember {
                        name: "b".into(),
                        hash: "2".into(),
                        bytes: vec![2],
                    },
                ],
            },
            theirs: Entry::AssetGroup {
                members: vec![
                    AssetMember {
                        name: "a".into(),
                        hash: "3".into(),
                        bytes: vec![3],
                    },
                    AssetMember {
                        name: "b".into(),
                        hash: "4".into(),
                        bytes: vec![4],
                    },
                ],
            },
            binary: false,
        };
        let mut s = ConflictSession::open("s2", conflict, "p1", "1", "{}").unwrap();
        assert_eq!(s.conflict.kind, ConflictKind::AssetGroup);
        let mixed = Candidate {
            id: "mixed".into(),
            label: "mixed".into(),
            source_revision: "ours+theirs".into(),
            source_path: "assets".into(),
            content_hash: String::new(),
            bytes: vec![9],
            asset_group_choices: BTreeMap::from([
                ("a".into(), "ours".into()),
                ("b".into(), "theirs".into()),
            ]),
            whole_version: true,
        };
        s.add_candidate(mixed.clone(), TrustTier::Untrusted, s.version)
            .unwrap_err();
        s.add_candidate(mixed, TrustTier::Trusted, s.version)
            .unwrap();
        let validator = builtin_validator();
        assert_eq!(
            s.validate_candidate("mixed", &validator, &[], s.version),
            Err(SessionError::ApprovalRequired)
        );
        let report = s
            .validate_candidate("mixed", &validator, &["ap-mixed".into()], s.version)
            .unwrap();
        assert!(report.ok);
        s.accept_candidate("mixed", "alice", s.version).unwrap();
        s.authorize("mixed", "bob", "ap-mixed", 2, s.version)
            .unwrap();
        assert!(s.build_publish_plan("mixed", s.version).is_ok());
    }
}
