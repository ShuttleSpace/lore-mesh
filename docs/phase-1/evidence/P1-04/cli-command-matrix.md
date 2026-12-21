# P1-04 CLI Command Matrix

Verified by `python3 tests/cli/run_cli_tests.py` (46 checks, 8 schema validations; see `cli-conformance.log` and `json-schema-report.json`).

| Area | Command / condition | Result | Exit |
|---|---|---|---|
| JSON envelope | `lo --json version` | `ok:true`, `data` matches `version` definition (`contract_version` `1.0.0`), `error:null` | 0 |
| JSON envelope | `lo --json doctor` | `data` matches `doctor` definition | 0 |
| JSON envelope | `lo --json task-status RUNNING` | matches `task_status`; `terminal=false` | 0 |
| JSON envelope | `lo --json task-status OUTCOME_UNKNOWN` | matches `task_status`; `must_query_before_retry=true` | 0 |
| JSON envelope | `lo --json capabilities` | matches `capabilities` definition (`schema_version` `1.0`) | 0 |
| JSON envelope | `lo --json --repo <ws> scan` | matches `scan` definition | 0 |
| Preview | `lo --json branch archive feature --dry-run` | `preview=true`, `action=branch.archive`, `mutated=false`; matches `archive_preview` | 0 |
| JSONL | `lo --jsonl version` | one JSON envelope line on stdout, schema-validated identically | 0 |
| Error envelope | `lo --json task-status BOGUS` | `INVALID_TASK_STATE` / `VALIDATION`, `retryable=false`, schema-validated | 3 |
| Non-interactive safety | `lo --json --non-interactive branch archive feature` | `CONFIRMATION_REQUIRED`, returns immediately with stdout empty, never waits for input | 3 |
| Force safety | same plus `--force` | `--force` is parsed but does not bypass confirmation | 3 |
| Unsupported | `lo --json branch rename a b` | `UNSUPPORTED_CAPABILITY` / `UNSUPPORTED` | 7 |
| Unknown command | `lo --json nonesuch` | `UNKNOWN_COMMAND` / `VALIDATION` | 3 |
| Usage / parse error | `lo --json --definitely-unknown-option version` | JSON `USAGE_ERROR` envelope on stderr | 2 |

## Contracts
- Envelope schema: `contracts/json-schema/errors/cli-envelope.schema.json` (required `schema_version`, `ok`, `command`, `data`, `error`; `$ref` to `api-error.schema.json`).
- Data schema: `contracts/json-schema/cli/cli-data.schema.json` (variants `version`, `doctor`, `task_status`, `capabilities`, `scan`, `vcs_data`, `archive_preview`, `operation`, `recovery_report`, `restore_preview`, `restore_result`).
- Exit codes: `contracts/json-schema/errors/exit-codes.json`; verified 0 success, 2 usage, 3 validation, 7 unsupported. Other categories are mapped centrally by `lo_api::exit_code_for_error` and exercised in P0/P1 recovery tests (`CONFLICT` etc.).

## Operation flags
`--operation <id>` wraps mutating commands in state-store idempotency; `lo operation query/cancel` and `lo recovery reconcile` are exercised in P1-05 (`local-recovery-matrix.csv`, `cli-conformance` in P1-05 logs). `--force` is never used to skip confirmations, guarded commit checks, or safety previews.
