//! Durable sync-operation and transfer-session persistence through the
//! control store's versioned aggregate table.
use crate::sync::{OpState, RemoteStore, SyncError, SyncOperation};
use crate::transfer::{
    Direction, TransferCapability, TransferItem, TransferSession, TransferState,
};
use lo_state_store::{Store, StoreError};
use serde::{Deserialize, Serialize};

const SYNC_KIND: &str = "sync_operation";
const TRANSFER_KIND: &str = "transfer_session";
const SYNC_CURSOR_KIND: &str = "sync_cursor";

/// Durable resume point for one remote/ref pair. The remote store is always
/// authoritative on recovery: `reconcile_from_remote` must be called before
/// trusting a cursor for a new attempt.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyncCursor {
    pub remote_id: String,
    pub ref_name: String,
    pub last_remote_head: Option<String>,
    pub last_remote_token: Option<u64>,
    pub operation_id: Option<String>,
    pub state: OpState,
    pub revision_cursor: usize,
    pub uploaded_revisions: std::collections::BTreeSet<String>,
    pub published_refs: Vec<String>,
    pub pending_target_head: Option<String>,
}

impl SyncCursor {
    pub fn new(remote_id: &str, ref_name: &str) -> Self {
        Self {
            remote_id: remote_id.into(),
            ref_name: ref_name.into(),
            last_remote_head: None,
            last_remote_token: None,
            operation_id: None,
            state: OpState::Planned,
            revision_cursor: 0,
            uploaded_revisions: std::collections::BTreeSet::new(),
            published_refs: Vec::new(),
            pending_target_head: None,
        }
    }

    pub fn cursor_id(remote_id: &str, ref_name: &str) -> String {
        format!("{remote_id}/{ref_name}")
    }

    pub fn from_operation(op: &SyncOperation) -> Self {
        Self {
            remote_id: op.plan.remote_id.clone(),
            ref_name: op.plan.ref_name.clone(),
            last_remote_head: op
                .plan
                .local_head
                .clone()
                .filter(|_| matches!(op.state, OpState::RefPublished)),
            last_remote_token: op.last_remote_token,
            operation_id: Some(op.operation_id.clone()),
            state: op.state.clone(),
            revision_cursor: op.cursor,
            uploaded_revisions: op.uploaded_revisions.clone(),
            published_refs: op.published_refs.clone(),
            pending_target_head: op.plan.local_head.clone(),
        }
    }

    pub fn save_to_store(
        &self,
        store: &mut Store,
        expected_version: u64,
    ) -> Result<u64, SyncError> {
        let json = serde_json::to_string(self).map_err(|e| SyncError::Io(e.to_string()))?;
        let id = Self::cursor_id(&self.remote_id, &self.ref_name);
        store
            .save_aggregate(SYNC_CURSOR_KIND, &id, expected_version, &json)
            .map_err(map_store_err)
    }

    pub fn load_from_store(
        store: &Store,
        remote_id: &str,
        ref_name: &str,
    ) -> Result<Option<(Self, u64)>, SyncError> {
        let id = Self::cursor_id(remote_id, ref_name);
        let Some(rec) = store
            .get_aggregate(SYNC_CURSOR_KIND, &id)
            .map_err(map_store_err)?
        else {
            return Ok(None);
        };
        let cursor =
            serde_json::from_str(&rec.state_json).map_err(|e| SyncError::Io(e.to_string()))?;
        Ok(Some((cursor, rec.version)))
    }

    pub fn list_in_store(store: &Store) -> Result<Vec<(String, u64)>, SyncError> {
        Ok(store
            .list_aggregates(SYNC_CURSOR_KIND)
            .map_err(map_store_err)?
            .into_iter()
            .map(|r| (r.aggregate_id, r.version))
            .collect())
    }

