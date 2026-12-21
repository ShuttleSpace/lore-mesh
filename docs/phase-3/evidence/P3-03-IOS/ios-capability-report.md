# iOS Platform Spike (V0.1)

Status: **EXPERIMENTAL** — simulator build/link and lifecycle smoke PASS; XCFramework device+simulator slices build PASS; real-device E2E and file authorization revoke / app termination recovery are **NEEDS_USER_INPUT**.

## Implemented
- `bindings/swift/`: SwiftPM package `Lo` wrapping `contracts/c/lo_public.h` (ABI v1) via C module `LoFFI`.
- `LoRuntime` context lifecycle, ABI/contract version query, capabilities JSON, `LoTaskHandle` cancel/query/run wrapper.
- `tests/platform/ios/run_ios_tests.py`: builds Rust `lo-ffi` for `aarch64-apple-ios-sim`, compiles `ios_smoke.swift` for the booted arm64 iOS simulator, runs via `simctl spawn`.
- XCFramework `liblo_ffi.xcframework` built with `ios-arm64` device and `ios-arm64-simulator` static slices (lipo/plist verified).
- Evidence: `xcframework-build.log`, `ios-sdk-conformance.log`, `ios-simulator-test.log`, `ios_smoke_sim`.

## Not verified / blockers
- No physical iOS device connected (`xcrun xctrace list devices` shows no physical iPhone/iPad) and no signing identity. Real-device app install/E2E cannot be claimed; connect a device, configure signing, and run device app lifecycle tests.
- File authorization (`startAccessingSecurityScopedResource`), revoke and app termination recovery behavior require device-level test app integration and are not yet implemented.
- Simulator binary is built as a CLI smoke executable; app bundle/package linking (`xcodebuild` app target) is not yet configured.
