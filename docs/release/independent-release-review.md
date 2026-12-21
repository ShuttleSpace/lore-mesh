# Independent Pre-Release Review (V0.1)

- Reviewer: independent release-review agent (separate from Phase 4 implementation work)
- Date: 2026-12-21
- Scope: `docs/phase-4/final/phase-result.json`, raw Phase 4 evidence, release docs and platform promotion matrix
- Decision: **DO NOT RELEASE** — release gate `NEEDS_USER_INPUT`

## Findings

1. **Artifact signing is not configured (blocking).** `artifact-signature-report.md` and `P4-01-SECURITY-CONFORMANCE/artifact-signature-status.json` mark all artifacts `NOT_SIGNED`: macOS desktop tar, OCI image, Android AAR/APK, iOS XCFramework, npm package. Checksums and manifests exist, but the P4-01 acceptance criterion "SBOM/许可证/签名/构建来源完整" is not satisfied. `tools/release/verify_release.py` fails on this item as intended.
2. **Security posture is test-based, not audited (partially blocking).** `security-gate-report.md` records 0 unknown/restricted licenses, 0 OSV vulnerabilities after upgrading `rusqlite` to 0.44.0 (remediated `RUSTSEC-2026-0459`), fuzz corpus clean, authz/audit tests passing. No third-party penetration test or independent security audit was performed; this is a residual risk, not a false PASS.
3. **Platform claims are conservative and consistent with evidence.** `platform-promotion-matrix.json` promotes only macOS arm64 desktop to Stable; Windows/Linux are Experimental CI-tested only; Android real-device JNI/SAF pass is PARTIAL and its full local VCS/sync/bundle loop is not implemented; iOS simulator PASS but physical device/signing BLOCKED; web/Harmony remain Experimental/blocked as previously recorded. No unverified platform is marked Stable.
4. **Phase 4 evidence is partially incomplete.** P4-02 fault injection has 6 reproducible PASS scenarios (crash persistence/retry dedupe, snapshot restore, concurrent CAS, disk full, unknown commit, auth revocation) and 2 honestly marked PARTIAL/BLOCKED (real network partition, real power-loss/filesystem crash). Standard-device performance baselines exist only for macOS arm64; Android/iOS/Windows/Linux baselines are missing, so P4-02 acceptance item 1 is BLOCKED.
5. **Backup/DR is complete for the implemented control-plane server, with an explicit scope limitation.** Restore drill verifies repo/ref/permission/client usability after restore, rejects `INCOMPLETE` snapshots and checksum tampering, and measures local RPO/RTO. The V0.1 server stores control-plane state only; it does not store Lore repository blobs and has no official Lore snapshot API. This limitation is disclosed in the drill report and runbook; no zero-data-loss claim is made. P4-03 passes for its documented control-plane scope.
6. **Release documentation exists and is traceable.** Rollback/migration boundaries, support/security response, OCI image runbook, platform matrix, checklist and this review are present. Host E2E (`tests/e2e/run_e2e.py`) passes all six steps on macOS; GitHub Actions CI matrix (ubuntu/macos/windows) passed at run `50736615845` for Phase 4 commit `c3ccd73` (including Linux E2E/fault/performance gates). Phase 4 final evidence commit follows; release remains blocked on the items above.

## Required user/owner input before final release gate

- Release signing credentials/attestation policy (or explicit checksum-only internal distribution approval).
- Physical iOS device + signing/provisioning; Android full-loop scope decision or implementation.
- Windows/Linux packaged install evidence and standard-device performance baselines, or a narrower release claim limited to macOS arm64 + single-node control-plane server.
- Decision on whether to accept residual risk for lack of third-party penetration test.

## Evidence reviewed

- `docs/phase-4/final/phase-result.json` and `docs/phase-4/final/independent-review.md`
- `docs/phase-4/evidence/P4-01-SECURITY-CONFORMANCE/security-gate-report.md`, `sbom.json`, `license-report.md`, `fuzz-regression.log`, `artifact-signature-status.json`
- `docs/phase-4/evidence/P4-02-FAULT-PERFORMANCE/performance-baseline.json`, `fault-injection-summary.csv`, `recovery-drill.log`
- `docs/phase-4/evidence/P4-03-BACKUP-DR/backup-manifest-schema.json`, `restore-drill-report.md`, `rpo-rto-measurement.json`, `oci-image-inspect.json`, `oci-image-smoke.log`
- `docs/phase-4/evidence/P4-04-RC-RELEASE/e2e-host.log`, `cross-platform-e2e-matrix.json`, `release-verification.json`
- `docs/release/platform-promotion-matrix.json`, `artifact-signature-report.md`, `rollback-migration.md`, `support-security-response.md`, `v0.1-release-checklist.md`


## Addendum — user-approved scope adjustments (2026-12-21)

Gate 4 is **PASS under user-approved scope adjustments SA-4-01/02/03**, recorded in `docs/phase-4/final/phase-result.json#approved_scope_adjustments`: release signing is deferred to final unified production hardening (unsigned checksum-only internal RC only, not a public production release); third-party penetration test and residual risk closure are deferred; mobile verification uses connected Android real device + iOS Simulator, other platforms use GitHub Actions CI, and physical iOS / Android full local VCS loop / Windows-Linux packaged baselines remain deferred scope. No artifact is claimed as signed or production-ready.
