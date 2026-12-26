# API Contract (P0-05)

`crates/lo-api` is the application boundary; it depends on `lo-domain` and `lo-host` only and
holds no global state.

## LoContext

Injected context holds: `instance_id`, `Arc<dyn Config>`, `Arc<dyn Executor>`, `Arc<dyn Host>`,
`Arc<dyn CredentialProvider>` and `Arc<ResourceBudget>`. It has accessors for each dependency;
tests construct contexts with fakes (see `api-test.log`). `Executor::execute` returns `Result`
so submission failures are recorded; `HostTaskExecutor` adapts `Host::spawn_task`.
`LoContext::run_task` runs a job through the injected executor while holding one RAII budget
permit for the job's lifetime.

## TaskHandle and state machine

`TaskHandle` wraps a `Task` behind `Arc<Mutex<...>>`, carries `correlation_id` and optional result.
Methods: `new`, `task_id`, `state`, `transition`, `request_cancel`, `mark_outcome_unknown`,
`resolve_outcome(ObservedOutcome)`, `resume`, `set_result(Value)`, `set_correlation_id`, `snapshot`,
`run_in_background`. `open`/`open_at` restore durable state; background runs persist RUNNING
before submission, map errors/panics to retryable/permanent/OUTCOME_UNKNOWN states, and persist
the result on completion. A cancellation request races with completion: completion remains a
valid terminal transition.
- `request_cancel` from RUNNING/PAUSED/PAUSE_REQUESTED → CANCEL_REQUESTED; from CANCEL_REQUESTED →
  CANCELLED; pre-running/retryable/partial states → CANCELLED directly; terminal states rejected.
- `resume` from PAUSED/FAILED_RETRYABLE/PARTIAL_SUCCESS → RUNNING; from OUTCOME_UNKNOWN returns
  `QUERY_REQUIRED` (OutcomeUnknown) until `resolve_outcome`.
- `resolve_outcome` maps observed Completed → COMPLETED, FailedRetryable → FAILED_RETRYABLE,
  FailedPermanent/Rejected/other terminal outcomes as specified; any unknown outcome keeps
  `OUTCOME_UNKNOWN`.
- `snapshot` returns task id, state, result and correlation id.

## Batch semantics

`BatchRequest` / `BatchPreview` / `BatchResult` / `ItemResult`: validate and preview before
execution; execute applies each item once; partial outcomes are explicit (no successful rollback
promise); per-item errors captured; request id plus operation id used for idempotency.

## Errors, exit codes, redaction

`ErrorCategory` covers Validation, Conflict, Permission, NotFound, Unsupported, Unavailable,
Transient, Internal, OutcomeUnknown. `ApiError` serializes to the API error schema with code,
category, message, retryable, recovery and optional correlation_id. CLI exit mapping:
1 Internal, 3 Validation, 4 NotFound, 5 Conflict, 6 Permission, 7 Unsupported, 8 Unavailable,
9 Transient, 10 OutcomeUnknown. `redact_secrets` removes token/secret/password/authorization/
private_key/credential/api_key/access_key/refresh_token values from JSON and key=value strings.
