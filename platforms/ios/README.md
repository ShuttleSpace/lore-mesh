# iOS Platform Spike (V0.1)

Status: **EXPERIMENTAL** — simulator build and lifecycle smoke PASS; real-device E2E and file authorization revoke / app termination recovery are **NEEDS_USER_INPUT**.

## Implemented
- `bindings/swift/`: SwiftPM package `Lo` wrapping `contracts/c/lo_public.h` (ABI v1) via C module `LoFFI`.
- `LoRuntime` context lifecycle, ABI/contract version query, capabilities JSON, `LoTaskHandle` cancel/query/run wrapper.
- `tests/platform/ios/run_ios_tests.py`: builds Rust `lo-ffi` for `aarch64-apple-ios-sim`, compiles `ios_smoke.swift` for the booted arm64 iOS simulator, runs via `simctl spawn`.
- Evidence: `docs/phase-3/evidence/P3-03-IOS/ios-simulator-test.log`.

## Not verified / blockers
- No physical iOS device connected (`xcrun xctrace list devices` shows no physical iPhone/iPad). Real-device E2E cannot be claimed; connect a device, register it, and run the same smoke plus device build.
- File authorization (`startAccessingSecurityScopedResource`), revoke and app termination recovery behavior require device-level test app integration and are not yet implemented.
- Simulator binary is built as a CLI smoke executable; app bundle/package linking (`xcodebuild` app target) is not yet configured.

## Object-storage peer addendum (P5-09, 2026-12-31)

- `bindings/swift/Sources/Lo/LoVcs.swift` now exposes `ObjectStoreOptions`, `extraEnv`, and
  `objectstorePush` / `objectstoreList` / `objectstorePull` / `objectstorePresign` matching `lo
  objectstore`. The file is included in the Swift package target.
- `tests/platform/ios/run_ios_objectstore_tests.py` compiled the Swift API for the booted iPhone 17
  simulator and passed bundle export, push/list/isolation, verified pull, presigned PUT/GET URLs, and
  simulator `URLSession` HTTP PUT/GET (200) against local Docker RustFS.
- Evidence: `docs/phase-5/evidence/P5-09-MOBILE-OBJECTSTORE/`.
- Physical iOS device verification remains deferred to the final device-validation pass. The current
  simulator harness uses `LoVcs` to launch the host Lo CLI via `posix_spawn`; real iOS app sandboxes
  will need an in-process or device-approved transport before claiming physical-device object-store
  support.
