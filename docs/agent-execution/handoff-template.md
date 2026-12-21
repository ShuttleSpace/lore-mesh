# NEEDS_USER_INPUT Handoff

```json
{
  "schema_version": "1.0",
  "task_id": "<WP id>",
  "status": "NEEDS_USER_INPUT",
  "missing_input": ["<credential/device/approval/decision>"],
  "missing_evidence": ["<evidence not yet produced>"],
  "owner": "<user role>",
  "next_action": "<exact action required before resuming>",
  "blocked_tasks": ["<dependent task ids>"],
  "side_effects_started": false
}
```

Rules: state exact missing input/evidence, never invent approval, do not start dependent tasks,
and release the execution lease without replaying unknown side effects. A phase result whose
`terminal_state` is `needs_user_input` or whose gate is `BLOCKED`/`NEEDS_USER_INPUT` must not
authorize the next phase.
