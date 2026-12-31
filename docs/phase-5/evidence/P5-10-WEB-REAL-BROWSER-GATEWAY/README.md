# P5-10 Web Real-Browser Gateway Evidence

- Recorded: 2026-12-31
- Scope: Lo Server object-bundle gateway, browser latest/list/presign/upload/download, SSE resume,
  presigned URL refresh, IndexedDB page-open queue, quota normalization, cross-browser HTTPS/CORS
  and large-repository stress.
- Status: `REVIEW`. The results below are feature verification evidence; they do not promote the
  work package to `PASSED` without independent verification.

## Environment

| Component | Verified environment |
| --- | --- |
| Host | macOS 26.7 (`25G229`), Node `v24.22.0`, `rustc 1.100.1` |
| Container runtime | Docker `29.10.2`, OrbStack local `*.orb.local` HTTPS hostnames |
| Web frontend | `https://loremesh-web.orb.local` via `nginx:alpine`, bind-mounted `bindings/web` |
| Lo Server proxy | `https://loremesh-server.orb.local` via `nginx:alpine` to loopback `lo-server` |
| Object store | Docker `loremesh-rustfs` (`rustfs/rustfs:latest`), public proxy `https://loremesh-rustfs.orb.local`, internal `http://127.0.0.1:19000` |
| Credentials | Ephemeral local admin bearer token and synthetic local RustFS credentials only (not persisted in evidence) |
| Browser engines | Chrome 159 headless (CDP), Firefox 162 headless (geckodriver 0.37.1), Safari 27 real app (`safari_driver=false` because system “Allow remote automation” is off) |

The runner uses isolated state/data directories and a fresh RustFS prefix
`p5-10-orbstack-<stamp>` per run, and removes its temporary nginx containers and Lo Server process
in `finally`.

## What Ran

`tests/platform/web/run_orbstack_web_e2e.mjs` starts Lo Server with:

- CORS allowlist `https://loremesh-web.orb.local`;
- internal object-store endpoint `http://127.0.0.1:19000`;
- public browser presign endpoint `https://loremesh-rustfs.orb.local`;
- path-style RustFS addressing and synthetic test credentials passed via `LORE_MESH_AWS_*`.

Each browser executes `bindings/web/tests/orbstack_scenario.js` over real cross-origin HTTPS:

1. capability contract, OPFS/IndexedDB feature detection, `navigator.storage.persist()` and
   `estimate()`;
2. simulated OPFS quota write failure and simulated IndexedDB queue quota failure;
3. local repository create/stage/commit/verify;
4. gateway capabilities, gateway upload, presigned upload, bucket list and latest discovery;
5. presigned download, then a 1-second presigned URL allowed to expire and verified to receive
   HTTP 403 before the client obtained a fresh URL and downloaded the correct bytes;
6. `importFromServer` into a second local repo and `syncFromServer` merge of two peers;
7. authenticated SSE live upload event and `Last-Event-ID` resume;
8. IndexedDB queue raw-row secret scan, automatic start, retry after simulated 503, ambiguous PUT
   blocking and successful SHA-256 reconciliation;
9. 160 files × 64 KiB (about 10.54 MiB bundle) create/stage/commit/export/import/verify stress
   repository.

## Results

| Check | Chrome | Firefox | Safari |
| --- | --- | --- | --- |
| Real HTTPS CORS fetch | PASS | PASS | PASS |
| Gateway upload + presigned upload + list/latest | PASS | PASS | PASS |
| Presigned expiry -> 403 -> refresh -> verified download | PASS (1 auth failure, 2 presign calls) | PASS (1, 2) | PASS (1, 2) |
| Peer import + sync merge | PASS (`merged`, 5 objects) | PASS (`merged`, 5 objects) | PASS (`merged`, 5 objects) |
| SSE live + `Last-Event-ID` resume | PASS (seq 4 -> 5) | PASS (seq 4 -> 5) | PASS (seq 4 -> 5) |
| Auto-start queue + retry + ambiguous PUT handling | PASS | PASS | PASS |
| Queue secrets absent from IndexedDB | PASS | PASS | PASS |
| OPFS/IndexedDB quota normalization | PASS (simulated) | PASS (simulated) | PASS (simulated) |
| 160-file / ~10.54 MiB repository | PASS (3957 ms total) | PASS (6925 ms total) | PASS (4218 ms total) |
| Persistence request | denied | timeout after 2 s | denied |

All three result files report `ok: true`; see `browser-results.json`, `chrome-result.json`,
`firefox-result.json`, `safari-result.json`, `run.log`, `lo-server.log`, and
`orbstack-topology.log`.

## Honest Limits and Options

- **Page-open queue only**: IndexedDB jobs are durable, but execution stops when the page/worker
  closes. Browser Background Sync is not implemented because the current transport gets
  short-lived presigned URLs using an in-page bearer token; persisting the token/URL would violate
  the credential boundary. Options: (a) HttpOnly SameSite session cookie + Service Worker
  Background Sync on Chromium, or (b) a native/desktop background worker.
- **SafariDriver**: Safari itself executed the scenario, but not through SafariDriver because
  macOS/Safari requires enabling “Allow remote automation”. This is recorded in
  `safari-result.json` as `safari_driver=false`; it is not a SafariDriver PASS.
- **Quota scope**: quota errors are simulated by injected failing writers and a fake quota
  IndexedDB transaction. Actual multi-gigabyte quota exhaustion, private-browsing eviction and
  storage partitioning were not tested.
- **Gateway size limit**: Lo Server `max_body` defaults to 8 MiB, so gateway uploads larger than
  that require the presigned transport. The current browser bundle path is still memory-buffered;
  streaming, multipart and resumable uploads are not implemented.
- **Provider coverage**: local RustFS and fake S3 only. Real AWS S3, Cloudflare R2, Alibaba OSS and
  Tencent COS credentials, TLS endpoints, CORS, clock skew and provider quirks remain unverified.
- **Mobile**: Android real-device validation can use ADB; iOS/OHOS have simulator/emulator
  coverage only. Physical iOS/OHOS verification is intentionally deferred to the final
  physical-device pass.
- **latest scope**: latest is per `(repo_id, replica_id)`; there is no implicit cross-replica
  latest index yet. Callers pass the remote publisher’s `replica_id`.

## Key Files

- `test-cases.md`: case-by-case acceptance record.
- `summary.json`: machine-readable status and measured metrics.
- `browser-results.json`: aggregate browser results.
- `*-result.json`: per-engine raw results (sanitized; no token or presigned URL).
- `run.log`: runner progress and pass/fail summary.
- `lo-server.log`, `orbstack-topology.log`, `chrome-process.log`: environment logs.

## Addendum 2026-12-31 — P5-12 superseding coverage

Added by implementation agent Codex; independent reviewer: pending.

The P5-10 limits that said page-open-only queue, no streaming/multipart/resumable transport,
simulated quota tests and no cross-replica latest index are superseded for the implemented
experimental path by `P5-12-WEB-BACKGROUND-SYNC-MULTIPART-STORAGE`. See
`../P5-12-WEB-BACKGROUND-SYNC-MULTIPART-STORAGE/README.md`, `chrome-result.json` (Chrome
closed-page Background Sync) and `bounded-storage-result.json` (bounded real-disk quota/private/
eviction/multi-tab result). The original P5-10 claims and PASS/REVIEW records above are not
rewritten; Safari/Firefox background execution and real cloud-provider/device validation remain
unverified as stated in P5-12.
