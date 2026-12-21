# Independent Reviewer Sign-Off — Phase -1 Gate

## Reviewer role and independence

- **Role:** Independent verifier for Phase -1 Gate (P-1-08 acceptance item 3), dispatched as a separate review subagent.
- **Independence:** I did not author the Phase -1 implementation, test harnesses, capability matrix, go/no-go report, ADR index, or phase-result. I inspected raw evidence logs, generated reports, and upstream Lore source/header locations directly rather than relying on summaries alone. I have no stake in declaring PASS.
- **Identity:** No personal identity is fabricated. This is an agent verifier review recorded on behalf of the supervised Phase -1 workflow.
- **Review date/context:** 2026-12-20, against repository evidence timestamps (`generated_at_utc` around 2026-12-20T21:36–21:37Z) and the fixed Lore baseline commit `8359fdf770ec19e21feff82b3f6698fad0129aeb`.

## Scope

Reviewed:
- `lo-engineering-design/work-packages/phase-minus-1/tasks/P-1-08.md`
- `lo-engineering-design/schemas/phase-result.schema.json`
- `docs/phase-minus-1/final/capability-matrix.json`
- `docs/phase-minus-1/final/go-no-go.md`
- `docs/phase-minus-1/final/adr-index.md`
- `docs/phase-minus-1/final/phase-result.json`
- `scripts/check-phase-minus-1.py`
- Raw evidence under `docs/phase-minus-1/{host-spikes,store-lifecycle,fragment-cas,bundle,fault-injection,api-inventory,lore-baseline}`
- Upstream Lore source/header at `/tmp/lore-upstream/lore-capi/lore.h`

## Raw evidence files/log excerpts inspected

- `docs/phase-minus-1/host-spikes/raw-logs/android-install.log`:
  - `Failure [INSTALL_FAILED_USER_RESTRICTED: Install canceled by user]`
  - `adb: failed to install platforms/spikes/android/app/build/lospike-debug.apk: Failure [INSTALL_FAILED_USER_RESTRICTED: Install canceled by user]`
- `docs/phase-minus-1/host-spikes/raw-logs/android-install-pm.log`: same `INSTALL_FAILED_USER_RESTRICTED: Install canceled by user`.
- `docs/phase-minus-1/lore-baseline/raw/toolchain-raw.txt`:
  - `security find-identity -v -p codesigning` -> `0 valid identities found`.
  - `xctrace list devices` lists Mac and Simulators only; no physical iOS device.
  - `adb devices -l` shows Xiaomi `24117RK2CC` / zorn attached.
- `docs/phase-minus-1/host-spikes/raw-logs/ios-device-build.log`: empty file.
- `docs/phase-minus-1/host-spikes/raw-logs/ios-sim-run.log`:
  - `RECOVER result=-1` and `RESULT ok=1`.
  - Confirms report statement that simulator recovery evidence is invalid.
- `docs/phase-minus-1/host-spikes/raw-logs/desktop-probe.log`:
  - roundtrip persisted, abrupt exit `crash_exit=9`, new-process recovery `recovered=true`.
- `docs/phase-minus-1/host-spikes/raw-logs/ios-sim-run.log` / `platforms/spikes/ios/app/main.m`:
  - `int rt = lo_ios_roundtrip(c); ... int rec = lo_ios_recover(c);`
  - `int ok = (rt == 1) && (rec == 1 || rec == -1);`
  - Confirms recovery ordering overwrite and masking of `rec == -1`.
- `platforms/spikes/android/app/src/com/loremesh/lospike/MainActivity.java`:
  - `nativeProbe()` called before `nativeRecover()`; recovery assertion conditionally masked:
    `if (!"kill".equals(mode) && rec == 1) ok &= true;`
- `docs/phase-minus-1/bundle/api-probes.log`:
  - `lore repository import --help exit=2`
  - `error: unrecognized subcommand 'import'`
  - `lore clone --help` shows `<url> [path]` only.
- `docs/phase-minus-1/bundle/bundle-capability.json`:
  - create/inspect/verify/roundtrip PASS; six malformed-input tests PASS;
  - `import_into_existing_same_identity_replica=BLOCKED`;
  - `clone_from_bundle=DEFERRED`.
