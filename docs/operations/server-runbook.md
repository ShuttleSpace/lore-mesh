# Lo Server Operations Runbook (V0.1)

## Scope

Single-node control-plane server. No HA, no multi-node consensus, no zero-data-loss claim.
The server state directory contains `state.db` (SQLite control state; schema v3), `audit.jsonl`, and `admin.token`. Legacy `state.json` is imported once and removed; a directory containing both `state.json` and `state.db` fails startup closed.
Repository blobs/objects are not stored by this V0.1 server build; include them in backup only when a repository storage backend exists.

## Doctor

```bash
lo-server doctor --state-dir /var/lib/lo/data
lo-server maintenance --state-dir /var/lib/lo/data
```

`doctor` and `maintenance` are offline consistency checks over state, audit chain and token presence. `maintenance` does not mutate state and reports `mutated: false`; quiesce writes before snapshot/upgrade operations.

## Backup (quiesced)

Stop the server, then create an official snapshot:

```bash
lo --json server stop --data-dir /var/lib/lo
lo-server backup --state-dir /var/lib/lo/data --out /backup/lo-$(date +%s)
# `snapshot` is an alias of `backup`
lo-server doctor --state-dir /backup/lo-...
```

`backup-manifest.json` records SHA-256 and byte size for every file and `consistency`:
- `COMPLETE`: safe to restore.
- `INCOMPLETE`: do not restore; inspect `reason` and retake after fixing server/audit state.

The manifest also records `components`: `control-plane` (`COMPLETE`/`INCOMPLETE`) and `repository-blobs` (`NOT_INCLUDED` in V0.1 because the server has no repository storage backend and no official Lore blob-store snapshot API; do not substitute private Lore Store file copying, and back up client repositories through supported public Lore/Lo Bundle workflows).

Writes after the last successful snapshot are not captured. RPO equals the operator-defined snapshot interval; see `docs/phase-4/evidence/P4-03-BACKUP-DR/rpo-rto-measurement.json` for the measured post-snapshot exposure and restore time.

## Restore (isolated verification, controlled switch)

```bash
lo-server restore --snapshot /backup/lo-... --target /srv/lo-restore
lo-server verify --state-dir /srv/lo-restore
# start a server on the restored directory and verify repos/refs/tokens/audit before switching
lo-server serve --state-dir /srv/lo-restore --bind 127.0.0.1:8787
# controlled switch: stop old server, move old dir aside, move restored dir into place
```

Restore refuses an existing target, an INCOMPLETE snapshot, or any manifest checksum mismatch.

## Upgrade boundary

1. Back up and verify a COMPLETE snapshot before upgrading.
2. Run upgrade compatibility checks (contract/state parse + `lo-server verify`).
3. Install the new binary and start with a copy of the restored state; verify doctor, audit chain, repo/ref/permission access.
4. If verification fails before new writes: switch back to the pre-upgrade binary/state snapshot.
5. Once the new version has accepted writes, do not roll back to an older binary blindly: restore the pre-upgrade snapshot explicitly after exporting/losing new writes, or run a forward migration. No automatic downgrade is supported.

## Maintenance / Retention

- Keep at least the latest COMPLETE snapshot plus one previous generation off-host; test restore periodically.
- `admin.token` is copied with mode 0600 inside snapshots and restore targets; protect backups as credentials.
- RPO/RTO must be re-measured when state size, storage, or hardware changes.

## OCI Image

Build (context is repo root):

```bash
docker build -f apps/lo-server/Dockerfile -t loremesh/lo-server:0.1.0 .
docker run --rm -p 8787:8787 -v lo-state:/var/lib/lo-server loremesh/lo-server:0.1.0
```

The image runs as non-root uid `lo` (10001) and defaults to `--allow-public --trusted-proxy 127.0.0.1/32`. Direct TLS termination is not compiled in; deploy behind a TLS-terminating reverse proxy and override `--trusted-proxy` to the proxy CIDR. The image state directory must be explicitly backed up/restored with the same `lo-server backup/restore` commands (mount it or copy via a sidecar).
