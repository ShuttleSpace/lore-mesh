# JSON-RPC 2.0 Control API

`tools/agent/rpc.py` implements a line-oriented JSON-RPC 2.0 server over stdin/stdout. Requests
without `id` are notifications and produce no response. Success responses carry `result`; errors
carry `{"code": ...}` with `-32601` unknown method, `-32602` invalid params/request, `-32000`
state/business error. Params are objects.

Run: `python3 -m tools.agent.rpc --db PATH [--actor NAME]`.

## Methods

| Method | Params | Result |
|---|---|---|
| `wp.create` | `{"task": {...}}` | task record |
| `wp.get` / `tasks.get` | `{"task_id": "..."}` | task record |
| `wp.list` / `tasks.list` | `{}` | task record array |
| `wp.claim` | `{"task_id", "owner", "ttl_seconds"}` | updated task record (`status=RUNNING`); errors `LEASE_HELD`, `STALE_LEASE_UNRESOLVED`, `TERMINAL` |
| `wp.renewLease` | `{"task_id", "owner", "ttl_seconds"}` | updated task record |
| `wp.releaseLease` | `{"task_id", "owner"}` | updated task record (`status=READY`) |
| `wp.resolveStaleLease` | `{"task_id", "actor", "observed_outcome"}` | updated task record (`status=READY`) |
| `wp.updateStatus` | `{"task_id", "status", "actor"}` | updated task record |
| `wp.approve` | `{"task_id", "approver", "approved", "note"}` | approval record |
| `wp.cancel` | `{"task_id", "actor"}` | updated task record (`status=CANCELLED`) |
| `events.list` | `{"task_id"?, "after"?}` | event record array |

Example:

```json
{"jsonrpc":"2.0","id":1,"method":"wp.claim","params":{"task_id":"P0-DEMO-01","owner":"executor-1","ttl_seconds":30}}
{"jsonrpc":"2.0","id":1,"result":{"id":"P0-DEMO-01","status":"RUNNING","lease_owner":"executor-1"}}
```

JSONL events are written by the orchestrator/demo to `events.jsonl` (one JSON object per line).
