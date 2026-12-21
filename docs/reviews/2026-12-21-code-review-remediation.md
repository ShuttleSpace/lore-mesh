# Code Review Remediation — 2026-12-21

Input: `/Users/humphrey/Downloads/lore-mesh-code-review-2026-12-21.md`

This pass fixes concrete correctness/security defects without claiming the architecture is complete. Anything not fixed remains a release blocker for the corresponding production claim.

## Fixed in this pass

| Finding | Change | Regression evidence |
|---|---|---|
| P0-03 predictable admin secret | Removed persisted `WebState.secret`; admin/session/capability tokens use 192-bit `getrandom` values; fail closed on RNG error; `admin.token` created exclusively and synced with `0600`; state/audit/state-dir permissions tightened on Unix; legacy state files accepted without secret. | `crates/lo-server-core/tests/server_conformance.rs` asserts secret absent and 0700/0600 modes; `cargo test --workspace --locked` |
| P0-04 weak frame idempotency | Transfer sessions persist frame metadata (`sequence_no`, `object_id`, expected/content hash, length, ACK state); exact duplicate frame returns the original durable ACK; same frame ID with different metadata returns `409 IDEMPOTENCY_CONFLICT`; legacy records without metadata fail closed; state is rolled back if persistence fails. | `transfer_capability_window_dedupe_hash_limits_and_confirmation` plus duplicate/tampered/sequence-conflict assertions |
| P0-08 unreliable bundle persistence | Writes use collision-resistant temp names, propagate `sync_all`, remove temp on failure, fsync parent directory on Unix; compression accepts only `none` or truthful `zstd-raw`; reader/writer reject the misleading `zstd` label. | `cargo test -p lo-bundle -p lo-sync-engine` |
| P1-01 CLI bridge deadlock / binary corruption / stale fallback | Subprocess reader threads drain stdout/stderr concurrently while polling exit/cancel/timeout; `show_bytes` returns raw bytes; CLI emits base64 for non-UTF-8 files; removed `/tmp/lore-target` default fallback. | Adapter unit tests and `cargo test --workspace --locked` |
| P1-03 budget leaks on cancellation/error | `ResourceBudget::try_acquire` returns an RAII `ResourcePermit`; dropping the permit releases the unit. | `contexts_are_injected_and_isolated` updated for drop-based release |
| P1-03 durable Task/Batch semantics | SQLite schema v2 adds durable `tasks` and append-only `task_events`; `TaskHandle::open` restores state/result/correlation and rolls back failed writes; `BatchExecutor::with_store` persists idempotency/results and replays after restart. | `durable_task_restores_state_result_and_correlation`, `durable_batch_replays_and_persists_conflicts`, `tasks_persist_state_and_history`, `v1_database_migrates_to_v2_without_losing_data` |
| P1-06 bounded server connections | Server has a configurable `max_connections` (default 256) and rejects excess connections with 503 before spawning more threads; existing read/write timeouts and `max_body` remain. | `rejects_new_connections_at_configured_limit` |
| P1-04 SQLite production/backup gaps | File stores enable WAL, `busy_timeout=5000`, `synchronous=FULL`; events are paged via `events_after_limit` (bounded default); backup manifests require `path`/`size`/`sha256`; restore uses unique temp files, `sync_all`, atomic replace and parent fsync. | `cargo test -p lo-state-store` (tamper/size/hash and legacy-manifest rejection) |
| P1-07 audit non-repudiation | Server loads/creates a mode-0600 Ed25519 checkpoint key, signs audit head checkpoints (`audit-checkpoint.json`), and optionally appends signed checkpoints to an operator-supplied external anchor (`--audit-anchor`); startup and `/v1/audit/verify` fail closed on tampered checkpoint/anchor or rolled-back audit chain. Snapshots include signing key and checkpoint. | `audit_checkpoint_signing_and_anchor_fail_closed`, `persistence_restart_revocation_and_audit_tamper_detection`, `tests/operations/test_backup_restore.py` |
| P1-08 auth boundary ambiguity | Added `docs/security/auth-boundary.md` stating local single-admin/single-org scope, non-claims, and operator responsibilities. | Documentation review |

## Partial / still blocking full production claims

- **P0-01, P0-05, P0-06, P0-07 (Lore data plane / host adapters / C ABI scope / sync engine production path):** current components remain the documented prototype/fake-plus-adapter layers. Production integration requires the planned Lore C API or structured bridge, SQLite-backed operation/session/frame journal, and real two-node Lore E2E. Not changed in this pass.
- **P0-02 / P1-06 remaining (HTTP protocol and scalability):** server is still the bounded local HTTP/JSON control plane, not the frozen HTTP/TLS/gRPC protocol architecture or a transactionally partitioned scalable service. Connection count is now capped, but there is no gRPC/data-plane multiplexing or multi-node scalability.
- **P0-08 remaining bundle requirements:** signature/encryption metadata, per-bundle data-key envelope, multi-volume splitting, and a full standard Zstandard stream remain explicitly DEFERRED in `docs/phase-2/evidence/P2-05-BUNDLE-V1/bundle-format-v1.md`. The current container is integrity-checked but not authenticating/encrypting; do not claim those properties.
- **P1-02 (dual authority):** Server `WebState` JSON and `lo-state-store` SQLite remain separate control-state models.
- **P1-03 remaining:** TaskHandle and BatchExecutor can now use durable SQLite state, but existing callers/APIs (CLI/FFI/server task endpoint) still use in-memory handles unless explicitly wired to a store.
- **P1-05 (domain use cases):** no speculative empty aggregates were added; full aggregate/use-case modeling is still required before external API stabilization.
- **P1-07 remaining:** server checkpoints are signed and can be anchored externally, but the anchor path must be independently append-only/remote in production; signing-key rotation/recovery and remote WORM storage are not implemented.
- **P1-08 remaining:** no OIDC/device authorization, refresh rotation/replay detection, or organization key recovery; only the V0.1 boundary is now explicit.
- **P2:** CLI remains monolithic; capability statuses still need release gating enforcement beyond test evidence; binary-safe paths were extended for `show` only (bundle/transfer remain structured binary already; diff paths need review).
