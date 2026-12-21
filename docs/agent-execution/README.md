# Agent Execution System (Phase 0)

This directory documents the Phase 0 orchestration loop implemented under `tools/agent/`.
The flow is: **Work Package JSON → validate → claim under SQLite execution lease → execute with
an allowed local command → collect non-empty evidence → independent verifier → PASSED / FAILED /
NEEDS_USER_INPUT → machine Gate check**.

## Components

| Component | File | Responsibility |
|---|---|---|
| WP validator | `tools/agent/wp_validate.py` | Validate task JSON against `schemas/work-package/task.schema.json` |
| State store | `tools/agent/store.py` | SQLite tasks/events/leases/approvals; append-only events; dedupe event_id |
| Execution lease | `tools/agent/store.py` | Single active owner per task; expired lease requires outcome reconciliation |
| JSON-RPC server | `tools/agent/rpc.py` | JSON-RPC 2.0 control API (`wp.*`, `events.list`, `tasks.list`) |
| Event stream | `tools/agent/store.py` | JSONL event log with at-least-once friendly event_id dedupe |
| Executor | `tools/agent/executor.py` | Local no-shell executor, captures logs; policy-limited |
| Independent verifier | `tools/agent/verifier.py` | Distinct identity checks evidence and machine checks; rejects self-approval |
| Orchestrator | `tools/agent/orchestrator.py` | Runs claim → execute → verify → status/handoff lifecycle |
| Gate checker | `tools/agent/gate_checker.py` | Reads phase-result.json + evidence; blocks next phase on failures |
| CI dry-run | `tools/agent/ci_dry_run.py` | Validates PR/Mainline/Nightly/Release workflows and runs layered checks |
| Demo | `tools/agent/demo_loop.py` | End-to-end PASS + NEEDS_USER_INPUT demonstration |

## Status and approval rules

- Task statuses: `NOT_STARTED`, `READY`, `RUNNING`, `REVIEW`, `PASSED`, `FAILED`, `BLOCKED`,
  `NEEDS_USER_INPUT`, `DEFERRED` (mirrors the work-package schema).
- The orchestrator sets `PASSED` only after an independent verifier accepts non-empty evidence and
  command records with exit code 0; the verifier rejects a verifier identity equal to the executor
  (no self-approval).
- Approval records persist task, approver, decision, note and timestamp. A missing required approval
  stops before execution and writes `NEEDS_USER_INPUT` handoff fields.
- Unknown operation outcomes / expired leases must be reconciled with `observed_outcome` before
  reclaim; the lease is never blindly replayed.

```bash
python3 -m tools.agent.demo_loop
python3 -m unittest tests.agent.test_agent_loop -v
python3 tools/agent/gate_checker.py docs/phase-0/final/phase-result.json
```

See `json-rpc.md`, `event-stream.md`, `execution-lease.md`, `ADR_TEMPLATE.md`, and
`handoff-template.md` for protocol details.
