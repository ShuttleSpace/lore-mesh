# Remediation Implementation Plan — 2026-12-21 Code Review

Input: `docs/reviews/2026-12-21-code-review-remediation.md` and `/Users/humphrey/Downloads/lore-mesh-code-review-2026-12-21.md`.

This plan converts the remaining review blockers into ordered, testable workstreams. It does not change the current support claims: a workstream is complete only after its code, tests, contracts and evidence documents are updated in the same change set. Existing V0.1 scope and the documented deferred production-hardening items remain valid until then.

## Ground rules

- Keep the layering and contracts in `lo-engineering-design/docs`: contract source of truth, generated artifacts never hand-edited, core does not depend on platform/UI/CLI.
- Never add a fake production path. Prototype/fake implementations may stay in tests and `lo-testkit`, but production entry points must fail closed when the real backend is unavailable.
- Preserve backward compatibility for persisted state and bundle formats; migrations are forward-only and use existing backup/restore rules.
- Every milestone must pass `python3 tools/lo-dev check`, `python3 tools/lo-dev test`, `python3 tools/lo-dev test-conformance`, plus the milestone's new tests, before it is marked PASS in `docs/reviews/2026-12-21-code-review-remediation.md`.
- Commit and push each independently reviewable milestone. Do not mix unrelated refactors with behavior changes.

## Workstream A — CLI, durable task/domain wiring (P1-03, P1-05, P2)

Dependency: none; do this first because it establishes the persistence and CLI seams used by later workstreams.

1. **Split CLI into modules without behavior changes.** Move argument parsing, help/localization, command dispatch groups (VCS/workspace/operations/bundle/server), JSON rendering and exit-code mapping out of `apps/lo-cli/src/main.rs` into modules under `apps/lo-cli/src/cli/`. Keep the binary entry point thin and keep every existing CLI test passing unchanged.
2. **CLI durable tasks and batches.** Add supported command groups for task create/show/list/transition/cancel and batch submit/show, backed by `TaskHandle::open_at`/`BatchExecutor::with_store` and the existing `--db`/state directory. Update `contracts/json-schema/cli/cli-data.schema.json`, CLI contract tests and help text (`en`/`zh`). Reject invalid transitions and stale version writes through the existing domain state machine.
3. **Domain aggregate persistence.** Add the next forward SQLite migration in `lo-state-store` for repositories, branches, conflict sessions, sync sessions and bundle jobs with aggregate JSON snapshots and compare-and-swap version columns. Implement the repository traits in `lo-api`/`lo-server-core`, then switch server handlers `create_repo`, branch create/list, conflict and sync-session routes from ad-hoc `WebState.refs` fields to domain aggregates. Keep a read/migrate path for existing `control_state` data and test upgrade from the current schema.
4. **CLI/DSL/SDK wiring.** Map CLI/DSL/SDK commands to the same domain commands and durable task handles; do not maintain a second state machine. Extend generated contracts where needed.
5. **Binary-safe paths.** Carry raw bytes from the Lore adapter through diff and show paths; encode non-UTF-8 payloads via the existing base64 envelope convention, and add binary fixtures covering show/diff/bundle/transfer. Keep text output unchanged for UTF-8.

Acceptance: existing CLI/workspace/server tests pass; new persistence-restart tests prove tasks, batches and aggregates survive restarts; schema migration test upgrades v3 -> v4 without data loss; binary diff/show tests pass.

## Workstream B — Bundle V1 completion (P0-08)

1. Add a standard Zstandard stream codec (e.g. pinned `zstd` crate after license/supply-chain review) with explicit codec names `zstd` vs legacy `zstd-raw`; negotiate on read, emit `zstd` for new bundles, and enforce decompressed size, ratio and CPU limits. Keep `zstd-raw` readable for compatibility.
2. Specify and implement multi-volume splitting as a backward-compatible container feature: manifest volume table (index, count, byte length, SHA-256), deterministic split boundaries, reader rejection of missing/duplicate/out-of-order volumes and verification across volumes. Single-volume readers must continue to reject multi-volume bundles explicitly rather than silently truncating.
3. Add roundtrip, corruption, truncation, compression-bomb and cross-volume streaming tests; update `bundle-format-v1.md` and remove the DEFERRED language only when tests pass.

Acceptance: standard zstd and multi-volume artifacts roundtrip; old single-volume bundles still read; malformed volume/compression cases fail closed.

## Workstream C — Security extensions (P1-07, P1-08)

