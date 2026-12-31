use crate::cli::support::*;
use crate::CLI_VERSION;
use lo_api::recovery::map_store_error;
use lo_api::workspace::WorkspaceIndex;
use lo_api::{escape, ApiError, ErrorCategory};
use lo_domain::{BranchState, TaskState};
use lo_lore_adapter::{default_lore_binary, CancelToken};
use lo_state_store::hash_request;
use std::fs;
use std::sync::Arc;
use std::time::Duration;

pub(crate) fn execute(p: &Parsed) -> Result<String, ApiError> {
    let vcs = make_vcs(p.offline);
    match p.command.as_str() {
        "version" => Ok(format!(
            "{{\"version\":\"{CLI_VERSION}\",\"contract_version\":\"1.0.0\"}}"
        )),
        "doctor" => Ok(format!(
            "{{\"cli_version\":\"{CLI_VERSION}\",\"platform\":\"{}\",\"lore_binary\":\"{}\"}}",
            escape(std::env::consts::OS),
            escape(&default_lore_binary())
        )),
        "storage" => crate::cli::storage_commands::storage_cmd(p),
        "task" => crate::cli::task_commands::task_cmd(p),
        "objectstore" => crate::cli::objectstore_commands::objectstore_cmd(p),
        "conflict" => crate::cli::conflict_commands::conflict_cmd(p),
        "batch" => crate::cli::task_commands::batch_cmd(p),
        "task-status" => match p.args.first().and_then(|s| TaskState::parse(s)) {
            Some(state) => Ok(task_status_data(state)),
            None => Err(ApiError::new(
                "INVALID_TASK_STATE",
                ErrorCategory::Validation,
                match p.args.first() {
                    Some(v) => format!("unknown task state: {v}"),
                    None => "task-status requires STATE".to_string(),
                },
            )),
        },
        "capabilities" => Ok(vcs.capabilities().to_json()),
        "init" => {
            let (url, path) = match p.args.first().map(String::as_str) {
                Some(first) if first.contains("://") => {
                    let path = p
                        .args
                        .get(1)
                        .map(|s| path_from_arg(s))
                        .unwrap_or_else(|| default_repo(p));
                    (first.to_string(), path)
                }
                Some(path_arg) => (String::new(), path_from_arg(path_arg)),
                None => (String::new(), default_repo(p)),
            };
            let desc = p.description.clone().unwrap_or_default();
            let out = vcs.init(&url, &path, &desc)?;
            if out.exit_code == 0 {
                record_repository_aggregate(p, &path)?;
            }
            Ok(vcs_data(&out.stdout, &out.stderr, out.exit_code))
        }
        "open" => {
            let path = p
                .args
                .first()
                .map(|s| path_from_arg(s))
                .unwrap_or_else(|| default_repo(p));
            let out = vcs.open(&path)?;
            if out.exit_code == 0 {
                record_repository_aggregate(p, &path)?;
            }
            Ok(vcs_data(&out.stdout, &out.stderr, out.exit_code))
        }
        "clone" => {
            let url = p.args.first().ok_or_else(|| {
                ApiError::new(
                    "USAGE_ERROR",
                    ErrorCategory::Validation,
                    "clone requires <url> <path>",
                )
            })?;
            let path = p.args.get(1).ok_or_else(|| {
                ApiError::new(
                    "USAGE_ERROR",
                    ErrorCategory::Validation,
                    "clone requires <url> <path>",
                )
            })?;
            let clone_path = path_from_arg(path);
            let out = vcs.clone(url, &clone_path, p.branch.as_deref())?;
            if out.exit_code == 0 {
                record_repository_aggregate(p, &clone_path)?;
            }
            Ok(vcs_data(&out.stdout, &out.stderr, out.exit_code))
        }
        "scan" => {
            let path = p
                .args
                .first()
                .map(|s| path_from_arg(s))
                .unwrap_or_else(|| default_repo(p));
            let cache = index_cache_path(&path);
            let mut idx = WorkspaceIndex::new_persistent(&path, &cache);
            let report = if p.full || p.scan {
                idx.scan_full()?
            } else {
                idx.load_or_scan(false)?
            };
            Ok(scan_json(&report))
        }
        "status" => {
            let path = p
                .args
                .first()
                .map(|s| path_from_arg(s))
                .unwrap_or_else(|| default_repo(p));
            let cache = index_cache_path(&path);
            let mut idx = WorkspaceIndex::new_persistent(&path, &cache);
            let report = idx.load_or_scan(p.scan)?;
            let out = vcs.status(&path, p.scan)?;
            Ok(format!(
                "{{\"workspace\":{},\"vcs\":{}}}",
                scan_json(&report),
                vcs_data(&out.stdout, &out.stderr, out.exit_code)
            ))
        }
        "stage" | "add" => {
            let repo = default_repo(p);
            let files: Vec<String> = if p.args.is_empty() {
                vec![".".to_string()]
            } else {
                p.args.clone()
            };
            let out = vcs.stage(&repo, &files)?;
            Ok(vcs_data(&out.stdout, &out.stderr, out.exit_code))
        }
        "commit" => {
            let msg = p.args.first().ok_or_else(|| {
                ApiError::new(
                    "USAGE_ERROR",
                    ErrorCategory::Validation,
                    "commit requires <message>",
                )
            })?;
            let repo = default_repo(p);
            if p.guarded {
                let cache = index_cache_path(&repo);
                let mut idx = WorkspaceIndex::new_persistent(&repo, &cache);
                let out = idx.commit_guarded(&vcs, msg)?;
                return Ok(vcs_data(&out.stdout, &out.stderr, out.exit_code));
            }
            let token = CancelToken::new();
            let cancel_file = p
                .operation
                .as_ref()
                .map(|id| crate::cli::operation_commands::cancel_path(&default_db(p), id));
            if let Some(cf) = &cancel_file {
                if cf.exists() {
                    token.cancel();
                }
            }
            let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
            let watcher = cancel_file.clone().map(|cf| {
                let token = token.clone();
                let stop = stop.clone();
                std::thread::spawn(move || {
                    while !stop.load(std::sync::atomic::Ordering::Relaxed) {
                        if cf.exists() {
                            token.cancel();
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(20));
                    }
                })
            });
            let result = vcs.commit(&repo, msg, Some(&token));
            if let Some(w) = watcher {
                stop.store(true, std::sync::atomic::Ordering::Relaxed);
                let _ = w.join();
            }
            if let Some(cf) = &cancel_file {
                let _ = fs::remove_file(cf);
            }
            let out = result?;
            for e in &out.events {
                emit_progress(p, p.operation.as_deref().unwrap_or("commit"), e);
            }
            Ok(vcs_data(&out.stdout, &out.stderr, out.exit_code))
        }
        "diff" => {
            let path = default_repo(p);
            let out = vcs.diff(&path)?;
            let bytes = out
                .stdout_bytes
                .unwrap_or_else(|| out.stdout.clone().into_bytes());
            match String::from_utf8(bytes) {
                Ok(text) => Ok(vcs_data(&text, &out.stderr, out.exit_code)),
                Err(e) => Ok(format!(
                    "{{\"encoding\":\"base64\",\"stdout\":\"{}\",\"stderr\":\"{}\",\"exit_code\":{}}}",
                    base64_encode(&e.into_bytes()),
                    escape(&out.stderr),
                    out.exit_code
                )),
            }
        }
        "log" => {
            let path = default_repo(p);
            let out = vcs.log(&path)?;
            Ok(vcs_data(&out.stdout, &out.stderr, out.exit_code))
        }
        "show" => {
            let rev = p.args.first().ok_or_else(|| {
                ApiError::new(
                    "USAGE_ERROR",
                    ErrorCategory::Validation,
                    "show requires <revision> <file>",
                )
            })?;
            let file = p.args.get(1).ok_or_else(|| {
                ApiError::new(
                    "USAGE_ERROR",
                    ErrorCategory::Validation,
                    "show requires <revision> <file>",
                )
            })?;
            let out = vcs.show(&default_repo(p), rev, file)?;
            let bytes = out
                .stdout_bytes
                .unwrap_or_else(|| out.stdout.clone().into_bytes());
            match String::from_utf8(bytes) {
                Ok(text) => Ok(format!("{{\"content\":\"{}\"}}", escape(&text))),
                Err(e) => Ok(format!(
                    "{{\"encoding\":\"base64\",\"content\":\"{}\"}}",
                    base64_encode(&e.into_bytes())
                )),
            }
        }
        "branch" => {
            let sub = p.args.first().ok_or_else(|| {
                ApiError::new(
                    "USAGE_ERROR",
                    ErrorCategory::Validation,
                    "branch requires <list|create|switch|archive|rename|copy|delete> ...",
                )
            })?;
            let path = default_repo(p);
            match sub.as_str() {
                "list" => {
                    let out = vcs.branch_list(&path)?;
                    Ok(vcs_data(&out.stdout, &out.stderr, out.exit_code))
                }
                "create" => {
                    let name = p.args.get(1).ok_or_else(|| {
                        ApiError::new(
                            "USAGE_ERROR",
                            ErrorCategory::Validation,
                            "branch create requires <name>",
                        )
                    })?;
                    let out = vcs.branch_create(&path, name)?;
                    if out.exit_code == 0 {
                        record_branch_aggregate(p, name, BranchState::Active)?;
                    }
                    Ok(vcs_data(&out.stdout, &out.stderr, out.exit_code))
                }
                "switch" => {
                    let name = p.args.get(1).ok_or_else(|| {
                        ApiError::new(
                            "USAGE_ERROR",
                            ErrorCategory::Validation,
                            "branch switch requires <name>",
                        )
                    })?;
                    let out = vcs.branch_switch(&path, name)?;
                    if out.exit_code == 0 {
                        record_branch_aggregate(p, name, BranchState::Active)?;
                    }
                    Ok(vcs_data(&out.stdout, &out.stderr, out.exit_code))
                }
                "archive" => {
                    let name = p.args.get(1).ok_or_else(|| {
                        ApiError::new(
                            "USAGE_ERROR",
                            ErrorCategory::Validation,
                            "branch archive requires <name>",
                        )
                    })?;
                    if p.dry_run {
                        return Ok(format!("{{\"preview\":true,\"action\":\"branch.archive\",\"branch\":\"{}\",\"mutated\":false}}", escape(name)));
                    }
                    if !p.confirm {
                        return Err(ApiError::new("CONFIRMATION_REQUIRED", ErrorCategory::Validation,
                            format!("branch archive {name} requires --dry-run or --confirm (non-interactive safe)")));
                    }
                    let out = vcs.branch_archive(&path, name)?;
                    if out.exit_code == 0 {
                        record_branch_aggregate(p, name, BranchState::Archived)?;
                    }
                    Ok(vcs_data(&out.stdout, &out.stderr, out.exit_code))
                }
                "rename" => {
                    let _ = vcs.branch_rename(
                        &path,
                        p.args.get(1).map(|s| s.as_str()).unwrap_or(""),
                        p.args.get(2).map(|s| s.as_str()).unwrap_or(""),
                    )?;
                    unreachable!()
                }
                "copy" => {
                    let _ = vcs.branch_copy(
                        &path,
                        p.args.get(1).map(|s| s.as_str()).unwrap_or(""),
                        p.args.get(2).map(|s| s.as_str()).unwrap_or(""),
                    )?;
                    unreachable!()
                }
                "delete" => {
                    let _ =
                        vcs.branch_delete(&path, p.args.get(1).map(|s| s.as_str()).unwrap_or(""))?;
                    unreachable!()
                }
                other => Err(ApiError::new(
                    "USAGE_ERROR",
                    ErrorCategory::Validation,
                    format!("unknown branch subcommand: {other}"),
                )),
            }
        }
        "merge" => {
            let branch = p.args.first().ok_or_else(|| {
                ApiError::new(
                    "USAGE_ERROR",
                    ErrorCategory::Validation,
                    "merge requires <revision>",
                )
            })?;
            let out = vcs.merge(&default_repo(p), branch)?;
            Ok(vcs_data(&out.stdout, &out.stderr, out.exit_code))
        }
        "resolve" => {
            let strategy = p.args.first().ok_or_else(|| {
                ApiError::new(
                    "USAGE_ERROR",
                    ErrorCategory::Validation,
                    "resolve requires <mine|theirs> [path...]",
                )
            })?;
            let paths = if p.args.len() > 1 {
                p.args[1..].to_vec()
            } else {
                Vec::new()
            };
            let out = vcs.resolve_conflict(&default_repo(p), strategy, &paths)?;
            Ok(vcs_data(&out.stdout, &out.stderr, out.exit_code))
        }
        "rebase" => {
            let _ = vcs.rebase(
                &default_repo(p),
                p.args.first().map(|s| s.as_str()).unwrap_or(""),
            )?;
            unreachable!()
        }
        "cherry-pick" => {
            let _ = vcs.cherry_pick(
                &default_repo(p),
                p.args.first().map(|s| s.as_str()).unwrap_or(""),
            )?;
            unreachable!()
        }
        "revert" => {
            let _ = vcs.revert(
                &default_repo(p),
                p.args.first().map(|s| s.as_str()).unwrap_or(""),
            )?;
            unreachable!()
        }
        "push" => {
            let out = vcs.push(&default_repo(p))?;
            Ok(vcs_data(&out.stdout, &out.stderr, out.exit_code))
        }
        "sync" => {
            let out = vcs.sync(&default_repo(p))?;
            Ok(vcs_data(&out.stdout, &out.stderr, out.exit_code))
        }
        "sync-session" => crate::cli::sync_commands::sync_cmd(p),
        "verify" => {
            let out = vcs.verify(&default_repo(p))?;
            Ok(vcs_data(&out.stdout, &out.stderr, out.exit_code))
        }
        "fragment" => {
            let sub = p.args.first().map(|s| s.as_str()).unwrap_or("");
            if sub != "query" {
                return Err(ApiError::new(
                    "USAGE_ERROR",
                    ErrorCategory::Validation,
                    "fragment requires query <address>",
                ));
            }
            let addr = p.args.get(1).ok_or_else(|| {
                ApiError::new(
                    "USAGE_ERROR",
                    ErrorCategory::Validation,
                    "fragment query requires <address>",
                )
            })?;
            let out = vcs.fragment_query(&default_repo(p), addr)?;
            Ok(vcs_data(&out.stdout, &out.stderr, out.exit_code))
        }
        "recovery" => crate::cli::operation_commands::recovery_cmd(p),
        "operation" => crate::cli::operation_commands::operation_cmd(p),
        "server" => crate::cli::server_commands::server_cmd(p),
        "bundle" => crate::cli::bundle_commands::bundle_cmd(p),
        "workflow" => crate::cli::workflow_commands::workflow_cmd(p),
        other => Err(ApiError::new(
            "UNKNOWN_COMMAND",
            ErrorCategory::Validation,
            format!("unknown command: {other}"),
        )),
    }
}