- `docs/phase-minus-1/bundle/roundtrip-test.log`: create/inspect/verify exit 0, `verify=PASS`, `roundtrip_HASH_MATCH=PASS`.
- `docs/phase-minus-1/bundle/malformed-input-tests.log`: all six malformed cases rejected before extraction.
- `docs/phase-minus-1/fault-injection/fault-matrix.csv` and `recovery-evidence.json`: claim `kill_during_push` and `cancel_vs_publish_race` PASS via SIGKILL mid-push.
- `docs/phase-minus-1/fault-injection/per-scenario-logs/kill_during_push.log`:
  - `killed_push_sigkill=False`
  - `kill_exit=0`
  - Push completed normally: `Pushed revision 3 -> e014ca1bfad86f1e5bc46a9f5bb283d9cc9d8714a3a61b5fd1766083b055a2af to branch main`
  - **This does not show a SIGKILL mid-push.**
- `docs/phase-minus-1/fault-injection/per-scenario-logs/kill_during_commit.log`:
  - `killed_sigkill=True`, `exit=-9`, verify passed, retry succeeded, `roundtrip_sha_match=True`.
- `docs/phase-minus-1/fault-injection/per-scenario-logs/transfer-resume-test.log`:
  - `kill=SIGKILL at ~30ms during sync --remote (in flight)`, `killed_sync_exit=-9`, retry succeeded.
- `docs/phase-minus-1/fault-injection/per-scenario-logs/disk_full.log`:
  - commit succeeded locally, push failed with server error code 3, verify passed, retry push succeeded.
- `docs/phase-minus-1/fault-injection/per-scenario-logs/permission_io.log`:
  - read-only store caused push failure; local commit retained; retry succeeded.
- `docs/phase-minus-1/fault-injection/per-scenario-logs/server_offline.log`:
  - push failed while server stopped; local commit retained; restart push succeeded.
- `docs/phase-minus-1/fault-injection/per-scenario-logs/cas_conflict.log`:
  - stale push exit 41 with `Branch has diverged, sync to merge remote changes`; recovery verify PASS.
- `docs/phase-minus-1/fault-injection/per-scenario-logs/idempotency.log`:
  - same id + same request succeeds; same id + different name rejected; same id + different description `rc=0` accepted.
- `docs/phase-minus-1/fault-injection/per-scenario-logs/api_gaps.log` and `cancel_vs_publish_race.log`:
  - cooperative cancel on branch push unsupported; surrogate points to `kill_during_push.log`.
- `docs/phase-minus-1/store-lifecycle/multi-instance-test.log`:
  - stage/worktree isolation PASS, concurrent CAS refusal PASS, crash recovery PASS.
- `docs/phase-minus-1/store-lifecycle/crash-recovery-test.log`:
  - `kill=SIGKILL at ~30ms during commit`, `killed_commit_exit=-9`, reopen/verify/retry/read-back PASS.
- `docs/phase-minus-1/fragment-cas/cas-race-test.log`:
  - stale push exit 41, exactly one winner.
- `docs/phase-minus-1/fragment-cas/link-closure-report.md`:
  - link add/update closure and fresh-clone content roundtrip PASS.
- `docs/phase-minus-1/fragment-cas/partition-boundary-test.log`:
  - local/remote query status behavior recorded as API gap evidence.
- `docs/phase-minus-1/fragment-cas/transfer-resume-test.log`:
  - SIGKILL during sync, reopen verify PASS, retry sync PASS.
- `docs/phase-minus-1/api-inventory/api-gap-register.md`:
  - GAP-01 bundle import missing; GAP-07 push lacks OperationId/cancel; GAP-08 description idempotency mismatch; GAP-09 SQLite corruption NOT_RUN; GAP-10/GAP-11 iOS/Android blockers.
- `docs/phase-minus-1/api-inventory/public-api-inventory.json`:
  - `c_api_function_count: 367`, `c_api_operation_count: 189`, CLI `usage_count: 179`.
  - No bundle symbol found; `lore_branch_push` summary includes `This call does not take a cancel yet.`

## API/source locations inspected

