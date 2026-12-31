# Phase 5 Object-Store and Multi-End Sync Test Cases

- Recorded: 2026-12-31
- Scope: P5-04 through P5-09 (object-store peer, web versioning/sync, RustFS E2E, mobile wrappers)
- Status: feature verification record only; this document does not change any work package from
  `REVIEW` to `PASSED`.
- Result legend: `PASS` = executed with non-empty evidence; `DEFERRED` = not executed because the
  required hardware, credentials, or deployment is not available.

## Test Environments

| ID | Environment | Details |
| --- | --- | --- |
| ENV-RUSTFS | Local S3-compatible server | Docker `rustfs/rustfs:latest`, `127.0.0.1:19000`, bucket `lore-mesh-test`, synthetic local test credentials only |
| ENV-CLI | Native host CLI | macOS host `lo` CLI, Rust unit/integration tests, local fake S3 and RustFS |
| ENV-WEB | Browser/WASM | Headless Chromium, WASM `LocalRepo`, OPFS + IndexedDB |
| ENV-ANDROID | Android real device | Redmi K30 Pro Zoom Edition, Android 12, aarch64, ADB serial `3acc2e3b`, `adb reverse tcp:19000 tcp:19000` |
| ENV-IOS-SIM | iOS simulator | iPhone 17, iOS 27.0, arm64 simulator |
| ENV-OHOS-EMU | OHOS emulator | Mate X7, HarmonyOS emulator, aarch64, `hdc rport tcp:19000` |

## Object-Store Core and CLI Cases

| ID | Feature and key assertions | Result / environment | Evidence |
| --- | --- | --- | --- |
| OS-001 | SigV4 primitives: RFC 4231 HMAC vectors, SHA-256 vector, timestamps, URI encoding, documented AWS canonical request, stable signing key. | PASS / ENV-CLI | `docs/phase-5/evidence/P5-04-OBJECT-STORE-PEER/rfc4231-sigv4-tests.log` |
| OS-002 | S3 request and error contract: ListObjectsV2 uses bucket path (path-style and virtual-host), `NoSuchKey` maps to not-found, `NoSuchBucket` keeps code/message, bodyless HEAD 404 is absent. | PASS / ENV-CLI | `docs/phase-5/evidence/P5-08-RUSTFS-OBJECTSTORE-E2E/objectstore-tests.log` |
| OS-003 | Presign contract: deterministic GET reference signature; PUT with path-style, prefix and session token; invalid method/expiry rejected; OSS/COS virtual-host URLs do not duplicate the bucket. | PASS / ENV-CLI | `docs/phase-5/evidence/P5-07-WEB-OBJECTSTORE-URL-SYNC/objectstore-tests.log` |
| OS-004 | Multi-repository peer: one bucket/prefix isolates `repo-1` and `repo-2` with the same bundle name; traversal in replica/name rejected; missing bundle returns not-found; browser `wasm-repos` namespace is isolated from Lore `repos`. | PASS / ENV-CLI | `docs/phase-5/evidence/P5-08-RUSTFS-OBJECTSTORE-E2E/objectstore-tests.log` |
| CLI-001 | Offline CLI workflow: `lo bundle export` -> `objectstore push` -> `list` -> `pull`; pull reports `bundle_verified=true` and byte-identical SHA-256; repository namespaces stay isolated. | PASS / ENV-CLI | `docs/phase-5/evidence/P5-04-OBJECT-STORE-PEER/object-store-peer-e2e.log` |
| CLI-002 | Real S3-compatible transport: same push/list/pull workflow against local Docker RustFS; missing key/bucket return explicit errors; presigned curl PUT/GET return HTTP 200 with matching SHA-256; presigned `wasm` object does not appear in bundle list. | PASS / ENV-CLI + ENV-RUSTFS | `docs/phase-5/evidence/P5-08-RUSTFS-OBJECTSTORE-E2E/cli-rustfs-e2e.log` |

## Web Host, Versioning and Sync Cases

