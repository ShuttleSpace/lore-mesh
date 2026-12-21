# V0.1 Rollback, Migration and Compatibility

## Version and compatibility baseline

- Product version: `0.1.0`; contract version reported by server/CLI: `1.0.0`; C ABI version: `1`; Bundle format version: `1`; generated TypeScript SDK `@loremesh/sdk 0.1.0`.
- Schema/state migrations are forward-only once new writes occur. `lo-state-store` keeps a pre-migration backup and supports restore of that backup during migration tests (`migration_backup_and_forward_recovery`).

## Rollback boundaries

1. Before upgrading: create and verify a `COMPLETE` server snapshot (`lo-server backup`), archive the previous binary and release manifest.
2. After upgrading, run `lo-server doctor --state-dir ...` and verify public API smoke (health, repo/branch, token, audit verify).
3. If verification fails **before any new writes**, stop the new server and restart the previous binary against the preserved pre-upgrade state snapshot.
4. If the new version has accepted writes, **do not blindly downgrade**. Export required data or keep the new binary, create a forward migration, or explicitly restore the pre-upgrade snapshot accepting loss of post-snapshot writes. Document the restored snapshot id and data-loss window.
5. Client SDK/contract compatibility: `@loremesh/sdk` is independently versioned; major protocol/ABI changes require a new contract version and migration note. Unknown/newer bundle format versions are rejected by the reader rather than partially imported.

## Tested rollback paths

- Desktop macOS arm64: release manager symlink rollback to previous preserved artifact PASS (`desktop-install-upgrade-rollback.log`).
- Server control-plane state: backup -> restore isolated target -> verify repo/ref/token/audit PASS (`docs/phase-4/evidence/P4-03-BACKUP-DR/restore-drill-report.md`).
- `lo-state-store`: migration failure rollback and backup restore PASS (cargo tests).
- Android/iOS local store rollback and production upgrade paths are not verified (Experimental).
