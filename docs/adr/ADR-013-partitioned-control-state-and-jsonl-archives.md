# ADR-013: Partitioned Control-State Storage, Backups, and JSONL Archives

- Status: Accepted
- Date: 2026-12-25
- Scope: `lo-state-store`, `lo-server-core`, `apps/lo-server`, operations tests

## Context

The control plane no longer snapshots the entire `WebState` JSON on every request. We need an explicit record of where each durable control entity lives, what a snapshot/restore includes, and why audit/event logs stay as append-only JSONL files.

## Decision

1. **Partitioned control entities live inside the single authoritative SQLite database `state.db`.** Each entity is a row in `domain_aggregates`, keyed by `(kind, aggregate_id)` and carrying a monotonic `version` for CAS updates and `state_json` for its aggregate snapshot. Kinds include `control.identity`, `control.token`, `control.device`, `control.org`, `control.team`, `control.repo`, `control.policy`, `control.approval`, `control.ref`, `control.capability`, `control.cap_token`, `control.refresh_token`, `control.device_auth`, and `control.auth_code`. `control.meta/state` records format marker `partitioned-v1`.
2. **Control revision and aggregate updates commit in one SQLite transaction.** `save_partitioned_control_state(expected_revision, control_state_json, writes)` checks the control-state revision CAS, applies only changed aggregate upserts/deletes, and advances `control_state.revision` atomically. Request paths diff against persisted entries rather than serializing all of `WebState`; SQLite remains the single authority.
3. **Transfer sessions are a bounded hot-state JSON file (`sessions.json`) written atomically.** High-frequency frame/ACK cursor updates rewrite only session records, not the whole control state. The file is included in snapshots.
4. **Audit and event ledgers are append-only JSONL, outside SQLite.**
   - Events: active `events.jsonl` plus `events-archive.jsonl` once retention (default 100000) is exceeded; pagination merges archive prefix with active tail and enforces sequence continuity.
   - Audit: active `audit.jsonl` plus `audit-archive.jsonl` with signed hash-chain checkpoints (`audit-checkpoint.json`), signing-key rotation keyring (`audit-keyring.json`), and optional external file/HTTP WORM anchors. Startup and `/v1/audit/verify` verify the full chain (archive + active tail) before truncating the in-memory tail to retention.
   - Reason: append-only, fsync'd, signed logs keep the tamper-evident audit/worm chain independent of database snapshots and make external anchoring practical. Operators are responsible for WORM/object-lock retention on archives and anchors.
5. **Snapshots cover both stores.** `lo-server snapshot` lists `state.db` (via SQLite `VACUUM INTO`, which captures `control_state` and every `domain_aggregates` row atomically), JSONL ledgers and their archives, `sessions.json`, keys/tokens/keyring/checkpoint. A checksum manifest records each file. `restore` verifies the manifest, stages atomically, and validates the restored directory by opening `Server::new`, which loads/validates aggregates, sessions, events, and the full audit chain before cutover. Repository content blobs remain outside the control-plane snapshot and are reported as `NOT_INCLUDED` in snapshot components.

## Consequences

- Backup/restore and integrity checks include partitioned aggregates because they are rows in `state.db`; no separate partition-file synchronization exists. Tests `backup_captures_partitioned_aggregates_and_restores_valid_schema` and `tests/operations/test_backup_restore.py` assert aggregate survival and DB integrity after restore.
- `domain_aggregates` has a single SQLite writer; request-path lock/contention is bounded by short transactions and per-session dirty tracking, not by whole-state snapshots.
- JSONL event/audit archives cannot be queried transactionally with control DB rows; server read APIs merge them with sequence checks, and retention/compaction is bounded. Archive files are permanent unless the operator applies approved retention; WORM anchoring is fail-closed for critical writes when configured.
- If future scale requires sharded/per-repo databases, the `domain_aggregates` key contract and snapshot manifest remain the compatibility boundary; a new ADR must define cross-shard backup semantics first.
