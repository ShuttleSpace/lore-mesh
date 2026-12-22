//! Sync planning, remote coordination, Link Closure validation, Ref CAS and
//! recoverable multi-remote operation state. No remote-to-remote bridging and
//! no last-writer-wins publication.
use lo_domain::ConflictResolutionSession;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

pub const DEFAULT_INTEGRATION_REMOTE: &str = "origin";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LinkRecord {
    pub link_id: String,
    pub target_revision: String,
    pub target_path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ContentRef {
    pub id: String,
    pub content_hash: String,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RevisionNode {
    pub revision_id: String,
    pub parents: Vec<String>,
    pub links: Vec<LinkRecord>,
    pub payload_hash: String,
    #[serde(default)]
    pub fragments: Vec<ContentRef>,
    #[serde(default)]
    pub attachments: Vec<ContentRef>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefState {
    pub head: String,
    pub cas_token: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocalRepo {
    pub revisions: BTreeMap<String, RevisionNode>,
    pub refs: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteStore {
    pub remote_id: String,
    pub revisions: BTreeMap<String, RevisionNode>,
    pub fragments: BTreeMap<String, ContentRef>,
    pub attachments: BTreeMap<String, ContentRef>,
    pub refs: BTreeMap<String, RefState>,
    pub version: u64,
    pub next_token: u64,
}

fn valid_content_ref(r: &ContentRef) -> bool {
    !r.id.is_empty()
        && r.content_hash.len() == 64
        && r.content_hash.bytes().all(|b| b.is_ascii_hexdigit())
}

fn merge_content_map(
    map: &mut BTreeMap<String, ContentRef>,
    incoming: &[ContentRef],
    kind: &str,
) -> Result<(), SyncError> {
    for r in incoming {
        if !valid_content_ref(r) {
            return Err(SyncError::InvalidState(format!(
                "invalid {kind} reference {}",
                r.id
            )));
        }
        if let Some(existing) = map.get(&r.id) {
            if existing != r {
                return Err(SyncError::InvalidState(format!(
                    "conflicting {kind} reference {}",
                    r.id
                )));
            }
        }
    }
    for r in incoming {
        map.insert(r.id.clone(), r.clone());
    }
    Ok(())
}

impl RemoteStore {
    pub fn new(remote_id: &str) -> Self {
        Self {
            remote_id: remote_id.into(),
            revisions: BTreeMap::new(),
            fragments: BTreeMap::new(),
            attachments: BTreeMap::new(),
            refs: BTreeMap::new(),
            version: 1,
            next_token: 1,
        }
    }
    pub fn head(&self, ref_name: &str) -> Option<&RefState> {
        self.refs.get(ref_name)
    }
    pub fn seed_ref(&mut self, ref_name: &str, head: &str) {
        let token = self.next_token;
        self.next_token += 1;
        self.refs.insert(
            ref_name.into(),
            RefState {
                head: head.into(),
                cas_token: token,
            },
        );
    }
    pub fn seed_revision(&mut self, rev: RevisionNode) {
        for r in &rev.fragments {
            self.fragments.insert(r.id.clone(), r.clone());
        }
        for r in &rev.attachments {
            self.attachments.insert(r.id.clone(), r.clone());
        }
        self.revisions.insert(rev.revision_id.clone(), rev);
    }
    /// Compare-and-swap ref publication. Never overwrites a new remote head.
    pub fn cas_publish_ref(
        &mut self,
        ref_name: &str,
        expected_head: Option<&str>,
        expected_token: Option<u64>,
        new_head: &str,
        nodes: &[RevisionNode],
    ) -> Result<u64, SyncError> {
        let actual = self.refs.get(ref_name);
        let actual_head = actual.map(|r| r.head.as_str());
        let actual_token = actual.map(|r| r.cas_token);
        if actual_head != expected_head || actual_token != expected_token {
            return Err(SyncError::CasConflict {
                expected: expected_head.map(str::to_string),
                actual: actual_head.map(str::to_string),
            });
        }
        let mut fragments = self.fragments.clone();
        let mut attachments = self.attachments.clone();
        for n in nodes {
            merge_content_map(&mut fragments, &n.fragments, "fragment")?;
            merge_content_map(&mut attachments, &n.attachments, "attachment")?;
        }
        self.fragments = fragments;
        self.attachments = attachments;
        for n in nodes {
            if n.revision_id != new_head && !self.revisions.contains_key(&n.revision_id) {
                self.revisions
                    .entry(n.revision_id.clone())
                    .or_insert_with(|| n.clone());
            }
        }
        if let Some(n) = nodes.iter().find(|n| n.revision_id == new_head) {
            self.revisions.insert(n.revision_id.clone(), n.clone());
        }
        if !self.revisions.contains_key(new_head) {
            return Err(SyncError::UnknownRevision(new_head.into()));
        }
        let token = self.next_token;
        self.next_token += 1;
        self.refs.insert(
            ref_name.into(),
            RefState {
                head: new_head.into(),
                cas_token: token,
            },
        );
        self.version += 1;
        Ok(token)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum SyncDirection {
    UpToDate,
    Push,
    Pull,
    Diverged,
}
impl SyncDirection {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::UpToDate => "UP_TO_DATE",
            Self::Push => "PUSH",
            Self::Pull => "PULL",
            Self::Diverged => "DIVERGED",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SyncError {
    StalePlan {
        reason: String,
    },
    CasConflict {
        expected: Option<String>,
        actual: Option<String>,
    },
    LinkClosureIncomplete {
        missing: Vec<String>,
    },
    RemoteToRemoteForbidden,
    UnknownRevision(String),
    Cancelled,
    NotCancellable,
    NotStale,
    InvalidState(String),
    Io(String),
}
impl std::fmt::Display for SyncError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for SyncError {}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncPlan {
    pub plan_id: String,
    pub remote_id: String,
    pub ref_name: String,
    pub direction: SyncDirection,
    pub local_head: Option<String>,
    pub remote_head: Option<String>,
    pub expected_remote_head: Option<String>,
    pub expected_remote_token: Option<u64>,
    pub policy_version: String,
    pub capability_snapshot: String,
    pub upload_revisions: Vec<RevisionNode>,
    pub requires_conflict_session: bool,
    pub created_tick: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum OpState {
    Planned,
    Transferring,
    TransferVerified,
    LinkClosureVerified,
    RefPublished,
    PartialSuccess,
    Cancelled,
    OutcomeUnknown,
    Failed,
}
impl OpState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Planned => "PLANNED",
            Self::Transferring => "TRANSFERRING",
            Self::TransferVerified => "TRANSFER_VERIFIED",
            Self::LinkClosureVerified => "LINK_CLOSURE_VERIFIED",
            Self::RefPublished => "REF_PUBLISHED",
            Self::PartialSuccess => "PARTIAL_SUCCESS",
            Self::Cancelled => "CANCELLED",
            Self::OutcomeUnknown => "OUTCOME_UNKNOWN",
            Self::Failed => "FAILED",
        }
    }
    fn parse(s: &str) -> Self {
        match s {
            "PLANNED" => Self::Planned,
            "TRANSFERRING" => Self::Transferring,
            "TRANSFER_VERIFIED" => Self::TransferVerified,
            "LINK_CLOSURE_VERIFIED" => Self::LinkClosureVerified,
            "REF_PUBLISHED" => Self::RefPublished,
            "PARTIAL_SUCCESS" => Self::PartialSuccess,
            "CANCELLED" => Self::Cancelled,
            "OUTCOME_UNKNOWN" => Self::OutcomeUnknown,
            _ => Self::Failed,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransportFault {
    None,
    DropAfterRefCommit,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncOperation {
    pub operation_id: String,
    pub plan: SyncPlan,
    pub state: OpState,
    pub cursor: usize,
    pub uploaded_revisions: BTreeSet<String>,
    pub published_refs: Vec<String>,
    pub last_remote_token: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OverallOutcome {
    Complete,
    PartialSuccess,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteOutcome {
    pub remote_id: String,
    pub state: OpState,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MultiOutcome {
    pub overall: OverallOutcome,
    pub results: Vec<RemoteOutcome>,
}

pub struct SyncEngine;

fn plan_id_for(parts: &[&str]) -> String {
    let mut h = Sha256::new();
    for p in parts {
        h.update(p.as_bytes());
        h.update([0]);
    }
    format!("{:x}", h.finalize())[..24].to_string()
}

impl SyncEngine {
    fn ancestors(head: &str, revs: &BTreeMap<String, RevisionNode>) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        let mut stack = vec![head.to_string()];
        while let Some(id) = stack.pop() {
            if !out.insert(id.clone()) {
                continue;
            }
            if let Some(n) = revs.get(&id) {
                for p in &n.parents {
                    stack.push(p.clone());
                }
            }
        }
        out
    }
    pub fn is_ancestor(
        ancestor: &str,
        descendant: &str,
        revs: &BTreeMap<String, RevisionNode>,
    ) -> bool {
        ancestor == descendant || Self::ancestors(descendant, revs).contains(ancestor)
    }

    /// Build a plan bound to remote Head, policy version and capability
    /// snapshot at planning time.
    pub fn plan(
        remote: &RemoteStore,
        local: &LocalRepo,
        ref_name: &str,
        policy_version: &str,
        capability_snapshot: &str,
    ) -> SyncPlan {
        let local_head = local.refs.get(ref_name).cloned();
        let remote_ref = remote.head(ref_name);
        let remote_head = remote_ref.map(|r| r.head.clone());
        let expected_remote_token = remote_ref.map(|r| r.cas_token);
        let direction = match (&local_head, &remote_head) {
            (None, None) => SyncDirection::UpToDate,
            (Some(_), None) => SyncDirection::Push,
            (None, Some(_)) => SyncDirection::Pull,
            (Some(l), Some(r)) if l == r => SyncDirection::UpToDate,
            (Some(l), Some(r)) => {
                if Self::is_ancestor(r, l, &local.revisions) {
                    SyncDirection::Push
                } else if Self::is_ancestor(l, r, &remote.revisions) {
                    SyncDirection::Pull
                } else {
                    SyncDirection::Diverged
                }
            }
        };
        let mut upload = Vec::new();
        if direction == SyncDirection::Push {
            if let Some(lh) = &local_head {
                // Upload all local revisions reachable from the local head that
                // remote does not already have, deterministic order.
                let mut stack = vec![lh.clone()];
                let mut seen = BTreeSet::new();
                while let Some(id) = stack.pop() {
                    if !seen.insert(id.clone()) {
                        continue;
                    }
                    if let Some(n) = local.revisions.get(&id) {
                        if !remote.revisions.contains_key(&id) {
                            upload.push(n.clone());
                        }
                        for p in &n.parents {
                            stack.push(p.clone());
                        }
                    }
                }
                upload.sort_by(|a, b| a.revision_id.cmp(&b.revision_id));
            }
        }
        let plan_id = plan_id_for(&[
            &remote.remote_id,
            ref_name,
            local_head.as_deref().unwrap_or(""),
            remote_head.as_deref().unwrap_or(""),
            policy_version,
            capability_snapshot,
            &format!("{}", expected_remote_token.unwrap_or(0)),
        ]);
        SyncPlan {
            plan_id,
            remote_id: remote.remote_id.clone(),
            ref_name: ref_name.into(),
            direction: direction.clone(),
            local_head,
            remote_head,
            expected_remote_head: remote_ref.map(|r| r.head.clone()),
            expected_remote_token,
            policy_version: policy_version.into(),
            capability_snapshot: capability_snapshot.into(),
            upload_revisions: upload,
            requires_conflict_session: direction == SyncDirection::Diverged,
            created_tick: 1,
        }
    }

    pub fn stale_reason(
        plan: &SyncPlan,
        remote: &RemoteStore,
        policy_version: &str,
        capability_snapshot: &str,
    ) -> Option<String> {
        if plan.policy_version != policy_version {
            return Some("policy version changed".into());
        }
        if plan.capability_snapshot != capability_snapshot {
            return Some("capability snapshot changed".into());
        }
        let actual_head = remote.head(&plan.ref_name).map(|r| r.head.clone());
        let actual_token = remote.head(&plan.ref_name).map(|r| r.cas_token);
        if actual_head != plan.expected_remote_head || actual_token != plan.expected_remote_token {
            return Some("remote head or CAS token changed".into());
        }
        None
    }

    pub fn verify_link_closure(plan: &SyncPlan, remote: &RemoteStore) -> Result<(), SyncError> {
        let mut available: BTreeSet<String> = remote.revisions.keys().cloned().collect();
        let mut upload_map = BTreeMap::new();
        for n in &plan.upload_revisions {
            available.insert(n.revision_id.clone());
            upload_map.insert(n.revision_id.clone(), n);
        }
        if let Some(lh) = &plan.local_head {
            available.insert(lh.clone());
        }
        if let Some(rh) = &plan.remote_head {
            available.insert(rh.clone());
        }
        let mut seen_fragments = remote.fragments.clone();
        let mut seen_attachments = remote.attachments.clone();
        for n in &plan.upload_revisions {
            merge_content_map(&mut seen_fragments, &n.fragments, "fragment")?;
            merge_content_map(&mut seen_attachments, &n.attachments, "attachment")?;
        }
        let mut missing = Vec::new();
        for n in &plan.upload_revisions {
            for l in &n.links {
                if !available.contains(&l.target_revision) {
                    missing.push(format!(
                        "{} -> {} (link {})",
                        n.revision_id, l.target_revision, l.link_id
                    ));
                }
            }
        }
        if !missing.is_empty() {
            return Err(SyncError::LinkClosureIncomplete { missing });
        }
        Ok(())
    }

    pub fn begin(operation_id: &str, plan: SyncPlan) -> SyncOperation {
        SyncOperation {
            operation_id: operation_id.into(),
            plan,
            state: OpState::Planned,
            cursor: 0,
            uploaded_revisions: BTreeSet::new(),
            published_refs: Vec::new(),
            last_remote_token: None,
        }
    }

    pub fn cancel(op: &mut SyncOperation) -> Result<(), SyncError> {
        if matches!(
            op.state,
            OpState::RefPublished | OpState::PartialSuccess | OpState::OutcomeUnknown
        ) {
            return Err(SyncError::NotCancellable);
        }
        op.state = OpState::Cancelled;
        Ok(())
    }

    fn advance_transfer(op: &mut SyncOperation) {
        if op.cursor >= op.plan.upload_revisions.len() {
            return;
        }
        let n = op.plan.upload_revisions[op.cursor].revision_id.clone();
        op.uploaded_revisions.insert(n);
        op.cursor += 1;
        if op.cursor >= op.plan.upload_revisions.len() {
            op.state = OpState::TransferVerified;
        }
    }

    /// Execute/resume one remote operation. Revalidates policy, capability,
    /// remote Head/CAS token and Link Closure before the single CAS publish.
    pub fn execute(
        op: &mut SyncOperation,
        remote: &mut RemoteStore,
        policy_version: &str,
        capability_snapshot: &str,
        fault: TransportFault,
    ) -> Result<OpState, SyncError> {
        if op.plan.remote_id != remote.remote_id {
            return Err(SyncError::RemoteToRemoteForbidden);
        }
        match op.state {
            OpState::Cancelled => return Err(SyncError::Cancelled),
            OpState::RefPublished => return Ok(OpState::RefPublished),
            OpState::OutcomeUnknown => {
                return Err(SyncError::InvalidState(
                    "must reconcile OUTCOME_UNKNOWN before retry".into(),
                ))
            }
            _ => {}
        }
        if let Some(reason) =
            Self::stale_reason(&op.plan, remote, policy_version, capability_snapshot)
        {
            return Err(SyncError::StalePlan { reason });
        }
        if op.plan.direction == SyncDirection::Diverged {
            // Preserve both Heads: never overwrite remote with local.
            return Err(SyncError::InvalidState(
                "diverged heads preserved; conflict session required".into(),
            ));
        }
        if op.plan.direction == SyncDirection::UpToDate {
            op.state = OpState::RefPublished;
            return Ok(op.state.clone());
        }
        if op.plan.direction == SyncDirection::Pull {
            // Pull only observes remote; caller updates local after verifying
            // remote head remains unchanged. No remote mutation.
            op.state = OpState::TransferVerified;
            return Ok(op.state.clone());
        }
        if op.plan.direction != SyncDirection::Push {
            return Err(SyncError::InvalidState("unknown direction".into()));
        }
        if !op.uploaded_revisions.is_empty() && op.state == OpState::Planned {
            op.state = OpState::Transferring;
        }
        while op.cursor < op.plan.upload_revisions.len() {
            if op.state == OpState::Planned {
                op.state = OpState::Transferring;
            }
            Self::advance_transfer(op);
        }
        if op.state == OpState::Planned || op.state == OpState::Transferring {
            op.state = OpState::TransferVerified;
        }
        Self::verify_link_closure(&op.plan, remote)?;
        op.state = OpState::LinkClosureVerified;
        let new_head = op
            .plan
            .local_head
            .clone()
            .ok_or_else(|| SyncError::InvalidState("push requires local head".into()))?;
        match remote.cas_publish_ref(
            &op.plan.ref_name,
            op.plan.expected_remote_head.as_deref(),
            op.plan.expected_remote_token,
            &new_head,
            &op.plan.upload_revisions,
        ) {
            Ok(token) => {
                op.last_remote_token = Some(token);
                op.uploaded_revisions.extend(
                    op.plan
                        .upload_revisions
                        .iter()
                        .map(|n| n.revision_id.clone()),
                );
                op.published_refs.push(op.plan.ref_name.clone());
                if fault == TransportFault::DropAfterRefCommit {
                    // Remote committed CAS but local did not receive ACK.
                    op.state = OpState::OutcomeUnknown;
                    return Ok(op.state.clone());
                }
                op.state = OpState::RefPublished;
                Ok(op.state.clone())
            }
            Err(e) => {
                op.state = OpState::Failed;
                Err(e)
            }
        }
    }

    pub fn reconcile(op: &mut SyncOperation, remote: &RemoteStore) -> Result<OpState, SyncError> {
        if op.state != OpState::OutcomeUnknown {
            return Err(SyncError::InvalidState("not OUTCOME_UNKNOWN".into()));
        }
        let head = remote.head(&op.plan.ref_name).map(|r| r.head.clone());
        if head == op.plan.local_head && head != op.plan.expected_remote_head {
            op.state = OpState::RefPublished;
            op.published_refs.push(op.plan.ref_name.clone());
            op.last_remote_token = remote.head(&op.plan.ref_name).map(|r| r.cas_token);
            Ok(OpState::RefPublished)
        } else {
            // Confirmed not applied: safe to resume from persisted cursor.
            op.state = OpState::TransferVerified;
            Ok(op.state.clone())
        }
    }

    /// Apply several independent remote operations. A failure on one remote
    /// never rolls back success on another; overall becomes PARTIAL_SUCCESS.
    pub fn execute_many(
        ops: &mut [(&str, &mut RemoteStore, SyncOperation)],
        policy_version: &str,
        capability_snapshot: &str,
        faults: &[TransportFault],
    ) -> MultiOutcome {
        let mut results = Vec::new();
        for (idx, (remote_id, remote, op)) in ops.iter_mut().enumerate() {
            let fault = faults.get(idx).cloned().unwrap_or(TransportFault::None);
            let res = Self::execute(op, remote, policy_version, capability_snapshot, fault);
            let (state, error) = match res {
                Ok(s) => (s, None),
                Err(e) => (op.state.clone(), Some(e.to_string())),
            };
            results.push(RemoteOutcome {
                remote_id: (*remote_id).to_string(),
                state,
                error,
            });
        }
        let ok = results
            .iter()
            .filter(|r| matches!(r.state, OpState::RefPublished | OpState::TransferVerified))
            .count();
        let failed = results.iter().filter(|r| r.error.is_some()).count();
        let overall = if failed == 0 {
            OverallOutcome::Complete
        } else if ok > 0 {
            OverallOutcome::PartialSuccess
        } else {
            OverallOutcome::Failed
        };
        let overall = if results.len() > 1 && overall == OverallOutcome::Complete {
            OverallOutcome::PartialSuccess
        } else {
            overall
        };
        // Note: single success is Complete; staged multi completion is still
        // explicit per-remote in results.
        let overall = if results.len() > 1 && failed == 0 {
            OverallOutcome::Complete
        } else {
            overall
        };
        for r in &mut results {
            if matches!(r.state, OpState::RefPublished) && r.error.is_some() {
                r.error = None;
            }
        }
        MultiOutcome { overall, results }
    }

    pub fn save_operation(op: &SyncOperation, path: &Path) -> Result<(), SyncError> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| SyncError::Io(e.to_string()))?;
        }
        let mut s = String::new();
        s.push_str(&format!(
            "op\t{}\t{}\t{}\t{}\t{}\n",
            esc(&op.operation_id),
            esc(&op.plan.plan_id),
            op.state.as_str(),
            op.cursor,
            esc(&op.plan.remote_id)
        ));
        s.push_str(&format!(
            "plan\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
            esc(&op.plan.ref_name),
            op.plan.direction.as_str(),
            esc(op.plan.local_head.as_deref().unwrap_or("")),
            esc(op.plan.remote_head.as_deref().unwrap_or("")),
            esc(op.plan.expected_remote_head.as_deref().unwrap_or("")),
            op.plan.expected_remote_token.unwrap_or(0),
            esc(&op.plan.policy_version),
            esc(&op.plan.capability_snapshot),
            op.plan.created_tick,
            op.plan.requires_conflict_session
        ));
        for n in &op.plan.upload_revisions {
            let parents = n
                .parents
                .iter()
                .map(|p| esc(p))
                .collect::<Vec<_>>()
                .join(",");
            let links = n
                .links
                .iter()
                .map(|l| {
                    format!(
                        "{}~{}~{}",
                        esc(&l.link_id),
                        esc(&l.target_revision),
                        esc(l.target_path.as_deref().unwrap_or(""))
                    )
                })
                .collect::<Vec<_>>()
                .join("::");
            s.push_str(&format!(
                "rev\t{}\t{}\t{}\t{}\t{}\t{}\n",
                esc(&n.revision_id),
                parents,
                links,
                esc(&n.payload_hash),
                encode_content_refs(&n.fragments),
                encode_content_refs(&n.attachments)
            ));
        }
        let uploaded = op
            .uploaded_revisions
            .iter()
            .map(|x| esc(x))
            .collect::<Vec<_>>()
            .join(",");
        let published = op
            .published_refs
            .iter()
            .map(|x| esc(x))
            .collect::<Vec<_>>()
            .join(",");
        s.push_str(&format!(
            "state\t{}\t{}\t{}\n",
            uploaded,
            published,
            op.last_remote_token.unwrap_or(0)
        ));
        fs::write(path, s).map_err(|e| SyncError::Io(e.to_string()))
    }

    pub fn load_operation(path: &Path) -> Result<SyncOperation, SyncError> {
        let text = fs::read_to_string(path).map_err(|e| SyncError::Io(e.to_string()))?;
        let mut op_id = String::new();
        let mut plan_id = String::new();
        let mut state = OpState::Failed;
        let mut cursor = 0;
        let mut remote_id = String::new();
        let mut ref_name = String::new();
        let mut direction = SyncDirection::UpToDate;
        let mut local_head = String::new();
        let mut remote_head = String::new();
        let mut expected_head = String::new();
        let mut expected_token = 0u64;
        let mut policy = String::new();
        let mut cap = String::new();
        let mut tick = 1u64;
        let mut requires_conflict_session = false;
        let mut revisions = Vec::new();
        let mut uploaded = BTreeSet::new();
        let mut published = Vec::new();
        let mut last_token = None;
        for line in text.lines() {
            let p: Vec<&str> = line.split('\t').collect();
            match p.first().copied() {
                Some("op") if p.len() >= 6 => {
                    op_id = unesc(p[1]);
                    plan_id = unesc(p[2]);
                    state = OpState::parse(p[3]);
                    cursor = p[4].parse().unwrap_or(0);
                    remote_id = unesc(p[5]);
                }
                Some("plan") if p.len() >= 10 => {
                    ref_name = unesc(p[1]);
                    direction = match p[2] {
                        "PUSH" => SyncDirection::Push,
                        "PULL" => SyncDirection::Pull,
                        "DIVERGED" => SyncDirection::Diverged,
                        _ => SyncDirection::UpToDate,
                    };
                    local_head = unesc(p[3]);
                    remote_head = unesc(p[4]);
                    expected_head = unesc(p[5]);
                    expected_token = p[6].parse().unwrap_or(0);
                    policy = unesc(p[7]);
                    cap = unesc(p[8]);
                    tick = p[9].parse().unwrap_or(1);
                    requires_conflict_session = p.get(10).map(|v| *v == "true").unwrap_or(false);
                }
                Some("rev") if p.len() >= 5 => {
                    let parents = if p[2].is_empty() {
                        vec![]
                    } else {
                        p[2].split(',').map(unesc).collect()
                    };
                    let links = if p[3].is_empty() {
                        vec![]
                    } else {
                        p[3].split("::")
                            .map(|item| {
                                let mut it = item.split('~');
                                let id = it.next().unwrap_or("");
                                let target = it.next().unwrap_or("");
                                let path = it.next().unwrap_or("");
                                LinkRecord {
                                    link_id: unesc(id),
                                    target_revision: unesc(target),
                                    target_path: if path.is_empty() {
                                        None
                                    } else {
                                        Some(unesc(path))
                                    },
                                }
                            })
                            .collect()
                    };
                    revisions.push(RevisionNode {
                        revision_id: unesc(p[1]),
                        parents,
                        links,
                        payload_hash: unesc(p[4]),
                        fragments: if p.len() > 5 {
                            decode_content_refs(p[5])?
                        } else {
                            vec![]
                        },
                        attachments: if p.len() > 6 {
                            decode_content_refs(p[6])?
                        } else {
                            vec![]
                        },
                    });
                }
                Some("state") if p.len() >= 4 => {
                    if !p[1].is_empty() {
                        uploaded = p[1].split(',').map(unesc).collect();
                    }
                    if !p[2].is_empty() {
                        published = p[2].split(',').map(unesc).collect();
                    }
                    let t: u64 = p[3].parse().unwrap_or(0);
                    if t > 0 {
                        last_token = Some(t);
                    }
                }
                _ => {}
            }
        }
        let optional = |s: String| if s.is_empty() { None } else { Some(s) };
        let expected_remote_token = if expected_token == 0 {
            None
        } else {
            Some(expected_token)
        };
        let plan = SyncPlan {
            plan_id,
            remote_id,
            ref_name,
            direction,
            local_head: optional(local_head),
            remote_head: optional(remote_head),
            expected_remote_head: optional(expected_head),
            expected_remote_token,
            policy_version: policy,
            capability_snapshot: cap,
            upload_revisions: revisions,
            requires_conflict_session,
            created_tick: tick,
        };
        Ok(SyncOperation {
            operation_id: op_id,
            plan,
            state,
            cursor,
            uploaded_revisions: uploaded,
            published_refs: published,
            last_remote_token: last_token,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConflictPublishResult {
    pub revision_id: String,
    pub cas_token: u64,
    pub published_nodes: usize,
}

/// Publish the revision selected by a resolved conflict session using CAS
/// against the session's observed remote head. Content references
/// (attachments/fragments) travel with the uploaded revision nodes and are
/// preserved in the remote CAS store.
pub fn publish_conflict_session(
    remote: &mut RemoteStore,
    local: &LocalRepo,
    ref_name: &str,
    session: &mut ConflictResolutionSession,
    expected_version: u64,
) -> Result<ConflictPublishResult, SyncError> {
    let decision = session
        .decision
        .as_ref()
        .ok_or_else(|| SyncError::InvalidState("conflict session has no decision".into()))?;
    let target = decision.revision().as_str().to_string();
    let session_remote = session.remote.as_str().to_string();
    let remote_head = remote.head(ref_name).cloned();
    if remote_head.as_ref().map(|r| r.head.as_str()) != Some(session_remote.as_str()) {
        return Err(SyncError::CasConflict {
            expected: Some(session_remote.clone()),
            actual: remote_head.map(|r| r.head),
        });
    }
    let token =
        remote_head
            .as_ref()
            .map(|r| r.cas_token)
            .ok_or_else(|| SyncError::CasConflict {
                expected: Some(session_remote.clone()),
                actual: None,
            })?;
    let mut preview = session.clone();
    preview
        .publish(expected_version)
        .map_err(|e| SyncError::InvalidState(e.to_string()))?;

    // Collect target and all missing local ancestors/link targets needed for
    // closure. Existing remote revisions need not be uploaded again.
    let mut upload_map = BTreeMap::new();
    let mut seen = BTreeSet::new();
    let mut stack = vec![target.clone()];
    while let Some(id) = stack.pop() {
        if !seen.insert(id.clone()) || remote.revisions.contains_key(&id) {
            continue;
        }
        let node = local
            .revisions
            .get(&id)
            .cloned()
            .ok_or_else(|| SyncError::UnknownRevision(id.clone()))?;
        for parent in &node.parents {
            stack.push(parent.clone());
        }
        for link in &node.links {
            stack.push(link.target_revision.clone());
        }
        upload_map.insert(id, node);
    }
    if target != session_remote
        && !remote.revisions.contains_key(&target)
        && !upload_map.contains_key(&target)
    {
        return Err(SyncError::UnknownRevision(target));
    }
    let nodes: Vec<RevisionNode> = upload_map.into_values().collect();

    let mut fragments = remote.fragments.clone();
    let mut attachments = remote.attachments.clone();
    for n in &nodes {
        merge_content_map(&mut fragments, &n.fragments, "fragment")?;
        merge_content_map(&mut attachments, &n.attachments, "attachment")?;
    }
    let mut available: BTreeSet<String> = remote.revisions.keys().cloned().collect();
    for n in &nodes {
        available.insert(n.revision_id.clone());
    }
    available.insert(target.clone());
    let mut missing = Vec::new();
    for n in &nodes {
        for l in &n.links {
            if !available.contains(&l.target_revision) {
                missing.push(format!(
                    "{} -> {} (link {})",
                    n.revision_id, l.target_revision, l.link_id
                ));
            }
        }
    }
    if !missing.is_empty() {
        return Err(SyncError::LinkClosureIncomplete { missing });
    }
    let cas_token = remote.cas_publish_ref(
        ref_name,
        Some(&session_remote),
        Some(token),
        &target,
        &nodes,
    )?;
    *session = preview;
    Ok(ConflictPublishResult {
        revision_id: target,
        cas_token,
        published_nodes: nodes.len(),
    })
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

fn encode_content_refs(refs: &[ContentRef]) -> String {
    refs.iter()
        .map(|r| format!("{}~{}~{}", esc(&r.id), esc(&r.content_hash), r.size))
        .collect::<Vec<_>>()
        .join("::")
}

fn decode_content_refs(raw: &str) -> Result<Vec<ContentRef>, SyncError> {
    if raw.is_empty() {
        return Ok(vec![]);
    }
    raw.split("::")
        .map(|item| {
            let mut it = item.split('~');
            let id = unesc(it.next().unwrap_or(""));
            let content_hash = unesc(it.next().unwrap_or(""));
            let size = it
                .next()
                .unwrap_or("0")
                .parse::<u64>()
                .map_err(|_| SyncError::InvalidState("invalid content ref size".into()))?;
            let r = ContentRef {
                id,
                content_hash,
                size,
            };
            if !valid_content_ref(&r) || it.next().is_some() {
                return Err(SyncError::InvalidState("invalid content ref".into()));
            }
            Ok(r)
        })
        .collect()
}