- `/tmp/lore-upstream/lore-capi/lore.h:54-63`: cancel-token semantics, including “does not take a cancel yet” wording.
- `/tmp/lore-upstream/lore-capi/lore.h:9573` (`lore_branch_push`) and async declaration: comment explicitly states `This call does not take a cancel yet.`
- `/tmp/lore-upstream/lore-capi/lore.h:12436` (`lore_repository_create`) and async docs: clarifies cancellation only before remote request; after that it runs to completion.
- `/tmp/lore-upstream/lore-capi/lore.h` search for `bundle`: no matches in the fixed header; supports the missing public bundle import API claim.
- `lore_storage_mutable_compare_and_swap` (`/tmp/lore-upstream/lore-capi/lore.h:15477`) and `lore_storage_copy` (`:15546`) exist; runtime conformance not exercised, consistent with `PUBLIC_STABLE_SYMBOL_ONLY` gap.
- `platforms/spikes/ios/app/main.m` and `platforms/spikes/android/app/src/com/loremesh/lospike/MainActivity.java`: probe masking/ordering claims confirmed.
- `scripts/check-phase-minus-1.py`: confirms evidence non-empty checks, schema subset validation, matrix/requirement consistency checks, and gate consistency rules; it does not validate semantic truth of log contents.

## Findings and corrections

### A. Gate decision and blocker accuracy

- **Confirmed:** Gate -1 cannot be PASS from the evidence provided. `FEAS-005` (real Desktop/Android/iOS host), `FEAS-006` (Bundle V1 import/clone), and `FEAS-007` (fault injection / SQLite corruption) are not all PASS; no user-approved scope adjustment exists (`approved_scope_adjustments: []`).
- **Confirmed:** Android evidence is accurately documented as blocked at installation by `INSTALL_FAILED_USER_RESTRICTED: Install canceled by user`; no real-device runtime logs exist.
- **Confirmed:** iOS evidence is accurately documented as blocked: no physical device, 0 signing identities, empty device-build log, and an invalid Simulator recovery result due probe overwrite/masking.
- **Confirmed:** Bundle V1 import is accurately marked BLOCKED: `lore repository import` exits 2; no public bundle import symbol; clone from bundle DEFERRED; no private Store workaround claimed.
- **Confirmed:** SQLite corruption is accurately marked NOT_RUN/BLOCKED; no fake PASS.
- **Not overclaimed:** Desktop host PASS is limited to the minimal filesystem probe; credential interface and full Lore-core host load are explicitly NOT_RUN.

### B. Correction required — unsupported fault-injection PASS claims

- **Location:** `docs/phase-minus-1/fault-injection/fault-matrix.csv`, `recovery-evidence.json`, `failure-analysis.md`, and downstream `capability-matrix.json` / `go-no-go.md` / `phase-result.json`.
- **Issue:** `kill_during_push.log` records `killed_push_sigkill=False` and `kill_exit=0`, with the push completing normally. Despite this, the reports claim `kill_during_push` and `cancel_vs_publish_race` PASS via “SIGKILL mid-push”.
- **Evidence:** `docs/phase-minus-1/fault-injection/per-scenario-logs/kill_during_push.log:16-22`; `cancel_vs_publish_race.log` merely points to `kill_during_push.log`.
- **Smallest correction:** Either re-run the push fault test with a verified in-flight kill (assert `killed_sigkill=True` before claiming a kill outcome, or use a large enough transfer/kill delay) or downgrade both `kill_during_push` and `cancel_vs_publish_race` to `NOT_RUN`/`INCONCLUSIVE` in the fault matrix, recovery evidence, failure analysis, capability matrix notes, and go/no-go summary. The Gate verdict remains `NEEDS_USER_INPUT`, but the reports must not claim unsubstantiated PASS.
- **Note:** `kill_during_commit` is supported by raw evidence (`killed_sigkill=True`, `exit=-9`) and does not need downgrade.

### C. Correction required — P-1-08 check script state

- **Location:** `scripts/check-phase-minus-1.py` expected evidence list and `docs/phase-minus-1/final/phase-result.json` P-1-08 acceptance item 3.
- **Issue:** The script requires non-empty `docs/phase-minus-1/final/independent-review.md` (also referenced by `FEAS-008` matrix evidence), and fails any acceptance item with status `NOT_RUN`. Currently P-1-08 acceptance “Independent verifier signed review” is `NOT_RUN`.
- **Smallest correction:** After this review file is written, the P-1-08 owner should update `phase-result.json` P-1-08 acceptance item 3 from `NOT_RUN` to `PASS` with a note that independent review was completed and signed, and ensure `docs/phase-minus-1/final/independent-review.md` is included in P-1-08 evidence if desired. Until then, `scripts/check-phase-minus-1.py` will still report a failure. I did not modify those files because this review is limited to `independent-review.md`.
- **Script limitation:** The script checks non-empty evidence and loose text keywords in `independent-review.md`; it does not validate the factual accuracy of the raw logs, which is why the correction in finding B matters.

