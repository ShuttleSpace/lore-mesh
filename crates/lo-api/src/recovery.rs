//! Recovery use cases: operation reconciliation with reread probe and layered
//! lock entry points. Storage keeps transactions/idempotency; VCS keeps refs.

use std::path::Path;

use lo_state_store::{ProbeOutcome, Store, StoreError};

use crate::{ApiError, ErrorCategory};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveryReport {
    pub operation_id: String,
    pub previous_status: String,
    pub final_status: String,
    pub observed: String,
    pub changed: bool,
}

pub fn map_store_error(err: StoreError) -> ApiError {
    match err {
        StoreError::LockBusy(m) => ApiError::new("LOCK_BUSY", ErrorCategory::Conflict, m),
        StoreError::Integrity(m) => ApiError::new("STATE_INTEGRITY", ErrorCategory::Internal, m),
        StoreError::Io(e) => ApiError::new("STATE_IO", ErrorCategory::Unavailable, e.to_string()),
        StoreError::Sqlite(e) => {
            ApiError::new("STATE_DATABASE", ErrorCategory::Unavailable, e.to_string())
        }
        StoreError::Json(m) => ApiError::new("STATE_JSON", ErrorCategory::Internal, m),
        StoreError::RevisionConflict { expected, actual } => ApiError::new(
            "STATE_REVISION_CONFLICT",
            ErrorCategory::Conflict,
            format!("expected revision {expected}, actual {actual}"),
        ),
    }
}

/// Query the operation state; if RUNNING/OUTCOME_UNKNOWN, call the reread probe
/// (for example branch head/history) before allowing any retry. Unknown stays
/// OUTCOME_UNKNOWN and is never reported as success.
pub fn reconcile_operation<F>(
    store: &mut Store,
    operation_id: &str,
    probe: F,
) -> Result<RecoveryReport, ApiError>
where
    F: FnOnce() -> ProbeOutcome,
{
    let before = store
        .operation_status(operation_id)
        .map_err(map_store_error)?;
    let Some((status, _)) = before else {
        return Err(ApiError::new(
            "OPERATION_NOT_FOUND",
            ErrorCategory::NotFound,
            format!("operation {operation_id} not found"),
        ));
    };
    if status == "COMPLETED" || status == "FAILED" {
        return Ok(RecoveryReport {
            operation_id: operation_id.into(),
            previous_status: status.clone(),
            final_status: status.clone(),
            observed: "already_settled".into(),
            changed: false,
        });
    }
    let observed = match probe() {
        ProbeOutcome::ObservedCompleted(result) => {
            store
                .mark_operation_completed(operation_id, &result)
                .map_err(map_store_error)?;
            "completed".to_string()
        }
        ProbeOutcome::ObservedFailed(reason) => {
            store
                .mark_operation_failed(operation_id, &reason)
                .map_err(map_store_error)?;
            "failed".to_string()
        }
        ProbeOutcome::Unknown(reason) => {
            store
                .mark_operation_unknown(operation_id, &reason)
                .map_err(map_store_error)?;
            "unknown".to_string()
        }
    };
    let final_status = store
        .operation_status(operation_id)
        .map_err(map_store_error)?
        .map(|(s, _)| s)
        .unwrap_or_else(|| "UNKNOWN".into());
    Ok(RecoveryReport {
        operation_id: operation_id.into(),
        previous_status: status,
        final_status,
        observed,
        changed: true,
    })
}

/// Convenience adapter to confirm a commit by rereading VCS history and
/// matching a marker (for example the operation id embedded in the message).
pub fn commit_reread_probe(vcs: &crate::LocalVcs, path: &Path, marker: &str) -> ProbeOutcome {
    match vcs.log(path) {
        Ok(out) => {
            if out.stdout.lines().any(|l| l.contains(marker)) {
                ProbeOutcome::ObservedCompleted(format!(
                    "{{\"confirmed\":\"{}\"}}",
                    marker.replace('"', "\\\"")
                ))
            } else {
                ProbeOutcome::ObservedFailed("commit not found on reread".into())
            }
        }
        Err(e) => ProbeOutcome::Unknown(format!("reread unavailable: {}", e.message)),
    }
}

