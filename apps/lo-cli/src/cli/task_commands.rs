use crate::cli::support::{default_db, json_str, Parsed};
use lo_api::escape;
use lo_api::recovery::map_store_error;
use lo_api::{
    batch_result_json, parse_batch_request, value_json, ApiError, BatchExecutor, ErrorCategory,
    HostTaskExecutor, ItemResult, TaskHandle, Value,
};
use lo_domain::{TaskId, TaskState};
use lo_host::LocalHost;
use lo_state_store::Store;
use std::fs;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

fn open_shared_store(p: &Parsed) -> Result<Arc<Mutex<Store>>, ApiError> {
    let db = default_db(p);
    if let Some(parent) = db.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| ApiError::new("STATE_IO", ErrorCategory::Unavailable, e.to_string()))?;
    }
    let mut store = Store::open(&db).map_err(map_store_error)?;
    store.migrate().map_err(map_store_error)?;
    Ok(Arc::new(Mutex::new(store)))
}

fn task_json(snapshot: &lo_api::TaskSnapshot) -> String {
    let state = snapshot.state;
    format!(
        "{{\"task_id\":\"{}\",\"state\":\"{}\",\"terminal\":{},\"must_query_before_retry\":{},\"result\":{},\"correlation_id\":{}}}",
        escape(snapshot.task_id.as_str()),
        escape(state.as_str()),
        state.is_terminal(),
        state.must_query_before_retry(),
        snapshot
            .result
            .as_ref()
            .map(value_json)
            .unwrap_or_else(|| "null".into()),
        snapshot
            .correlation_id
            .as_ref()
            .map(|v| json_str(v))
            .unwrap_or_else(|| "null".into())
    )
}

fn task_id_arg(p: &Parsed, usage: &str) -> Result<TaskId, ApiError> {
    let raw = p
        .args
        .get(1)
        .ok_or_else(|| ApiError::new("USAGE_ERROR", ErrorCategory::Validation, usage))?;
    TaskId::parse(raw.clone()).map_err(|e| {
        ApiError::new(
            "INVALID_TASK_ID",
            ErrorCategory::Validation,
            format!("invalid task id: {e}"),
        )
    })
}