### D. Documentation consistency note

- **Location:** `contracts/lore-capability-map/requirement-api-evidence.csv` vs `docs/phase-minus-1/final/capability-matrix.json` / `go-no-go.md`.
- **Issue:** The CSV marks several later-phase requirements as `PASS` or `PUBLIC_STABLE` (e.g. `CORE-001`, `CORE-002`, `CORE-003`, `CORE-004`, `CORE-005`, `SRV-003`, `SYNC-001`, `SEC-001`, `ENG-001`, `ENG-002`, `ENG-008`), while the capability matrix and go-no-go classify most of those same requirements as `DEFERRED` / “not claimed implemented”. The CSV is described as recording the same evidence pointers and gap notes, so the status vocabulary drift is confusing even though the Gate decision remains blocked.
- **Smallest correction:** Align the CSV `phase_minus_1_status` values with the capability matrix (`DEFERRED` rather than `PASS`/`PUBLIC_STABLE` for later-phase requirements), or explicitly document that the CSV column means a different classification axis.

### E. Other verified checks

- `docs/phase-minus-1/final/phase-result.json` schema shape matches `lo-engineering-design/schemas/phase-result.schema.json` (required fields present; `terminal_state: needs_user_input`; `gate_decision: NEEDS_USER_INPUT`; no invalid task status mapping).
- Capability matrix includes `FEAS-001..FEAS-008`; non-PASS FEAS entries exist; `gate_decision` cannot legally be PASS; consistent with phase-result.
- ADR index records owners, decisions, consequences, and evidence paths; ADR-007 explicitly keeps Phase 0 locked.
- `go-no-go.md` explicitly states Phase 0 is locked and lists the exact missing user inputs and expected evidence for Android, iOS, Bundle import scope, SQLite corruption harness/scope, and re-review.

## Verdict

**Gate -1: NEEDS_USER_INPUT**

Phase -1 has not achieved PASS. The documented blockers are real and accurately grounded in raw logs/source except for the `kill_during_push` / `cancel_vs_publish_race` overclaim noted above. Phase 0 remains locked pending user input, evidence correction, and re-review.

## Independent verifier sign-off (P-1-08 acceptance item 3)

I have independently inspected raw evidence logs and key upstream API/source locations. The Phase -1 Gate -1 verdict of `NEEDS_USER_INPUT` is confirmed, and the blockers for Android device installation authorization, iOS physical device/signing identity, Bundle V1 import API/scope decision, and SQLite corruption harness/scope decision are accurately recorded and not overclaimed. Sign-off is given for completion of the independent review task with the explicit finding that the `kill_during_push` and `cancel_vs_publish_race` PASS claims must be corrected or re-run because the raw log shows `killed_push_sigkill=False` with a completed push. This signature does not authorize Gate -1 PASS or Phase 0 execution.

---

## Supervisor disposition (post-review; does not alter the signed review)

- **Finding B corrected:** `docs/phase-minus-1/fault-injection/fault-matrix.csv`, `recovery-evidence.json`, `failure-analysis.md`, capability matrix, Go/No-Go and phase-result now record `kill_during_push` and `cancel_vs_publish_race` as `NOT_RUN` because the raw log shows `killed_push_sigkill=False` and a completed push. A re-run with a verified in-flight kill is still required.
- **Finding C completed:** this review was persisted at `docs/phase-minus-1/final/independent-review.md`; `phase-result.json` P-1-08 acceptance item 3 records the completed independent review.
- **Finding D corrected:** `contracts/lore-capability-map/requirement-api-evidence.csv` `phase_minus_1_status` values were aligned to `capability-matrix.json`; prior API classification notes are retained in `gap_or_note` where different.
- **Gate -1 remains `NEEDS_USER_INPUT`; Phase 0 remains locked.**

---

## Addendum—Independent Verification of Updated P-1-05 Evidence (Android real device, iOS Simulator supplementary)

### Scope reviewed

