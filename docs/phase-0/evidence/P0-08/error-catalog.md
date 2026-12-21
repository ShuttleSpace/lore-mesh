# Lo Error & Exit-Code Catalog (Phase 0)

Machine-readable schema: `contracts/json-schema/errors/api-error.schema.json`.
CLI envelope: `contracts/json-schema/errors/cli-envelope.schema.json`.
Exit-code table: `contracts/json-schema/errors/exit-codes.json`.

## Error envelope fields

| Field | Meaning |
| --- | --- |
| `code` | Stable uppercase code (`^[A-Z][A-Z0-9_]{1,63}$`); terminal text never substitutes for it |
| `category` | One of the 9 categories below |
| `message` | Human-readable detail, passed through `redact_secrets` before output |
| `retryable` | Default from category; explicit at call site where needed |
| `recovery` | Stable recovery action token |
| `correlation_id` | Optional correlation ID propagated from request |

## Categories, default retryability, recovery and CLI exit codes

| Category | Default retryable | Recovery | Exit code |
| --- | --- | --- | --- |
| `INTERNAL` | false | `report_error` | 1 |
| `VALIDATION` | false | `fix_input` | 3 |
| `NOT_FOUND` | false | `check_resource` | 4 |
| `CONFLICT` | false | `refresh_and_retry` | 5 |
| `PERMISSION` | false | `grant_permission` | 6 |
| `UNSUPPORTED` | false | `choose_supported_platform` | 7 |
| `UNAVAILABLE` | true | `retry_later` | 8 |
| `TRANSIENT` | true | `retry_with_backoff` | 9 |
| `OUTCOME_UNKNOWN` | false | `query_operation_before_retry` | 10 |

Reserved process exit codes: `0` success, `2` CLI usage/parse error, `130` interrupted.
`OUTCOME_UNKNOWN` never retries automatically; the operation outcome must be queried first.

## Implemented codes (examples)

- `INVALID_TASK_STATE` (VALIDATION, exit 3)
- `INVALID_TASK_TRANSITION` (CONFLICT, exit 5)
- `INVALID_DOMAIN_INPUT` (VALIDATION, exit 3)
- `QUERY_REQUIRED` (OUTCOME_UNKNOWN, exit 10)
- `CANCEL_NOT_ALLOWED` / `RESUME_NOT_ALLOWED` / `OUTCOME_NOT_UNKNOWN` (CONFLICT, exit 5)
- `CAPABILITY_UNAVAILABLE` (UNAVAILABLE, exit 8)
- `INVALID_REQUEST_HASH` (VALIDATION, exit 3)
- `USAGE_ERROR` / `UNKNOWN_COMMAND` (CLI usage/validation, exit 2 for parse usage, 3 for unknown command)
- `IDEMPOTENCY_CONFLICT` (CONFLICT, exit 5)

## Sensitive-data redaction

`lo_api::redact_secrets` redacts values for keys `token`, `secret`, `password`, `passwd`,
`authorization`, `private_key`, `credential`, `api_key`, `access_key`, `refresh_token`
in both JSON-style (`"token":"value"`) and `key=value` forms. CLI error messages pass through
the same function. Tested by `redaction_and_exit_codes` and `tests/contract/test_p0_08.py`.
