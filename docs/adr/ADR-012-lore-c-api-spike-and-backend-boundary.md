# ADR-012 Lore C API Availability Spike and Backend Boundary

- Status: Accepted (spike complete; implementation pending)
- Date: 2026-12-22

## Findings
The pinned Lore source (`/tmp/lore-upstream`, baseline commit `8359fdf770ec19e21feff82b3f6698fad0129aeb`) exposes a public C API in `lore-capi/lore.h` covering repository create/clone/info, branch create/list/switch/archive/merge, file stage/dirty/diff, revision tree commit, and branch sync/push. Operations are asynchronous: callers pass `lore_global_args_t`, operation arguments, and an event callback; work completes through COMPLETE/END events and returns `lore_error_code_t` on failure.

## Decision
- M5 must implement `LoreBackend` through this public C API. No private Lore store access and no production text-output parsing are permitted.
- The existing CLI-backed adapter remains the current compatibility path until the C API backend is implemented behind the same boundary; new production features must target the boundary rather than shell output.
- Because the public API covers the required operations, no structured CLI bridge ADR is needed.

## Open work
- Implement the event-callback FFI binding, async-to-sync adapter, durable operation journal (`operation_id`, idempotency key, request hash, control revision, target repo/branch, observed outcome), `OUTCOME_UNKNOWN` reconcile-by-probe, durable sync plan/cursor persistence, and real two-node Lore E2E evidence.
