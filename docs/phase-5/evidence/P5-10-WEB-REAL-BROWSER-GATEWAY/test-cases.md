# P5-10 Test Cases: Real Browser Gateway and Object-Store Sync

- Recorded: 2026-12-31
- Scope: P5-10-WEB-REAL-BROWSER-GATEWAY
- Result legend: `PASS` = executed with non-empty browser/host evidence; `DEFERRED` = not executed
  because the required hardware, credentials, setting or deployment is unavailable.
- Work-package status remains `REVIEW`; these cases do not self-promote the task to `PASSED`.

## Environments

| ID | Environment | Details |
| --- | --- | --- |
| ENV-ORBSTACK | OrbStack HTTPS | `https://loremesh-web.orb.local`, `https://loremesh-server.orb.local`, `https://loremesh-rustfs.orb.local`; Docker `29.10.2`, `nginx:alpine`, real loopback `lo-server` |
| ENV-RUSTFS | Local S3-compatible store | Docker container `loremesh-rustfs`, `rustfs/rustfs:latest`, `127.0.0.1:19000`; synthetic local credentials |
| ENV-CHROME | Chrome 159 headless | `HeadlessChrome/159.0.0.0`, CDP-driven |
| ENV-FIREFOX | Firefox 162 headless | `Gecko/20100101 Firefox/162.0`, geckodriver `0.37.1` |
| ENV-SAFARI | Safari 27 real app | `Version/27.0 Safari/605.1.15`; SafariDriver unavailable because “Allow remote automation” is off |

## Gateway and Browser Cases

| ID | Feature and key assertions | Result / environment | Evidence |
| --- | --- | --- | --- |
| WEB-GW-001 | Server object-store configuration accepts internal `endpoint` and public `presign_endpoint`; capabilities report configured/multi-repository/limits; missing/empty credentials and invalid presign durations fail validation. | PASS / ENV-RUSTFS + server conformance | `server-conformance.log`, `lo-server.log` |
| WEB-GW-002 | Gateway routes require Bearer auth and repository read/write authorization; reader cannot presign PUT; paths/names with traversal are rejected; invalid LMWB1 magic is rejected; audit and `objectstore.bundle.uploaded` events are emitted. | PASS / server conformance + browser | `server-conformance.log`, `chrome-result.json`, `firefox-result.json`, `safari-result.json` |
| WEB-GW-003 | Gateway CORS exposes `etag`, `x-lore-mesh-content-sha256` and `retry-after`; presigned URL responses use `Cache-Control: no-store`; browser cross-origin fetch succeeds over OrbStack HTTPS. | PASS / ENV-ORBSTACK | `server-conformance.log`, `run.log`, `orbstack-topology.log` |
| WEB-GW-004 | Real browser uploads a verified `LMWB1` bundle through gateway, uploads another through gateway-issued presigned PUT, lists both, and discovers `latest.lmb` with `expires_in=900` and a URL using the public RustFS domain. | PASS / ENV-CHROME/FIREFOX/SAFARI | `chrome-result.json`, `firefox-result.json`, `safari-result.json` |
| WEB-GW-005 | A 1-second presigned GET is allowed to expire; the browser receives HTTP 403, refreshes via `POST .../presign`, downloads the bundle with the same SHA-256, and makes exactly 2 presign calls (initial + refresh). | PASS / all three browsers + ENV-RUSTFS | `presign_refresh` in all three `*-result.json` |
| WEB-GW-006 | `importFromServer` imports latest bundle into a second repo and verifies content; `syncFromServer` merges origin/peer edits with `status=merged` and 5 verified objects. | PASS / all three browsers | `sync` in all three `*-result.json` |
| WEB-GW-007 | Authenticated SSE delivers live `objectstore.bundle.uploaded`; reconnecting with `Last-Event-ID: evt-4` resumes at seq 5 without replaying earlier events. | PASS / all three browsers | `sse` in all three `*-result.json`, `run.log` |

## Queue, Quota and Stress Cases

