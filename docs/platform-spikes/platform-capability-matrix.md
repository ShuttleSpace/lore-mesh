# Platform Capability Matrix

| Platform | Capability | Status | Notes |
|---|---|---|---|
| HarmonyOS | Rust cross-compile + ABI symbols | VERIFIED_BUILD_ONLY | `liblo_ffi.so` aarch64 OHOS |
| HarmonyOS | NAPI `.so` + ArkTS stage HAP packaging | VERIFIED_BUILD_ONLY | `liblo_ohos.so` exports `napi_register_module_v1`; unsigned HAP contains lib + `ets/modules.abc`; no device/signing |
| HarmonyOS | Emulator install / ArkTS/NAPI smoke E2E | VERIFIED | HarmonyOS 7.0.0 emulator: unsigned HAP install + `smoke: PASS` |
| HarmonyOS | Emulator VCS/sync E2E with real `loreserver` | VERIFIED | Redmi emulator (aarch64 OHOS): pre-staged `lo`/`lore` init/stage/commit/push/clone/push/sync/log against real `loreserver` over `grpc://`; emulator SELinux denies `getsockopt(SO_ERROR)`, so bundled `lore` uses the tracked TCP-connector patch (`tests/platform/ohos/run_ohos_vcs_emulator_test.py`; evidence `ohos-vcs-emulator-e2e.log`) |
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
| Mobile (Android real device) hosts `loreserver` ↔ Desktop (macOS packaged) | Reverse sync interop | VERIFIED | Android instrumentation starts bundled `loreserver`; packaged macOS `lo` initializes/stages/commits/pushes/clones over `grpc://` through `adb forward` (`tests/platform/interop/run_android_server_desktop_client.py`; evidence `android-server-desktop-client-summary.json`) |
| Mobile (iOS simulator) | VCS/sync CLI smoke | VERIFIED | Booted arm64 iOS simulator: Swift `LoVcs` POSIX-spawns bundled CLI; init/stage/commit/push/clone/push/sync/log against real `loreserver` (`ios-vcs-summary.json`) |
| Mobile (iOS simulator) ↔ Desktop | VCS sync interop | VERIFIED | Packaged macOS desktop `lo` seeds repo over real `loreserver`; iOS simulator Swift `LoVcs` clones/commits/pushes new + updated files; desktop syncs and logs them (`tests/platform/ios/run_ios_vcs_tests.py`; evidence `docs/phase-5/evidence/P5-01-MOBILE-IOS/ios-vcs-summary.json`) |
| Mobile (HarmonyOS emulator) ↔ Desktop | VCS sync interop | VERIFIED | Packaged macOS desktop `lo` seeds repo over real `loreserver`; OHOS emulator pre-staged `lo`/`lore` clones/commits/pushes new + updated files; desktop syncs and logs them (`tests/platform/ohos/run_ohos_vcs_emulator_test.py`; evidence `docs/phase-5/evidence/P5-03-OHOS-PACKAGING/ohos-packaging-summary.json`) |
