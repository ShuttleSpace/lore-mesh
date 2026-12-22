# ADR-012 Lore C API Availability Spike and Backend Boundary

- Status: Accepted (spike complete; C API backend is wired behind `LorePort` as `CapiLorePort` (selected with `LO_LORE_BACKEND=capi`, CLI fallback for unbound operations) and dynamic bindings cover create/clone, stage, commit, status, push, sync, branch-create/list, history and verify)
- Date: 2026-12-22

## Findings
The pinned Lore source (`/tmp/lore-upstream`, baseline commit `8359fdf770ec19e21feff82b3f6698fad0129aeb`) exposes a public C API in `lore-capi/lore.h` covering repository create/clone/info, branch create/list/switch/archive/merge, file stage/dirty/diff, revision tree commit, and branch sync/push. Operations are asynchronous: callers pass `lore_global_args_t`, operation arguments, and an event callback; work completes through COMPLETE/END events and returns `lore_error_code_t` on failure.

## Decision
- M5 must implement `LoreBackend` through this public C API. No private Lore store access and no production text-output parsing are permitted.
- The existing CLI-backed adapter remains the current compatibility path until the C API backend is implemented behind the same boundary; new production features must target the boundary rather than shell output.
- Because the public API covers the required operations, no structured CLI bridge ADR is needed.

## Open work
- Implement the event-callback FFI binding, async-to-sync adapter, durable operation journal (`operation_id`, idempotency key, request hash, control revision, target repo/branch, observed outcome), `OUTCOME_UNKNOWN` reconcile-by-probe, durable sync plan/cursor persistence, and real two-node Lore E2E evidence.

## Progress
- `lo-lore-adapter::capi::CapiLore` dynamically loads the public Lore shared library (path from `LO_LORE_CAPI_LIB` or the local artifact default), forwards the zero-initialized C argument structs, captures COMPLETE/END callback events, and has real tests for offline create → stage → commit → branch-create plus remote create → stage → commit → push against a real `loreserver` with a second `lore clone` verifying the pushed file, and status parsing branch/revision/number from the real C status event.
- Attachment/fragment references and conflict-session publication are now preserved through sync/CAS/domain transitions with tests; OHOS local-filesystem Host and browser OPFS bridge scaffold are in place. Still open: broader real two-node Lore E2E across all operations and platform packaging/wasm-bindgen async bridge wiring.