- Re-read `docs/phase-minus-1/final/independent-review.md` and independently inspected:
  - `docs/phase-minus-1/host-spikes/{android-device-report.md,ios-device-report.md,device-matrix.json}`
  - `docs/phase-minus-1/final/{capability-matrix.json,phase-result.json,go-no-go.md}`
  - Raw logs: `android-device-info/-install/-normal-fresh/-keystore-reopen/-kill-stage/-recover/-saf/-saf-revoke`, `android-native-build`, `android-build-recovery-fix`, `android-javac`, `android-aapt`, `ios-sim-fresh-normal/-reopen/-kill-stage/-recover/-run/-build`, `ios-device-build`, and `lore-baseline/raw/toolchain-raw.txt`
  - Source: `platforms/spikes/android/app/src/com/loremesh/lospike/MainActivity.java`, `platforms/spikes/ios/app/main.m`
  - Screenshots: `android-saf-picker.png`, `ios-sim-app.png`
  - CSV rows `FEAS-005`, `PLAT-002`, `PLAT-003`, `ENG-006` in `contracts/lore-capability-map/requirement-api-evidence.csv`
- Ran `python3 scripts/check-phase-minus-1.py` → `CHECK PASSED` (exit 0). Note: the script validates presence/schema/consistency, not raw-log truth.

### Raw evidence findings

**Android (real device)—substantially supported**
- Install: `android-install.log` shows incremental install `Success` / `Install command complete in 3478 ms`; older `android-install-pm.log` still records the prior `INSTALL_FAILED_USER_RESTRICTED` failure (historical, not stale as an active claim).
- Fresh normal run: `RECOVERY result=-1 state=0`, `JNI_PROBE result=1`, `SANDBOX_EXTERNAL_DENIED FileNotFoundException`, `KEYSTORE result=1`, `RESULT ok=1 state=2`. Matches report.
- Reopen: `RECOVERY result=-1 state=2`, `KEYSTORE_REOPEN pt=keystore-secret-v1`, `RESULT ok=1`. Matches.
- Kill/recovery: `KILL_STAGE result=1 pid=9751`, `process_after_kill=absent`; recover run shows `RECOVERY result=1 state=1` before `JNI_PROBE result=1` and `RESULT ok=1 state=2`. Source confirms the fix: `nativeRecover()` precedes `nativeProbe()` and recover mode uses non-masked `ok &= rec == 1` (MainActivity.java:84-88). Prior probe-ordering/masking defect is resolved.
- SAF: `SAF_WRITE_OK`, `SAF_READ_OK ... bytes=16 content=saf-roundtrip-v1`; revoke: `SAF_REVOKE released=1`, `SAF_AFTER_REVOKE result=denied SecurityException`. Screenshot `android-saf-picker.png` shows the real DocumentsUI create dialog with `lospike-saf.txt`. Supported.

**iOS—supplementary Simulator evidence supported; physical-device blocker real**
- `ios-device-build.log` is empty (0 bytes); `toolchain-raw.txt` shows `0 valid identities found` and `xctrace list devices` lists only the Mac and Simulators—no physical iOS device. Blocker confirmed.
- Simulator logs match report: fresh `ROUNDTRIP result=1`, `KEYCHAIN_ADD status=0`, `RESULT ok=1 rec=-1`; reopen `KEYCHAIN_REOPEN pt=keychain-secret-v1`; kill-stage `STAGE_KILL result=1`, `state.txt=pending-kill`, `kill.lock exists: yes`; recover `RECOVER result=1`, `ROUNDTRIP result=1`, `KEYCHAIN_REOPEN`, `RESULT ok=1 rec=1`, `state.txt=ios-host-v1`.
- Source `main.m:51-59` confirms `lo_ios_recover` runs before `lo_ios_roundtrip`, recover mode requires `rec == 1`, and Keychain roundtrip is included. No Document Picker code exists in `main.m`; the report's "Document Picker not implemented/verified" is accurate. `ios-sim-app.png` is a blank white screen consistent with the spike's empty view controller and is correctly described as supplementary only.

**Cross-artifact consistency**
- `FEAS-005` BLOCKED, `ENG-006` BLOCKED, `PLAT-002` BLOCKED, `PLAT-003` PASS in CSV, capability matrix, device matrix, go-no-go, and phase-result are mutually consistent.
- `phase-result.json` keeps P-1-05 BLOCKED with the iOS acceptance item BLOCKED and the Android item PASS; `gate_decision: NEEDS_USER_INPUT`; `approved_scope_adjustments: []`. FEAS-007 remains BLOCKED with `kill_during_push`/`cancel_vs_publish_race` and SQLite corruption NOT_RUN (prior Finding B correction retained).
- Android PASS while iOS is BLOCKED is coherent: `PLAT-003` is a per-platform status, while `FEAS-005`/`ENG-006` are aggregate and correctly stay BLOCKED on the unmet iOS physical-device requirement.