pub(crate) fn task_cmd(p: &Parsed) -> Result<String, ApiError> {
    let sub = p.args.first().map(String::as_str).unwrap_or("");
    match sub {
        "create" => {
            let id = task_id_arg(p, "task create requires <task-id>")?;
            let store = open_shared_store(p)?;
            {
                let guard = store.lock().unwrap_or_else(|e| e.into_inner());
                if guard
                    .get_task(id.as_str())
                    .map_err(map_store_error)?
                    .is_some()
                {
                    return Err(ApiError::new(
                        "TASK_EXISTS",
                        ErrorCategory::Conflict,
                        format!("task {id} already exists"),
                    ));
                }
            }
            let handle = TaskHandle::open(id, store)?;
            Ok(task_json(&handle.snapshot()))
        }
        "show" | "status" => {
            let id = task_id_arg(p, "task show requires <task-id>")?;
            let store = open_shared_store(p)?;
            {
                let guard = store.lock().unwrap_or_else(|e| e.into_inner());
                if guard
                    .get_task(id.as_str())
                    .map_err(map_store_error)?
                    .is_none()
                {
                    return Err(ApiError::new(
                        "TASK_NOT_FOUND",
                        ErrorCategory::NotFound,
                        format!("task {id} not found"),
                    ));
                }
            }
            let handle = TaskHandle::open(id, store)?;
            Ok(task_json(&handle.snapshot()))
        }
        "list" => {
            let store = open_shared_store(p)?;
            let guard = store.lock().unwrap_or_else(|e| e.into_inner());
            let records = guard.list_tasks().map_err(map_store_error)?;
            let items: Vec<String> = records
                .iter()
                .map(|r| {
                    let state = TaskState::parse(&r.state).unwrap_or(TaskState::Created);
                    format!(
                        "{{\"task_id\":\"{}\",\"state\":\"{}\",\"terminal\":{},\"must_query_before_retry\":{},\"result\":{},\"correlation_id\":{}}}",
                        escape(&r.task_id),
                        escape(state.as_str()),
                        state.is_terminal(),
                        state.must_query_before_retry(),
                        r.result_json.clone().unwrap_or_else(|| "null".into()),
                        r.correlation_id
                            .as_ref()
                            .map(|v| json_str(v))
                            .unwrap_or_else(|| "null".into())
                    )
                })
                .collect();
            Ok(format!("{{\"tasks\":[{}]}}", items.join(",")))
        }
        "transition" => {
            let id = task_id_arg(p, "task transition requires <task-id> <STATE>")?;
            let raw = p.args.get(2).ok_or_else(|| {
                ApiError::new(
                    "USAGE_ERROR",
                    ErrorCategory::Validation,
                    "task transition requires <task-id> <STATE>",
                )
            })?;
            let state = TaskState::parse(raw).ok_or_else(|| {
                ApiError::new(
                    "INVALID_TASK_STATE",
                    ErrorCategory::Validation,
                    format!("unknown task state: {raw}"),
                )
            })?;
            let handle = TaskHandle::open(id, open_shared_store(p)?)?;
            handle.transition(state)?;
            Ok(task_json(&handle.snapshot()))
        }
        "cancel" => {
            let id = task_id_arg(p, "task cancel requires <task-id>")?;
            let handle = TaskHandle::open(id, open_shared_store(p)?)?;
            handle.request_cancel()?;
            Ok(task_json(&handle.snapshot()))
        }
        "run" => {
            let usage = "task run requires <task-id> <echo|fail|unknown>";
            let id = task_id_arg(p, usage)?;
            let kind = p
                .args
                .get(2)
                .ok_or_else(|| ApiError::new("USAGE_ERROR", ErrorCategory::Validation, usage))?;
            let job_kind = match kind.as_str() {
                "echo" => "echo",
                "fail" => "fail",
                "unknown" => "unknown",
                _ => {
                    return Err(ApiError::new(
                        "USAGE_ERROR",
                        ErrorCategory::Validation,
                        usage,
                    ))
                }
            };
            if p.background && std::env::var_os("LO_TASK_BACKGROUND_WORKER").is_none() {
                let handle = TaskHandle::open(id.clone(), open_shared_store(p)?)?;
                let snapshot = handle.snapshot();
                if !matches!(
                    snapshot.state,
                    TaskState::Created
                        | TaskState::Validating
                        | TaskState::Planned
                        | TaskState::FailedRetryable
                        | TaskState::Paused
                        | TaskState::PartialSuccess
                ) {
                    return Err(ApiError::new(
                        "TASK_NOT_RUNNABLE",
                        ErrorCategory::Conflict,
                        format!("cannot run task from {}", snapshot.state.as_str()),
                    ));
                }
                let mut command = Command::new(std::env::current_exe().map_err(|e| {
                    ApiError::new(
                        "TASK_SPAWN_FAILED",
                        ErrorCategory::Unavailable,
                        e.to_string(),
                    )
                })?);
                command
                    .args(std::env::args().skip(1).filter(|arg| arg != "--background"))
                    .env("LO_TASK_BACKGROUND_WORKER", "1")
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null());
                #[cfg(windows)]
                {
                    use std::os::windows::process::CommandExt;
                    command.creation_flags(0x0000_0008 | 0x0000_0200);
                }
                // shortcut: detached worker is not a service supervisor; add setsid/service handling if daemonization is required.
                command.spawn().map_err(|e| {
                    ApiError::new(
                        "TASK_SPAWN_FAILED",
                        ErrorCategory::Unavailable,
                        e.to_string(),
                    )
                })?;
                return Ok(task_json(&snapshot));
            }
            let handle = TaskHandle::open(id, open_shared_store(p)?)?;
            let executor = HostTaskExecutor::new(Arc::new(LocalHost::new()));
            handle.run_in_background(&executor, move || match job_kind {
                "fail" => Err(ApiError::new(
                    "TASK_JOB_FAILED",
                    ErrorCategory::Internal,
                    "task job failed",
                )),
                "unknown" => Err(ApiError::new(
                    "TASK_JOB_OUTCOME_UNKNOWN",
                    ErrorCategory::OutcomeUnknown,
                    "task job outcome unknown",
                )),
                _ => Ok(Value::String("ok".into())),
            })?;
            let started = Instant::now();
            loop {
                let snapshot = handle.snapshot();
                if snapshot.state.is_terminal() || snapshot.state.must_query_before_retry() {
                    return Ok(task_json(&snapshot));
                }
                if started.elapsed() >= Duration::from_secs(10) {
                    return Err(ApiError::new(
                        "TASK_WAIT_TIMEOUT",
                        ErrorCategory::Unavailable,
                        format!("task {} did not finish within 10s", snapshot.task_id),
                    ));
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        other => Err(ApiError::new(
            "UNKNOWN_COMMAND",
            ErrorCategory::Validation,
            format!("unknown task subcommand: {other}"),
        )),
    }
}

pub(crate) fn batch_cmd(p: &Parsed) -> Result<String, ApiError> {
    let sub = p.args.first().map(String::as_str).unwrap_or("");
    match sub {
        "preview" | "submit" => {
            let input = p.input.as_ref().ok_or_else(|| {
                ApiError::new(
                    "USAGE_ERROR",
                    ErrorCategory::Validation,
                    "batch requires --input <file>",
                )
            })?;
            let text = fs::read_to_string(input)
                .map_err(|e| ApiError::new("INPUT_IO", ErrorCategory::Validation, e.to_string()))?;
            let default_op = p.operation.as_deref().unwrap_or("batch-cli");
            let request = parse_batch_request(&text, default_op).map_err(|e| {
                ApiError::new("INVALID_BATCH_REQUEST", ErrorCategory::Validation, e)
            })?;
            if sub == "preview" {
                let preview = BatchExecutor::preview(&request);
                return Ok(format!(
                    "{{\"total\":{},\"executable\":{},\"rejected\":{}}}",
                    preview.total, preview.executable, preview.rejected
                ));
            }
            let operation = p.operation.as_ref().ok_or_else(|| {
                ApiError::new(
                    "USAGE_ERROR",
                    ErrorCategory::Validation,
                    "batch submit requires --operation <id>",
                )
            })?;
            if request.operation_id.as_str() != operation.as_str() {
                return Err(ApiError::new(
                    "BATCH_OPERATION_MISMATCH",
                    ErrorCategory::Validation,
                    "batch input operation_id must match --operation",
                ));
            }
            let store = open_shared_store(p)?;
            let mut executor = BatchExecutor::with_store(store.clone());
            let result = executor.execute(&request, |item| {
                let Ok(task_id) = TaskId::parse(item.key.clone()) else {
                    return ItemResult::Error(ApiError::new(
                        "INVALID_TASK_ID",
                        ErrorCategory::Validation,
                        format!("invalid task id: {}", item.key),
                    ));
                };
                let Some(state) = TaskState::parse(&item.payload) else {
                    return ItemResult::Error(ApiError::new(
                        "INVALID_TASK_STATE",
                        ErrorCategory::Validation,
                        format!("unknown task state: {}", item.payload),
                    ));
                };
                match TaskHandle::open(task_id, store.clone()).and_then(|h| h.transition(state)) {
                    Ok(s) => ItemResult::Applied(s.as_str().to_string()),
                    Err(e) => ItemResult::Error(e),
                }
            })?;
            Ok(batch_result_json(&result))
        }
        "show" => {
            let op = p.operation.as_ref().ok_or_else(|| {
                ApiError::new(
                    "USAGE_ERROR",
                    ErrorCategory::Validation,
                    "batch show requires --operation <id>",
                )
            })?;
            let store = open_shared_store(p)?;
            let guard = store.lock().unwrap_or_else(|e| e.into_inner());
            match guard.operation_status(op).map_err(map_store_error)? {
                Some((status, result)) if status == "COMPLETED" => {
                    Ok(result.unwrap_or_else(|| "null".into()))
                }
                Some((status, result)) => Err(ApiError::new(
                    "BATCH_NOT_READY",
                    ErrorCategory::Conflict,
                    format!(
                        "batch operation {op} is {status}: {}",
                        result.unwrap_or_default()
                    ),
                )),
                None => Err(ApiError::new(
                    "BATCH_NOT_FOUND",
                    ErrorCategory::NotFound,
                    format!("batch operation {op} not found"),
                )),
            }
        }
        other => Err(ApiError::new(
            "UNKNOWN_COMMAND",
            ErrorCategory::Validation,
            format!("unknown batch subcommand: {other}"),
        )),
    }
}
