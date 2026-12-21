# Phase -1 ADR Index

All ADRs are Phase -1 feasibility decisions; none authorizes private Lore Store access, CAS bypass, signature forgery, or Phase 0 work.

## ADR-001 — Fix upstream Lore baseline and record reproducible toolchain

- Status: accepted
- Date: 2026-12-20
- Owner: Architecture Owner / Tooling Engineer
- Context: Phase -1 must evaluate one fixed Lore implementation and toolchain.
- Decision: Pin Lore commit `8359fdf770ec19e21feff82b3f6698fad0129aeb`, record `Cargo.lock` SHA-256, toolchain versions, raw collection output and build probes; keep upstream checkout unmodified.
- Consequences: Any later API behavior must be revalidated against this commit; dependency download is not yet fully hermetic; build warning about missing `libLLVM.dylib` in `rust-objcopy` is recorded.
- Evidence: `docs/phase-minus-1/lore-baseline/baseline-report.md`, `docs/phase-minus-1/lore-baseline/lore-commit.txt`, `docs/phase-minus-1/toolchain-manifest.json`, `docs/phase-minus-1/dependency-inventory.json`, `docs/phase-minus-1/lore-baseline/build-probe-cli.log`, `docs/phase-minus-1/lore-baseline/build-probe-capi.log`.

## ADR-002 — Public surface only; no private Store or CAS bypass

- Status: accepted
- Date: 2026-12-20
- Owner: Lore Adapter Engineer / Architecture Owner
- Context: Lore public API inventory shows gaps; private internals could appear to bypass them.
- Decision: Use only public Lore CLI/C API/header surfaces. Never edit `.lore` private files, replay private keys, bypass Partition ACL/CAS, or fake success. Symbols without runtime verification remain experimental, not stable contracts.
- Consequences: Unsupported semantics are recorded as PUBLIC_GAP/BLOCKED/DEFERRED (e.g., fragment state machine, sub-fragment checkpoint, Bundle import); later work must not depend on them without ADR/API resolution.
- Evidence: `docs/phase-minus-1/api-inventory/api-gap-register.md`, `docs/phase-minus-1/api-inventory/public-api-inventory.json`, `docs/phase-minus-1/api-inventory/symbol-export-list.txt`.

## ADR-003 — Platform host promotion requires real-device evidence

- Status: accepted, amended by ADR-008 (iOS Simulator Phase -1 scope; Android real-device PASS)
- Date: 2026-12-20 (amended 2026-12-21)
- Owner: Platform Integration Lead
- Context: Desktop probe passed; Android APK build cannot install due device user restriction; iOS has no physical device/signing identity and Simulator recovery result is invalid.
- Decision: Desktop host is verified only for the minimal filesystem/persistence/recovery probe and remains limited on credential interface/full Lore-core host loading. Android and iOS stay BLOCKED/Experimental. Simulator/emulator output is supplementary and cannot substitute for real-device evidence or override task acceptance.
- Consequences: `FEAS-005`, `PLAT-002`, `PLAT-003`, `ENG-006` are blocked; user must provide device access/installation confirmation, physical iOS device and authorized signing identity/profile, and probes must be fixed and rerun.
- Evidence: `docs/phase-minus-1/host-spikes/device-matrix.json`, `docs/phase-minus-1/host-spikes/desktop-host-report.md`, `docs/phase-minus-1/host-spikes/android-device-report.md`, `docs/phase-minus-1/host-spikes/ios-device-report.md`, `docs/phase-minus-1/host-spikes/raw-logs/android-install.log`, `docs/phase-minus-1/host-spikes/raw-logs/ios-sim-run.log`, `docs/phase-minus-1/lore-baseline/raw/toolchain-raw.txt`.

## ADR-004 — Bundle V1: prototype container only; import blocked, clone deferred

- Status: accepted, amended by ADR-008 (Option C V0.1 bundle scope)
- Date: 2026-12-20 (amended 2026-12-21)
- Owner: Bundle Engineer / Architecture Owner
- Context: Fixed Lore commit exposes no public bundle import or clone-from-bundle API; `lore repository import` does not exist; `lore clone` accepts URL only.
- Decision: Bundle create/inspect/verify/roundtrip and malformed-input rejection are validated for the throwaway `lo-bundle-spike/1` container using public dump/status and isolated files. Import into an existing same-identity Replica is BLOCKED pending public API or a user-approved scope/ADR decision; Bundle Clone is DEFERRED. Do not use private Store or rewrite IDs/hashes.
- Consequences: `FEAS-006` and `BND-001` are BLOCKED; Bundle V1 import remains in Gate -1 gap list. If product requires import, choose a public-API-compatible semantic (e.g., materialize as new revision with user approval) or obtain Lore API.
- Evidence: `docs/phase-minus-1/bundle/bundle-format-spike.md`, `docs/phase-minus-1/bundle/clone-api-decision.md`, `docs/phase-minus-1/bundle/bundle-capability.json`, `docs/phase-minus-1/bundle/api-probes.log`, `docs/phase-minus-1/bundle/roundtrip-test.log`, `docs/phase-minus-1/bundle/malformed-input-tests.log`.

## ADR-005 — Fragment/Link/CAS semantics: fragment-level retry, CAS at push, explicit gaps