### Corrections (minor; none change the Gate decision)

1. **Unsubstantiated Android OS metadata.** `android-device-info.log` contains no `getprop` output—the command failed with `getprop: Max 2 arguments`. Therefore "Android 17 (API 37), security patch 2026-10-01" in `android-device-report.md` and `device-matrix.json` is not backed by any raw log in the repo. Re-capture `adb shell getprop ro.build.version.release`, `ro.build.version.sdk`, `ro.build.version.security_patch` into `android-device-info.log`, or mark these fields as reported-by-operator rather than log-verified.
2. **External-storage path mismatch.** The report states the denied write targeted `/sdcard/Download/lospike.txt`; `MainActivity.java:94` writes `/sdcard/lospike-denied.txt`. Update the report text to match the code.
3. **Simulator runtime version mismatch.** `device-matrix.json` says "iOS Simulator runtime 27.3", while `toolchain-raw.txt` lists `iPhone 17 Simulator (27.0)` (SDK 27.3 vs runtime 27.0 are distinct). Reconcile the wording.
4. **PLAT-003 title scope caveat.** The requirement title includes "Kotlin SDK", but the spike is a Java/JNI demo app only; PASS is valid for the host probe acceptance item (P-1-05), not for any Kotlin SDK surface. Keep that limitation explicit in the note.
5. **Empty cited build log.** `android-aapt.log` is 0 bytes though listed among build logs; harmless since install/runtime logs exist, but drop the reference or note it.

### Verdict

**Gate -1: NEEDS_USER_INPUT—confirmed.** Phase 0 remains locked. FEAS-005/ENG-006 stay BLOCKED on iOS physical device + signing identity and unverified Document Picker; FEAS-006 (Bundle import) and FEAS-007 (push/cancel rerun, SQLite corruption) are unchanged blockers. No scope adjustment exists. This addendum does not authorize Gate -1 PASS.

### Independent sign-off—updated P-1-05 evidence

I independently verified the raw Android real-device logs, fixed probe ordering in `MainActivity.java`, the iOS Simulator supplementary logs and fixed `main.m`, the iOS physical-device absence in `toolchain-raw.txt`, the screenshots, the CSV rows, and the updated final artifacts, and re-ran `check-phase-minus-1.py` (passed). I confirm: Android real-device host evidence is genuine and sufficient for the P-1-05 Android acceptance item and `PLAT-003` PASS (subject to the metadata-log correction above); iOS Simulator evidence is genuine but supplementary only, and `PLAT-002`/`FEAS-005`/`ENG-006` correctly remain BLOCKED pending a physical iOS device, signing identity, and Document Picker verification. Gate -1 remains `NEEDS_USER_INPUT`; Phase 0 is not authorized.

---

## Supervisor disposition (post-addendum; does not alter the reviewer addendum)

- Re-captured `docs/phase-minus-1/host-spikes/raw-logs/android-device-info.log` with `adb shell getprop` (model 24117RK2CC, device zorn, release 17, SDK 37, security patch 2026-10-01, arm64-v8a) after the addendum's metadata-log correction; updated report path to `/sdcard/lospike-denied.txt`.
- Replaced Simulator runtime wording with "iOS Simulator runtime 27.0 (SDK 27.3)" in `device-matrix.json`; marked PLAT-003 PASS as host-probe acceptance only (Java/JNI demo, no Kotlin SDK surface); removed empty `android-aapt.log` reference from the Android report.
- Re-ran `python3 scripts/check-phase-minus-1.py`: expected PASS (verified after edits).
- Gate -1 remains `NEEDS_USER_INPUT`; updated P-1-05 evidence independently reviewed and signed off in the addendum above. Phase 0 remains locked.

---

## Independent Reviewer Addendum 2 — Push/Cancel Fault Rerun (2026-12-21)

# Independent Verifier Addendum: Push/Cancel Fault-Injection Rerun

**Verdict: CONSISTENT. No blocking correction required.** This addendum confirms the evidence and report wording only. It does not authorize Gate -1 PASS or Phase 0.

## Confirmed points