1. **Audit key rotation and WORM.** Add key IDs and signed key-transition checkpoints; retain old verification keys for a documented window and provide recovery from a backup snapshot. Implement an external anchor trait with a file adapter plus an HTTP/WORM adapter contract tested against a local mock. Add CLI/server configuration for rotation and anchor, preserving fail-closed startup on invalid/tampered history.
2. **OIDC and device authorization.** Add pluggable OIDC issuer configuration (discovery/JWKS), device authorization + PKCE flow, stable `issuer + subject` mapping, short-lived access tokens, refresh-token rotation with family replay detection, online revocation checks and organization key recovery. Keep the local admin token path as an explicit development/local mode. Add integration tests against a mock IdP and update `docs/security/auth-boundary.md` with claims and non-claims.

Acceptance: rotation/rollback/tamper tests; WORM append failure blocks critical writes; replay/revoked-device tests fail closed; no secrets in logs/audit.

## Workstream D — Protocol and scalable control plane (P0-02, P1-06)

1. Define and version the HTTP/TLS and data-plane contracts: OpenAPI updates for cursor pagination, idempotency keys/request hashes, ETag/If-Match, operation resources and error model; Protobuf definitions for data-plane frames/events; generated Rust types in contracts.
2. Implement TLS termination support (rustls with configurable certificate/key, loopback plaintext only for explicit local mode) and HTTP/2/gRPC streaming data plane with bounded windows, cancellation and flow control.
3. Decompose control state persistence: per-repository/session transaction partitions or per-repo shard files with CAS, bounded event/archive pagination and explicit retention; remove whole-`WebState` serialization from request paths. Keep SQLite single-authority semantics and migration tests.
4. Add concurrency/load tests, connection/worker limits, multi-client SSE replay and graceful shutdown tests; document deployment topology.

Acceptance: contract generation drift check passes; TLS/gRPC interoperability tests pass; load test demonstrates bounded memory/connection behavior; existing REST clients remain compatible.

## Workstream E — Real Lore data plane, host and sync production path (P0-01, P0-05, P0-06, P0-07)

Dependency: Workstreams A and D establish persistence/protocol seams; the pinned Lore C API availability is the critical path.

1. Define a `LoreBackend` boundary separating content/fragment/ref operations from transport; implement the real backend through the pinned Lore C API (or a structured bridge only if the C API lacks a required operation, recorded in an ADR). Remove text-output substring parsing from production paths and preserve `lo-testkit` fakes for tests only.
2. Add durable operation intent/result journal (`operation_id`, idempotency key, request hash, control revision, target repo/branch, observed outcome), implement `OUTCOME_UNKNOWN` reconcile-by-probe before retry, and wire recovery into the API/server.
3. Make the sync engine persist plans, sessions, frame/ACK cursors and CAS updates through the store; implement attachment/fragment preservation and conflict-session publication; make host adapters expose real file handle capabilities rather than path assumptions; keep C ABI limited to documented stable lifecycle/host-selected operations.
4. Prove the production path with a two-node Lore end-to-end suite: create/commit/publish/pull/sync, conflict resolution publication, offline recovery, bundle roundtrip and fault injection. Record evidence under the phase evidence tree and update the remediation table only for proven items.

Acceptance: two-node E2E passes against real Lore; no production path falls back to fakes/unsupported capability; crash/restart recovery has no duplicate publish or lost acknowledged data.

## Sequencing and milestones

