# P5-09-MOBILE-OBJECTSTORE

Mobile validation of the object-storage peer against the dedicated local Docker RustFS service
(`loremesh-rustfs`, `127.0.0.1:19000`, bucket `lore-mesh-test`, synthetic local test credentials).

## Granularity and namespace

- The object-store backend is **multi-repository**: one bucket plus prefix hosts any number of
  repositories.
- Lore Bundle objects use
  `<prefix>/lore-mesh/v1/repos/<repo_id>/replicas/<replica_id>/bundles/<name>`.
- Browser LMWB1 bundles use the sibling namespace
  `<prefix>/lore-mesh/v1/wasm-repos/<repo_id>/replicas/<replica_id>/bundles/<name>`.
- The publish/sync unit is one immutable, verified bundle object for
  `(repo_id, replica_id, name)`. Repository and replica namespaces are isolated during list/pull.

## Implemented

- `bindings/swift/Sources/Lo/LoVcs.swift`: `ObjectStoreOptions`, credential environment injection,
  and `objectstorePush`, `objectstoreList`, `objectstorePull`, `objectstorePresign` methods matching
  the `lo objectstore` JSON contract. `LoVcs.swift` is included in the Swift package sources.
- `bindings/kotlin/src/main/kotlin/com/loremesh/loandroid/LoCli.kt`: Kotlin CLI wrapper for
  object-store push/list/pull/presign.
- `platforms/android/testapp/.../LoInstrumentation.kt`: on-device `objectstore` instrumentation
  phase, including presigned HTTP PUT/GET through `HttpURLConnection`.
- `tests/platform/android/run_android_objectstore_e2e.py`: ADB real-device runner using
  `adb reverse tcp:19000 tcp:19000`.
- `tests/platform/ios/ios_objectstore_smoke.swift` and
  `tests/platform/ios/run_ios_objectstore_tests.py`: Swift simulator object-store and presigned
  `URLSession` checks.
- `tests/platform/ohos/ohos_http_transfer.rs` and
  `tests/platform/ohos/run_ohos_objectstore_emulator_test.py`: OHOS emulator checks using the
  `liblo_cli.so` extracted from the rebuilt HAP and an ARM64 OHOS HTTP helper for presigned PUT/GET.

## What was verified

- **Android real device** (`3acc2e3b`, Redmi K30 Pro Zoom Edition, Android 12, aarch64):
  bundled CLI exists, bundle export, object-store push/list, repository namespace isolation, pull with
  `bundle_verified:true` and byte equality, presigned PUT/GET URLs, device HTTP PUT/GET 200 and
  byte-identical download. Evidence: `android-objectstore-e2e.log`,
  `android-objectstore-summary.json`.
- **iOS simulator** (`iPhone 17`, iOS 27.0, booted arm64 simulator): Swift `LoVcs` bundle export,
  object-store push/list/isolation/pull verification, presign generation, and simulator-process
  `URLSession` PUT/GET through the presigned URLs (HTTP 200, matching bundle bytes). Evidence:
  `ios-objectstore-simulator.log`, `ios-objectstore-summary.json`.
- **OHOS emulator** (`Mate X7`, HarmonyOS emulator, aarch64): rebuilt unsigned HAP installed and
  `EntryAbility` started; the HAP-packaged `libs/arm64-v8a/liblo_cli.so` was extracted and executed
  on the emulator with the musl loader; bundle export/verify, object-store push/list/isolation/pull
  with hash verification, presign generation, and on-emulator HTTP PUT/GET 200 with byte equality.
  `platforms/ohos/build_ohos.py` now always packages `lo-cli`; `--vcs` additionally bundles the
  upstream Lore CLI. Evidence: `ohos-hap-build.log`, `ohos-objectstore-emulator.log`,
  `ohos-objectstore-summary.json`.

## Issues found and resolved during verification

- Android target debug manifest blocked local HTTP with `Cleartext HTTP traffic to 127.0.0.1 not
  permitted`. The debug/demo target manifest now enables cleartext traffic for the local RustFS E2E;
  the first failure is preserved in `android-objectstore-e2e-first-failure.log`.
- The OHOS quick-boot snapshot restored a six-day-old clock, producing S3
  `RequestTimeTooSkewed`. The runner now cold-boots when starting the emulator and fails fast on
  >600s clock skew; the successful run recorded `clock_skew_seconds: 0`. It also corrected
  `bundle verify` to pass `--input`. The first failure is preserved in
  `ohos-objectstore-emulator-first-failure.log`.

## Not verified

- **Physical iOS and OHOS devices**: no physical device is attached. Per user instruction this is
  deferred to the final physical-device validation pass. The Swift `LoVcs` path uses `posix_spawn`
  in the simulator and the OHOS path drives the pre-staged HAP-packaged CLI through hdc; physical
  iOS/OHOS app sandboxes require device-specific in-process/permission integration and real-device
  verification.
- **Real cloud providers**: AWS S3, Cloudflare R2, Alibaba OSS and Tencent COS accounts, TLS endpoints,
  and provider-specific quirks remain unverified. RustFS is the local S3-compatible proof service.
- **OHOS in-app object-execution path**: on the unsigned emulator, app-side exec is blocked by the
  sandbox/SELinux (the existing P5-03 VCS limitation); the object-store proof uses the
  HAP-packaged CLI executed via hdc.
- Background/automatic sync scheduling and UI-level mobile flows are not part of this work package.

## Reproduce

Start RustFS and ensure the test bucket exists (see
`docs/phase-5/evidence/P5-08-RUSTFS-OBJECTSTORE-E2E/README.md`), then export synthetic local test
credentials:

```bash
export LORE_MESH_AWS_ACCESS_KEY_ID=<local-test-access-key-id>
export LORE_MESH_AWS_SECRET_ACCESS_KEY=<local-test-secret-access-key>
```

Android real device (rebuild the APKs first with the normal Android build script):

```bash
python3 tests/platform/android/run_android_objectstore_e2e.py
```

iOS simulator:

```bash
cargo build --release -p lo-cli --bin lo --offline
python3 tests/platform/ios/run_ios_objectstore_tests.py
```

OHOS emulator (cold-boot the emulator if its clock is stale):

```bash
CARGO_NET_OFFLINE=true python3 platforms/ohos/build_ohos.py
python3 tests/platform/ohos/run_ohos_objectstore_emulator_test.py
```

## Status

`REVIEW` — Android real-device, iOS-simulator and OHOS-emulator evidence is complete. Independent
review, physical iOS/OHOS device validation and real cloud-provider validation are still required
before `PASSED`.

## Test case register

The case-by-case record for P5-04 through P5-09, including assertions, environments, evidence paths,
preserved first failures and deferred physical-device/cloud-provider cases, is in
`docs/phase-5/evidence/P5-09-MOBILE-OBJECTSTORE/test-cases.md`.