| ID | Feature and key assertions | Result / environment | Evidence |
| --- | --- | --- | --- |
| WEB-001 | Typed async OPFS host bridge: `host_open_opfs`/`host_read`/`host_write`/`host_size`/`host_fsync`/`host_close` pass Node protocol checks and run in headless Chromium; `Partial` OPFS is accepted while unavailable capability is refused. | PASS / ENV-WEB | `docs/phase-5/evidence/P5-05-WEB-HOST-CORS/host-bridge-tests.log`, `docs/phase-5/evidence/P5-05-WEB-HOST-CORS/browser-wasm.log` |
| WEB-002 | Lo Server CORS: disabled by default; allowlisted origin echoed with `Vary: Origin`; disallowed origin gets no CORS header; OPTIONS preflight returns 204 with allowed methods/headers; wildcard echoes origin; invalid origin config rejected. | PASS / ENV-CLI | `docs/phase-5/evidence/P5-05-WEB-HOST-CORS/cors-server-tests.log` |
| WEB-003 | Browser version management: fast-forward and three-way merge, merge commit records `second_parent`, DAG log walks both parents, conflict fails closed with `MERGE_CONFLICT` and explicit file resolution, dirty checkout/merge refused, current/missing branch delete refused. | PASS / ENV-WEB | `docs/phase-5/evidence/P5-06-WEB-VERSIONING-SYNC/cargo-wasm-tests.log`, `docs/phase-5/evidence/P5-06-WEB-VERSIONING-SYNC/browser-wasm.log` |
| WEB-004 | Multi-device bundle sync: `importBundle` preserves logical `repo_id`; OPFS `store_id` isolates same-`repo_id` replicas; `syncBundle` merges/FF-adds branches, reports diverged non-head branches, rejects repo-id mismatch and dirty worktrees. | PASS / ENV-WEB | `docs/phase-5/evidence/P5-06-WEB-VERSIONING-SYNC/cargo-wasm-tests.log`, `docs/phase-5/evidence/P5-06-WEB-VERSIONING-SYNC/browser-wasm.log` |
| WEB-005 | Presigned URL browser transport: CLI signs PUT/GET URLs; `publishBundle` uploads, `importBundleFromUrl` downloads/verifies into a new repo, `syncBundleFromUrl` merges and resolves conflicts; `file://` rejected and error text omits the URL. | PASS / ENV-WEB | `docs/phase-5/evidence/P5-07-WEB-OBJECTSTORE-URL-SYNC/browser-wasm.log` |
| WEB-006 | Real RustFS browser E2E: headless Chromium uses CLI presigned PUT/GET URLs against RustFS with bucket CORS; publish/import/sync pass and prior local VCS/worker/OPFS/IndexedDB checks still pass. | PASS / ENV-WEB + ENV-RUSTFS | `docs/phase-5/evidence/P5-08-RUSTFS-OBJECTSTORE-E2E/browser-rustfs.log` |

## Mobile Cases

| ID | Feature and key assertions | Result / environment | Evidence |
| --- | --- | --- | --- |
| AND-001 | Android real device core workflow: bundled `liblo_cli.so` executable present, credentials supplied, on-device bundle export, push/list, repository namespace isolation, pull with `bundle_verified=true` and byte equality. | PASS / ENV-ANDROID + ENV-RUSTFS | `docs/phase-5/evidence/P5-09-MOBILE-OBJECTSTORE/android-objectstore-e2e.log`, `docs/phase-5/evidence/P5-09-MOBILE-OBJECTSTORE/android-objectstore-summary.json` |
| AND-002 | Android real device presigned HTTP workflow: CLI presigns PUT/GET URLs; `HttpURLConnection` PUT/GET return HTTP 200 and downloaded bytes equal the bundle. | PASS / ENV-ANDROID + ENV-RUSTFS | `docs/phase-5/evidence/P5-09-MOBILE-OBJECTSTORE/android-objectstore-e2e.log` |
| IOS-001 | iOS simulator core workflow through Swift `LoVcs`: bundle export, objectstore push/list, repository namespace isolation, pull with verified bundle bytes. | PASS / ENV-IOS-SIM + ENV-RUSTFS | `docs/phase-5/evidence/P5-09-MOBILE-OBJECTSTORE/ios-objectstore-simulator.log`, `docs/phase-5/evidence/P5-09-MOBILE-OBJECTSTORE/ios-objectstore-summary.json` |
| IOS-002 | iOS simulator presigned HTTP workflow: Swift `LoVcs.objectstorePresign` generates PUT/GET URLs; simulator-process `URLSession` PUT/GET return HTTP 200 with byte-identical bundle. | PASS / ENV-IOS-SIM + ENV-RUSTFS | `docs/phase-5/evidence/P5-09-MOBILE-OBJECTSTORE/ios-objectstore-simulator.log` |
| OHOS-001 | OHOS packaging/runtime: HAP always packages `liblo_cli.so`; emulator install/start succeeds, `hdc rport` forwards RustFS, packaged CLI `objectstore --help` runs, emulator/host clock skew is 0 seconds. | PASS / ENV-OHOS-EMU + ENV-RUSTFS | `docs/phase-5/evidence/P5-09-MOBILE-OBJECTSTORE/ohos-hap-build.log`, `docs/phase-5/evidence/P5-09-MOBILE-OBJECTSTORE/ohos-objectstore-emulator.log` |
| OHOS-002 | OHOS emulator core workflow: on-device bundle export and `bundle verify`, SHA-256 computed, objectstore push/list, repository namespace isolation, pull with verified bytes. | PASS / ENV-OHOS-EMU + ENV-RUSTFS | `docs/phase-5/evidence/P5-09-MOBILE-OBJECTSTORE/ohos-objectstore-emulator.log`, `docs/phase-5/evidence/P5-09-MOBILE-OBJECTSTORE/ohos-objectstore-summary.json` |
| OHOS-003 | OHOS emulator presigned HTTP workflow: CLI presigns PUT/GET URLs; HAP-independent OHOS HTTP helper on the emulator performs PUT/GET HTTP 200 with byte-identical bundle; subsequent bundle list sees the presigned object. | PASS / ENV-OHOS-EMU + ENV-RUSTFS | `docs/phase-5/evidence/P5-09-MOBILE-OBJECTSTORE/ohos-objectstore-emulator.log` |

