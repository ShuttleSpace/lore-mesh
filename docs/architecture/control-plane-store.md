# Control-plane state store

Lo Server keeps its mutable control-plane state in one SQLite database (`state.db`) managed by `lo-state-store` (schema v4). Partitioned control entities live in `domain_aggregates` rows keyed by `(kind, aggregate_id)` with a `version` for CAS and `state_json`; the control revision and changed aggregates commit in one transaction (`save_partitioned_control_state`). This is the single authority for identities, tokens, devices, organizations, teams, repositories, policies, approvals, branch head metadata, capabilities, transfer sessions, and server events.

## Rules

- Every control-plane mutation is persisted through the partitioned control-state transaction (`save_partitioned_control_state`) or `Store::save_control_state(expected_revision, json)` in a SQLite transaction with a compare-and-swap revision. A stale writer fails with `RevisionConflict` instead of overwriting newer state; request paths diff changed entities instead of rewriting the whole control state.
- Legacy `state.json` is imported once into the SQLite control state, then removed. If both `state.db` and `state.json` exist, startup fails closed instead of choosing an authority.
- `lo-server snapshot` uses SQLite `VACUUM INTO` through `backup_control_db` to create a consistent database copy; the audit ledger (`audit.jsonl`), `admin.token`, audit signing key and checkpoint are snapshotted alongside it with checksums.
- The audit ledger and its signed checkpoints remain a separate append-only file ledger by design (see P1-07); it is not a second control-state model.
- Lo does not copy Lore repository objects, fragments, or blobs into this database. `WebState.refs` holds only control-plane branch metadata for authorization/publish bookkeeping; Lore remains authoritative for repository content and VCS operations.

## Lore operation boundary

Lore mutations must remain outside the control-state transaction. A Lore data-plane operation is recorded in the control state as an intent with an idempotency key, expected control revision, operation id, target repository/branch, and requested action; the Lore adapter performs the operation and records an observed result; recovery reconciles an `OUTCOME_UNKNOWN` intent by probing Lore state before retrying. The control store now backs publish idempotency (`operation_id` + request hash) and startup reconciliation of `RUNNING` operations to `OUTCOME_UNKNOWN`; `GET /v1/operations/{id}` exposes the journal entry. The Lore data plane itself is still not wired to the real C API, so this document fixes the boundary and does not claim Lore mutation journaling is implemented (`docs/adr/ADR-012-lore-c-api-spike-and-backend-boundary.md`).


Event retention is configurable with `--event-retention` (default 100000 in-memory events). Older events are appended to `events-archive.jsonl` and paginated by `GET /v1/events` across the archive and retained in-memory tail.


Audit retention is configurable with `--audit-retention` (default `100000` in-memory records). Older audit records are retained in `audit-archive.jsonl`; startup verifies the full `audit.jsonl` chain against the archive prefix before bounding the in-memory tail, and `/v1/audit/events` paginates across archive and tail. The active `audit.jsonl` is compacted to the retained tail once it exceeds retention plus a half-retention slack, so active log size is bounded; `audit-archive.jsonl` is the append-only historical prefix and is retained under the operator/WORM retention policy rather than deleted by the server.

Event records are persisted in `events.jsonl` (active tail) and `events-archive.jsonl` (archived prefix) rather than inside the serialized `WebState` control snapshot. Startup validates the combined sequence, applies `--event-retention`, compacts the active log, and derives the next event sequence from the event ledger; legacy events embedded in an old control snapshot are migrated once. Snapshots include both event files and audit archive files.

Transfer sessions are persisted separately in `sessions.json` (atomic rewrite only when a session changes) instead of inside the control-state snapshot; startup loads/migrates legacy embedded sessions. Snapshots include `sessions.json`.

Contract generation now emits deterministic Rust/prost data-plane message types (`bindings/generated/rust/src/data_plane.rs`) from `contracts/protobuf/lo_data_plane.proto`, with a round-trip test in `bindings/generated/rust/tests/data_plane_roundtrip.rs`.

## Sync / transfer aggregates

`lo-sync-engine` persists `SyncOperation` snapshots as `domain_aggregates` kind `sync_operation` and `TransferSession` snapshots (including received chunks and cursors) as kind `transfer_session`. Saves use the existing optimistic version CAS, so a resumed engine detects stale local state before overwriting it.

The server exposes `/v1/conflict-sessions` and `/v1/sync-sessions` (create/get and lifecycle actions) in the control-plane OpenAPI contract; each mutation persists kind `conflict_session` or `sync_session` with optimistic version CAS and a domain-version precondition.
