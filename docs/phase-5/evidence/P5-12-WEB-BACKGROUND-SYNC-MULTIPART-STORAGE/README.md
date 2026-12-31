# P5-12 Background Sync, Multipart, Index Leases and Storage Usage Evidence

- Recorded: 2026-12-31
- Scope: closed-page Chromium Background Sync, multibrowser fallback reporting, streaming OPFS
  export, S3 multipart/resumable upload, cross-replica mutable repository index + fencing lease,
  bounded real-disk quota/private/eviction/multi-tab tests, and native/browser storage usage
  metadata.
- Status: `REVIEW`; independent verification is still required before promotion to `PASSED`.

## Environment

| Component | Verified environment |
| --- | --- |
| Host | macOS 26.7, Node `v24.22.0`, Rust toolchain in local workspace |
| Web/server HTTPS | OrbStack local domains: `https://loremesh-web.orb.local`, `https://loremesh-server.orb.local` |
| Object store | Docker `loremesh-rustfs`, internal `http://127.0.0.1:19000`, public `https://loremesh-rustfs.orb.local`; synthetic local credentials only |
| Browsers | Chrome 159 headless via CDP, Firefox 162 via geckodriver, Safari 27 real app (`safari_driver=false`: Allow remote automation off) |
| Bounded disk test | Disposable Chrome profile with 64 MiB hard bound, CDP quota override 2 MiB, quota probe hard cap 8 MiB |

The runner uses isolated temporary state directories, a fresh RustFS prefix per run, and removes
temporary containers/processes in `finally`. No bearer token or presigned URL is stored in evidence.

## What Ran

`tests/platform/web/run_orbstack_web_e2e.mjs` exercised each browser over real cross-origin HTTPS:

1. capability/feature checks with honest Background Sync capability detection;
2. HttpOnly browser-session cookie create/query, cross-origin cookie access, and gateway authorization;
3. gateway/presigned upload, multipart upload with 3 parts, verified completion and index revision
   update, repeated completion reconciliation;
4. repository index, cross-replica latest discovery, and lease acquire/renew/contention/release;
5. existing presigned expiry refresh, download/import/sync, SSE resume, queue retry/ambiguous
   reconciliation and 160-file stress regression;
6. background queue registration. Chrome then verifies the application page target is closed:
   the object is absent before close, the Service Worker `sync` event is dispatched after close
   (CDP replacement blank target attaches to the worker), the object appears after close, and the
   repository index points to it. Firefox/Safari record explicit page-open fallback reasons.

`bindings/web/tests/bounded_storage.mjs` ran against a disposable Chrome profile:

- CDP quota override active at `2,097,152` bytes; real OPFS write stream hits a real
  `QuotaExceededError` normalized to `STORAGE_QUOTA_EXCEEDED`, aborting without partial bytes and
  with at most 8 MiB attempted;
- a disposable incognito browser context cannot see the normal context's repository metadata and
  its own repository does not leak back after context disposal;
- `Storage.clearDataForOrigin` removes repository metadata, OPFS files, staged uploads and queue
  jobs; reopening the evicted repository fails cleanly;
- two tabs race a queued upload through IndexedDB claims: exactly one server upload occurs (tab A)
  and the queue is empty after both finish;
- profile size is checked against the 64 MiB bound (measured about 3.21 MiB) and the temporary
  profile is removed.

`lo storage` and `LocalRepo.storageUsage()` measure logical file bytes and write `storage_usage`
into repository aggregate metadata. CLI tests cover shared `LO_STATE_DIR` (reported, not
attributed), per-repository state, and explicit `LO_STATE_DB` (`scope=custom`).

## Results