## Repository Gates

| ID | Feature and key assertions | Result / environment | Evidence |
| --- | --- | --- | --- |
| GATE-001 | `python3 tools/lo-dev check` (`cargo metadata`, codegen drift, architecture check, contract lint). | PASS / host | `docs/phase-5/evidence/P5-09-MOBILE-OBJECTSTORE/lo-dev-check.log` |
| GATE-002 | `python3 tools/lo-dev test` (workspace cargo tests, contract tests, architecture tests). | PASS / host | `docs/phase-5/evidence/P5-09-MOBILE-OBJECTSTORE/lo-dev-test.log` |
| GATE-003 | `python3 tools/lo-dev test-conformance`, evidence schema tests, and `wp_validate.py` for Phase 5 work packages. | PASS / host | `docs/phase-5/evidence/P5-09-MOBILE-OBJECTSTORE/lo-dev-test-conformance.log`, `docs/phase-5/evidence/P5-09-MOBILE-OBJECTSTORE/evidence-schema-tests.log`, `docs/phase-5/evidence/P5-09-MOBILE-OBJECTSTORE/wp-validate.log` |

## Preserved Failures and Regressions

| ID | Failure found | Resolution | Evidence |
| --- | --- | --- | --- |
| REG-001 | Fake S3 accepted `/bucket/prefix/?list-type=2`, masking a real ListObjectsV2 path bug. | Fixed bucket-path request shape and added path/error regression tests; verified against RustFS. | `docs/phase-5/evidence/P5-08-RUSTFS-OBJECTSTORE-E2E/README.md` |
| REG-002 | OSS/COS provider defaults duplicated the bucket in host and path. | Switched OSS/COS defaults to bucket-less virtual-host endpoints; unit coverage added. | `docs/phase-5/evidence/P5-07-WEB-OBJECTSTORE-URL-SYNC/README.md` |
| REG-003 | Android debug/demo build blocked cleartext HTTP to local RustFS. | Enabled cleartext traffic in the debug/demo manifests for this local E2E and reran on the real device. | `docs/phase-5/evidence/P5-09-MOBILE-OBJECTSTORE/android-objectstore-e2e-first-failure.log` |
| REG-004 | OHOS quick-boot snapshot had a six-day-old clock and RustFS returned `RequestTimeTooSkewed`. | Runner cold-boots the emulator and rejects clock skew over 600 seconds; successful run recorded 0 seconds. | `docs/phase-5/evidence/P5-09-MOBILE-OBJECTSTORE/ohos-objectstore-emulator-first-failure.log` |
| REG-005 | Required `lo-dev test` hit loopback capability failure inside the restricted sandbox. | Reran the required check outside the sandbox; it passed. | `docs/phase-5/evidence/P5-09-MOBILE-OBJECTSTORE/lo-dev-test-sandbox-failure.log` |

## Deferred Cases