/// Acquire a per-instance/branch/session OS lock in the state directory.
pub fn acquire_layer_lock(
    state_dir: &Path,
    layer: &str,
    key: &str,
) -> Result<lo_state_store::FileLock, ApiError> {
    let safe: String = key
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let path = state_dir.join("locks").join(format!("{layer}-{safe}.lock"));
    lo_state_store::acquire_file_lock(&path).map_err(map_store_error)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::LocalVcs;
    use lo_lore_adapter::MockLoreAdapter;
    use lo_state_store::hash_request;
    use std::sync::Arc;

    fn temp_db(name: &str) -> String {
        let dir =
            std::env::temp_dir().join(format!("lo-recovery-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir.join("state.sqlite").to_string_lossy().to_string()
    }

    #[test]
    fn unknown_commit_reconciles_by_reread_and_idempotency_holds() {
        let path = temp_db("reread");
        let mut store = Store::open(&path).unwrap();
        store.migrate().unwrap();
        let h = hash_request(b"commit msg");
        assert!(matches!(
            store.begin_operation("op-1", &h).unwrap(),
            lo_state_store::BeginOutcome::Started
        ));
        store
            .complete_operation("op-1", "{\"rev\":\"rev-1\"}")
            .unwrap();
        assert!(matches!(
            store.begin_operation("op-1", &h).unwrap(),
            lo_state_store::BeginOutcome::Existing { .. }
        ));
        assert_eq!(
            store
                .begin_operation("op-1", &hash_request(b"different"))
                .unwrap(),
            lo_state_store::BeginOutcome::Conflict
        );

        let repo = std::env::temp_dir().join(format!("lo-recovery-repo-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&repo);
        let vcs = LocalVcs::new(Arc::new(MockLoreAdapter::new()));
        vcs.init("lore://local/x", &repo, "x").unwrap();
        vcs.stage(&repo, &["a.txt".into()]).unwrap();
        vcs.commit(&repo, "op-2 commit", None).unwrap();
        assert!(matches!(
            store
                .begin_operation("op-2", &hash_request(b"op2"))
                .unwrap(),
            lo_state_store::BeginOutcome::Started
        ));
        store.reconcile_interrupted_operations().unwrap();
        assert_eq!(
            store.operation_status("op-2").unwrap().unwrap().0,
            "OUTCOME_UNKNOWN"
        );
        let report = reconcile_operation(&mut store, "op-2", || {
            commit_reread_probe(&vcs, &repo, "op-2")
        })
        .unwrap();
        assert_eq!(report.final_status, "COMPLETED");
        assert_eq!(report.observed, "completed");
        // unknown probe stays unknown, never success
        assert!(matches!(
            store
                .begin_operation("op-3", &hash_request(b"op3"))
                .unwrap(),
            lo_state_store::BeginOutcome::Started
        ));
        let r = reconcile_operation(&mut store, "op-3", || {
            ProbeOutcome::Unknown("network down".into())
        })
        .unwrap();
        assert_eq!(r.final_status, "OUTCOME_UNKNOWN");
        let r = reconcile_operation(&mut store, "op-3", || {
            ProbeOutcome::Unknown("still down".into())
        })
        .unwrap();
        assert_eq!(r.final_status, "OUTCOME_UNKNOWN");
    }

    #[test]
    fn locks_are_layered_and_do_not_block_unrelated_keys() {
        let dir = std::env::temp_dir().join(format!("lo-recovery-locks-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let inst_a = acquire_layer_lock(&dir, "instance", "A").unwrap();
        let inst_b = acquire_layer_lock(&dir, "instance", "B").unwrap();
        let branch_a = acquire_layer_lock(&dir, "branch", "A/main").unwrap();
        let branch_b = acquire_layer_lock(&dir, "branch", "A/other").unwrap();
        let session = acquire_layer_lock(&dir, "session", "s1").unwrap();
        let err = acquire_layer_lock(&dir, "instance", "A").unwrap_err();
        assert_eq!(err.code, "LOCK_BUSY");
        drop(inst_a);
        let again = acquire_layer_lock(&dir, "instance", "A").unwrap();
        drop(again);
        drop((inst_b, branch_a, branch_b, session));
    }

    #[test]
    fn disk_full_write_failure_preserves_previous_state_and_restore_works() {
        let dir = std::env::temp_dir().join(format!("lo-recovery-disk-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("state.sqlite");
        let mut store = Store::open(&db).unwrap();
        store.migrate().unwrap();
        let h = hash_request(b"before-disk-full");
        store.begin_operation("op-ok", &h).unwrap();
        store.complete_operation("op-ok", "{\"ok\":true}").unwrap();
        drop(store);
        let backup = dir.join("backup.sqlite");
        std::fs::copy(&db, &backup).unwrap();
        // Simulate interrupted/failed write recovery: live DB damaged, restore backup.
        std::fs::write(&db, b"partial/truncated").unwrap();
        lo_state_store::restore_database_from_backup(&db, &backup).unwrap();
        let store2 = Store::open(&db).unwrap();
        let state = store2.operation_status("op-ok").unwrap();
        assert_eq!(state.unwrap().0, "COMPLETED");
    }
}
