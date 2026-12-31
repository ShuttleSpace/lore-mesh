# P5-13 S3 Pagination, Retry/Clock Skew and Mobile Auto-Sync Evidence

- Recorded: 2026-12-31
- Scope: `ListObjectsV2` pagination beyond 1,000 objects, S3 retry/clock-skew provider variants,
  provider aliases, and Android/iOS/OHOS background auto-sync with UI flows.
- Status: `REVIEW`; independent verification is still required before promotion to `PASSED`.

## Environment

| Component | Verified environment |
| --- | --- |
| Host | macOS 26.7, Rust `1.100.1`, Node `v24.22.0` |
| Object store | Docker `loremesh-rustfs` (`rustfs/rustfs:latest`), `http://127.0.0.1:19000`, bucket `lore-mesh-test`, synthetic local credentials only |
| Android | Redmi K30 Pro Zoom Edition (`3acc2e3b`) via ADB, real `loreserver` over LAN |
| iOS | iPhone 17 Simulator (`6D7192EF-7F90-4033-A7FC-AA70017D9C6F`), iOS 27.0, real `loreserver` on loopback |
| OHOS | HarmonyOS Mate X7 emulator (`127.0.0.1:5555`, aarch64), real `loreserver` on LAN, unsigned HAP |

The test scripts create isolated temporary repositories, server state and RustFS prefixes, and
remove temporary processes/state on exit. No access keys, bearer tokens or presigned URLs are
recorded in this directory.

## What Ran

### S3 / object store

`cargo test -p lo-remote-objectstore --offline` covers:

- strict `ListObjectsV2` continuation-token pagination and fail-closed handling for missing,
  empty, repeated and cyclic (`A -> B -> A`) tokens;
- `RetryPolicy` defaults and behavior: bounded exponential jitter, `Retry-After` and
  `x-amz-retry-after` seconds/HTTP-date parsing, GET/HEAD transient retries, throttled write
  retries, and no automatic retry for ambiguous PUT 5xx/transport failures;
- clock-skew correction for `RequestTimeTooSkewed` and provider variants
  (`SignatureDoesNotMatch` with time-skew message), including `x-amz-date`, `Date` and RFC3339
  `<ServerTime>` body values, with a single correction/retry and seven-day bound;
- provider aliases for AWS/S3, Cloudflare R2 variants, Aliyun OSS, Tencent COS, S3-compatible,
  CloudNext and RustFS.

The ignored live test
`live_list_objects_v2_paginates_beyond_one_thousand_objects` created 1,005 objects in a temporary
RustFS prefix, listed them through `ListObjectsV2` and verified all 1,005 keys and ordering
(`listed=1005 first=.../object-0000 last=.../object-1004`), then deleted the fixture objects.

### Android

`tests/platform/android/run_android_autosync_e2e.py --device 3acc2e3b` ran a real `loreserver`,
installed the target and instrumentation APKs, and drove the UI:

1. configure repository path and enable automatic sync, registering periodic JobScheduler work
   (`jobId=5101`);
2. `Sync now` pulls `foreground-v2` and the UI renders persisted `SUCCEEDED`;
3. system-started `SyncJobService` runs without the app UI and applies `background-v3`;
4. relaunch shows persisted status, repository path, toggle and periodic schedule;
5. UI screenshot captured.

Result: 17/17 checks passed (`android-autosync-summary.json`).

### iOS

`tests/platform/ios/run_ios_autosync_e2e.py` built and installed the UIKit app on the iPhone 17
Simulator and drove XCUITest/idb:

1. UI accepts repository path, enables auto-sync and honestly reports that `BGTaskScheduler` is
   unavailable on Simulator;
2. `Sync now` pulls `foreground-v2` and renders `SUCCEEDED`;
3. settings and status persist across terminate/relaunch;
4. launching with `LO_IOS_SIMULATE_BG=1` runs the same app-level background handler body used by
   `BGAppRefreshTask` without a UI tap and applies `background-v3`;
5. UI reflects persisted background success; screenshot captured.

