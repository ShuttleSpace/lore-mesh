use crate::cli::support::{default_db, default_db_for, default_repo, Parsed};
use lo_api::recovery::{acquire_layer_lock, map_store_error, reconcile_operation, RecoveryReport};
use lo_api::{escape, ApiError, ErrorCategory};
use lo_state_store::{ProbeOutcome, Store};
use std::fs;
use std::path::{Path, PathBuf};

pub(crate) fn cancel_path(db: &Path, operation: &str) -> PathBuf {
    let safe: String = operation
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let mut s = db.as_os_str().to_os_string();
    s.push(format!(".cancel-{safe}"));
    PathBuf::from(s)
}

fn recovery_report_json(r: &RecoveryReport) -> String {
    format!("{{\"operation_id\":\"{}\",\"previous_status\":\"{}\",\"final_status\":\"{}\",\"observed\":\"{}\",\"changed\":{}}}",
        escape(&r.operation_id), escape(&r.previous_status), escape(&r.final_status), escape(&r.observed), r.changed)
}

pub(crate) fn open_store_at(p: &Parsed, repo: &Path) -> Result<Store, ApiError> {
    let db = default_db_for(p, repo);
    if let Some(parent) = db.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| ApiError::new("STATE_IO", ErrorCategory::Unavailable, e.to_string()))?;
    }
    let mut store = Store::open(&db).map_err(map_store_error)?;
    store.migrate().map_err(map_store_error)?;
    Ok(store)
}

pub(crate) fn open_store(p: &Parsed) -> Result<Store, ApiError> {
    open_store_at(p, &default_repo(p))
}

pub(crate) fn recovery_cmd(p: &Parsed) -> Result<String, ApiError> {
    let sub = p.args.first().map(|s| s.as_str()).unwrap_or("");
    if sub == "locks" {
        let dir = default_db(p)
            .parent()
            .map(|x| x.to_path_buf())
            .unwrap_or_else(|| PathBuf::from("."));
        let lock = acquire_layer_lock(&dir, "instance", "default").map_err(|e| e)?;
        let path = lock.path().display().to_string();
        drop(lock);
        return Ok(format!("{{\"layers\":[\"instance\",\"branch\",\"session\"],\"lock_path\":\"{}\",\"acquired\":true}}", escape(&path)));
    }
    if sub == "restore" {
        let backup = p.backup.as_ref().ok_or_else(|| {
            ApiError::new(
                "USAGE_ERROR",
                ErrorCategory::Validation,
                "recovery restore requires --backup <path>",
            )
        })?;
        let live = default_db(p);
        let mut check = Store::open(backup).map_err(map_store_error)?;
        let ok = check.integrity_check().map_err(map_store_error)?;
        if !ok {
            return Err(ApiError::new(
                "STATE_INTEGRITY",
                ErrorCategory::Internal,
                "backup integrity_check failed",
            ));
        }
        if p.dry_run {
            return Ok(format!("{{\"preview\":true,\"action\":\"recovery.restore\",\"backup\":\"{}\",\"live\":\"{}\",\"integrity_ok\":true,\"mutated\":false}}", escape(backup), escape(&live.display().to_string())));
        }
        if !p.confirm {
            return Err(ApiError::new(
                "CONFIRMATION_REQUIRED",
                ErrorCategory::Validation,
                "recovery restore requires --dry-run or --confirm (non-interactive safe)",
            ));
        }
        lo_state_store::restore_database_from_backup(&live, Path::new(backup))
            .map_err(map_store_error)?;
        return Ok(format!("{{\"preview\":false,\"action\":\"recovery.restore\",\"backup\":\"{}\",\"live\":\"{}\",\"restored\":true}}", escape(backup), escape(&live.display().to_string())));
    }
    if sub != "reconcile" {
        return Err(ApiError::new("USAGE_ERROR", ErrorCategory::Validation, "recovery requires reconcile --operation <id> --observed <completed|failed|unknown> | locks | restore --backup <path>"));
    }
    let op = p.operation.as_ref().ok_or_else(|| {
        ApiError::new(
            "USAGE_ERROR",
            ErrorCategory::Validation,
            "recovery reconcile requires --operation <id>",
        )
    })?;
    let observed = p.observed.as_deref().ok_or_else(|| {
        ApiError::new(
            "USAGE_ERROR",
            ErrorCategory::Validation,
            "recovery reconcile requires --observed completed|failed|unknown",
        )
    })?;
    let result = p.result.clone().unwrap_or_else(|| "{}".to_string());
    let mut store = open_store(p)?;
    let report = reconcile_operation(&mut store, op, || match observed {
        "completed" => ProbeOutcome::ObservedCompleted(result.clone()),
        "failed" => ProbeOutcome::ObservedFailed(result.clone()),
        "unknown" => ProbeOutcome::Unknown(result.clone()),
        other => ProbeOutcome::Unknown(format!("unrecognized observed value: {other}")),
    })?;
    Ok(recovery_report_json(&report))
}