| ID | Feature and key assertions | Result / environment | Evidence |
| --- | --- | --- | --- |
| WEB-QUEUE-001 | Queue persists job bytes/metadata in IndexedDB; raw rows do not contain bearer token or `X-Amz-Signature`; auto-start uploads a job without manual `runOnce` and removes it on success. | PASS / all three browsers | `queue` in all three `*-result.json` |
| WEB-QUEUE-002 | Simulated 503 presign failures are consumed across retries and the job eventually uploads under automatic exponential backoff. | PASS / all three browsers | `queue.retry_presign_failures=2`, `queue.retry_uploads=1` |
| WEB-QUEUE-003 | A PUT with lost response is not retried: job becomes `blocked`; a re-run skips it. When the object actually exists and hashes match, the queue reconciles it and completes. | PASS / all three browsers | `queue` in all three `*-result.json` |
| WEB-STORAGE-001 | Failed OPFS write calls `abort()` and not `close()`; quota error normalizes to `STORAGE_QUOTA_EXCEEDED`; fake IndexedDB quota transaction also normalizes to `STORAGE_QUOTA_EXCEEDED`. | PASS / all three browsers (simulated failures) | `storage` in all three `*-result.json`, `bindings/web/tests/remote_unit.mjs` |
| WEB-STORAGE-002 | Storage estimate is captured before/after; `navigator.storage.persist()` outcome is represented as `granted`/`denied`/`timeout`/`unsupported`. | PASS / all three browsers; Firefox headless timed out after 2 s | `storage.persisted` in all three `*-result.json` |
| WEB-STRESS-001 | 160 files × 64 KiB create/stage/commit/export/import/verify yields a ~10.54 MiB bundle, 160 verified files, and matching content in Chrome, Firefox and Safari. | PASS / all three browsers | `stress` in all three `*-result.json` |

## Host and Repository Gates

| ID | Feature and key assertions | Result / environment | Evidence |
| --- | --- | --- | --- |
| GATE-001 | `lo-remote-objectstore` unit/integration tests: SigV4, pagination, skew correction, retry rules, endpoint separation, path/segment validation, namespace isolation. | PASS / host | `objectstore-tests.log` |
| GATE-002 | `lo-server-core` gateway conformance: auth, invalid bundle, CORS, no-store, audit/SSE, public presign endpoint, read-only PUT denial. | PASS / host | `server-conformance.log` |
| GATE-003 | WASM build and browser local VCS regression (`write/read/merge/worker/sync`). | PASS / host + Chrome | `wasm-build.log`, `browser-wasm.log` |
| GATE-004 | `tools/architecture-check/check_arch.py`, `lo-dev check`, `lo-dev test`, `lo-dev test-conformance`, evidence schema and work-package validation. | PASS / host | `architecture-check.log`, `lo-dev-check.log`, `lo-dev-test.log`, `lo-dev-test-conformance.log`, `evidence-schema-tests.log`, `wp-validate.log` |

## Deferred and Bounded Coverage

| ID | Case | Why not fully run | Follow-up |
| --- | --- | --- | --- |
| DEF-WEB-001 | Browser Background Sync / Service Worker upload while page is closed. | Current auth model uses in-page bearer -> short-lived presign; no cookie/refresh-token session exists, and Background Sync is Chromium-only. | Design HttpOnly SameSite session cookie + Service Worker, or native background worker; verify closed-page retry and logout/revocation. |
| DEF-WEB-002 | SafariDriver automated session. | System setting “Allow remote automation” is disabled; runner opened real Safari directly and recorded `safari_driver=false`. | Enable setting on an authorized test host and rerun with SafariDriver, retaining this direct-app evidence separately. |
| DEF-WEB-003 | Actual full disk quota exhaustion, private browsing/eviction, storage partitioning and multi-tab conflicts. | Would require destructive/quota filling and controlled OS profiles; current tests inject quota errors. | Use disposable browser profiles/VM and fill OPFS/IndexedDB to quota; verify recovery and eviction behavior. |
| DEF-WEB-004 | Real AWS S3, Cloudflare R2, Alibaba OSS and Tencent COS accounts. | No provider credentials/TLS endpoints supplied; only authorized local RustFS/fake S3. | Supply temporary minimal-permission test buckets, verify TLS/CORS/SigV4/clock-skew/presign behavior, then revoke credentials. |
| DEF-WEB-005 | Physical iOS/OHOS devices and physical-device background upload. | User requested deferring physical iOS/OHOS validation to the final pass; Android can use ADB, iOS/OHOS have simulator/emulator coverage. | Connect physical devices at final stage, install signed builds, verify storage/background/transport. |
| DEF-WEB-006 | Cross-replica latest discovery without knowing publisher replica id. | latest is intentionally scoped to `(repo_id, replica_id)`; no mutable index/cross-replica scan exists. | If product requires repo-wide latest, add a separate index/lease protocol and test concurrent publishers. |