    /// Query the remote fact and update this cursor. Never infer completion
    /// from the local cursor alone.
    pub fn reconcile_from_remote(&mut self, remote: &RemoteStore) -> Result<(), SyncError> {
        if remote.remote_id != self.remote_id {
            return Err(SyncError::RemoteToRemoteForbidden);
        }
        let remote_ref = remote.head(&self.ref_name);
        let remote_head = remote_ref.map(|r| r.head.clone());
        let remote_token = remote_ref.map(|r| r.cas_token);
        if self.state == OpState::OutcomeUnknown {
            if remote_head.is_some() && remote_head == self.pending_target_head {
                self.state = OpState::RefPublished;
                if !self.published_refs.contains(&self.ref_name) {
                    self.published_refs.push(self.ref_name.clone());
                }
            } else {
                self.state = OpState::TransferVerified;
            }
        }
        self.last_remote_head = remote_head;
        self.last_remote_token = remote_token;
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct PersistedTransferItem {
    object_id: String,
    total_size: u64,
    content_hash: String,
    state: TransferState,
    chunks: Vec<(u64, String)>,
    received_bytes: u64,
}

#[derive(Serialize, Deserialize)]
struct PersistedTransferSession {
    session_id: String,
    operation_id: String,
    subject: String,
    repo_id: String,
    direction: Direction,
    now: u64,
    capability: TransferCapability,
    window_bytes: usize,
    outstanding_bytes: usize,
    used_bytes: u64,
    items: std::collections::BTreeMap<String, PersistedTransferItem>,
    seen_frames: std::collections::BTreeSet<u64>,
    seen_chunks: std::collections::BTreeSet<(String, u64, String)>,
    ack_cursor: u64,
    remote_confirmed_bytes: u64,
    discontinued: bool,
}

fn map_store_err(e: StoreError) -> SyncError {
    SyncError::Io(e.to_string())
}
fn to_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}
fn from_hex(s: &str) -> Result<Vec<u8>, SyncError> {
    if s.len() % 2 != 0 {
        return Err(SyncError::Io("odd hex chunk".into()));
    }
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).map_err(|e| SyncError::Io(e.to_string())))
        .collect()
}

impl SyncOperation {
    /// Persist with optimistic compare-and-swap on the stored aggregate version.
    pub fn save_to_store(
        &self,
        store: &mut Store,
        expected_version: u64,
    ) -> Result<u64, SyncError> {
        let json = serde_json::to_string(self).map_err(|e| SyncError::Io(e.to_string()))?;
        store
            .save_aggregate(SYNC_KIND, &self.operation_id, expected_version, &json)
            .map_err(map_store_err)
    }
    pub fn load_from_store(
        store: &Store,
        operation_id: &str,
    ) -> Result<Option<(Self, u64)>, SyncError> {
        let Some(rec) = store
            .get_aggregate(SYNC_KIND, operation_id)
            .map_err(map_store_err)?
        else {
            return Ok(None);
        };
        let op = serde_json::from_str(&rec.state_json).map_err(|e| SyncError::Io(e.to_string()))?;
        Ok(Some((op, rec.version)))
    }
    pub fn list_in_store(store: &Store) -> Result<Vec<(String, u64)>, SyncError> {
        Ok(store
            .list_aggregates(SYNC_KIND)
            .map_err(map_store_err)?
            .into_iter()
            .map(|r| (r.aggregate_id, r.version))
            .collect())
    }
}

