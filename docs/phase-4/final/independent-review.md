# Independent Phase 4 Gate Review

- Reviewer: independent phase-review agent (separate from Phase 4 implementation)
- Date: 2026-12-21
- Phase: PHASE_4
- Gate recommendation: **NEEDS_USER_INPUT** (V0.1 production release remains BLOCKED)

## Scope and method

Reviewed `docs/phase-4/final/phase-result.json` against raw evidence directories under `docs/phase-4/evidence/`, release docs under `docs/release/`, task definitions `P4-01..P4-04`, and actual command outputs. Did not accept summary claims without opening the evidence files. Confirmed `tools/release/verify_release.py` fails on unsigned artifacts and that local checks/tests pass.

## Per-task findings

### P4-01 Security, permission, extension and supply-chain
- PASS: security authz/audit/redaction tests, fuzz corpus regression (34 bundle corpus + 5 malformed HTTP/frame cases), SBOM (57 packages), license report (0 unknown/restricted), OSV scan (0 findings after `rusqlite` update to 0.44.0).
- BLOCKED: production artifact signing is not configured (`artifact-signature-status.json` = `NOT_CONFIGURED`); no signed macOS/Windows/Android/iOS/OCI/npm artifact or attestation. No third-party penetration test was performed. P4-01 acceptance item 3 is not met.

### P4-02 Fault injection and performance
- PASS: reproducible fault scenarios for crash persistence + retry dedupe, snapshot restore after crash, concurrent CAS, disk full, unknown-outcome commit, auth revocation; 6 PASS, 2 honestly marked PARTIAL/BLOCKED (network partition, real power-loss/fs crash). macOS arm64 bundle performance baseline has absolute caps and historical comparison; regression script exits nonzero and is wired into CI release/Linux gates.
- BLOCKED: standard-device/dataset performance baselines for Android, iOS, Windows, Linux do not exist; P4-02 acceptance items 1 and 2 are not met.

### P4-03 Backup, restore, upgrade and operations
- PASS for documented control-plane scope: isolated restore drill verifies token, repository, ref and `/v1/audit/verify`; `INCOMPLETE` snapshot is refused; tampered checksum/size is refused; RPO/RTO measured locally; upgrade/rollback boundary documented; OCI image built and `/health` smoke PASS.
- LIMIT: V0.1 server stores control-plane `state.json`/`audit.jsonl`/`admin.token`, not Lore repository blobs; no official Lore Store snapshot API is present. No zero-data-loss claim; full Lore + SQLite snapshot remains a documented gap.

### P4-04 RC release
- PASS: platform promotion matrix is conservative (only macOS arm64 Stable; Windows/Linux CI-tested Experimental; Android/iOS/Harmony/web experimental or blocked); rollback/migration/support/security-response docs exist; host E2E PASS; release checklist and independent release review exist; traceability records artifact/SBOM/toolchain/Lore SHA.
- BLOCKED: full cross-platform E2E is incomplete (Android device full local VCS/sync/bundle loop not implemented; physical iOS device/signing blocked; Windows/Linux packaged install evidence and standards-device baselines missing); required Phase 3/P4 gates are not all PASS; no user-approved scope adjustment; unsigned artifacts prevent release.

## Gate decision

`NEEDS_USER_INPUT` is the correct terminal state. The safe independent work is complete and evidence-backed, but V0.1 RC must not be published as a production release until the owner provides signing credentials, platform devices/runners, and an Android full-loop scope decision or implementation, then re-runs the release verification and CI gate.

## Evidence reviewed

- `docs/phase-4/evidence/P4-01-SECURITY-CONFORMANCE/*`
- `docs/phase-4/evidence/P4-02-FAULT-PERFORMANCE/*`
- `docs/phase-4/evidence/P4-03-BACKUP-DR/*`
- `docs/phase-4/evidence/P4-04-RC-RELEASE/*`
- `docs/release/v0.1-release-checklist.md`, `platform-promotion-matrix.json`, `artifact-signature-report.md`, `rollback-migration.md`, `support-security-response.md`, `independent-release-review.md`
- `docs/operations/server-runbook.md`


## Addendum — user-approved scope adjustments (2026-12-21)

Gate 4 is **PASS under user-approved scope adjustments SA-4-01/02/03**, recorded in `docs/phase-4/final/phase-result.json#approved_scope_adjustments`: release signing is deferred to final unified production hardening (unsigned checksum-only internal RC only, not a public production release); third-party penetration test and residual risk closure are deferred; mobile verification uses connected Android real device + iOS Simulator, other platforms use GitHub Actions CI, and physical iOS / Android full local VCS loop / Windows-Linux packaged baselines remain deferred scope. No artifact is claimed as signed or production-ready.

## Post-gate gap closure (2026-12-21)

- P4-02 network partition is now executed: a TCP proxy cuts a transfer frame mid-body and resets both sockets; no partial object is visible, complete returns 409, retry is idempotent, final state REGISTERED, audit valid. Fault matrix is now 8 PASS, 1 PARTIAL.
- P4-02 active-write crash simulation now runs SIGKILL while concurrent control-plane writes are in flight, leaves an orphan truncated `state.json.tmp`, restarts and verifies valid audit/state 3/3 times; server persistence now fsyncs state file + parent directory. Actual hardware power loss remains PARTIAL/unverified.
- P4-03 manifest now records scope components (`control-plane COMPLETE`, `repository-blobs NOT_INCLUDED` with reason) and isolated restore drill additionally verifies a post-restore publish. Lore blob-store snapshot remains a documented gap because no official snapshot API exists and private Store copying is forbidden.