1. **`kill_during_push` was really killed mid-push.** The log records `push_bytes=536870912`, `killed_push_sigkill=True` and `kill_exit=-9`. The raw push output agrees with that:
   - The killed push prints "1 revision(s) ahead … pushing" but never prints a `Pushed revision` line.
   - A fresh clone afterwards (`reread1`) is still on the base state `1466097…`, and `reread_remote_has_commit=False`.
   - The retry push exits 0 with `Pushed revision 3 -> ef08a57…`, and the remote history then includes `3 push race commit`.
   - `fault-matrix.csv`, `recovery-evidence.json`, `failure-analysis.md` §4 and `phase-result.json` all report this the same way.
2. **`cancel_vs_publish_race` is clearly labelled as a SIGKILL surrogate.** The log states `cooperative_cancel_on_branch_push=UNSUPPORTED`, quotes the header note "This call does not take a cancel yet", and says `surrogate=SIGKILL mid-push`. The status reads "PASS (SIGKILL surrogate in flight)" everywhere it appears: the CSV, the evidence JSON, failure-analysis §7, go-no-go, phase-result and capability-matrix. `phase-result.json` also lists "only SIGKILL surrogate evidence exists" as a known limitation.
3. **No report still claims push/cancel is NOT_RUN.** The only NOT_RUN left in the fault-injection set is `sqlite_corruption`.
4. **SQLite corruption is still reported honestly.** The CSV and evidence JSON mark it NOT_RUN ("no safe public fault hook; direct store edits forbidden"). FEAS-007 and QUAL-001 stay BLOCKED in go-no-go, phase-result and capability-matrix, together with the unverified performance thresholds.
5. **The Gate and Phase 0 are unchanged.** go-no-go says `GATE_MINUS_1: NEEDS_USER_INPUT` and "Phase 0 authorization: NOT GRANTED / remains locked". `phase-result.json` has `gate_decision: NEEDS_USER_INPUT` and `terminal_state: needs_user_input`. FEAS-005 (iOS physical device), FEAS-006 and FEAS-007 remain BLOCKED, and there is no user-approved scope adjustment.
6. **The import analysis does not overclaim.** Identity-preserving import is BLOCKED. `lore repository import` fails as an unrecognized subcommand, and there is no bundle or import symbol in the public C ABI or CLI. Option A is explicitly described as not identity-preserving, and Option C says it clears the blocker only through user approval, "not by claiming PASS". The recommendation keeps `import_into_existing_same_identity_replica=BLOCKED` and `clone_from_bundle=DEFERRED`.

## Observations (non-blocking, recommended wording fixes)

- **The cancel surrogate is not independent evidence.** `cancel_vs_publish_race` reuses the same killed run as `kill_during_push`; it is not a separate run. The CSV and evidence JSON say "SIGKILL mid-push" but don't say it is the same run, though the cancel log does point to `kill_during_push.log`. Suggest adding "(same run as kill_during_push)" to the CSV and evidence JSON so readers don't count it as two fault runs.
- **History labels are confusing.** `remote_history_after_reread` already shows `2 retry after kill` before the retry push happens. It is most likely a commit left over from an earlier harness run with a misleading message, but readers could take it as a sign the retry happened early. Suggest a short note in failure-analysis §4 explaining where revision 2 came from.
- **There is no 0-byte or partial-state check.** The reread only checks revision identity. Checking for orphan fragments or server-side garbage after the kill is not claimed, and it shouldn't be.
- **The server-write-loss finding should carry forward.** failure-analysis §3 notes that the server's buffered write was lost when it was stopped less than 10 s after a successful push. This is a durability finding and should stay visible as an open item under QUAL-001 rather than inside a harness-development note.

## Required corrections

None that change any status. The wording fixes above are optional.

**Gate -1 remains `NEEDS_USER_INPUT`. Phase 0 remains locked.**

Owner follow-up applied after addendum: `fault-matrix.csv`/`recovery-evidence.json` now label the cancel scenario as the same run as `kill_during_push`; `failure-analysis.md` §4 clarifies revision 2 came from the earlier `kill_during_commit` retry; the 10 s flush-window finding is carried in QUAL-001 notes. No status changed.

---

## Independent Reviewer Addendum 3 — Final Gate -1 Re-verification after User-Approved Scope Adjustments (2026-12-21)

### Scope reviewed

