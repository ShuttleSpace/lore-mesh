# P4-03 Restore Drill Report

- Date: 2026-12-21
- Host: macOS arm64 (local, isolated temp directories)
- Binary: `target/debug/lo-server`
- Command: `python3 tests/operations/test_backup_restore.py`

## Drill Result

1. Created server state with admin token, identity `alice`, repository `dr-repo`, and ref `main -> rev-dr-1` through the public control-plane API.
2. Stopped the server (quiesced snapshot), ran `lo-server snapshot --state-dir ... --out ...`.
   - Manifest `schema_version=1.0`, three files (`state.json`, `audit.jsonl`, `admin.token`), SHA-256 + byte size each, `consistency=COMPLETE`.
   - Components: `control-plane COMPLETE`; `repository-blobs NOT_INCLUDED` with reason (no official Lore blob-store snapshot API; private Lore Store copying is forbidden).
   - `lo-server verify` accepted the snapshot and validated the audit hash chain.
3. Corrupted a copy of the source audit ledger and took a snapshot:
   - `snapshot` exited non-zero and wrote `consistency=INCOMPLETE` with `reason`.
   - `restore` refused the INCOMPLETE snapshot and created no target directory.
4. Tampered with a COMPLETE snapshot after creation:
   - `restore` refused due checksum/size mismatch.
5. Restored snapshot into a new isolated directory with `lo-server restore` (staging temp dir + atomic rename).
   - Started a fresh `lo-server` on the restored directory.
   - Verified the prior token still authenticates, repository and `main -> rev-dr-1` ref are present, and `/v1/audit/verify` returns `valid=true`.
   - Performed a post-restore publish (`main: rev-dr-1 -> rev-dr-2`) with the restored token; accepted and visible, proving repository/ref/client write path remains usable after restore.

## PASS / Limits

- PASS: isolated restore, checksum verification, component scope manifest, inconsistent snapshot flagged `INCOMPLETE`, audit chain verification, repo/ref/permission usability and post-restore publish.
- LIMIT: this repository's `lo-server` stores control-plane state (`state.json`, `audit.jsonl`, `admin.token`) and does not yet store Lore repository blobs/objects; a full Lore Store snapshot API is not present in V0.1. The snapshot covers the control plane only and manifest marks `repository-blobs: NOT_INCLUDED`; it must not be represented as a full Lore backup.
- LIMIT: no OCI image was built in this environment and no production-like dataset was present; RPO/RTO measurement is local single-host only.
- RPO/RTO measured values: see `rpo-rto-measurement.json`.