| Check | Result | Evidence |
| --- | --- | --- |
| Chrome closed-page Background Sync | PASS (`page_target_closed=true`, `before_close_object_absent=true`, `uploaded_after_close=true`, `indexed_after_close=true`) | `chrome-result.json`, `browser-results.json`, `run.log` |
| Firefox fallback | PASS as fallback (`background-sync-unsupported`; no false background claim) | `firefox-result.json` |
| Safari fallback | PASS as fallback (`browser-session-cookie-unavailable`; real Safari app, not SafariDriver) | `safari-result.json` |
| Multipart / repeated completion / index | PASS in all three browsers (3 parts, matching SHA-256, index revision updated) | `*-result.json` |
| Cross-replica index / lease | PASS in all three browsers (fencing token, contention code, release; cross-replica latest) | `*-result.json`, `server-conformance.log` |
| Bounded real-disk quota/private/eviction/multi-tab | PASS (`ok=true`, quota 2 MiB, profile 64 MiB cap, profile removed) | `bounded-storage-result.json`, `bounded-storage-run.log` |
| Native `lo storage` | PASS (228 CLI checks, 27 schema validations) | `cli-tests.log` |
| Rust/JS unit and browser regression | PASS | `objectstore-tests.log`, `server-conformance.log`, `remote-client-tests.log`, `host-bridge-tests.log`, `browser-wasm.log` |
| Repository gates | PASS | `architecture-check.log`, `lo-dev-check.log`, `lo-dev-test.log`, `lo-dev-test-conformance.log`, `evidence-schema-tests.log`, `wp-validate.log` |

## Honest Limits

- **Background Sync proof scope**: Chromium is the only tested browser with `ServiceWorker.sync`.
  The closed-page proof uses CDP `ServiceWorker.dispatchSyncEvent` after the application page
  target is closed; it proves Service Worker queue execution without the page, not a wakeup after
  the entire browser process exits or OS reboot. Firefox lacks `SyncManager`; Safari did not send a
  usable cross-site HttpOnly cookie in this real-app run. Both honestly fall back to the page-open
  IndexedDB queue. A native/desktop background worker remains a future option.
- **SafariDriver**: Safari's system “Allow remote automation” is disabled, so the runner opened the
  real Safari app and the result is not a SafariDriver PASS.
- **Bounded disk tests**: quota is enforced with Chrome's origin quota override and a disposable
  profile, not by filling the host filesystem. The CDP quota query confirmed the 2 MiB override,
  while advisory `navigator.storage.estimate()` continued to report the host quota in that run.
  `clearDataForOrigin` models eviction; OS-pressure and cross-origin storage partitioning are not
  tested. This satisfies the bounded-disk policy without risking host disk exhaustion.
- **Multipart/provider coverage**: multipart/resumable behavior is verified against local RustFS,
  fake S3 and the local gateway. AWS S3, Cloudflare R2, Alibaba OSS and Tencent COS credentials and
  provider-specific conditional PUT/CORS/TLS quirks remain unverified.
- **Cross-replica mutable index**: index/lease use conditional PUT (`If-Match`/`If-None-Match`).
  Providers without reliable conditional PUT semantics must be validated before enabling this
  discovery mode in production; immutable bundle objects remain the recovery source.
- **Storage accounting**: CLI values are logical file bytes, not allocated filesystem blocks;
  shared `LO_STATE_DIR` bytes are reported separately and not attributed. Browser values describe
  OPFS + IndexedDB logical bytes and advisory `navigator.storage.estimate()`.
- **Background credential/transport boundary**: browser Bundle download/import remains
  memory-buffered; multipart uploads and export streaming are bounded, but very large import into a
  tab still needs memory headroom. Presigned URLs and bearer tokens are never persisted.
- **Physical devices**: Android real-device validation can use ADB; iOS/OHOS have simulator/emulator
  coverage only, and physical iOS/OHOS validation is intentionally left to the final
  physical-device pass. No physical-device PASS is claimed here.

## Key Files

- `test-cases.md`: case-by-case acceptance record.
- `summary.json`: machine-readable status and metrics.
- `run.log`, `browser-results.json`, `*-result.json`: real browser evidence.
- `bounded-storage-result.json`, `bounded-storage-run.log`: bounded real-disk evidence.
- `objectstore-tests.log`, `server-conformance.log`, `cli-tests.log`, `remote-client-tests.log`,
  `host-bridge-tests.log`, `browser-wasm.log`: unit/regression evidence.
- `architecture-check.log`, `lo-dev-check.log`, `lo-dev-test.log`, `lo-dev-test-conformance.log`,
  `evidence-schema-tests.log`, `wp-validate.log`: required gates.
