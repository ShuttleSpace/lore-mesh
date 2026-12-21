# Phase -1 Go/No-Go

- Phase: Phase -1 (Lore / Host / Bundle / CAS Feasibility)
- Date: 2026-12-21
- Lore commit: `8359fdf770ec19e21feff82b3f6698fad0129aeb`
- Gate decision: **`GATE_MINUS_1: PASS`**
- Phase 0 authorization: **GRANTED (Gate 0 still required before Phase 1)**
- User-approved scope adjustments: see ADR-008 and `phase-result.json` `approved_scope_adjustments`.

## Required capability summary

| Requirement | Capability | Status | Key evidence | Owner | Workaround / next action | ADR |
|---|---|---|---|---|---|---|
| FEAS-001 | Fixed Lore commit, dependency state, reproducible toolchain | PASS | `docs/phase-minus-1/lore-baseline/baseline-report.md`, `lore-commit.txt`, `docs/phase-minus-1/toolchain-manifest.json`, build probes | Architecture Owner / Tooling Engineer | Keep baseline pinned; record non-hermetic download and `rust-objcopy` warning; no Gate blocker | ADR-001 |
| FEAS-002 | Lore public API capability inventory | PASS | `docs/phase-minus-1/api-inventory/public-api-inventory.json`, `symbol-export-list.txt`, `api-gap-register.md` | Lore Adapter Engineer | Use gap register; untested symbols remain experimental | ADR-002 |
| FEAS-003 | Real Lore store/repository lifecycle, isolation and crash recovery | PASS | `docs/phase-minus-1/store-lifecycle/store-lifecycle-report.md`, trace, multi-instance and crash logs | Lore Adapter Engineer | Keep public CLI/API only; CAS handled at publish | ADR-002 |
| FEAS-004 | Fragment, Link closure, verify and Ref CAS | PASS | `docs/phase-minus-1/fragment-cas/fragment-api-capability.json`, `link-closure-report.md`, CAS/transfer/partition logs | Sync Engine Engineer | Use fragment-level retry; record state-checkpoint/C API gaps | ADR-005 |
| FEAS-005 | Real Desktop/Android/iOS Host | PASS (iOS Simulator scope adjustment) | `docs/phase-minus-1/host-spikes/device-matrix.json`, `desktop-host-report.md`, `android-device-report.md`, `ios-device-report.md`, raw logs/screenshots | Platform Integration Lead | Desktop and Android real-device PASS; iOS Simulator PASS under approved scope (Document Picker/bookmark/revoke, Keychain, kill/recovery). Physical iOS device/signing remains a Phase 3 promotion gate, not claimed now | ADR-003 / ADR-008 |
| FEAS-006 | Bundle V1 real import/clone closure | PASS (Option C scope adjustment) | `docs/phase-minus-1/bundle/bundle-format-spike.md`, `bundle-capability.json`, `clone-api-decision.md`, `import-to-existing-replica-analysis.md`, `api-probes.log` | Bundle Engineer | V0.1 bundle scope is export/inspect/verify/transfer only; import-to-existing-replica remains technically BLOCKED at pinned API and exempted by approved Option C; Clone DEFERRED; no private Store | ADR-004 / ADR-008 |
| FEAS-007 | Fault injection and recovery evidence | PASS (isolated SQLite harness approved) | `docs/phase-minus-1/fault-injection/fault-matrix.csv`, `recovery-evidence.json`, `failure-analysis.md`, `sqlite-control-state-evidence.json`, `tests/fault-injection/phase-minus-1/test_sqlite_control_state.py` | Reliability Engineer | All tested faults PASS including verified in-flight kill_during_push/cancel SIGKILL surrogate and isolated SQLite corruption/lock harness; P4-02 performance thresholds remain deferred | ADR-006 / ADR-008 |
| FEAS-008 | Phase -1 Go/No-Go | PASS | `capability-matrix.json`, this report, `adr-index.md`, `phase-result.json`, `independent-review.md` | Architecture Owner / Independent Verifier | Gate -1 PASS; proceed only to Phase 0, and stop at Gate 0 | ADR-007 / ADR-008 |
| PLAT-001 | Desktop real host | PASS | `desktop-host-report.md`, `raw-logs/desktop-probe.log` | Platform Integration Lead | Credential interface/full Lore core probe still not run | ADR-003 |
| PLAT-002 | iOS host & Swift SDK | DEFERRED (Phase 3 promotion) | `ios-device-report.md`, `device-matrix.json`, `raw-logs/ios-sim-*.log`, picker/bookmark/revoke screenshots, `toolchain-raw.txt` | Platform Integration Lead | Phase -1 Simulator host probe PASS under approved scope; Swift SDK is later phase; physical device + signing identity/profile required before Stable | ADR-003 / ADR-008 |
| PLAT-003 | Android host & Kotlin SDK | PASS (host probe only; no Kotlin SDK surface verified) | `android-device-report.md`, `device-matrix.json`, `raw-logs/android-device-*.log`, screenshot | Platform Integration Lead | Verified on real Xiaomi 24117RK2CC; handle SAF revocation as explicit failure path; spike is Java/JNI demo only | ADR-003 |
| BND-001 | Bundle V1 | DEFERRED (Phase 2; V0.1 scope adjustment) | `bundle/bundle-capability.json`, `bundle-format-spike.md`, `clone-api-decision.md`, `import-to-existing-replica-analysis.md` | Bundle Engineer | Phase 2 implements Bundle V1; V0.1 export/inspect/verify PASS; import technically BLOCKED and exempt; clone deferred; no private Store | ADR-004 / ADR-008 |
| QUAL-001 | Fault, durability, performance thresholds | DEFERRED (Phase 4 P4-02) | `fault-injection/recovery-evidence.json`, `failure-analysis.md`, `sqlite-control-state-evidence.json` | Reliability Engineer | Phase -1 fault/SQLite harness PASS; performance thresholds not measured/claimed and remain P4-02 scope | ADR-006 / ADR-008 |