pub(crate) fn operation_cmd(p: &Parsed) -> Result<String, ApiError> {
    let sub = p.args.first().map(|s| s.as_str()).unwrap_or("");
    let mut store = open_store(p)?;
    match sub {
        "query" | "status" => {
            if let Some(id) = &p.operation {
                match store.operation_status(id).map_err(map_store_error)? {
                    Some((status, result)) => Ok(format!(
                        "{{\"operation_id\":\"{}\",\"status\":\"{}\",\"result\":{}}}",
                        escape(id),
                        escape(&status),
                        result.unwrap_or_else(|| "null".into())
                    )),
                    None => Err(ApiError::new(
                        "OPERATION_NOT_FOUND",
                        ErrorCategory::NotFound,
                        format!("operation {id} not found"),
                    )),
                }
            } else {
                let ids = store.operation_ids().map_err(map_store_error)?;
                let items: Vec<String> = ids
                    .into_iter()
                    .map(|id| {
                        let (status, result) = store
                            .operation_status(&id)
                            .ok()
                            .flatten()
                            .unwrap_or(("UNKNOWN".into(), None));
                        format!(
                            "{{\"operation_id\":\"{}\",\"status\":\"{}\",\"result\":{}}}",
                            escape(&id),
                            escape(&status),
                            result.unwrap_or_else(|| "null".into())
                        )
                    })
                    .collect();
                Ok(format!("{{\"operations\":[{}]}}", items.join(",")))
            }
        }
        "cancel" => {
            let id = p.operation.as_ref().ok_or_else(|| {
                ApiError::new(
                    "USAGE_ERROR",
                    ErrorCategory::Validation,
                    "operation cancel requires --operation <id>",
                )
            })?;
            let state = store.operation_status(id).map_err(map_store_error)?;
            match state {
                None => Err(ApiError::new(
                    "OPERATION_NOT_FOUND",
                    ErrorCategory::NotFound,
                    format!("operation {id} not found"),
                )),
                Some((status, _)) if status == "OUTCOME_UNKNOWN" => Err(ApiError::new(
                    "OUTCOME_UNKNOWN",
                    ErrorCategory::OutcomeUnknown,
                    "operation outcome unknown; query/reconcile before retry or cancel",
                )),
                Some((status, _)) if status == "COMPLETED" || status == "FAILED" => Ok(format!(
                    "{{\"operation_id\":\"{}\",\"status\":\"{}\",\"cancel_requested\":false}}",
                    escape(id),
                    escape(&status)
                )),
                Some(_) => {
                    let cf = cancel_path(&default_db(p), id);
                    fs::write(&cf, "cancel").map_err(|e| {
                        ApiError::new("STATE_IO", ErrorCategory::Unavailable, e.to_string())
                    })?;
                    Ok(format!("{{\"operation_id\":\"{}\",\"status\":\"RUNNING\",\"cancel_requested\":true,\"signal\":\"{}\"}}", escape(id), escape(&cf.display().to_string())))
                }
            }
        }
        "resume" => recovery_cmd(p),
        other => Err(ApiError::new(
            "USAGE_ERROR",
            ErrorCategory::Validation,
            format!("unknown operation subcommand: {other}"),
        )),
    }
}