Result: 13/13 checks passed (`ios-autosync-summary.json`). The app registers and submits
`com.loremesh.lomesh.sync.refresh`; OS-scheduled wakeup on Simulator is unavailable and remains a
physical-device validation item.

### OHOS

`tests/platform/ohos/run_ohos_autosync_emulator_test.py` verified on the Mate X7 emulator:

- the unsigned HAP includes the bundled `lo`/`lore` CLIs and a `workScheduler` extension
  (`SyncWorkAbility`);
- hdc-driven OHOS CLI clone/sync against real `loreserver` applies `seed-v1` then `emulator-v2`;
- the ArkUI page renders repository path, auto-sync toggle, save/schedule, Sync now and persisted
  status controls;
- enabling auto-sync registers repeating/persisted WorkScheduler work `workId=5102` and the UI
  displays `SCHEDULED`;
- config and status persist across force-stop/relaunch; the `SyncWorkAbility` extension process
  starts;
- taskpool `Sync now` invokes the NAPI host and reports an explicit failure
  (`Permission denied (os error 13)`) rather than a false success.

Result: 21/21 checks passed (`ohos-autosync-summary.json`). On the unsigned emulator, SELinux
blocks app-sandbox execution of bundled/staged OHOS CLIs, so OS-triggered `onWorkStart` completion
and app-side sync require a signed HAP or physical device.

## Results

| Check | Result | Evidence |
| --- | --- | --- |
| S3 unit + integration tests | PASS (26 unit + 11 integration) | `objectstore-tests.log` |
| Live RustFS ListObjectsV2 1,005 objects | PASS (`listed=1005`, first/last keys verified) | `rustfs-list-pagination-live.log` |
| Retry policy, Retry-After, ambiguous write guard | PASS (unit tests) | `objectstore-tests.log` |
| Clock-skew provider variants | PASS (unit tests) | `objectstore-tests.log` |
| Provider aliases / CLI error text | PASS (unit tests) | `objectstore-tests.log` |
| Android ADB real-device UI + JobScheduler | PASS (17/17) | `android-autosync-e2e.log`, `android-autosync-summary.json`, `android-autosync-ui.png` |
| iOS Simulator UI + persistence + handler | PASS (13/13; OS BGTaskScheduler not verified) | `ios-autosync-e2e.log`, `ios-autosync-summary.json`, `ios-autosync-ui.png` |
| OHOS emulator UI + WorkScheduler + hdc sync | PASS (21/21; app-sandbox exec blocked) | `ohos-autosync-e2e.log`, `ohos-autosync-summary.json`, `ohos-autosync-ui.jpeg` |
| Repository gates | PASS | `architecture-check.log`, `lo-dev-check.log`, `lo-dev-test.log`, `lo-dev-test-conformance.log`, `evidence-schema-tests.log`, `wp-validate.log` |

## Honest Limits

- **Real cloud providers**: AWS S3, Cloudflare R2, Alibaba OSS, Tencent COS and CloudNext behavior
  is covered by protocol-format unit tests and local RustFS only. Real TLS, CORS, throttling,
  provider clock-skew errors and account-specific IAM behavior are unverified without authorized
  credentials. See `provider-matrix.md`.
- **iOS BGTaskScheduler**: `BGTaskScheduler` is unavailable on Simulator. Registration/submission
  and the shared handler body are verified, but OS-scheduled wakeup must be validated on a
  physical iPhone.
- **OHOS unsigned emulator**: SELinux denies app-sandbox exec (`EACCES`), so UI `Sync now` and
  WorkScheduler callback cannot finish a sync there. WorkScheduler registration, extension
  process launch and hdc-hosted CLI sync are verified; signed HAP/device validation remains.
- **Physical devices**: Android was tested on a real device via ADB. Physical iOS and OHOS devices
  are unavailable and remain for the final physical-device pass.
- **Upstream OHOS CLI rebuild**: `python3 platforms/ohos/build_ohos.py --vcs` currently fails
  because `/tmp/lore-upstream-ohos` lacks source files referenced by
  `platforms/ohos/patches/lore-ohos.patch`; the existing staged
  `liblo_cli.so`/`liblore_cli.so` and plain HAP build were used.
