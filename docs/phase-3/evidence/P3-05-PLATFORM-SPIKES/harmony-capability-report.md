# HarmonyOS Capability Report (V0.1 Spike)

Status: PARTIAL — native cross-compile VERIFIED; on-device runtime E2E BLOCKED / NEEDS_USER_INPUT.

| Capability | Result | Evidence |
|---|---|---|
| HarmonyOS Rust library cross-compile (`aarch64-unknown-linux-ohos`) | PASS | `liblo_ffi.so` (ELF 64-bit ARM aarch64 shared object, 414K) and `liblo_ffi.a` built with OpenHarmony SDK clang + Rust 1.99.1 target |
| C ABI exports in cross-compiled library | PASS | `llvm-nm -D` lists `lo_abi_version`, `lo_context_*`, `lo_task_*`, `lo_contract_version`, `lo_last_error_message`, `lo_string_free` |
| HarmonyOS/ArkTS Stage application packaging (HAP) | BLOCKED / NEEDS_USER_INPUT | DevEco Studio + hvigor available, but no HarmonyOS device/emulator target (`hdc list targets` => `[Empty]`) and no ArkTS binding project scaffolded |
| Real Harmony device install and offline-capability E2E | BLOCKED / NEEDS_USER_INPUT | No connected Harmony device; user must connect a device or start a DevEco emulator with `hdc` access, then run the HAP smoke |

Toolchain locations:
- DevEco Studio: `/Applications/DevEco-Studio.app`
- OpenHarmony SDK: `/Applications/DevEco-Studio.app/Contents/sdk/default/openharmony`
- `hdc`: `/Applications/DevEco-Studio.app/Contents/sdk/default/openharmony/toolchains/hdc`
- `ohpm`: 26.0.1.220; `hvigorw` present
- Rust target: `aarch64-unknown-linux-ohos` under toolchain `1.99.1-aarch64-apple-darwin`

The cross-compiled library is not claimed as device-verified. No HarmonyOS support level above Experimental is claimed for V0.1.