- `docs/phase-minus-1/final/{go-no-go.md,adr-index.md,capability-matrix.json,phase-result.json,independent-review.md}`
- `docs/phase-minus-1/host-spikes/{ios-device-report.md,device-matrix.json}` and raw logs `ios-sim-picker.log`, `ios-sim-bookmark.log`, `ios-sim-revoke.log`, `ios-sim-normal-regression.log` plus screenshots `ios-sim-picker-browse.png`, `ios-sim-picker-file.png`, `ios-sim-bookmark-result.png`, `ios-sim-revoke-result.png`
- `docs/phase-minus-1/bundle/{bundle-capability.json,bundle-format-spike.md,clone-api-decision.md,import-to-existing-replica-analysis.md}`
- `docs/phase-minus-1/fault-injection/{fault-matrix.csv,recovery-evidence.json,failure-analysis.md,sqlite-control-state-evidence.json,per-scenario-logs/sqlite_corruption.log}`
- `tests/fault-injection/phase-minus-1/test_sqlite_control_state.py`
- `contracts/lore-capability-map/requirement-api-evidence.csv`
- User-approved scope adjustments recorded in the conversation: iOS Simulator for Phase -1 P-1-05 (Document Picker/bookmark/revoke; physical device deferred to Phase 3); Bundle Option C (V0.1 export/inspect/verify/transfer only; import exempt and technically BLOCKED; Clone deferred); isolated disposable SQLite control-state harness (no Lore store edits; performance thresholds deferred to P4-02).

### Raw evidence verification

- **iOS Simulator:** `ios-sim-picker.log` shows picker read `bytes=16 content=external-auth-v1`, bookmark saved, `AFTER_STOP_ACCESS readable=1` (correctly recorded as a Simulator limitation), and `RESULT ok=1`; `ios-sim-bookmark.log` shows stale=0 resolve and reopen read of 16 bytes; `ios-sim-revoke.log` shows resolve failure `The file doesn’t exist.` and `BOOKMARK_REVOKE denied=1`; `ios-sim-normal-regression.log` shows `ROUNDTRIP result=1`, `KEYCHAIN_REOPEN`, `RESULT ok=1 rec=-1`. Screenshots exist non-empty (picker/browse/file/bookmark/revoke). Physical-device absence remains documented (0 signing identities; empty device build log); no real-device proof is claimed.
- **Bundle:** `bundle-capability.json`, `bundle-format-spike.md`, `clone-api-decision.md`, and `import-to-existing-replica-analysis.md` consistently mark import as technically BLOCKED at pinned Lore API and exempted for V0.1 under user-approved Option C; clone DEFERRED; no private Store workaround. Phase -1 roundtrip/malformed evidence remains PASS.
- **SQLite harness:** `sqlite-control-state-evidence.json` and `sqlite_corruption.log` show all four scenarios PASS (corruption before publish, after remote CAS, during verify, lock conflict), each recovering with no partial operation rows/duplicate publish, on an isolated disposable fixture only; p50 0.707ms/p95 1.29ms recorded explicitly as a non-threshold baseline. No Lore store access.
- **Consistency:** `phase-result.json` has `terminal_state=passed`, `gate_decision=PASS`, three `approved_scope_adjustments`; task statuses P-1-01..P-1-08 PASSED. `capability-matrix.json` has `gate_decision=PASS`, FEAS-001..008 PASS, and later-phase requirements (ENG-006/007, PLAT-002, BND-001, QUAL-001, etc.) DEFERRED—not overclaimed. `go-no-go.md` records `GATE_MINUS_1: PASS`, authorizes Phase 0 only, and requires Gate 0 before Phase 1. `adr-index.md` records ADR-008 and marks ADR-007 superseded.
- **Checker:** `python3 scripts/check-phase-minus-1.py` → `CHECK PASSED: Phase -1 evidence, schema, matrix and gate consistency verified` (exit 0). Schema validation caught and cleared task-level unexpected fields and a DEFERRED test status before final pass.

### Verdict

**Gate -1: PASS** under the recorded user-approved scope adjustments. Phase 0 is authorized; Gate 0 must pass before Phase 1 and no later phase may skip its Gate. Deferred items (physical iOS device/signing before Phase 3 Stable, Bundle import/clone in Phase 2, production SQLite control-state in Phase 0 P0-07, performance thresholds in Phase 4 P4-02) remain explicitly unclaimed.
