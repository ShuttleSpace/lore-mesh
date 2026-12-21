# TaskHandle State Machine (P0-05)

`TaskHandle` delegates transitions to `lo-domain::Task` and exposes:

- `transition(to)` — domain-validated edge; invalid edge → `ApiError(INVALID_TASK_TRANSITION, Conflict)`.
- `request_cancel()` — maps RUNNING/PAUSED/PAUSE_REQUESTED to CANCEL_REQUESTED, CANCEL_REQUESTED to
  CANCELLED, CREATED/VALIDATING/PLANNED/FAILED_RETRYABLE/PARTIAL_SUCCESS to CANCELLED; terminal
  states return conflict error.
- `mark_outcome_unknown()` — allowed from RUNNING/CANCEL_REQUESTED; sets OUTCOME_UNKNOWN.
- `resume()` — PAUSED/FAILED_RETRYABLE/PARTIAL_SUCCESS → RUNNING; OUTCOME_UNKNOWN returns
  `QUERY_REQUIRED`; other states return `RESUME_NOT_ALLOWED` conflict.
- `resolve_outcome(ObservedOutcome)` — resolves OUTCOME_UNKNOWN to terminal/retryable state based
  on observed outcome; non-unknown state returns conflict.
- `set_result` — result allowed only in terminal/partial-compatible states; stores JSON-like `Value`.
- `snapshot` — read-only view of task id, state, result and correlation id.

Tested by `cargo test -p lo-api` (see `api-test.log`): invalid transition, cancel transitions,
outcome-unknown query-before-retry, batch idempotency/partial results, redaction and exit codes.
