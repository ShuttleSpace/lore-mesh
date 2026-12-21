# P-1-05 — iOS Host Spike Report

- Task: P-1-05 (`platforms/spikes/ios/**`)
- Result: **PASS under user-approved Phase -1 Simulator scope adjustment** (Document Picker/file authorization/revoke, Keychain, persistence and kill/recovery verified on iOS Simulator).
- Source kind: native device/simulator staticlib builds; Xcode Simulator run with ad-hoc Simulator signing only. No physical iOS device (`xctrace` lists none; `security find-identity -v -p codesigning` shows 0 valid identities). Physical-device evidence is **not claimed**; it remains required before Phase 3 Stable iOS promotion per ADR-003.

## Environment

- Xcode 27.3 (27C47), iOS SDK 27.3, iOS Simulator SDK 27.3.
- Simulator: iPhone 17, UDID `6D7192EF-7F90-4033-A7FC-AA70017D9C6F`, runtime 27.0.
- Physical iOS device: none discovered; `raw-logs/ios-device-build.log` is empty; no authorized signing identity/provisioning profile.
- Native builds: `raw-logs/ios-native-build.log` (device `aarch64-apple-ios/release/liblospike_ios.a` and simulator `aarch64-apple-ios-sim/release/liblospike_ios.a` both built, exit 0).

## Scope adjustment

The user approved (m01414) implementing and validating Document Picker/file authorization/revoke on iOS Simulator for Phase -1, with real-device iOS evidence acknowledged as unavailable. This is recorded in `phase-result.json` `approved_scope_adjustments` and ADR-008. Simulator evidence is accepted for the Phase -1 host probe only; it is not a claim of physical-device validation and does not satisfy Phase 3 Stable promotion requirements.

## Simulator evidence

Probe fixes in `platforms/spikes/ios/app/main.m`:
- `lo_ios_recover` runs before `lo_ios_roundtrip`; recovery result is no longer masked with `rec == -1`.
- Keychain roundtrip added, with `__TEXT,__entitlements` embedded in the Simulator binary for `SecItemAdd`.
- Document Picker flow added with modes `picker`, `bookmark`, `revoke`; helper app `platforms/spikes/ios/helper-app/` exposes `Documents/external-auth.txt` (content `external-auth-v1`) through Files.
- Bookmark flow: `UIDocumentPickerViewController` open mode → `startAccessingSecurityScopedResource` → read content → save bookmark data (`bookmark.data`) → relaunch resolves bookmark and re-reads content.
- Revoke flow: uninstall the helper app (removes external provider/file), relaunch mode `revoke`; bookmark resolution fails with `The file doesn’t exist.` and read is denied.

| Test | Result | Evidence |
|---|---|---|
| Fresh normal launch: file roundtrip, recovery check, Keychain create | PASS | `raw-logs/ios-sim-fresh-normal.log`: `ROUNDTRIP result=1`, `KEYCHAIN_ADD status=0`, `RESULT ok=1 rec=-1` |
| Force-stop/relaunch: Keychain item reopened | PASS | `raw-logs/ios-sim-reopen.log`: `KEYCHAIN_REOPEN pt=keychain-secret-v1`, `RESULT ok=1 rec=-1` |
| Stage kill: persist `pending-kill` + `kill.lock`, terminate (`_exit(9)`) | PASS | `raw-logs/ios-sim-kill-stage.log`: `STAGE_KILL result=1`, `state.txt=pending-kill`, `kill.lock exists: yes` |
| Recovery launch: read persisted pending state before probe | PASS | `raw-logs/ios-sim-recover.log`: `RECOVER result=1`, `ROUNDTRIP result=1`, `RESULT ok=1 rec=1`, final `state.txt=ios-host-v1` |
| Document Picker: select external file, read content, save bookmark | PASS | `raw-logs/ios-sim-picker.log`: `PICKER_ACCESS started=1 bytes=16 content=external-auth-v1`, `BOOKMARK_SAVE ok=1 bytes=1260`, `RESULT ok=1 kind=picker`; screenshots `ios-sim-picker-browse.png`, `ios-sim-picker-file.png` |
| Bookmark reopen: resolve bookmark, start access, re-read external file | PASS | `raw-logs/ios-sim-bookmark.log`: `BOOKMARK_RESOLVE ok=1 stale=0`, `BOOKMARK_OPEN started=1 bytes=16 content=external-auth-v1`, `RESULT ok=1 kind=bookmark` |
| File authorization revoke: remove external provider app, relaunch | PASS | `raw-logs/ios-sim-revoke.log`: `BOOKMARK_RESOLVE ok=0 error=The file doesn’t exist.`, `BOOKMARK_REVOKE denied=1`, `RESULT ok=1 kind=revoke` |
| Normal-mode regression after picker changes | PASS | `raw-logs/ios-sim-normal-regression.log`: `RECOVER result=-1`, `ROUNDTRIP result=1`, `KEYCHAIN_REOPEN`, `RESULT ok=1 rec=-1` |

Screenshots: `screenshots-or-recordings/ios-sim-picker-browse.png`, `ios-sim-picker-file.png`, `ios-sim-bookmark-result.png`, `ios-sim-revoke-result.png`, `ios-sim-app.png`.

## Observed limitations (not hidden)

- `stopAccessingSecurityScopedResource` followed by a same-process read still returned `readable=1` on this Simulator (`AFTER_STOP_ACCESS readable=1` in picker log). The Simulator does not enforce same-process denial for that check; authorization/revoke was therefore tested at the external boundary by removing the provider app, which invalidated the bookmark and denied the read.
- Simulator cannot prove physical-device sandbox/Keychain/Document Picker behavior. Physical-device evidence (model/OS/SDK/ABI/logs, signed build) remains absent and is **not claimed**.
- Simulator `SecItemAdd` required the embedded entitlement section; this is Simulator-specific and not a substitute for a properly signed device app.

## Gate impact

- `P-1-05` acceptance: **PASS under approved Simulator scope adjustment** (Desktop PASS, Android PASS, iOS Simulator PASS; physical iOS not claimed).
- `FEAS-005` / `ENG-006`: PASS for Phase -1 with approved scope adjustment; physical iOS promotion remains pending Phase 3.
- `PLAT-002`: Phase -1 Simulator spike PASS; real-device Swift SDK/Stable promotion remains unverified and is a later-phase requirement.