| Milestone | Scope | Exit criteria |
|---|---|---|
| M0 | This plan | Reviewed plan committed; remediation doc links to it |
| M1 | Workstream A | **Completed (`55b5e5e`):** CLI modules + durable task/batch/domain persistence; all existing tests green |
| M2 | Workstream B | **Completed:** standard zstd + multi-volume bundle tests green; clone semantics explicitly DEFERRED in `ADR-015` and clone-requiring bundles rejected fail-closed by import |
| M3 | Workstream C | **Completed (`dbe7ede`):** audit key rotation/keyring + file WORM anchor, built-in device authorization, refresh rotation/family replay revocation, org recovery key lifecycle; external OIDC discovery/JWKS and HTTP WORM adapter remain explicit deployment boundaries |
| M4 | Workstream D | **Implemented (follow-up ongoing):** direct TLS termination, bounded event/audit pagination, `GET /v1/operations/{id}`, publish idempotency/key-conflict handling and concurrent client/connection-limit tests implemented; Protobuf data-plane frames/events generate checked-in Rust/prost types; real gRPC/HTTP2 bidirectional streaming (`GrpcDataPlane`, `lo-server --grpc-bind`, Bearer auth, 256 KiB stream/512 KiB connection windows, max 64 concurrent streams, bounded outbound flow control, cancellation and session resume) implemented with conformance coverage; `ADR-014` records tonic/tokio data-plane admission and the time-bounded architecture exception; events are externalized from the `WebState` snapshot into bounded archive/active logs; events and transfer sessions are externalized from the `WebState` snapshot; partitioned control-state persistence (`domain_aggregates` + revision CAS) and per-session dirty tracking for remaining control entities implemented; event retention + archive pagination and audit tail retention/archive verification implemented; active audit/event log compaction is bounded; `ADR-013` records partition/JSONL/archive backup semantics and `tests/operations/test_backup_restore.py` + state-store tests assert restored aggregates and schema integrity; graceful shutdown (`Server::shutdown`, Unix `SIGTERM`/`SIGINT` wiring, bounded join, optional gRPC shutdown), multi-client SSE replay/resume and concurrent load consistency tests added; deployment topology/limits documented in `docs/operations/server-runbook.md` and `docs/architecture/control-plane-store.md`; real-process external boundary tests cover OIDC discovery/JWKS + unknown-kid refresh + online revocation + RS256 verification and HTTP WORM compliance headers + authenticated posts + fail-closed startup/rotation outage; OIDC issuer/JWKS URLs require HTTPS outside loopback; permanent archive/WORM object-lock retention policy and credential provisioning remain operator policy |
| M5 | Workstream E | **C API backend and durable sync/host seams wired:** control-store operation journal backs publish idempotency and startup `OUTCOME_UNKNOWN` reconciliation; sync operations, transfer sessions/checksums/chunk cursors, and durable per-remote/ref `SyncCursor` records (with remote-truth reconciliation and CAS) persist as versioned aggregates; dynamic public Lore C API bindings cover create/clone, stage, commit, status, push, sync, branch create/list, history, verify and are selectable behind `LorePort` (`LO_LORE_BACKEND=capi`), with a real `loreserver` push/clone test; host adapters now perform real file range/seek/atomic-replace/fsync/lock/close, clock, task executor and network checks with opaque handles and capability-driven errors (`resolve_bookmark` no longer fabricates a handle). Attachment/fragment references now travel with revision nodes through planning, CAS publication, durable sync-operation round trips and conflict-session publication with CAS-before-domain-transition checks; OHOS exposes a native local-filesystem Host with opaque handles, and OHOS also has an ArkTS/NAPI stage app with an unsigned HAP build containing `liblo_ohos.so`, and the browser OPFS host bridge is wired to Rust/WASM through wasm-bindgen async `host_call` and verified in headless Chromium. OHOS emulator E2E now passes (unsigned HAP install, EntryAbility launch, NAPI getCapabilities/writeFile/readFile smoke), and packaged Windows x64 (`lo.exe` under Whisky Wine) and Linux arm64 (OrbStack Docker) binaries pass real `lore` local VCS loops (init/add/commit/status/log/branch) plus two-node `loreserver` sync E2E (Wine over gRPC with QUIC disabled; Docker over default QUIC) covering init/add/commit/push/clone/push/sync/verify. Mobile↔desktop interop passes between Android real device (bundled Lo/Lore CLIs) and packaged macOS desktop `lo` via a shared real `loreserver` (`tests/platform/interop/run_mobile_desktop_interop.py`): desktop seeds a repo, Android clones/verifies/updates/commits/pushes, desktop syncs both new and updated files. Android real device also hosts a bundled real `loreserver` for reverse desktop sync (`run_android_server_desktop_client.py`); iOS simulator VCS/sync smoke passes via Swift `LoVcs` POSIX-spawned bundled CLI; OHOS emulator VCS/sync E2E passes against real `loreserver` via `grpc://` using the tracked OHOS `lore-transport` TCP-connector patch (blocking std connect because emulator SELinux denies `getsockopt(SO_ERROR)`), with evidence under `docs/phase-5/evidence/P5-03-OHOS-PACKAGING/`. Direct iOS simulator ↔ packaged macOS desktop `lo` and OHOS emulator ↔ packaged macOS desktop `lo` interop also passes (desktop seeds, emulator/simulator clones/commits/pushes new + updated files, desktop syncs/logs). Two-node real Lore E2E now also passes (`tests/e2e/run_two_node_lore_e2e.py`, evidence `docs/phase-5/evidence/M5-TWO-NODE-LORE/`): explicit merge, conflict resolve/publish, offline `--offline` commit + failed push + recovery, idempotent publish, bundle roundtrip and SIGKILL crash/restart after acknowledged push (with upstream `loreserver` local-store flush window configured to 1s and elapsed before kill; default asynchronous flush is 10s). Remaining: physical OHOS/iOS device install/signing |

M2 and M3 may proceed in parallel with M4 once M1's state-store migration lands. M5 starts with an API/availability spike against the pinned Lore commit before implementing the backend; if a required Lore operation has no public API, stop and record an ADR rather than inventing a private call.

## Deferred production hardening (unchanged)

Release signing/notarization/keystores/OCI signing, third-party penetration test and final risk closure remain deferred to final production hardening per `SA-4-01`/`SA-4-02`. Platform limitations already recorded for physical iOS, physical OHOS device install/signing, Safari/Firefox and other device baselines remain explicit until their own evidence exists.
