# Platform Capability Matrix

| Platform | Capability | Status | Notes |
|---|---|---|---|
| HarmonyOS | Rust cross-compile + ABI symbols | VERIFIED_BUILD_ONLY | `liblo_ffi.so` aarch64 OHOS |
| HarmonyOS | NAPI `.so` + ArkTS stage HAP packaging | VERIFIED_BUILD_ONLY | `liblo_ohos.so` exports `napi_register_module_v1`; unsigned HAP contains lib + `ets/modules.abc`; no device/signing |
| HarmonyOS | Emulator install / ArkTS/NAPI smoke E2E | VERIFIED | HarmonyOS 7.0.0 emulator: unsigned HAP install + `smoke: PASS` |
| HarmonyOS | Physical device install/signing E2E | NEEDS_USER_INPUT | no physical device or signing profile |
| Browser (Chromium) | TS SDK ESM / schema / crypto / fetch | VERIFIED_SMOKE | headless Chrome smoke passes |
| Browser (WebKit/Safari) | TS SDK smoke | NEEDS_USER_INPUT | enable Safari Allow Remote Automation |
| Browser (Firefox) | TS SDK smoke | BLOCKED | Firefox not installed |
| Browser (any) | cross-origin SSE/server conformance | NOT_VERIFIED | no CORS/same-origin test proxy yet |
| Web WASM | local VCS / OPFS / IndexedDB | VERIFIED_SMOKE | headless Chromium local VCS PASS (experimental, Lo-free) |
| Web WASM | Rust/WASM async host bridge | VERIFIED_SMOKE | wasm-bindgen `host_call` + OPFS host bridge open/write/fsync/read/close in headless Chromium |
| Desktop (macOS host) | Rust/TS CLI | VERIFIED | Phase 2/3 host tests |
| Desktop (Windows x64) | packaged `lo.exe` + real `lore.exe` local VCS loop and two-node `loreserver.exe` sync | VERIFIED_HOST | Whisky Wine on macOS: install/upgrade/rollback/recovery + real Lore init/add/commit/status/log/branch + two-node loreserver sync E2E over grpc transport with QUIC disabled (Wine Winsock cannot bind quinn QUIC) (`tests/platform/desktop/run_wine_windows_test.py`); native Windows CI release run PASS |
| Desktop (Linux arm64) | packaged Linux binary + real `lore` local VCS loop and two-node `loreserver` sync | VERIFIED_HOST | OrbStack Docker Ubuntu 24.04 arm64: version + real Lore init/add/commit/status/log/branch + two-node loreserver sync E2E over default QUIC transport (`tests/platform/desktop/run_docker_linux_test.py`); native Linux CI release runs PASS |
| Mobile (Android real device) ↔ Desktop (macOS packaged) | Shared `loreserver` cross-platform sync interop | VERIFIED | Redmi K30 Pro Zoom (Android 12, arm64) packages `liblo_cli.so`/`liblore_cli.so`; desktop packaged darwin-arm64 `lo` seeds repo, Android clones/pushes, desktop syncs both new and updated files (`tests/platform/interop/run_mobile_desktop_interop.py`; evidence `docs/phase-5/evidence/P5-01-MOBILE-ANDROID/mobile-desktop-interop-summary.json`) |
| Mobile (iOS simulator) ↔ Desktop | VCS sync interop | NOT_IMPLEMENTED | iOS binding currently provides FFI lifecycle/task ABI smoke only; no VCS/sync client yet |
| Mobile (HarmonyOS emulator) ↔ Desktop | VCS sync interop | NOT_IMPLEMENTED | NAPI bridge currently provides `getCapabilities`/`writeFile`/`readFile` smoke only; no VCS/sync client yet |
