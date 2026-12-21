# Lo Event, Task, Audit & Progress Catalog (Phase 0)

Schema: `contracts/events/event-envelope.schema.json` (draft-07, `schema_version: "1.0"`).

## Envelope

Required: `schema_version`, `event_id`, `sequence`, `kind`, `class`, `occurred_at`,
`operation_id`, `correlation_id`, `payload`. Optional: `durability`
(`persistent` default, or `coalescable`).

- `event_id` is the idempotency key; replaying it never repeats a side effect.
- `sequence` is monotonically increasing and is the SSE/Event Cursor position. Cursors advance
  strictly; reconnect replays `sequence > cursor` from the persistent append-only log.
- `class` separates event families:
  - `domain`: repository/branch/task/bundle state changes; persistent.
  - `task`: task lifecycle (`operation_started`, `operation_completed`,
    `operation_outcome_unknown`, cancellation/retry transitions); persistent.
  - `audit`: approvals, gate decisions, owner overrides, capability/scope changes; persistent.
  - `progress`: coalescable progress updates (safe to merge when no consumer acknowledged).

## Persistent vs coalescable

Persistent events are appended to the SQLite `events` table (append-only triggers forbid
UPDATE/DELETE; duplicate `event_id` inserts are ignored). Coalescable progress events may be
merged between snapshots, but once emitted into the log they follow the same replay rules.

## Ordering & delivery

- Sequence order is authoritative within one store.
- Consumers may resume from a cursor; repeated delivery of an `event_id` is a no-op.
- A stale cursor (older than retention) receives a snapshot/reset signal rather than silently
  skipping events (reserved for Phase 1 protocol wiring).

## Initial event kinds

| kind | class | durability | payload summary |
| --- | --- | --- | --- |
| `operation_started` | task | persistent | `{}` |
| `operation_completed` | task | persistent | operation result JSON |
| `operation_outcome_unknown` | task | persistent | `{}` |
| `task.state_changed` | task | persistent | `{from,to,reason}` |
| `task.cancel_requested` | task | persistent | `{from}` |
| `audit.gate_decision` | audit | persistent | `{phase,decision,reviewer}` |
| `audit.owner_approval` | audit | persistent | `{scope,approval}` |
| `progress.item` | progress | coalescable | `{done,total,label}` |

## Storage/replay guarantees

Implemented in `crates/lo-state-store`: `events_no_update` and `events_no_delete` triggers raise
`events are append-only`; `append_event` uses `INSERT OR IGNORE` so replay with the same
`event_id` is idempotent and executes no side effects. Tested by
`events_are_append_only_and_replay_idempotent` and `tests/contract/test_p0_08.py`.
