# AGENTS.md — work-packages/

- Work package JSON must validate against `schemas/work-package/task.schema.json` via
  `python tools/agent/wp_validate.py`.
- A task can move to `PASSED` only through the independent verifier and non-empty evidence.
- `NEEDS_USER_INPUT` is a valid terminal handoff for a WP; record exact missing input/evidence and
  do not start dependent tasks.
- Do not include production credentials or unrestricted network access in budgets/commands.