- Status: accepted
- Date: 2026-12-20
- Owner: Sync Engine Engineer / Lore Adapter Owner
- Context: Public API lacks a discrete transfer state machine and stable sub-fragment checkpoint; local commits can create children of the same parent while CAS is enforced at push.
- Decision: Verify closure/hash before publish; use fragment-level sync/prefetch retry; treat `RECEIVED` and stable sub-fragment checkpoints as API gaps; reread remote state on CAS conflict and reject stale publish. Do not claim direct state-machine or sub-fragment capability.
- Consequences: Sync design must use public retry and reread semantics; C API storage/copy/mutable-CAS functions are symbol-only until runtime conformance; stale branch-push exit 41 must be handled.
- Evidence: `docs/phase-minus-1/fragment-cas/fragment-api-capability.json`, `docs/phase-minus-1/fragment-cas/link-closure-report.md`, `docs/phase-minus-1/fragment-cas/cas-race-test.log`, `docs/phase-minus-1/fragment-cas/transfer-resume-test.log`, `docs/phase-minus-1/fragment-cas/partition-boundary-test.log`, `docs/phase-minus-1/store-lifecycle/store-lifecycle-report.md`.

## ADR-006 — Recovery: unknown outcome reread; SQLite corruption remains unverified

- Status: accepted, amended by ADR-008 (isolated SQLite control-state harness)
- Date: 2026-12-20 (amended 2026-12-21)
- Owner: Reliability Engineer / State Owner
- Context: Fault probes passed for kill/offline/CAS/disk-full/permission/duplicate-ID surrogate/cancel surrogate; verified in-flight SIGKILL rerun confirmed push-kill and cancel-surrogate recovery, but push has no OperationId/cooperative cancel, repository-create idempotency ignores description, and SQLite corruption has no safe public fault hook.
- Decision: Treat killed/in-flight operations as `OUTCOME_UNKNOWN` and reread remote before retry; use explicit IDs as surrogate evidence only; record repository-create description gap; mark SQLite corruption NOT_RUN/BLOCKED rather than editing private store or inventing a pass.
- Consequences: `FEAS-007` and `QUAL-001` remain BLOCKED for Gate -1 on SQLite corruption and performance thresholds; push/cancel fault rerun is PASS. Later Phase 0/2 must build an isolated control-state corruption/locking test harness or obtain user-approved scope decision.
- Evidence: `docs/phase-minus-1/fault-injection/fault-matrix.csv`, `docs/phase-minus-1/fault-injection/recovery-evidence.json`, `docs/phase-minus-1/fault-injection/failure-analysis.md`, `docs/phase-minus-1/fault-injection/per-scenario-logs/*.log`.

## ADR-007 — Gate -1 decision is NEEDS_USER_INPUT; Phase 0 remains locked

- Status: superseded by ADR-008 (final Gate -1 PASS after user-approved scope adjustments)
- Date: 2026-12-20 (superseded 2026-12-21)
- Owner: Architecture Owner / Independent Verifier
- Context: Required Phase -1 capabilities include unresolved BLOCKED items and missing real-device/input evidence; Gate rules permit PASS only when V0.1 required capabilities are PASS or user-approved scope adjustments preserve safety/data integrity.
- Decision: Record Gate -1 as `NEEDS_USER_INPUT` (not PASS). Do not start Phase 0 or any later phase until blockers are resolved and an independent review confirms a new Gate decision.
- Consequences: Required user inputs: iOS physical device and signing identity/profile (or explicit simulator-only scope adjustment); decision on Bundle V1 import scope/API; SQLite corruption harness/scope decision and performance thresholds. Phase 0 remains unexecuted.
- Evidence: `docs/phase-minus-1/final/go-no-go.md`, `docs/phase-minus-1/final/capability-matrix.json`, `docs/phase-minus-1/final/phase-result.json`, `docs/phase-minus-1/final/independent-review.md`.


## ADR-008 — User-approved Phase -1 scope adjustments and final Gate -1 PASS

- Status: accepted
- Date: 2026-12-21
- Owner: Architecture Owner / Independent Verifier
- Context: Phase -1 evidence established PASS for FEAS-001..004 and real-device Android/Desktop, but three capability gaps remained: iOS physical-device signing/Document Picker, Bundle V1 import at pinned Lore API, and SQLite corruption fault injection. Gate rules allow PASS when required capabilities are PASS or covered by explicit user-approved scope adjustments that preserve safety/data integrity. User approved three adjustments: (1) use iOS Simulator for Phase -1 host probe incl. Document Picker/revoke, with physical device deferred to Phase 3 Stable promotion; (2) Bundle Option C: V0.1 bundle scope limited to export/inspect/verify/transfer, import-to-existing-replica exempt (remains technically BLOCKED at pinned API), Bundle Clone deferred; (3) isolated disposable SQLite control-state fault/lock harness allowed (no Lore private store edits).
- Decision: Record the three scope adjustments in `phase-result.json` (`approved_scope_adjustments`) and proceed to Gate -1 PASS: FEAS-005, FEAS-006, FEAS-007 PASS under the recorded scope adjustments; FEAS-008 PASS after independent review and `scripts/check-phase-minus-1.py`. Physical iOS device/signing, Bundle import, Bundle Clone, production SQLite control-state and P4-02 performance thresholds remain deferred/unclaimed and must be handled in their later phases/gates. Phase 0 is authorized, but Gate 0 must pass before Phase 1 and no phase may skip its Gate.
- Consequences: Phase 0 may start. The deferred items must not be reported as delivered; Phase 3 iOS Stable promotion requires physical-device evidence; Phase 2 Bundle V1 inherits the import/clone gap; Phase 4 sets performance thresholds.
- Evidence: `docs/phase-minus-1/final/go-no-go.md`, `docs/phase-minus-1/final/capability-matrix.json`, `docs/phase-minus-1/final/phase-result.json`, `docs/phase-minus-1/final/independent-review.md`, `docs/phase-minus-1/host-spikes/ios-device-report.md`, `docs/phase-minus-1/bundle/import-to-existing-replica-analysis.md`, `docs/phase-minus-1/fault-injection/sqlite-control-state-evidence.json`, `tests/fault-injection/phase-minus-1/test_sqlite_control_state.py`.
