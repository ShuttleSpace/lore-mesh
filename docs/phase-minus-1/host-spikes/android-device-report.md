# P-1-05 — Android Real-Device Host Spike Report

- Task: P-1-05 (`platforms/spikes/android/**`)
- Result: **PASS** (real Xiaomi device runtime + logcat + screenshot)
- Source kind: real host build, real-device install and runtime execution.

## Device and toolchain

- Device: Xiaomi `24117RK2CC` (codename `zorn`), serial `1579c88c`; wireless ADB serial `adb-1579c88c-wxuWOz._adb-tls-connect._tcp`.
- OS: Android 17 (API 37), security patch `2026-10-01`.
- ABI: `arm64-v8a`.
- Build: Android NDK clang `27.0.12077973` (`aarch64-linux-android28`), Android platform 36, JDK/javac 17, d8 min-api 28, aapt2, zipalign, apksigner debug keystore.
- Build/install logs:
  - `raw-logs/android-native-build.log`
  - `raw-logs/android-build-recovery-fix.log`
  - `raw-logs/android-javac.log`
  - `raw-logs/android-install.log` (`Success`, `Install command complete in 3478 ms`)
  - `raw-logs/android-device-info.log`

## Probe results (actual device logs)

All logs are in `docs/phase-minus-1/host-spikes/raw-logs/`:

| Acceptance item | Test | Result | Evidence |
|---|---|---|---|
| init/open/write/read/close/reopen persistence | Fresh normal mode after `pm clear`; second launch after force-stop | PASS | `android-device-normal-fresh.log` (`JNI_PROBE result=1 state=2`); `android-device-keystore-reopen.log` |
| app-private sandbox write/fsync/rename/read | `nativeProbe` writes `state.txt.tmp`, fsyncs, renames, reads `android-jni-v1` | PASS | `android-device-normal-fresh.log`, `android-device-recover.log` |
| external shared storage denial observed | Attempt to write `/sdcard/lospike-denied.txt` | PASS (denied as expected) | `android-device-normal-fresh.log` (`SANDBOX_EXTERNAL_DENIED FileNotFoundException`) |
| Android KeyStore AES-GCM roundtrip + reopen | First-run create; force-stop and relaunch with existing prefs/alias | PASS | `android-device-normal-fresh.log` (`KEYSTORE result=1`); `android-device-keystore-reopen.log` (`KEYSTORE_REOPEN pt=keystore-secret-v1`) |
| process killed after staging; recovery without exit callback | `am start --es mode kill` writes `kill.lock`/`pending-kill` and kills process (`pidof` empty); relaunch with `mode recover` | PASS | `android-device-kill-stage.log` (`KILL_STAGE result=1`); `android-device-recover.log` (`RECOVERY result=1 state=1` before probe, `RESULT ok=1 state=2`) |
| SAF create/document write/read roundtrip | DocumentsUI create picked `lospike-saf.txt` in Downloads; app writes `saf-roundtrip-v1` via SAF URI | PASS | `android-device-saf.log` (`SAF_WRITE_OK`, `SAF_READ_OK bytes=16`); screenshot `screenshots-or-recordings/android-saf-picker.png` |
| SAF persisted URI revoke and denial | `mode safrevoke` releases persisted URI permission; app tries to reopen URI | PASS | `android-device-saf-revoke.log` (`SAF_REVOKE released=1`, `SAF_AFTER_REVOKE result=denied SecurityException`) |

## Host Contract capability statement

- Supported and verified on this device: app-private file atomic replace (`fsync` + rename), AndroidKeyStore AES-GCM roundtrip, SAF create/read/write, persisted SAF URI permission and revocation denial, process-kill persistence recovery using on-disk lock/state.
- Not verified / unsupported assumptions:
  - SAF grants are not stable atomic storage: persisted grants can be revoked and IO then fails; no assumption of retained write access after revoke.
  - No reliance on process-exit callbacks; recovery reads persisted lock/state.
  - Keystore user-authentication-bound keys / biometric prompts were not exercised.
  - Native library was loaded through the JNI demo app; full Lore core host loading is covered by other tasks/hosts, not this probe.
- The earlier invalid probe ordering (`nativeProbe()` before `nativeRecover()`, conditional masking) was fixed in `MainActivity.java` and revalidated on the real device; the recover log shows recovery before probe with non-masked success.

## Gate impact

- `P-1-05` Android acceptance: PASS.
- `PLAT-003` Android Host: PASS (real-device evidence complete for this spike).
- `FEAS-005` / `ENG-006` remain blocked only by the iOS physical-device requirement; own Android blocker is cleared.