Other V0.1 requirements (ENG-003..005, ENG-008..010, CORE-001..005, SRV-001..003, SYNC-001, CON-001, ABI-001, PLAT-004, SDK-TS-001, SEC-001, OPS-001, REL-001) are **DEFERRED** to their phases in `docs/phase-minus-1/final/capability-matrix.json`; they are not claimed as implemented. `ENG-006`, `ENG-007` and `PLAT-002` are deferred to Phase 0/3 implementation work while their Phase -1 probe/harness evidence is recorded. The mapping table `contracts/lore-capability-map/requirement-api-evidence.csv` records the same evidence pointers and gap notes.

## Gate -1 result

Phase -1 has completed all required independent feasibility work under the recorded user-approved scope adjustments, and **Gate -1 PASSES**:

1. **`FEAS-005` / Hosts — PASS with approved iOS Simulator scope.**
   - **Android (PASS):** real Xiaomi `24117RK2CC` (Android 17 / API 37 / arm64-v8a), APK installed, JNI sandbox roundtrip, external-storage denial, AndroidKeyStore AES-GCM add/reopen, SAF create/read and persisted-URI revoke denial, process-kill recovery verified. Evidence: `android-device-report.md`, `raw-logs/android-device-*.log`, `screenshots-or-recordings/android-saf-picker.png`.
   - **iOS (PASS under approved Simulator scope):** Simulator logs verify Document Picker file selection (16-byte `external-auth-v1`), security-scoped access, bookmark save/reopen, revoke after provider app removal, Keychain add/reopen, kill/restart recovery, and normal regression. Physical device/signing is absent (0 identities, empty `ios-device-build.log`) and explicitly not claimed; user approved Simulator scope for Phase -1 and physical device remains a Phase 3 promotion gate (ADR-008). Known limitation: `AFTER_STOP_ACCESS readable=1` on Simulator; revocation verified by provider removal. Evidence: `ios-device-report.md`, `raw-logs/ios-sim-{picker,bookmark,revoke,normal-regression}.log`, picker/bookmark/revoke screenshots.
   - **Desktop (PASS):** minimal filesystem persistence/fsync/rename/abrupt-exit recovery probe passed; credential interface and full Lore-core host loading not exercised.
2. **`FEAS-006` / Bundle V1 — PASS under approved Option C scope.**
   - Custom `lo-bundle-spike/1` create/inspect/verify/roundtrip and malformed-input rejection PASS (`roundtrip-test.log`, `malformed-input-tests.log`).
   - Import into an existing same-identity Replica remains technically BLOCKED at pinned Lore APIs (`lore repository import` exit 2; no public bundle import symbol) and is explicitly exempted from V0.1 by user-approved Option C (ADR-008). Bundle Clone remains DEFERRED. No private Store workaround.
3. **`FEAS-007` / Fault injection — PASS under approved isolated SQLite harness scope.**
   - Fault scenarios PASS: kill_during_commit, kill_during_push (verified in-flight SIGKILL), cancel_vs_publish_race (SIGKILL surrogate, same run as kill_during_push), server_offline, cas_conflict, disk_full, permission_io, duplicate-ID surrogate.
   - `sqlite_corruption` and `sqlite_lock_conflict` PASS on an approved isolated disposable SQLite control-state harness (`test_sqlite_control_state.py`): corruption before publish, after remote CAS, during verify, and external lock conflict all recover via backup restore and remote reread; no Lore private store access. `recovery-evidence.json`, `sqlite-control-state-evidence.json`, `per-scenario-logs/sqlite_corruption.log`.
   - P4-02 performance/resource thresholds are not measured and are not claimed; local fixture baseline is recorded for reference only. Recorded API findings (push lacks OperationId/cooperative cancel, repository-create ignores changed description, 10 s server immutable-store flush window) remain open quality notes.
4. **`FEAS-008` / Gate — PASS.**
   - Independent review was completed and recorded in `independent-review.md`; prior findings were corrected (in-flight push rerun, Android real-device PASS, SQLite isolated harness, Bundle Option C, iOS Simulator scope). `scripts/check-phase-minus-1.py` reports `CHECK PASSED`.

## Deferred / unclaimed items (carried forward, not Gate -1 blockers under approved scope)

- Physical iOS device + Apple signing identity/profile: before Phase 3 iOS Stable promotion.
- Bundle import-to-existing-replica and Bundle Clone: permanently out of V0.1 scope via approved Option C; Phase 2 Bundle V1 to decide/implement.
- SQLite production control-state implementation and migrations: Phase 0 P0-07; P4-02 performance thresholds: Phase 4.
- Deferred later-phase requirements listed in `capability-matrix.json` are not implemented or claimed by Phase -1.

## Gate -1 output

```text
GATE_MINUS_1: PASS
```

Phase -1 is complete. Phase 0 is authorized to begin; Phase 0 must complete and pass Gate 0 before Phase 1. No later phase may skip its Gate.