pub(crate) fn is_mutating(command: &str) -> bool {
    matches!(
        command,
        "init"
            | "clone"
            | "stage"
            | "add"
            | "commit"
            | "branch"
            | "push"
            | "sync"
            | "merge"
            | "resolve"
            | "rebase"
            | "cherry-pick"
            | "revert"
    )
}

pub(crate) fn run_with_operation(p: &Parsed) -> Result<String, ApiError> {
    if !is_mutating(&p.command) {
        return execute(p);
    }
    let Some(op_id) = &p.operation else {
        return execute(p);
    };
    let mut store = crate::cli::operation_commands::open_store(p)?;
    let request_json = format!(
        "{{\"command\":\"{}\",\"args\":[{}]}}",
        escape(&p.command),
        p.args
            .iter()
            .map(|a| json_str(a))
            .collect::<Vec<_>>()
            .join(",")
    );
    let hash = hash_request(request_json.as_bytes());
    match store
        .begin_operation(op_id, &hash)
        .map_err(map_store_error)?
    {
        lo_state_store::BeginOutcome::Existing {
            status,
            result_json,
        } => {
            return match status.as_str() {
                "COMPLETED" => Ok(result_json.unwrap_or_else(|| "null".into())),
                "OUTCOME_UNKNOWN" => Err(ApiError::new("OUTCOME_UNKNOWN", ErrorCategory::OutcomeUnknown,
                    format!("operation {op_id} outcome unknown; run `lo operation query --operation {op_id}` or recovery reconcile before retry"))),
                "FAILED" => Err(ApiError::new("OPERATION_FAILED", ErrorCategory::Conflict,
                    format!("operation {op_id} previously failed: {}", result_json.unwrap_or_default()))),
                _ => Err(ApiError::new("OPERATION_IN_PROGRESS", ErrorCategory::Conflict,
                    format!("operation {op_id} is {status}; query before retrying"))),
            };
        }
        lo_state_store::BeginOutcome::Conflict => {
            return Err(ApiError::new(
                "OPERATION_ID_CONFLICT",
                ErrorCategory::Conflict,
                format!("operation id {op_id} already exists with a different request hash"),
            ));
        }
        lo_state_store::BeginOutcome::Started => {}
    }
    match execute(p) {
        Ok(data) => {
            store
                .complete_operation(op_id, &data)
                .map_err(map_store_error)?;
            Ok(data)
        }
        Err(e) => {
            if e.category == ErrorCategory::OutcomeUnknown {
                store
                    .mark_operation_unknown(op_id, &e.message)
                    .map_err(map_store_error)?;
            } else {
                store
                    .mark_operation_failed(op_id, &format!("{}: {}", e.code, e.message))
                    .map_err(map_store_error)?;
            }
            Err(e)
        }
    }
}
