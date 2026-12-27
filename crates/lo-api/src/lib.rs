//! Application boundary: injected context, task handles and batch semantics.
//! Depends on lo-domain and host contract only; no global state.

pub mod recovery;
pub mod vcs;
pub mod workspace;
pub use vcs::LocalVcs;

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

use lo_domain::{DomainError, OperationId, TaskId, TaskState};
use lo_host::Host;
use lo_state_store::{BeginOutcome, Store, StoreError};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ErrorCategory {
    Validation,
    Conflict,
    Permission,
    NotFound,
    Unsupported,
    Unavailable,
    Transient,
    Internal,
    OutcomeUnknown,
}

impl ErrorCategory {
    pub fn as_str(&self) -> &'static str {
        match self {
            ErrorCategory::Validation => "VALIDATION",
            ErrorCategory::Conflict => "CONFLICT",
            ErrorCategory::Permission => "PERMISSION",
            ErrorCategory::NotFound => "NOT_FOUND",
            ErrorCategory::Unsupported => "UNSUPPORTED",
            ErrorCategory::Unavailable => "UNAVAILABLE",
            ErrorCategory::Transient => "TRANSIENT",
            ErrorCategory::Internal => "INTERNAL",
            ErrorCategory::OutcomeUnknown => "OUTCOME_UNKNOWN",
        }
    }

    pub fn default_retryable(&self) -> bool {
        matches!(self, ErrorCategory::Transient | ErrorCategory::Unavailable)
    }

    fn parse(value: &str) -> Option<Self> {
        Some(match value {
            "VALIDATION" => ErrorCategory::Validation,
            "CONFLICT" => ErrorCategory::Conflict,
            "PERMISSION" => ErrorCategory::Permission,
            "NOT_FOUND" => ErrorCategory::NotFound,
            "UNSUPPORTED" => ErrorCategory::Unsupported,
            "UNAVAILABLE" => ErrorCategory::Unavailable,
            "TRANSIENT" => ErrorCategory::Transient,
            "INTERNAL" => ErrorCategory::Internal,
            "OUTCOME_UNKNOWN" => ErrorCategory::OutcomeUnknown,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApiError {
    pub code: String,
    pub category: ErrorCategory,
    pub message: String,
    pub retryable: bool,
    pub recovery: String,
    pub correlation_id: Option<String>,
}

impl ApiError {
    pub fn new(code: &str, category: ErrorCategory, message: impl Into<String>) -> Self {
        let retryable = category.default_retryable();
        let recovery = match category {
            ErrorCategory::Validation => "fix_input",
            ErrorCategory::Conflict => "refresh_and_retry",
            ErrorCategory::Permission => "grant_permission",
            ErrorCategory::NotFound => "check_resource",
            ErrorCategory::Unsupported => "choose_supported_platform",
            ErrorCategory::Unavailable => "retry_later",
            ErrorCategory::Transient => "retry_with_backoff",
            ErrorCategory::Internal => "report_error",
            ErrorCategory::OutcomeUnknown => "query_operation_before_retry",
        };
        Self {
            code: code.to_string(),
            category,
            message: message.into(),
            retryable,
            recovery: recovery.to_string(),
            correlation_id: None,
        }
    }

    pub fn with_correlation_id(mut self, id: impl Into<String>) -> Self {
        self.correlation_id = Some(id.into());
        self
    }

    pub fn to_json(&self) -> String {
        let corr = match &self.correlation_id {
            Some(v) => format!("\"{}\"", escape(v)),
            None => "null".to_string(),
        };
        format!(
            "{{\"code\":\"{}\",\"category\":\"{}\",\"message\":\"{}\",\"retryable\":{},\"recovery\":\"{}\",\"correlation_id\":{}}}",
            escape(&self.code), self.category.as_str(), escape(&self.message),
            self.retryable, escape(&self.recovery), corr
        )
    }
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for ApiError {}

impl From<DomainError> for ApiError {
    fn from(err: DomainError) -> Self {
        let (code, category) = match &err {
            DomainError::InvalidTransition { .. } => {
                ("INVALID_TASK_TRANSITION", ErrorCategory::Conflict)
            }
            DomainError::InvalidBranchTransition { .. }
            | DomainError::InvalidRepositoryTransition { .. }
            | DomainError::InvalidReplicaTransition { .. }
            | DomainError::InvalidConflictTransition { .. }
            | DomainError::InvalidSyncTransition { .. }
            | DomainError::InvalidBundleTransition { .. }
            | DomainError::InvalidConflictState { .. } => {
                ("INVALID_DOMAIN_TRANSITION", ErrorCategory::Conflict)
            }
            DomainError::StaleVersion { .. } => ("STALE_VERSION", ErrorCategory::Conflict),
            DomainError::StaleGeneration { .. } => ("STALE_GENERATION", ErrorCategory::Conflict),
            DomainError::StaleSyncPlan => ("STALE_SYNC_PLAN", ErrorCategory::Conflict),
            DomainError::ApprovalRequired => ("APPROVAL_REQUIRED", ErrorCategory::Conflict),
            _ => ("INVALID_DOMAIN_INPUT", ErrorCategory::Validation),
        };
        ApiError::new(code, category, err.to_string())
    }
}

/// Stable CLI exit code mapping for structured API errors.
pub fn exit_code_for_category(category: &ErrorCategory) -> i32 {
    match category {
        ErrorCategory::Internal => 1,
        ErrorCategory::Validation => 3,
        ErrorCategory::NotFound => 4,
        ErrorCategory::Conflict => 5,
        ErrorCategory::Permission => 6,
        ErrorCategory::Unsupported => 7,
        ErrorCategory::Unavailable => 8,
        ErrorCategory::Transient => 9,
        ErrorCategory::OutcomeUnknown => 10,
    }
}

pub fn exit_code_for_error(error: &ApiError) -> i32 {
    exit_code_for_category(&error.category)
}

/// Redact secret-looking values from strings before they reach logs or CLI
/// output. Covers JSON-style `"key":"value"` and `key=value` forms.
pub fn redact_secrets(input: &str) -> String {
    const SENSITIVE: &[&str] = &[
        "token",
        "secret",
        "password",
        "passwd",
        "authorization",
        "private_key",
        "credential",
        "api_key",
        "access_key",
        "refresh_token",
    ];
    let chars: Vec<char> = input.chars().collect();
    let lower: Vec<char> = input.to_ascii_lowercase().chars().collect();
    let mut out = String::with_capacity(input.len());
    let mut i = 0usize;
    while i < chars.len() {
        let mut hit = false;
        for key in SENSITIVE {
            let klen = key.len();
            if i + klen > chars.len() {
                continue;
            }
            let candidate: String = lower[i..i + klen].iter().collect();
            if candidate != *key {
                continue;
            }
            if i > 0 && (chars[i - 1].is_ascii_alphanumeric() || chars[i - 1] == '_') {
                continue;
            }
            let mut j = i + klen;
            if j < chars.len() && (chars[j] == '"' || chars[j] == '\'') {
                j += 1;
            }
            while j < chars.len() && chars[j].is_whitespace() {
                j += 1;
            }
            if j >= chars.len() || (chars[j] != ':' && chars[j] != '=') {
                continue;
            }
            j += 1;
            while j < chars.len() && chars[j].is_whitespace() {
                j += 1;
            }
            let quote = if j < chars.len() && (chars[j] == '"' || chars[j] == '\'') {
                let q = chars[j];
                j += 1;
                Some(q)
            } else {
                None
            };
            let value_start = j;
            if quote.is_some() {
                while j < chars.len() && chars[j] != quote.unwrap() {
                    j += 1;
                }
                if j < chars.len() {
                    j += 1;
                }
            } else {
                while j < chars.len()
                    && !chars[j].is_whitespace()
                    && chars[j] != ','
                    && chars[j] != '&'
                    && chars[j] != ';'
                {
                    j += 1;
                }
            }
            out.extend(&chars[i..value_start]);
            out.push_str("[REDACTED]");
            if let Some(q) = quote {
                out.push(q);
            }
            i = j;
            hit = true;
            break;
        }
        if !hit {
            out.push(chars[i]);
            i += 1;
        }
    }
    out
}

pub fn escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

pub trait Config: Send + Sync {
    fn instance_id(&self) -> &str;
    fn get(&self, key: &str) -> Option<String>;
}

pub trait Executor: Send + Sync {
    fn execute(
        &self,
        task_id: &str,
        job: Box<dyn FnOnce() + Send + 'static>,
    ) -> Result<(), ApiError>;
}

/// Adapts a platform `Host::spawn_task` implementation to the API executor seam.
pub struct HostTaskExecutor {
    host: Arc<dyn Host>,
}

impl HostTaskExecutor {
    pub fn new(host: Arc<dyn Host>) -> Self {
        Self { host }
    }
}

impl Executor for HostTaskExecutor {
    fn execute(
        &self,
        task_id: &str,
        job: Box<dyn FnOnce() + Send + 'static>,
    ) -> Result<(), ApiError> {
        self.host.spawn_task(task_id, job).map_err(|err| {
            ApiError::new(
                "TASK_EXECUTOR_UNAVAILABLE",
                ErrorCategory::Unavailable,
                format!("{}: {}", err.code, err.message),
            )
        })
    }
}

pub trait CredentialProvider: Send + Sync {
    fn get(&self, key: &str) -> Result<String, ApiError>;
}

/// Durable repository/branch aggregate seam (P1-05). Aggregate snapshots are
/// the source of truth; callers keep legacy control-state read paths for migration.
pub trait RepositoryAggregateStore: Send + Sync {
    fn get_repository_aggregate(&self, repo_id: &str) -> Result<Option<(u64, String)>, ApiError>;
    fn list_repository_aggregates(&self) -> Result<Vec<(String, u64, String)>, ApiError>;
    fn save_repository_aggregate(
        &self,
        repo_id: &str,
        expected_version: u64,
        state_json: &str,
    ) -> Result<u64, ApiError>;
    fn get_branch_aggregate(
        &self,
        repo_id: &str,
        branch: &str,
    ) -> Result<Option<(u64, String)>, ApiError>;
    fn list_branch_aggregates(&self, repo_id: &str)
        -> Result<Vec<(String, u64, String)>, ApiError>;
    fn save_branch_aggregate(
        &self,
        repo_id: &str,
        branch: &str,
        expected_version: u64,
        state_json: &str,
    ) -> Result<u64, ApiError>;
}

#[derive(Debug)]
pub struct ResourceBudget {
    limit: usize,
    in_use: Mutex<usize>,
}

impl ResourceBudget {
    pub fn new(limit: usize) -> Self {
        Self {
            limit,
            in_use: Mutex::new(0),
        }
    }

    pub fn limit(&self) -> usize {
        self.limit
    }

    pub fn in_use(&self) -> usize {
        *self.in_use.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Acquires one unit. The returned permit releases the unit on drop, so
    /// cancellation and error paths cannot leak budget.
    pub fn try_acquire(&self) -> Result<ResourcePermit<'_>, ApiError> {
        let mut used = self.in_use.lock().unwrap_or_else(|e| e.into_inner());
        if *used >= self.limit {
            return Err(ApiError::new(
                "RESOURCE_BUDGET_EXHAUSTED",
                ErrorCategory::Unavailable,
                "resource budget exhausted",
            ));
        }
        *used += 1;
        Ok(ResourcePermit { budget: self })
    }
}

/// RAII permit for one unit of a `ResourceBudget`.
pub struct ResourcePermit<'a> {
    budget: &'a ResourceBudget,
}

impl Drop for ResourcePermit<'_> {
    fn drop(&mut self) {
        let mut used = self.budget.in_use.lock().unwrap_or_else(|e| e.into_inner());
        *used = used.saturating_sub(1);
    }
}

pub struct LoContext {
    instance_id: String,
    config: Arc<dyn Config>,
    executor: Arc<dyn Executor>,
    host: Arc<dyn Host>,
    credentials: Arc<dyn CredentialProvider>,
    budget: Arc<ResourceBudget>,
}

impl LoContext {
    pub fn new(
        config: Arc<dyn Config>,
        executor: Arc<dyn Executor>,
        host: Arc<dyn Host>,
        credentials: Arc<dyn CredentialProvider>,
        budget: Arc<ResourceBudget>,
    ) -> Self {
        Self {
            instance_id: config.instance_id().to_string(),
            config,
            executor,
            host,
            credentials,
            budget,
        }
    }

    pub fn instance_id(&self) -> &str {
        &self.instance_id
    }

    pub fn config(&self) -> &Arc<dyn Config> {
        &self.config
    }

    pub fn executor(&self) -> &Arc<dyn Executor> {
        &self.executor
    }

    pub fn host(&self) -> &Arc<dyn Host> {
        &self.host
    }

    pub fn credentials(&self) -> &Arc<dyn CredentialProvider> {
        &self.credentials
    }

    pub fn budget(&self) -> &Arc<ResourceBudget> {
        &self.budget
    }

    /// Run a durable task on the injected executor while holding one budget
    /// permit for the lifetime of the job.
    pub fn run_task<F>(&self, handle: &TaskHandle, job: F) -> Result<(), ApiError>
    where
        F: FnOnce() -> Result<Value, ApiError> + Send + 'static,
    {
        let budget = self.budget.clone();
        handle.run_in_background(self.executor.as_ref(), move || {
            let _permit = budget.try_acquire()?;
            job()
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    Null,
    Bool(bool),
    Int(i64),
    String(String),
    Bytes(Vec<u8>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Handle {
    Resource(lo_host::ResourceHandle),
    Task(TaskId),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventCursor {
    sequence: u64,
}

impl EventCursor {
    pub fn new(sequence: u64) -> Self {
        Self { sequence }
    }

    pub fn sequence(&self) -> u64 {
        self.sequence
    }

    pub fn advance(&mut self, next: u64) -> Result<u64, ApiError> {
        if next <= self.sequence {
            return Err(ApiError::new(
                "CURSOR_NOT_ADVANCING",
                ErrorCategory::Conflict,
                "cursor must advance strictly",
            ));
        }
        self.sequence = next;
        Ok(self.sequence)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ObservedOutcome {
    Completed,
    PartialSuccess,
    FailedRetryable,
    FailedPermanent,
    Cancelled,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum JsonValue {
    Null,
    Bool(bool),
    Int(i64),
    Str(String),
    Arr(Vec<JsonValue>),
    Obj(Vec<(String, JsonValue)>),
}

impl JsonValue {
    fn get(&self, key: &str) -> Option<&JsonValue> {
        match self {
            JsonValue::Obj(fields) => fields.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }
    fn str_field(&self, key: &str) -> Result<String, String> {
        match self.get(key) {
            Some(JsonValue::Str(v)) => Ok(v.clone()),
            _ => Err(format!("missing string field {key}")),
        }
    }
    fn int_field(&self, key: &str) -> Result<i64, String> {
        match self.get(key) {
            Some(JsonValue::Int(v)) => Ok(*v),
            _ => Err(format!("missing integer field {key}")),
        }
    }
    fn bool_field(&self, key: &str) -> Result<bool, String> {
        match self.get(key) {
            Some(JsonValue::Bool(v)) => Ok(*v),
            _ => Err(format!("missing bool field {key}")),
        }
    }
}

fn json_string(value: &str) -> String {
    format!("\"{}\"", escape(value))
}

fn encode_hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn decode_hex(value: &str) -> Result<Vec<u8>, String> {
    if value.len() % 2 != 0 {
        return Err("odd hex length".into());
    }
    let mut out = Vec::with_capacity(value.len() / 2);
    let chars: Vec<char> = value.chars().collect();
    for pair in chars.chunks(2) {
        let byte = u8::from_str_radix(&format!("{}{}", pair[0], pair[1]), 16)
            .map_err(|_| "invalid hex".to_string())?;
        out.push(byte);
    }
    Ok(out)
}

fn encode_value(value: &Value) -> String {
    match value {
        Value::Null => "null".into(),
        Value::Bool(v) => v.to_string(),
        Value::Int(v) => v.to_string(),
        Value::String(v) => json_string(v),
        Value::Bytes(v) => format!("{{\"bytes\":{}}}", json_string(&encode_hex(v))),
    }
}

fn decode_value(value: &JsonValue) -> Result<Value, String> {
    Ok(match value {
        JsonValue::Null => Value::Null,
        JsonValue::Bool(v) => Value::Bool(*v),
        JsonValue::Int(v) => Value::Int(*v),
        JsonValue::Str(v) => Value::String(v.clone()),
        JsonValue::Obj(_) => {
            let bytes = value.str_field("bytes")?;
            Value::Bytes(decode_hex(&bytes)?)
        }
        JsonValue::Arr(_) => return Err("unexpected array in task result".into()),
    })
}

fn encode_error(err: &ApiError) -> JsonValue {
    JsonValue::Obj(vec![
        ("code".into(), JsonValue::Str(err.code.clone())),
        (
            "category".into(),
            JsonValue::Str(err.category.as_str().into()),
        ),
        ("message".into(), JsonValue::Str(err.message.clone())),
        ("retryable".into(), JsonValue::Bool(err.retryable)),
        ("recovery".into(), JsonValue::Str(err.recovery.clone())),
        (
            "correlation_id".into(),
            err.correlation_id
                .clone()
                .map(JsonValue::Str)
                .unwrap_or(JsonValue::Null),
        ),
    ])
}

fn decode_error(value: &JsonValue) -> Result<ApiError, String> {
    let category = ErrorCategory::parse(&value.str_field("category")?)
        .ok_or_else(|| "unknown error category".to_string())?;
    let correlation_id = match value.get("correlation_id") {
        Some(JsonValue::Str(v)) => Some(v.clone()),
        Some(JsonValue::Null) => None,
        _ => return Err("invalid correlation_id".into()),
    };
    Ok(ApiError {
        code: value.str_field("code")?,
        category,
        message: value.str_field("message")?,
        retryable: value.bool_field("retryable")?,
        recovery: value.str_field("recovery")?,
        correlation_id,
    })
}

/// Serialize a task result value using the API contract's canonical JSON form.
pub fn value_json(value: &Value) -> String {
    encode_value(value)
}

/// Serialize a BatchResult as the stored/idempotent JSON representation.
pub fn batch_result_json(result: &BatchResult) -> String {
    encode_batch_result(result)
}

/// Parse the CLI/batch JSON request document into a BatchRequest.
pub fn parse_workflow_steps(input: &str) -> Result<Vec<Vec<String>>, String> {
    let root = parse_json(input)?;
    let Some(JsonValue::Arr(steps)) = root.get("steps") else {
        return Err("workflow requires a steps array".into());
    };
    let mut result = Vec::with_capacity(steps.len());
    for (index, step) in steps.iter().enumerate() {
        let Some(JsonValue::Arr(argv)) = step.get("argv") else {
            return Err(format!("step {index} requires argv array"));
        };
        let mut args = Vec::with_capacity(argv.len());
        for value in argv {
            let JsonValue::Str(arg) = value else {
                return Err(format!("step {index} argv entries must be strings"));
            };
            args.push(arg.clone());
        }
        if args.is_empty() {
            return Err(format!("step {index} argv must not be empty"));
        }
        result.push(args);
    }
    Ok(result)
}

pub fn parse_batch_request(
    input: &str,
    default_operation_id: &str,
) -> Result<BatchRequest, String> {
    let root = parse_json(input)?;
    let operation_id = root
        .get("operation_id")
        .and_then(|v| match v {
            JsonValue::Str(s) => Some(s.clone()),
            _ => None,
        })
        .unwrap_or_else(|| default_operation_id.to_string());
    OperationId::parse(&operation_id).map_err(|e| e.to_string())?;
    let operation_id = OperationId::parse(&operation_id).map_err(|e| e.to_string())?;
    let request_hash = root.str_field("request_hash").unwrap_or_default();
    let allow_partial = root
        .get("allow_partial")
        .and_then(|v| match v {
            JsonValue::Bool(b) => Some(*b),
            _ => None,
        })
        .unwrap_or(false);
    let Some(JsonValue::Arr(items)) = root.get("items") else {
        return Err("missing batch items".into());
    };
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        out.push(BatchItem {
            key: item.str_field("key")?,
            payload: item.str_field("payload")?,
        });
    }
    Ok(BatchRequest {
        operation_id,
        request_hash,
        items: out,
        allow_partial,
    })
}

/// Decode a persisted BatchResult JSON document.
pub fn decode_batch_result_json(input: &str) -> Result<BatchResult, String> {
    decode_batch_result(input)
}

fn encode_batch_result(result: &BatchResult) -> String {
    let results = result
        .results
        .iter()
        .map(|item| {
            let (kind, value) = match item {
                ItemResult::Applied(v) => ("applied", JsonValue::Str(v.clone())),
                ItemResult::Partial(v) => ("partial", JsonValue::Str(v.clone())),
                ItemResult::Skipped(v) => ("skipped", JsonValue::Str(v.clone())),
                ItemResult::Error(e) => ("error", encode_error(e)),
            };
            JsonValue::Obj(vec![
                ("kind".into(), JsonValue::Str(kind.into())),
                ("value".into(), value),
            ])
        })
        .collect();
    let root = JsonValue::Obj(vec![
        (
            "operation_id".into(),
            JsonValue::Str(result.operation_id.as_str().into()),
        ),
        ("partial".into(), JsonValue::Bool(result.partial)),
        ("results".into(), JsonValue::Arr(results)),
    ]);
    encode_json(&root)
}

fn decode_batch_result(input: &str) -> Result<BatchResult, String> {
    let root = parse_json(input)?;
    let operation_id =
        OperationId::parse(&root.str_field("operation_id")?).map_err(|e| e.to_string())?;
    let partial = root.bool_field("partial")?;
    let Some(JsonValue::Arr(items)) = root.get("results") else {
        return Err("missing batch results".into());
    };
    let mut results = Vec::with_capacity(items.len());
    for item in items {
        let kind = item.str_field("kind")?;
        let value = item
            .get("value")
            .ok_or_else(|| "missing value".to_string())?;
        results.push(match kind.as_str() {
            "applied" => ItemResult::Applied(str_value(value)?),
            "partial" => ItemResult::Partial(str_value(value)?),
            "skipped" => ItemResult::Skipped(str_value(value)?),
            "error" => ItemResult::Error(decode_error(value)?),
            _ => return Err("unknown batch result kind".into()),
        });
    }
    Ok(BatchResult {
        operation_id,
        results,
        partial,
    })
}

fn str_value(value: &JsonValue) -> Result<String, String> {
    match value {
        JsonValue::Str(v) => Ok(v.clone()),
        _ => Err("expected string".into()),
    }
}

fn parse_json(input: &str) -> Result<JsonValue, String> {
    let chars: Vec<char> = input.chars().collect();
    let mut pos = 0usize;
    let value = parse_json_value(&chars, &mut pos)?;
    skip_ws(&chars, &mut pos);
    if pos != chars.len() {
        return Err("trailing JSON content".into());
    }
    Ok(value)
}

fn skip_ws(chars: &[char], pos: &mut usize) {
    while *pos < chars.len() && chars[*pos].is_whitespace() {
        *pos += 1;
    }
}

fn parse_json_value(chars: &[char], pos: &mut usize) -> Result<JsonValue, String> {
    skip_ws(chars, pos);
    let Some(c) = chars.get(*pos).copied() else {
        return Err("unexpected end of JSON".into());
    };
    match c {
        'n' => {
            expect_literal(chars, pos, "null")?;
            Ok(JsonValue::Null)
        }
        't' => {
            expect_literal(chars, pos, "true")?;
            Ok(JsonValue::Bool(true))
        }
        'f' => {
            expect_literal(chars, pos, "false")?;
            Ok(JsonValue::Bool(false))
        }
        '"' => Ok(JsonValue::Str(parse_json_string(chars, pos)?)),
        '[' => {
            *pos += 1;
            let mut items = Vec::new();
            skip_ws(chars, pos);
            if chars.get(*pos) == Some(&']') {
                *pos += 1;
                return Ok(JsonValue::Arr(items));
            }
            loop {
                items.push(parse_json_value(chars, pos)?);
                skip_ws(chars, pos);
                match chars.get(*pos) {
                    Some(',') => *pos += 1,
                    Some(']') => {
                        *pos += 1;
                        break;
                    }
                    _ => return Err("expected , or ]".into()),
                }
            }
            Ok(JsonValue::Arr(items))
        }
        '{' => {
            *pos += 1;
            let mut fields = Vec::new();
            skip_ws(chars, pos);
            if chars.get(*pos) == Some(&'}') {
                *pos += 1;
                return Ok(JsonValue::Obj(fields));
            }
            loop {
                skip_ws(chars, pos);
                let key = parse_json_string(chars, pos)?;
                skip_ws(chars, pos);
                if chars.get(*pos) != Some(&':') {
                    return Err("expected :".into());
                }
                *pos += 1;
                let value = parse_json_value(chars, pos)?;
                fields.push((key, value));
                skip_ws(chars, pos);
                match chars.get(*pos) {
                    Some(',') => *pos += 1,
                    Some('}') => {
                        *pos += 1;
                        break;
                    }
                    _ => return Err("expected , or }".into()),
                }
            }
            Ok(JsonValue::Obj(fields))
        }
        '-' | '0'..='9' => {
            let start = *pos;
            if c == '-' {
                *pos += 1;
            }
            while *pos < chars.len() && chars[*pos].is_ascii_digit() {
                *pos += 1;
            }
            let text: String = chars[start..*pos].iter().collect();
            Ok(JsonValue::Int(
                text.parse().map_err(|_| "invalid integer".to_string())?,
            ))
        }
        _ => Err("unexpected JSON token".into()),
    }
}

fn expect_literal(chars: &[char], pos: &mut usize, literal: &str) -> Result<(), String> {
    for expected in literal.chars() {
        if chars.get(*pos) != Some(&expected) {
            return Err("invalid JSON literal".into());
        }
        *pos += 1;
    }
    Ok(())
}

fn parse_json_string(chars: &[char], pos: &mut usize) -> Result<String, String> {
    if chars.get(*pos) != Some(&'"') {
        return Err("expected string".into());
    }
    *pos += 1;
    let mut out = String::new();
    while let Some(c) = chars.get(*pos).copied() {
        *pos += 1;
        match c {
            '"' => return Ok(out),
            '\\' => {
                let escaped = *chars.get(*pos).ok_or_else(|| "bad escape".to_string())?;
                *pos += 1;
                match escaped {
                    '"' => out.push('"'),
                    '\\' => out.push('\\'),
                    '/' => out.push('/'),
                    'n' => out.push('\n'),
                    'r' => out.push('\r'),
                    't' => out.push('\t'),
                    'b' => out.push('\u{0008}'),
                    'f' => out.push('\u{000c}'),
                    'u' => {
                        let mut code = 0u32;
                        for _ in 0..4 {
                            let digit = *chars
                                .get(*pos)
                                .ok_or_else(|| "bad unicode escape".to_string())?;
                            *pos += 1;
                            code = code * 16
                                + digit
                                    .to_digit(16)
                                    .ok_or_else(|| "bad unicode escape".to_string())?;
                        }
                        out.push(
                            char::from_u32(code).ok_or_else(|| "invalid codepoint".to_string())?,
                        );
                    }
                    _ => return Err("unknown escape".into()),
                }
            }
            c if (c as u32) < 0x20 => return Err("control character in string".into()),
            c => out.push(c),
        }
    }
    Err("unterminated string".into())
}

fn encode_json(value: &JsonValue) -> String {
    match value {
        JsonValue::Null => "null".into(),
        JsonValue::Bool(v) => v.to_string(),
        JsonValue::Int(v) => v.to_string(),
        JsonValue::Str(v) => json_string(v),
        JsonValue::Arr(items) => {
            let body: Vec<String> = items.iter().map(encode_json).collect();
            format!("[{}]", body.join(","))
        }
        JsonValue::Obj(fields) => {
            let body: Vec<String> = fields
                .iter()
                .map(|(k, v)| format!("{}:{}", json_string(k), encode_json(v)))
                .collect();
            format!("{{{}}}", body.join(","))
        }
    }
}

fn store_api_error(err: StoreError) -> ApiError {
    ApiError::new(
        "PERSIST_FAILED",
        ErrorCategory::Internal,
        format!("control state persistence failed: {err}"),
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskSnapshot {
    pub task_id: TaskId,
    pub state: TaskState,
    pub result: Option<Value>,
    pub correlation_id: Option<String>,
}

struct TaskInner {
    task: lo_domain::Task,
    result: Option<Value>,
    correlation_id: Option<String>,
    store: Option<Arc<Mutex<Store>>>,
}

#[derive(Clone)]
pub struct TaskHandle {
    inner: Arc<Mutex<TaskInner>>,
}

impl std::fmt::Debug for TaskHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        f.debug_struct("TaskHandle")
            .field("task", &inner.task)
            .field("result", &inner.result)
            .field("correlation_id", &inner.correlation_id)
            .field("persistent", &inner.store.is_some())
            .finish()
    }
}

impl TaskInner {
    fn persist(&self) -> Result<(), ApiError> {
        let Some(store) = &self.store else {
            return Ok(());
        };
        let result_json = self.result.as_ref().map(encode_value);
        let mut guard = store.lock().unwrap_or_else(|e| e.into_inner());
        guard
            .put_task(
                self.task.id.as_str(),
                self.task.state.as_str(),
                result_json.as_deref(),
                self.correlation_id.as_deref(),
            )
            .map_err(store_api_error)
    }
}

impl TaskHandle {
    pub fn new(task_id: TaskId) -> Self {
        Self {
            inner: Arc::new(Mutex::new(TaskInner {
                task: lo_domain::Task::new(task_id),
                result: None,
                correlation_id: None,
                store: None,
            })),
        }
    }

    /// Open or create a durable task in `state_dir/state.db`. This is the
    /// convenience entry point for CLI/FFI callers that only know a state dir.
    pub fn open_at(task_id: TaskId, state_dir: &Path) -> Result<Self, ApiError> {
        std::fs::create_dir_all(state_dir).map_err(|e| {
            ApiError::new(
                "STATE_STORE_UNAVAILABLE",
                ErrorCategory::Unavailable,
                format!("create state dir: {e}"),
            )
        })?;
        let mut store = Store::open(&state_dir.join("state.db")).map_err(store_api_error)?;
        store.migrate().map_err(store_api_error)?;
        Self::open(task_id, Arc::new(Mutex::new(store)))
    }

    /// Open a task backed by the durable control-state store. Existing state
    /// and result are restored; an unseen task is created atomically.
    pub fn open(task_id: TaskId, store: Arc<Mutex<Store>>) -> Result<Self, ApiError> {
        let mut task = lo_domain::Task::new(task_id.clone());
        let mut result = None;
        let mut correlation_id = None;
        {
            let mut guard = store.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(record) = guard.get_task(task_id.as_str()).map_err(store_api_error)? {
                task.state = TaskState::parse(&record.state).ok_or_else(|| {
                    ApiError::new(
                        "CORRUPT_TASK_STATE",
                        ErrorCategory::Internal,
                        format!("unknown persisted task state {}", record.state),
                    )
                })?;
                correlation_id = record.correlation_id;
                if let Some(json) = record.result_json {
                    result = Some(
                        decode_value(&parse_json(&json).map_err(|e| {
                            ApiError::new("CORRUPT_TASK_RESULT", ErrorCategory::Internal, e)
                        })?)
                        .map_err(|e| {
                            ApiError::new("CORRUPT_TASK_RESULT", ErrorCategory::Internal, e)
                        })?,
                    );
                }
            } else {
                guard
                    .put_task(task_id.as_str(), task.state.as_str(), None, None)
                    .map_err(store_api_error)?;
            }
        }
        Ok(Self {
            inner: Arc::new(Mutex::new(TaskInner {
                task,
                result,
                correlation_id,
                store: Some(store),
            })),
        })
    }

    pub fn task_id(&self) -> TaskId {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .task
            .id
            .clone()
    }

    pub fn state(&self) -> TaskState {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .task
            .state
    }

    pub fn transition(&self, to: TaskState) -> Result<TaskState, ApiError> {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let previous = inner.task.state;
        inner.task.apply(to)?;
        if let Err(err) = inner.persist() {
            inner.task.state = previous;
            return Err(err);
        }
        Ok(inner.task.state)
    }

    pub fn request_cancel(&self) -> Result<TaskState, ApiError> {
        let current = self.state();
        let target = match current {
            TaskState::Created
            | TaskState::Validating
            | TaskState::Planned
            | TaskState::FailedRetryable
            | TaskState::PartialSuccess => TaskState::Cancelled,
            TaskState::Running | TaskState::Paused | TaskState::PauseRequested => {
                TaskState::CancelRequested
            }
            TaskState::CancelRequested => TaskState::Cancelled,
            _ => {
                return Err(ApiError::new(
                    "CANCEL_NOT_ALLOWED",
                    ErrorCategory::Conflict,
                    format!("cannot cancel from {}", current.as_str()),
                ))
            }
        };
        self.transition(target)
    }

    /// A killed/unknown process can leave the outcome unknown. No retry is
    /// allowed until an explicit observation resolves that state.
    pub fn mark_outcome_unknown(&self) -> Result<TaskState, ApiError> {
        self.transition(TaskState::OutcomeUnknown)
    }

    pub fn resolve_outcome(&self, observed: ObservedOutcome) -> Result<TaskState, ApiError> {
        if self.state() != TaskState::OutcomeUnknown {
            return Err(ApiError::new(
                "OUTCOME_NOT_UNKNOWN",
                ErrorCategory::Conflict,
                "resolve_outcome requires OUTCOME_UNKNOWN",
            ));
        }
        let target = match observed {
            ObservedOutcome::Completed => TaskState::Completed,
            ObservedOutcome::PartialSuccess => TaskState::PartialSuccess,
            ObservedOutcome::FailedRetryable => TaskState::FailedRetryable,
            ObservedOutcome::FailedPermanent => TaskState::FailedPermanent,
            ObservedOutcome::Cancelled => TaskState::Cancelled,
        };
        self.transition(target)
    }

    pub fn resume(&self) -> Result<TaskState, ApiError> {
        match self.state() {
            TaskState::Paused | TaskState::FailedRetryable | TaskState::PartialSuccess => {
                self.transition(TaskState::Running)
            }
            TaskState::OutcomeUnknown => Err(ApiError::new(
                "QUERY_REQUIRED",
                ErrorCategory::OutcomeUnknown,
                "query outcome before resume",
            )),
            other => Err(ApiError::new(
                "RESUME_NOT_ALLOWED",
                ErrorCategory::Conflict,
                format!("cannot resume from {}", other.as_str()),
            )),
        }
    }

    pub fn set_result(&self, value: Value) -> Result<(), ApiError> {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let previous = inner.result.replace(value);
        if let Err(err) = inner.persist() {
            inner.result = previous;
            return Err(err);
        }
        Ok(())
    }

    pub fn set_correlation_id(&self, id: impl Into<String>) -> Result<(), ApiError> {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let previous = inner.correlation_id.replace(id.into());
        if let Err(err) = inner.persist() {
            inner.correlation_id = previous;
            return Err(err);
        }
        Ok(())
    }

    pub fn snapshot(&self) -> TaskSnapshot {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        TaskSnapshot {
            task_id: inner.task.id.clone(),
            state: inner.task.state,
            result: inner.result.clone(),
            correlation_id: inner.correlation_id.clone(),
        }
    }

    /// Start a durable task on an executor. The RUNNING state is persisted
    /// before submission; completion updates the same record from the worker.
    pub fn run_in_background<F>(&self, executor: &dyn Executor, job: F) -> Result<(), ApiError>
    where
        F: FnOnce() -> Result<Value, ApiError> + Send + 'static,
    {
        self.begin_background()?;
        let handle = self.clone();
        let wrapped = move || {
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(job));
            handle.finish_background(outcome);
        };
        if let Err(err) = executor.execute(self.task_id().as_str(), Box::new(wrapped)) {
            let target = if err.category.default_retryable() {
                TaskState::FailedRetryable
            } else {
                TaskState::FailedPermanent
            };
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if inner.task.state == TaskState::Running {
                let previous_state = inner.task.state;
                let previous_result = inner.result.clone();
                if inner.task.apply(target).is_ok() {
                    inner.result = Some(Value::String(err.to_json()));
                    if inner.persist().is_err() {
                        inner.task.state = previous_state;
                        inner.result = previous_result;
                    }
                }
            }
            return Err(err);
        }
        Ok(())
    }

    fn begin_background(&self) -> Result<(), ApiError> {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let previous_state = inner.task.state;
        let previous_result = inner.result.clone();
        let path: &[TaskState] = match previous_state {
            TaskState::Created => &[
                TaskState::Validating,
                TaskState::Planned,
                TaskState::Running,
            ],
            TaskState::Validating => &[TaskState::Planned, TaskState::Running],
            TaskState::Planned => &[TaskState::Running],
            TaskState::FailedRetryable | TaskState::Paused | TaskState::PartialSuccess => {
                &[TaskState::Running]
            }
            other => {
                return Err(ApiError::new(
                    "TASK_NOT_RUNNABLE",
                    ErrorCategory::Conflict,
                    format!("cannot run task from {}", other.as_str()),
                ))
            }
        };
        for next in path {
            if let Err(err) = inner.task.apply(*next) {
                inner.task.state = previous_state;
                return Err(err.into());
            }
        }
        inner.result = None;
        if let Err(err) = inner.persist() {
            inner.task.state = previous_state;
            inner.result = previous_result;
            return Err(err);
        }
        Ok(())
    }

    fn finish_background(
        &self,
        outcome: Result<Result<Value, ApiError>, Box<dyn std::any::Any + Send>>,
    ) {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        let current = inner.task.state;
        if current != TaskState::Running && current != TaskState::CancelRequested {
            return;
        }
        let (mut target, result) = match outcome {
            Ok(Ok(value)) => (TaskState::Completed, Some(value)),
            Ok(Err(err)) => {
                let target = match &err.category {
                    ErrorCategory::OutcomeUnknown => TaskState::OutcomeUnknown,
                    category if category.default_retryable() => TaskState::FailedRetryable,
                    _ => TaskState::FailedPermanent,
                };
                (target, Some(Value::String(err.to_json())))
            }
            Err(_) => (
                TaskState::OutcomeUnknown,
                Some(Value::String(
                    ApiError::new(
                        "TASK_PANICKED",
                        ErrorCategory::OutcomeUnknown,
                        "background task panicked",
                    )
                    .to_json(),
                )),
            ),
        };
        if current == TaskState::CancelRequested
            && target != TaskState::Completed
            && target != TaskState::OutcomeUnknown
        {
            target = TaskState::Cancelled;
        }
        let previous_result = inner.result.clone();
        if inner.task.apply(target).is_err() {
            return;
        }
        inner.result = result;
        if inner.persist().is_err() {
            inner.task.state = current;
            inner.result = previous_result;
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchItem {
    pub key: String,
    pub payload: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ItemResult {
    Applied(String),
    Partial(String),
    Skipped(String),
    Error(ApiError),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchPreview {
    pub total: usize,
    pub executable: usize,
    pub rejected: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchRequest {
    pub operation_id: OperationId,
    pub request_hash: String,
    pub items: Vec<BatchItem>,
    pub allow_partial: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BatchResult {
    pub operation_id: OperationId,
    pub results: Vec<ItemResult>,
    pub partial: bool,
}

impl BatchResult {
    pub fn has_errors(&self) -> bool {
        self.results
            .iter()
            .any(|r| matches!(r, ItemResult::Error(_)))
    }
}

#[derive(Default)]
pub struct BatchExecutor {
    history: HashMap<String, (String, BatchResult)>,
    store: Option<Arc<Mutex<Store>>>,
}

impl BatchExecutor {
    pub fn with_store(store: Arc<Mutex<Store>>) -> Self {
        Self {
            history: HashMap::new(),
            store: Some(store),
        }
    }

    pub fn preview(request: &BatchRequest) -> BatchPreview {
        if request.request_hash.trim().is_empty() {
            return BatchPreview {
                total: request.items.len(),
                executable: 0,
                rejected: request.items.len(),
            };
        }
        let rejected = request
            .items
            .iter()
            .filter(|i| i.key.trim().is_empty())
            .count();
        BatchPreview {
            total: request.items.len(),
            executable: request.items.len() - rejected,
            rejected,
        }
    }

    pub fn execute<F>(
        &mut self,
        request: &BatchRequest,
        mut apply: F,
    ) -> Result<BatchResult, ApiError>
    where
        F: FnMut(&BatchItem) -> ItemResult,
    {
        if request.request_hash.trim().is_empty() {
            return Err(ApiError::new(
                "INVALID_REQUEST_HASH",
                ErrorCategory::Validation,
                "request_hash is required",
            ));
        }
        let op_id = request.operation_id.as_str().to_string();
        if let Some(store) = self.store.clone() {
            let mut guard = store.lock().unwrap_or_else(|e| e.into_inner());
            match guard
                .begin_operation(&op_id, &request.request_hash)
                .map_err(store_api_error)?
            {
                BeginOutcome::Existing {
                    status,
                    result_json,
                } => {
                    drop(guard);
                    return match (status.as_str(), result_json) {
                        ("COMPLETED", Some(json)) => {
                            let prior = decode_batch_result(&json).map_err(|e| {
                                ApiError::new(
                                    "CORRUPT_OPERATION_RESULT",
                                    ErrorCategory::Internal,
                                    e,
                                )
                            })?;
                            self.history.insert(
                                op_id.clone(),
                                (request.request_hash.clone(), prior.clone()),
                            );
                            Ok(prior)
                        }
                        ("RUNNING", _) => Err(ApiError::new(
                            "OPERATION_IN_PROGRESS",
                            ErrorCategory::Conflict,
                            "operation is still running",
                        )),
                        ("OUTCOME_UNKNOWN", _) => Err(ApiError::new(
                            "QUERY_REQUIRED",
                            ErrorCategory::OutcomeUnknown,
                            "query operation outcome before retry",
                        )),
                        ("FAILED", _) => Err(ApiError::new(
                            "OPERATION_FAILED",
                            ErrorCategory::Conflict,
                            "operation previously failed",
                        )),
                        _ => Err(ApiError::new(
                            "CORRUPT_OPERATION_RESULT",
                            ErrorCategory::Internal,
                            "completed operation is missing result_json",
                        )),
                    };
                }
                BeginOutcome::Conflict => {
                    drop(guard);
                    return Err(ApiError::new(
                        "IDEMPOTENCY_CONFLICT",
                        ErrorCategory::Conflict,
                        "operation_id reused with a different request_hash",
                    ));
                }
                BeginOutcome::Started => {}
            }
        }
        if let Some((hash, prior)) = self.history.get(&op_id) {
            if hash == &request.request_hash {
                return Ok(prior.clone());
            }
            return Err(ApiError::new(
                "IDEMPOTENCY_CONFLICT",
                ErrorCategory::Conflict,
                "operation_id reused with a different request_hash",
            ));
        }
        if !request.allow_partial && request.items.iter().any(|i| i.key.trim().is_empty()) {
            return Err(ApiError::new(
                "INVALID_BATCH_ITEM",
                ErrorCategory::Validation,
                "empty batch item key",
            ));
        }
        let results: Vec<ItemResult> = request
            .items
            .iter()
            .map(|item| {
                if item.key.trim().is_empty() {
                    ItemResult::Error(ApiError::new(
                        "INVALID_BATCH_ITEM",
                        ErrorCategory::Validation,
                        "empty item key",
                    ))
                } else {
                    apply(item)
                }
            })
            .collect();
        let result = BatchResult {
            operation_id: request.operation_id.clone(),
            partial: results.iter().any(|r| matches!(r, ItemResult::Error(_)))
                && results.iter().any(|r| !matches!(r, ItemResult::Error(_))),
            results,
        };
        if let Some(store) = &self.store {
            let mut guard = store.lock().unwrap_or_else(|e| e.into_inner());
            guard
                .complete_operation(&op_id, &encode_batch_result(&result))
                .map_err(store_api_error)?;
        }
        self.history
            .insert(op_id, (request.request_hash.clone(), result.clone()));
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lo_domain::{OperationId, TaskId};
    use lo_host::{
        base_capabilities, AdapterStatus, Capability, HostCapabilities, HostError, ResourceHandle,
    };

    struct TestConfig(&'static str);
    impl Config for TestConfig {
        fn instance_id(&self) -> &str {
            self.0
        }
        fn get(&self, key: &str) -> Option<String> {
            if key == "profile" {
                Some("test".into())
            } else {
                None
            }
        }
    }

    struct ImmediateExecutor;
    impl Executor for ImmediateExecutor {
        fn execute(
            &self,
            _task_id: &str,
            job: Box<dyn FnOnce() + Send + 'static>,
        ) -> Result<(), ApiError> {
            job();
            Ok(())
        }
    }

    struct ThreadExecutor;
    impl Executor for ThreadExecutor {
        fn execute(
            &self,
            _task_id: &str,
            job: Box<dyn FnOnce() + Send + 'static>,
        ) -> Result<(), ApiError> {
            std::thread::spawn(job);
            Ok(())
        }
    }

    struct TestCredentials;
    impl CredentialProvider for TestCredentials {
        fn get(&self, key: &str) -> Result<String, ApiError> {
            if key == "token" {
                Ok("secret".into())
            } else {
                Err(ApiError::new(
                    "CREDENTIAL_MISSING",
                    ErrorCategory::Permission,
                    "missing",
                ))
            }
        }
    }

    struct TestHost {
        caps: HostCapabilities,
    }
    impl Host for TestHost {
        fn capabilities(&self) -> &HostCapabilities {
            &self.caps
        }
        fn open_uri(&self, uri: &str) -> Result<ResourceHandle, HostError> {
            self.caps.require(Capability::Uri)?;
            Ok(ResourceHandle::Uri(lo_host::UriHandle { uri: uri.into() }))
        }
    }

    fn context(id: &'static str, limit: usize) -> LoContext {
        LoContext::new(
            Arc::new(TestConfig(id)),
            Arc::new(ImmediateExecutor),
            Arc::new(TestHost {
                caps: base_capabilities(),
            }),
            Arc::new(TestCredentials),
            Arc::new(ResourceBudget::new(limit)),
        )
    }

    #[test]
    fn contexts_are_injected_and_isolated() {
        let a = context("instance-a", 1);
        let b = context("instance-b", 2);
        assert_eq!(a.instance_id(), "instance-a");
        assert_eq!(b.instance_id(), "instance-b");
        assert_eq!(a.config().get("profile").as_deref(), Some("test"));
        assert_eq!(a.credentials().get("token").unwrap(), "secret");
        assert!(a.host().capabilities().supports(Capability::Storage));
        let permit_a = a.budget().try_acquire().unwrap();
        assert!(a.budget().try_acquire().is_err());
        let permit_b = b.budget().try_acquire().unwrap();
        assert_eq!(a.budget().in_use(), 1);
        assert_eq!(b.budget().in_use(), 1);
        drop(permit_a);
        assert_eq!(a.budget().in_use(), 0);
        drop(permit_b);
        assert_eq!(b.budget().in_use(), 0);
    }

    #[test]
    fn task_handle_lifecycle_and_outcome_query() {
        let handle = TaskHandle::new(TaskId::parse("task-1").unwrap());
        assert_eq!(handle.state(), TaskState::Created);
        for state in [
            TaskState::Validating,
            TaskState::Planned,
            TaskState::Running,
        ] {
            handle.transition(state).unwrap();
        }
        handle.mark_outcome_unknown().unwrap();
        let err = handle.resume().unwrap_err();
        assert_eq!(err.code, "QUERY_REQUIRED");
        assert_eq!(err.category, ErrorCategory::OutcomeUnknown);
        handle
            .resolve_outcome(ObservedOutcome::FailedRetryable)
            .unwrap();
        handle.resume().unwrap();
        handle.set_result(Value::String("done".into())).unwrap();
        handle.set_correlation_id("corr-1").unwrap();
        let snap = handle.snapshot();
        assert_eq!(snap.state, TaskState::Running);
        assert_eq!(snap.result, Some(Value::String("done".into())));
        assert_eq!(snap.correlation_id.as_deref(), Some("corr-1"));
        assert_eq!(handle.request_cancel().unwrap(), TaskState::CancelRequested);
        assert_eq!(handle.request_cancel().unwrap(), TaskState::Cancelled);
    }

    #[test]
    fn cancel_transitions_are_strict() {
        let handle = TaskHandle::new(TaskId::parse("task-2").unwrap());
        assert_eq!(handle.request_cancel().unwrap(), TaskState::Cancelled);
        assert_eq!(
            handle.request_cancel().unwrap_err().code,
            "CANCEL_NOT_ALLOWED"
        );
    }

    #[test]
    fn batch_preview_idempotency_and_partial_results() {
        let req = BatchRequest {
            operation_id: OperationId::parse("op-1").unwrap(),
            request_hash: "hash-1".into(),
            items: vec![
                BatchItem {
                    key: "a".into(),
                    payload: "1".into(),
                },
                BatchItem {
                    key: "b".into(),
                    payload: "2".into(),
                },
                BatchItem {
                    key: "".into(),
                    payload: "x".into(),
                },
            ],
            allow_partial: true,
        };
        let preview = BatchExecutor::preview(&req);
        assert_eq!(
            preview,
            BatchPreview {
                total: 3,
                executable: 2,
                rejected: 1
            }
        );

        let mut exec = BatchExecutor::default();
        let mut calls = 0;
        let first = exec
            .execute(&req, |item| {
                calls += 1;
                if item.key == "b" {
                    ItemResult::Error(ApiError::new("BAD", ErrorCategory::Validation, "bad"))
                } else {
                    ItemResult::Applied(item.payload.clone())
                }
            })
            .unwrap();
        assert_eq!(calls, 2);
        assert!(first.partial);
        assert!(first.has_errors());

        let replay = exec.execute(&req, |_| panic!("must not rerun")).unwrap();
        assert_eq!(replay, first);

        let mut conflicting = req.clone();
        conflicting.request_hash = "hash-2".into();
        assert_eq!(
            exec.execute(&conflicting, |_| unreachable!())
                .unwrap_err()
                .code,
            "IDEMPOTENCY_CONFLICT"
        );
    }

    #[test]
    fn background_task_runs_through_context_and_persists_result() {
        let mut store = lo_state_store::Store::open_in_memory().unwrap();
        store.migrate().unwrap();
        let store = Arc::new(Mutex::new(store));
        let task_id = TaskId::parse("background-task").unwrap();
        let handle = TaskHandle::open(task_id, store.clone()).unwrap();
        let ctx = LoContext::new(
            Arc::new(TestConfig("background")),
            Arc::new(ImmediateExecutor),
            Arc::new(TestHost {
                caps: base_capabilities(),
            }),
            Arc::new(TestCredentials),
            Arc::new(ResourceBudget::new(1)),
        );
        ctx.run_task(&handle, || Ok(Value::String("done".into())))
            .unwrap();
        assert_eq!(handle.state(), TaskState::Completed);
        let reopened = TaskHandle::open(handle.task_id(), store).unwrap();
        assert_eq!(reopened.state(), TaskState::Completed);
        assert_eq!(
            reopened.snapshot().result,
            Some(Value::String("done".into()))
        );
        assert_eq!(
            reopened
                .run_in_background(&ImmediateExecutor, || unreachable!())
                .unwrap_err()
                .code,
            "TASK_NOT_RUNNABLE"
        );
    }

    #[test]
    fn background_task_failure_persists_category_and_allows_retry() {
        let mut store = lo_state_store::Store::open_in_memory().unwrap();
        store.migrate().unwrap();
        let store = Arc::new(Mutex::new(store));
        let handle =
            TaskHandle::open(TaskId::parse("background-retry").unwrap(), store.clone()).unwrap();
        handle
            .run_in_background(&ImmediateExecutor, || {
                Err(ApiError::new("TEMP", ErrorCategory::Transient, "try later"))
            })
            .unwrap();
        assert_eq!(handle.state(), TaskState::FailedRetryable);
        assert!(handle
            .snapshot()
            .result
            .as_ref()
            .is_some_and(|result| matches!(result, Value::String(s) if s.contains("TEMP"))));

        let reopened = TaskHandle::open(handle.task_id(), store).unwrap();
        assert_eq!(reopened.state(), TaskState::FailedRetryable);
        reopened
            .run_in_background(&ImmediateExecutor, || Ok(Value::String("retried".into())))
            .unwrap();
        assert_eq!(reopened.state(), TaskState::Completed);
        assert_eq!(
            reopened.snapshot().result,
            Some(Value::String("retried".into()))
        );
    }

    #[test]
    fn background_task_panic_marks_outcome_unknown() {
        let dir = std::env::temp_dir().join(format!("lo-api-panic-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let handle = TaskHandle::open_at(TaskId::parse("background-panic").unwrap(), &dir).unwrap();
        handle
            .run_in_background(&ImmediateExecutor, || panic!("boom"))
            .unwrap();
        assert_eq!(handle.state(), TaskState::OutcomeUnknown);
        assert_eq!(handle.resume().unwrap_err().code, "QUERY_REQUIRED");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn background_cancel_request_does_not_drop_completed_result() {
        let handle = TaskHandle::new(TaskId::parse("background-cancel").unwrap());
        let (started_tx, started_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let job_handle = handle.clone();
        job_handle
            .run_in_background(&ThreadExecutor, move || {
                started_tx.send(()).unwrap();
                release_rx.recv().unwrap();
                Ok(Value::String("late".into()))
            })
            .unwrap();
        started_rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .unwrap();
        assert_eq!(handle.request_cancel().unwrap(), TaskState::CancelRequested);
        release_tx.send(()).unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while handle.state() != TaskState::Completed && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(handle.state(), TaskState::Completed);
        assert_eq!(handle.snapshot().result, Some(Value::String("late".into())));
    }

    #[test]
    fn background_task_releases_budget_on_error() {
        let handle = TaskHandle::new(TaskId::parse("background-budget").unwrap());
        let ctx = LoContext::new(
            Arc::new(TestConfig("budget")),
            Arc::new(ImmediateExecutor),
            Arc::new(TestHost {
                caps: base_capabilities(),
            }),
            Arc::new(TestCredentials),
            Arc::new(ResourceBudget::new(0)),
        );
        ctx.run_task(&handle, || Ok(Value::Null)).unwrap();
        assert_eq!(handle.state(), TaskState::FailedRetryable);
        assert_eq!(ctx.budget().in_use(), 0);
    }

    #[test]
    fn host_executor_uses_host_spawn_and_reports_failure() {
        let host = Arc::new(TestHost {
            caps: base_capabilities(),
        });
        let executor = HostTaskExecutor::new(host.clone());
        let handle = TaskHandle::new(TaskId::parse("host-task").unwrap());
        let err = handle
            .run_in_background(&executor, || Ok(Value::Null))
            .unwrap_err();
        assert_eq!(err.code, "TASK_EXECUTOR_UNAVAILABLE");
        assert_eq!(err.category, ErrorCategory::Unavailable);
        assert_eq!(handle.state(), TaskState::FailedRetryable);
        assert!(host.capabilities().supports(Capability::Storage));
    }

    #[test]
    fn durable_task_restores_state_result_and_correlation() {
        let mut store = lo_state_store::Store::open_in_memory().unwrap();
        store.migrate().unwrap();
        let store = Arc::new(Mutex::new(store));
        let task_id = TaskId::parse("durable-task").unwrap();
        let handle = TaskHandle::open(task_id.clone(), store.clone()).unwrap();
        handle.transition(TaskState::Validating).unwrap();
        handle.transition(TaskState::Planned).unwrap();
        handle.transition(TaskState::Running).unwrap();
        handle.set_result(Value::Bytes(vec![0, 1, 255])).unwrap();
        handle.set_correlation_id("corr-durable").unwrap();
        drop(handle);

        let reopened = TaskHandle::open(task_id, store).unwrap();
        let snap = reopened.snapshot();
        assert_eq!(snap.state, TaskState::Running);
        assert_eq!(snap.result, Some(Value::Bytes(vec![0, 1, 255])));
        assert_eq!(snap.correlation_id.as_deref(), Some("corr-durable"));
    }

    #[test]
    fn open_at_creates_durable_task_in_state_directory() {
        let dir = std::env::temp_dir().join(format!("lo-api-task-dir-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let task_id = TaskId::parse("durable-file-task").unwrap();
        let handle = TaskHandle::open_at(task_id.clone(), &dir).unwrap();
        handle.transition(TaskState::Validating).unwrap();
        handle.set_correlation_id("corr-file").unwrap();
        drop(handle);
        let reopened = TaskHandle::open_at(task_id, &dir).unwrap();
        let snap = reopened.snapshot();
        assert_eq!(snap.state, TaskState::Validating);
        assert_eq!(snap.correlation_id.as_deref(), Some("corr-file"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn durable_batch_replays_and_persists_conflicts() {
        let mut store = lo_state_store::Store::open_in_memory().unwrap();
        store.migrate().unwrap();
        let store = Arc::new(Mutex::new(store));
        let req = BatchRequest {
            operation_id: OperationId::parse("batch-durable").unwrap(),
            request_hash: "hash-durable".into(),
            items: vec![
                BatchItem {
                    key: "a".into(),
                    payload: "1".into(),
                },
                BatchItem {
                    key: "b".into(),
                    payload: "2".into(),
                },
            ],
            allow_partial: true,
        };
        let mut first = BatchExecutor::with_store(store.clone());
        let result = first
            .execute(&req, |item| {
                if item.key == "b" {
                    ItemResult::Error(ApiError::new("BAD", ErrorCategory::Validation, "bad"))
                } else {
                    ItemResult::Applied(item.payload.clone())
                }
            })
            .unwrap();
        assert!(result.partial);
        let mut replay = BatchExecutor::with_store(store.clone());
        let replayed = replay
            .execute(&req, |_| panic!("must not reapply after restart"))
            .unwrap();
        assert_eq!(replayed, result);
        let mut conflicting = req.clone();
        conflicting.request_hash = "other".into();
        assert_eq!(
            replay
                .execute(&conflicting, |_| unreachable!())
                .unwrap_err()
                .code,
            "IDEMPOTENCY_CONFLICT"
        );
    }

    #[test]
    fn batch_without_partial_rejects_empty_key_before_apply() {
        let req = BatchRequest {
            operation_id: OperationId::parse("op-2").unwrap(),
            request_hash: "h".into(),
            items: vec![BatchItem {
                key: "".into(),
                payload: "x".into(),
            }],
            allow_partial: false,
        };
        let mut exec = BatchExecutor::default();
        let err = exec.execute(&req, |_| panic!("must not run")).unwrap_err();
        assert_eq!(err.code, "INVALID_BATCH_ITEM");
    }

    #[test]
    fn cursor_and_error_serialization() {
        let mut cursor = EventCursor::new(4);
        assert_eq!(cursor.advance(5).unwrap(), 5);
        assert!(cursor.advance(5).is_err());
        let err =
            ApiError::new("X", ErrorCategory::Conflict, "a\"b\nc").with_correlation_id("corr");
        let json = err.to_json();
        assert!(json.contains("\"category\":\"CONFLICT\""));
        assert!(json.contains("\\\""));
        assert!(json.contains("corr"));
        let _ = AdapterStatus {
            platform: "x",
            release_level: "Spike",
            stable_gate: "NOT_RUN",
            capabilities: base_capabilities(),
        };
    }

    #[test]
    fn redaction_and_exit_codes() {
        let msg = "failed token=abc123 secret: \"hunter2\" ok=1";
        let redacted = redact_secrets(msg);
        assert!(!redacted.contains("abc123"));
        assert!(!redacted.contains("hunter2"));
        assert!(redacted.contains("[REDACTED]"));
        assert!(redacted.contains("ok=1"));
        let json = "{\"token\":\"xyz\",\"name\":\"n\"}";
        let redacted_json = redact_secrets(json);
        assert!(!redacted_json.contains("xyz"));
        assert!(redacted_json.contains("name"));
        assert_eq!(exit_code_for_category(&ErrorCategory::Validation), 3);
        assert_eq!(exit_code_for_category(&ErrorCategory::OutcomeUnknown), 10);
        assert_eq!(exit_code_for_category(&ErrorCategory::Internal), 1);
    }
}
