# HarmonyOS Capability Report

Status: NAPI/ArkTS packaging BUILD_VERIFIED; device install and runtime E2E NEEDS_USER_INPUT.

| Capability | Result | Evidence |
|---|---|---|
| HarmonyOS Rust library cross-compile (`aarch64-unknown-linux-ohos`) | PASS | `liblo_ffi.so` / `liblo_ffi.a` built with OpenHarmony SDK clang + Rust 1.99.1 target |
| Rust NAPI module (`liblo_ohos.so`) | PASS (build only) | `lo-napi-ohos` exposes `getCapabilities`/`writeFile`/`readFile`; exports `napi_register_module_v1` and `.init_array` registration; NEEDED `libace_napi.z.so` |
| ArkTS stage project + unsigned HAP packaging | PASS (build only) | `platforms/ohos/` stage app imports `liblo_ohos.so`; `entry-default-unsigned.hap` contains `libs/arm64-v8a/liblo_ohos.so`, `ets/modules.abc`, `module.json` |
| Real Harmony device install and ArkTS smoke E2E | NEEDS_USER_INPUT | `hdc list targets` is empty; no HarmonyOS device/emulator and no signing profile |

Toolchain locations:
- DevEco Studio: `/Applications/DevEco-Studio.app`
- OpenHarmony SDK: `/Applications/DevEco-Studio.app/Contents/sdk/default/openharmony`
- Rust target: `aarch64-unknown-linux-ohos` under toolchain `1.99.1-aarch64-apple-darwin`
- Build/test: `python3 platforms/ohos/build_ohos.py`, `python3 tests/platform/ohos/run_ohos_tests.py`
- Evidence: `docs/phase-5/evidence/P5-03-OHOS-PACKAGING/ohos-packaging-summary.json`

The NAPI library and HAP are build-verified only, unsigned, and not device-verified. ArkTS smoke (`getCapabilities`/`writeFile`/`readFile`) is implemented but not executed without a device. No HarmonyOS support level above Experimental is claimed.