impl TransferSession {
    fn to_persisted(&self) -> PersistedTransferSession {
        PersistedTransferSession {
            session_id: self.session_id.clone(),
            operation_id: self.operation_id.clone(),
            subject: self.subject.clone(),
            repo_id: self.repo_id.clone(),
            direction: self.direction.clone(),
            now: self.now,
            capability: self.capability.clone(),
            window_bytes: self.window_bytes,
            outstanding_bytes: self.outstanding_bytes,
            used_bytes: self.used_bytes,
            items: self
                .items
                .iter()
                .map(|(id, item)| {
                    (
                        id.clone(),
                        PersistedTransferItem {
                            object_id: item.object_id.clone(),
                            total_size: item.total_size,
                            content_hash: item.content_hash.clone(),
                            state: item.state.clone(),
                            chunks: item.chunks.iter().map(|(o, b)| (*o, to_hex(b))).collect(),
                            received_bytes: item.received_bytes,
                        },
                    )
                })
                .collect(),
            seen_frames: self.seen_frames.clone(),
            seen_chunks: self.seen_chunks.clone(),
            ack_cursor: self.ack_cursor,
            remote_confirmed_bytes: self.remote_confirmed_bytes,
            discontinued: self.discontinued,
        }
    }
    fn from_persisted(p: PersistedTransferSession) -> Result<Self, SyncError> {
        let mut items = std::collections::BTreeMap::new();
        for (id, item) in p.items {
            let mut chunks = std::collections::BTreeMap::new();
            for (o, h) in item.chunks {
                chunks.insert(o, from_hex(&h)?);
            }
            items.insert(
                id,
                TransferItem {
                    object_id: item.object_id,
                    total_size: item.total_size,
                    content_hash: item.content_hash,
                    state: item.state,
                    chunks,
                    received_bytes: item.received_bytes,
                },
            );
        }
        Ok(Self {
            session_id: p.session_id,
            operation_id: p.operation_id,
            subject: p.subject,
            repo_id: p.repo_id,
            direction: p.direction,
            now: p.now,
            capability: p.capability,
            window_bytes: p.window_bytes,
            outstanding_bytes: p.outstanding_bytes,
            used_bytes: p.used_bytes,
            items,
            seen_frames: p.seen_frames,
            seen_chunks: p.seen_chunks,
            ack_cursor: p.ack_cursor,
            remote_confirmed_bytes: p.remote_confirmed_bytes,
            discontinued: p.discontinued,
        })
    }
    pub fn save_to_store(
        &self,
        store: &mut Store,
        expected_version: u64,
    ) -> Result<u64, SyncError> {
        let json = serde_json::to_string(&self.to_persisted())
            .map_err(|e| SyncError::Io(e.to_string()))?;
        store
            .save_aggregate(TRANSFER_KIND, &self.session_id, expected_version, &json)
            .map_err(map_store_err)
    }
    pub fn load_from_store(
        store: &Store,
        session_id: &str,
    ) -> Result<Option<(Self, u64)>, SyncError> {
        let Some(rec) = store
            .get_aggregate(TRANSFER_KIND, session_id)
            .map_err(map_store_err)?
        else {
            return Ok(None);
        };
        let p = serde_json::from_str(&rec.state_json).map_err(|e| SyncError::Io(e.to_string()))?;
        Ok(Some((Self::from_persisted(p)?, rec.version)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sync::{RemoteStore, SyncEngine, TransportFault};
    use crate::transfer::sha256_hex;
    use crate::{RevisionNode, TransferFrame};
    use lo_state_store::Store;
    use std::collections::BTreeMap;

    #[test]
    fn sync_operation_roundtrip_and_cas_conflict() {
        let mut store = Store::open_in_memory().unwrap();
        store.migrate().unwrap();
        let remote = RemoteStore::new("origin");
        let local = crate::sync::LocalRepo {
            revisions: BTreeMap::from([(
                "r1".into(),
                RevisionNode {
                    revision_id: "r1".into(),
                    parents: vec![],
                    links: vec![],
                    payload_hash: "h".into(),
                    fragments: vec![],
                    attachments: vec![],
                },
            )]),
            refs: BTreeMap::from([("main".into(), "r1".into())]),
        };
        let op = SyncEngine::begin(
            "op-persist",
            SyncEngine::plan(&remote, &local, "main", "p1", "c1"),
        );
        let v = op.save_to_store(&mut store, 0).unwrap();
        assert_eq!(v, 1);
        assert!(matches!(
            op.save_to_store(&mut store, 0),
            Err(SyncError::Io(_))
        ));
        let (loaded, ver) = SyncOperation::load_from_store(&store, "op-persist")
            .unwrap()
            .unwrap();
        assert_eq!(ver, 1);
        assert_eq!(loaded.plan.plan_id, op.plan.plan_id);
        assert_eq!(loaded.operation_id, op.operation_id);
        assert_eq!(SyncOperation::list_in_store(&store).unwrap().len(), 1);
    }

    #[test]
    fn transfer_session_roundtrip_preserves_chunks_and_resume() {
        let mut store = Store::open_in_memory().unwrap();
        store.migrate().unwrap();
        let cap = TransferCapability {
            capability_id: "cap-p".into(),
            subject: "alice".into(),
            repo_id: "r".into(),
            direction: Direction::Upload,
            max_bytes: 1000,
            issued_at: 10,
            ttl_secs: 60,
            operation_id: "op".into(),
            object_scope: std::collections::BTreeSet::from(["obj".to_string()]),
        };
        let mut s = TransferSession::new(cap, 100);
        let data = b"abcdefghij";
        let hash = sha256_hex(data);
        let f = |seq, off: usize, payload: &[u8]| TransferFrame {
            protocol_version: 1,
            operation_id: "op".into(),
            session_id: "cap-p".into(),
            frame_id: seq,
            sequence_no: seq,
            frame_type: crate::transfer::FrameType::Data,
            payload_length: payload.len() as u32,
            content_hash: hash.clone(),
            compression: "none".into(),
            dictionary_id: None,
            declared_uncompressed_len: payload.len() as u64,
            object_id: "obj".into(),
            offset: off as u64,
            total_size: data.len() as u64,
            payload: payload.to_vec(),
        };
        s.receive(f(1, 0, &data[..5])).unwrap();
        let v = s.save_to_store(&mut store, 0).unwrap();
        let (mut loaded, _) = TransferSession::load_from_store(&store, "cap-p")
            .unwrap()
            .unwrap();
        assert_eq!(loaded.resume_offset("obj"), 5);
        assert_eq!(loaded.ack_cursor, 1);
        assert!(matches!(
            s.save_to_store(&mut store, v + 1),
            Err(SyncError::Io(_))
        ));
        loaded.receive(f(2, 5, &data[5..])).unwrap();
        assert!(loaded.is_complete("obj") == false);
        assert_eq!(loaded.items["obj"].state, TransferState::HashVerified);
        loaded.register("obj").unwrap();
        loaded.confirm_remote("obj").unwrap();
        assert!(loaded.is_complete("obj"));
        assert!(TransferSession::load_from_store(&store, "does-not-exist")
            .unwrap()
            .is_none());
    }
    #[test]
    fn sync_cursor_persists_and_reconciles_against_remote_truth() {
        let mut store = Store::open_in_memory().unwrap();
        store.migrate().unwrap();
        let mut remote = RemoteStore::new("origin");
        let base = RevisionNode {
            revision_id: "r1".into(),
            parents: vec![],
            links: vec![],
            payload_hash: "h1".into(),
            fragments: vec![],
            attachments: vec![],
        };
        remote.seed_revision(base.clone());
        remote.seed_ref("main", "r1");
        let local = crate::sync::LocalRepo {
            revisions: BTreeMap::from([(
                "r2".into(),
                RevisionNode {
                    revision_id: "r2".into(),
                    parents: vec!["r1".into()],
                    links: vec![],
                    payload_hash: "h2".into(),
                    fragments: vec![],
                    attachments: vec![],
                },
            )]),
            refs: BTreeMap::from([("main".into(), "r2".into())]),
        };
        let mut op = SyncEngine::begin(
            "op-cursor",
            SyncEngine::plan(&remote, &local, "main", "p1", "c1"),
        );
        op.cursor = 0;
        op.state = OpState::OutcomeUnknown;
        let mut cursor = SyncCursor::from_operation(&op);
        // Remote has not applied r2 yet: recovery marks it resumable.
        cursor.reconcile_from_remote(&remote).unwrap();
        assert_eq!(cursor.last_remote_head.as_deref(), Some("r1"));
        assert_eq!(cursor.state, OpState::TransferVerified);
        let v = cursor.save_to_store(&mut store, 0).unwrap();
        assert_eq!(v, 1);
        // Simulate remote publication before local ACK was persisted.
        remote.seed_ref("main", "r2");
        let (mut loaded, ver) = SyncCursor::load_from_store(&store, "origin", "main")
            .unwrap()
            .unwrap();
        assert_eq!(ver, 1);
        loaded.state = OpState::OutcomeUnknown;
        loaded.pending_target_head = Some("r2".into());
        loaded.reconcile_from_remote(&remote).unwrap();
        assert_eq!(loaded.state, OpState::RefPublished);
        assert_eq!(loaded.last_remote_head.as_deref(), Some("r2"));
        assert!(loaded.published_refs.contains(&"main".to_string()));
        assert_eq!(SyncCursor::list_in_store(&store).unwrap().len(), 1);
        assert!(matches!(
            loaded.save_to_store(&mut store, 0),
            Err(SyncError::Io(_))
        ));
    }
}