| ID | Case | Why not run | Required follow-up |
| --- | --- | --- | --- |
| DEF-001 | Physical iOS device: Swift objectstore APIs, presigned PUT/GET, app-sandbox/permission and in-process transport. | No physical iOS device attached; user requested deferring physical iOS/OHOS validation to the final pass. | Connect/register a real iPhone, build signed app target, add in-process transport or approved CLI path, rerun core + presigned HTTP cases. |
| DEF-002 | Physical OHOS device: signed HAP, in-app CLI/transport execution, objectstore push/list/pull/presign and HTTP PUT/GET. | No physical OHOS device attached; unsigned emulator blocks app-side exec, so emulator used HAP-packaged CLI via hdc. | Connect a physical HarmonyOS device, sign HAP, validate in-app execution/permissions, rerun all OHOS cases. |
| DEF-003 | Real AWS S3, Cloudflare R2, Alibaba OSS and Tencent COS accounts: SigV4 provider behavior, TLS endpoints, bucket CORS and provider quirks. | No provider credentials or external deployment supplied; only local RustFS and fake S3 were authorized. | Supply temporary test accounts/buckets with minimal permissions, run CLI + browser + mobile presigned flows over HTTPS, then revoke credentials. |
| DEF-004 | Browser Safari/Firefox and OPFS/IndexedDB quota, eviction and large-repository stress. | Only headless Chromium is provisioned; Safari automation needs user input and Firefox is not installed. | Add browser/engine coverage and quota/large-repo stress tests before promoting web adapter beyond Experimental. |
| DEF-005 | Mobile background/automatic sync scheduling and UI-level flows. | Out of scope for this work package; current proofs are command/instrumentation and harness level. | Design and verify platform background execution, retry/resume, user-visible sync state and error recovery. |
| DEF-006 | ListObjectsV2 pagination beyond 1000 objects and real-provider clock-skew handling. | Current test buckets contain a handful of objects; provider clock behavior is untested. | Create >1000-object prefix in a disposable bucket, verify pagination, and test clock-skew/retry behavior with controlled time offset. |
| DEF-007 | Line-level merge conflict markers and binary/asset-group merge policy. | Current browser adapter explicitly uses safe whole-file explicit resolution only. | Decide product policy, implement merge engine support, and add browser/unit conflict tests. |

## 2026-12-31 Addendum: P5-10 / P5-11 Follow-up

The original DEF rows above are kept as the historical record for P5-09. The following dated
updates are backed by `docs/phase-5/evidence/P5-10-WEB-REAL-BROWSER-GATEWAY/` and the targeted
logs under `docs/phase-5/evidence/P5-11-MERGE-AND-OBJECTSTORE-BOUNDARIES/`; they do not change the
historical P5-09 work-package status.

| Original case | New evidence / result | Remaining boundary |
| --- | --- | --- |
| DEF-004 | Chrome 159 headless, Firefox 162 headless and real Safari 27 ran against OrbStack HTTPS domains, real `lo-server` and Docker RustFS. Both OPFS and simulated IndexedDB quota failures normalized to `STORAGE_QUOTA_EXCEEDED`; a 160-file, ~10.54 MiB repository completed create/stage/commit/export/import/verify in all three engines. SafariDriver was unavailable (`Allow remote automation` disabled), so Safari was opened as the real app and recorded with `safari_driver=false`. | Actual disk-quota exhaustion/eviction, private-browsing storage partitioning, multi-tab races and GB-scale repositories were not exhausted. |
| DEF-006 | `lo-remote-objectstore` unit tests cover >1000-object `ListObjectsV2` continuation-token pagination, `RequestTimeTooSkewed` correction within seven days, safe GET/HEAD retry and no PUT auto-retry. RustFS E2E exercises real ListObjectsV2/LastModified/latest discovery and internal-vs-public endpoint separation. | Real AWS/R2/OSS/COS clock-skew/TLS/CORS behavior is still unverified without provider credentials. |
| DEF-007 | Safe line-oriented auto-merge is implemented for non-overlapping valid UTF-8 text edits, identical edits, CRLF and adjacent single-line replacements. Overlap, same-position ambiguous insertions, binary/NUL/invalid UTF-8, deletion-vs-modification and inputs over 16 MiB / 100k lines / 2048 edit distance fail closed. Explicit `resolutions` override automatic results. | Conflict-marker files, parser/AST-aware merge, rename detection and binary asset-group policy are not implemented and remain explicit conflicts. |
