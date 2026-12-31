# P5-13 Test Cases: S3 Pagination/Retry and Mobile Auto-Sync

- Recorded: 2026-12-31
- Scope: P5-13-S3-PAGINATION-RETRY-MOBILE-SYNC
- Result legend: `PASS` = executed with non-empty machine evidence; `DEFERRED` = requires an
  external provider, signed build or physical device.
- Work-package status remains `REVIEW`; these cases do not self-promote the task to `PASSED`.

## S3 Pagination

| ID | Assertions | Result / evidence |
| --- | --- | --- |
| PAG-001 | Unit test follows `NextContinuationToken` across multiple pages and preserves key order. | PASS / `objectstore-tests.log` |
| PAG-002 | Truncated page with missing/empty token returns an explicit error instead of silent truncation. | PASS / `objectstore-tests.log` |
| PAG-003 | Repeated continuation token and `A -> B -> A` token cycle are rejected without infinite looping. | PASS / `objectstore-tests.log` |
| PAG-004 | Live local RustFS publishes 1,005 objects, lists all 1,005 in order (`object-0000`..`object-1004`), then cleans up. | PASS / `rustfs-list-pagination-live.log` (`listed=1005`) |
| PAG-005 | Listing retries transient page failures (`503 SlowDown` / `500 InternalError`) and preserves the continuation token across attempts. | PASS / `objectstore-tests.log` |

## Retry and Clock Skew

| ID | Assertions | Result / evidence |
| --- | --- | --- |
| RET-001 | `RetryPolicy` defaults to 4 attempts, 200 ms base delay, 5 s max; custom values are clamped (`max_attempts >= 1`, `max_delay >= base_delay`). | PASS / `objectstore-tests.log` |
| RET-002 | `Retry-After` and `x-amz-retry-after` honor both seconds and HTTP-date values, clamped to max delay. | PASS / `objectstore-tests.log` |
| RET-003 | GET/HEAD retry on transport failure and 408/5xx/throttling; retries use bounded exponential jitter. | PASS / `objectstore-tests.log` |
| RET-004 | Throttled writes (`429`/`SlowDown`) retry, but ambiguous PUT 5xx outcomes are attempted only once. | PASS / `objectstore-tests.log` |
| CLK-001 | `403 RequestTimeTooSkewed` adjusts the signed timestamp from `x-amz-date`/`Date` and retries once; offsets beyond seven days are rejected. | PASS / `objectstore-tests.log` |
| CLK-002 | RFC3339 `<ServerTime>` in the error body corrects clock skew for OSS-style responses; `SignatureDoesNotMatch` with time-skew message and `Date` header corrects COS-style responses. | PASS / `objectstore-tests.log` |
| PRV-001 | Provider aliases map AWS/S3, Cloudflare R2 variants, OSS/Aliyun, COS/Tencent, compatible/CloudNext/RustFS to expected providers. | PASS / `objectstore-tests.log` |
| PRV-002 | CLI unknown-provider error documents `cloudnext` as an accepted alias. | PASS / `apps/lo-cli/src/cli/objectstore_commands.rs` (compile + unit suite); `objectstore-tests.log` |

## Mobile Auto-Sync

| ID | Assertions | Result / evidence |
| --- | --- | --- |
| AND-001 | Real Android device UI configures repository path, enables auto-sync, saves and registers periodic JobScheduler work (`jobId=5101`). | PASS / `android-autosync-e2e.log`, `android-autosync-summary.json` |
| AND-002 | Android `Sync now` updates repository to `foreground-v2` and UI renders `SUCCEEDED`. | PASS / `android-autosync-e2e.log` |
| AND-003 | System-started `SyncJobService` applies `background-v3` without the app UI; relaunch shows persisted status and schedule. | PASS / `android-autosync-e2e.log` |
| AND-004 | Concurrent foreground/background sync is guarded by an atomic busy flag; status is not overwritten by a skipped run; retryable errors map to `RETRYING`. | PASS / source review + `android-autosync-e2e.log` |
| IOS-001 | iOS Simulator UI accepts repository path, enables auto-sync and reports `BGTaskScheduler` unavailable. | PASS / `ios-autosync-e2e.log`, `ios-autosync-summary.json` |
| IOS-002 | iOS `Sync now` applies `foreground-v2` and renders `SUCCEEDED`; config/status persist across terminate/relaunch. | PASS / `ios-autosync-e2e.log` |
| IOS-003 | App-level background handler applies `background-v3` without a UI tap and UI reflects success; staged CLIs run with 0755. | PASS / `ios-autosync-e2e.log` |
| IOS-004 | `BGTaskScheduler` registration and `com.loremesh.lomesh.sync.refresh` submission are wired; OS-scheduled wakeup is not available on Simulator. | DEFERRED / physical iPhone required |
| OHOS-001 | HAP includes bundled CLIs and registers `SyncWorkAbility` as `workScheduler` extension. | PASS / `ohos-autosync-e2e.log`, `ohos-autosync-summary.json` |
| OHOS-002 | UI configures repository path/toggle and registers repeating persisted work `workId=5102`; UI shows `SCHEDULED`; state persists across relaunch. | PASS / `ohos-autosync-e2e.log` |
| OHOS-003 | hdc-hosted OHOS CLI clones and syncs shared repository (`seed-v1` -> `emulator-v2`). | PASS / `ohos-autosync-e2e.log` |
| OHOS-004 | `SyncWorkAbility` extension process starts; taskpool `Sync now` runs NAPI and reports an explicit failure on the unsigned emulator. | PASS / `ohos-autosync-e2e.log` |
| OHOS-005 | OS-triggered `onWorkStart` completes a sync inside the app sandbox. | DEFERRED / unsigned emulator SELinux blocks exec; signed HAP/device required |

## Gates

| ID | Assertions | Result / evidence |
| --- | --- | --- |
| GATE-001 | `check_arch.py`, `lo-dev check`, `lo-dev test`, `lo-dev test-conformance`, evidence schema and WP validation pass. | PASS / logs in this directory |

## Deferred

| ID | Case | Reason / follow-up |
| --- | --- | --- |
| DEF-CLOUD-001 | Real AWS S3, Cloudflare R2, Alibaba OSS, Tencent COS and CloudNext TLS/IAM/clock-skew/throttling behavior. | No authorized cloud credentials or test buckets supplied; only local RustFS and protocol-format unit tests. |
| DEF-IOS-001 | iOS physical device BGTaskScheduler wakeup. | Simulator does not implement BGTaskScheduler; validate with signed physical iPhone. |
| DEF-OHOS-001 | OHOS signed HAP app-sandbox sync and OS-triggered WorkScheduler callback. | Unsigned emulator blocks app-sandbox exec (SELinux EACCES); validate with signed HAP/real device. |
| DEF-HW-001 | Physical iOS/OHOS devices. | No physical devices available; leave to final physical-device pass. Android real device was validated via ADB. |
