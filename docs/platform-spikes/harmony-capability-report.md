# HarmonyOS Capability Report

Status: NAPI/ArkTS packaging BUILD_VERIFIED; emulator E2E PASS; emulator VCS/sync E2E PASS; physical device E2E NEEDS_USER_INPUT.

| Capability | Result | Evidence |
|---|---|---|
| HarmonyOS Rust library cross-compile (`aarch64-unknown-linux-ohos`) | PASS | `liblo_ffi.so` / `liblo_ffi.a` built with OpenHarmony SDK clang + Rust 1.99.1 target |
| Rust NAPI module (`liblo_ohos.so`) | PASS | `lo-napi-ohos` exposes `getCapabilities`/`writeFile`/`readFile`; exports `napi_register_module_v1`; NEEDED `libace_napi.z.so` |
| ArkTS stage project + unsigned HAP packaging | PASS | `platforms/ohos/`; `entry-default-unsigned.hap` contains `libs/arm64-v8a/liblo_ohos.so`, `ets/modules.abc`, `module.json` |
| HarmonyOS emulator install, launch and ArkTS/NAPI smoke E2E | PASS | HarmonyOS 7.0.0 arm64 emulator (`127.0.0.1:5555`): unsigned HAP install, `EntryAbility` launch, `getCapabilities` rendered, `writeFile`/`readFile` smoke `PASS` |
| HarmonyOS emulator VCS/sync E2E | PASS | Pre-staged OHOS `lo`/`lore` CLIs against real `loreserver` over `grpc://`: init/stage/commit/push/clone/push/sync/log all PASS; emulator SELinux denies `getsockopt(SO_ERROR)`, tracked `lore-transport` patch uses blocking std TCP connect + tokio `from_std`; evidence `docs/phase-5/evidence/P5-03-OHOS-PACKAGING/ohos-vcs-emulator-e2e.log` |
| HarmonyOS emulator ↔ packaged desktop `lo` interop | PASS | Desktop packaged `lo` seeds repo over shared `loreserver`; OHOS emulator clones/commits/pushes new + updated files; desktop syncs/logs them; evidence `docs/phase-5/evidence/P5-03-OHOS-PACKAGING/ohos-packaging-summary.json` (`vcs_emulator.desktop_interop`) |
| Physical Harmony device install/signing E2E | NEEDS_USER_INPUT | no physical HarmonyOS device or signing profile connected |

Toolchain locations:
- DevEco Studio: `/Applications/DevEco-Studio.app`
- OpenHarmony SDK: `/Applications/DevEco-Studio.app/Contents/sdk/default/openharmony`
- Emulator instance: `Mate X7` (HarmonyOS 7.0.0); start with `Emulator -start "Mate X7" -noWindow`
- Rust target: `aarch64-unknown-linux-ohos` under toolchain `1.99.1-aarch64-apple-darwin`
- Build/test: `python3 platforms/ohos/build_ohos.py`, `python3 tests/platform/ohos/run_ohos_tests.py`, `python3 tests/platform/ohos/run_ohos_emulator_test.py`, `python3 tests/platform/ohos/run_ohos_vcs_emulator_test.py`
- Evidence: `docs/phase-5/evidence/P5-03-OHOS-PACKAGING/`

The ArkTS/NAPI smoke and hdc-shell-driven VCS/sync E2E are emulator-verified. The HAP is still unsigned; physical-device install/signing has not been verified, so no HarmonyOS support level above Experimental is claimed.
