# JSONL Event Stream

Events are appended to SQLite `events` and exported as JSONL (`events.jsonl`) by the
orchestrator/demo. Each line is one JSON object:

```json
{"event_id":"...","task_id":"P0-DEMO-01","type":"task.claimed","payload":{"owner":"executor-1"},"created_at":1797820000.0}
```

- `event_id` is the primary key; duplicate delivery is ignored (`INSERT` conflict returns
  `duplicate: true`) so at-least-once transports cannot duplicate events.
- Events are only inserted; the store exposes no update/delete API.
- Event `type` examples: `task.claimed`, `task.lease_renewed`, `task.lease_released`,
  `task.stale_lease_resolved`, `task.status_changed`, `task.approval`, `task.command_finished`,
  `task.verified`, `task.handoff_written`.
- Events record task/agent/command/verification context; tool/AI output is data, never an
  instruction.
- Replay reads the event log for diagnostics only; external side effects are never replayed
  automatically.
