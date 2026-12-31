# @loremesh/local-wasm (Experimental)

Lo-free browser local VCS runtime built with Rust/WASM, OPFS and IndexedDB. It is an experimental
browser adapter for local versioning, bundle-based multi-device sync and Lo Server/object-store
bundle transport. It does **not** read or write Lore native formats.

## Build and test

```bash
CARGO_NET_OFFLINE=true python3 tools/wasm/build_wasm.py
node bindings/web/tests/remote_unit.mjs
node bindings/web/tests/host_bridge.mjs
node bindings/web/tests/browser.mjs
```

`build_wasm.py` requires the `wasm32-unknown-unknown` Rust target and a matching `wasm-bindgen`
CLI. `browser.mjs` requires Chrome/Chromium; set `CHROME_PATH` when it is not in a standard
location.

### OrbStack real-browser HTTPS E2E

The OrbStack runner starts nginx frontends on `*.orb.local`, a real `lo-server` with the
object-store gateway, and uses the running Docker `loremesh-rustfs` service. It runs Chrome,
Firefox and Safari scenarios over real HTTPS and cross-origin CORS:

```bash
LOREMESH_ORBSTACK_BROWSERS=chrome,firefox,safari \
LOREMESH_ORBSTACK_BROWSER_TIMEOUT_MS=240000 \
node tests/platform/web/run_orbstack_web_e2e.mjs
```

Prerequisites: Docker/OrbStack, `nginx:alpine`, a running `loremesh-rustfs` container, a built
`target/debug/lo-server`, Chrome, geckodriver/Firefox and Safari. The runner writes evidence under
`docs/phase-5/evidence/P5-10-WEB-REAL-BROWSER-GATEWAY/`.

## API

`bindings/web/src/index.js` exports `LocalRepo`, storage helpers, `LoServerClient`,
`BackgroundUploadQueue` and `initWasm`.

- `LocalRepo.create(name, options)` / `open(name)` / `exists(name)` / `remove(name)`
- `writeFile`, `readFile`, `readText`, `deleteFile`, `stage`, `stageAll`, `unstage`, `commit`
- `status`, `diff`, `branches`, `createBranch`, `deleteBranch`, `checkout`, `log`, `show`, `verify`
- `merge(rev, message, { resolutions, author, timestamp })`
- `exportBundle` / `importBundle` / `importFromFile` / `pickBundleFile`
- `syncBundle(input, options)` / `syncFromFile(file, options)`
- `publishToServer(client, { replicaId, name, transport })`
- `syncFromServer(client, { replicaId, bundleName?, ... })`
- `LocalRepo.importFromServer(client, { repoId, replicaId, ... })`
- `LoServerClient` — gateway capabilities, latest/list/presign, upload/download, SSE events
- `BackgroundUploadQueue` — IndexedDB-backed page-open upload queue

Repository metadata is in IndexedDB; objects and the worktree are in OPFS under an origin-local
`store_id` so multiple local replicas of one logical `repo_id` do not collide. Writes persist
objects/worktree before metadata, and `open()` reconciles the worktree. `LMWB1` bundles verify
every manifest/object hash before import or sync.

## Lo Server gateway and object-store layout

Lo Server can be configured with an S3-compatible backend:

```bash
lo-server serve --state-dir ./state \
  --cors-origin https://loremesh-web.orb.local \
  --objectstore-target s3://bucket/prefix \
  --objectstore-provider compatible \
  --objectstore-region us-east-1 \
  --objectstore-endpoint http://127.0.0.1:19000 \
  --objectstore-presign-endpoint https://loremesh-rustfs.orb.local \
  --objectstore-path-style
```

Credentials come from `LORE_MESH_AWS_*` or `AWS_*`; they are never returned to the browser. The
bucket/prefix is a **multi-repository** backend. A browser bundle is one immutable object at:

```text
<prefix>/lore-mesh/v1/wasm-repos/<repo_id>/replicas/<replica_id>/bundles/<name>
```

Lore Bundle V1 objects remain under `lore-mesh/v1/repos/...`, so CLI verification never mixes
formats. `latest` discovery is intentionally scoped to one `(repo_id, replica_id)` namespace and
uses provider `LastModified` with a key tie-breaker; a peer consuming another device's publications
passes that publisher's `replica_id`.

Gateway routes are repository-authorized and expose:

- `GET /v1/repositories/{repo_id}/object-bundles/capabilities`
- `GET /v1/repositories/{repo_id}/object-bundles/{replica_id}/latest`
- `GET /v1/repositories/{repo_id}/object-bundles/{replica_id}/objects`
- `POST /v1/repositories/{repo_id}/object-bundles/{replica_id}/presign`
- `PUT|GET /v1/repositories/{repo_id}/object-bundles/{replica_id}/objects/{name}`

Uploads validate the `LMWB1` magic and are audited/emitted as `objectstore.bundle.uploaded` events.
Responses carrying presigned URLs are `Cache-Control: no-store`.

## Presigned URLs and background upload

`LoServerClient` never stores a bearer token or presigned URL in IndexedDB. It obtains short-lived
SigV4 URLs from the gateway, refreshes once on 401/403, retries a presigned GET once after a
transport failure, and treats a presigned PUT network failure/timeout or HTTP 408/5xx as
`UPLOAD_OUTCOME_UNKNOWN` rather than retrying blindly.

`BackgroundUploadQueue` persists only job metadata and bundle bytes. While the page is open it
starts automatically, drains serially, retries retryable failures with exponential backoff, and
wakes on `online`/visibility changes. On an unknown PUT outcome it downloads the object through the
authorized gateway and compares size/SHA-256; a match completes the job, otherwise the job is
`blocked` until explicitly handled. The queue and tests assert that tokens and presigned URLs are
absent from persisted rows.

Browser Background Sync is **not implemented**. A Service Worker may run after the page closes,
but this flow obtains presigned URLs through an in-page bearer token; persisting the token or URL
would violate the credential boundary. Alternatives:

- add an HttpOnly, SameSite session cookie and a Service Worker/Background Sync flow
  (Chromium-only);
- use a native/desktop background worker with its own authorized transport;
- keep the current page-open IndexedDB queue for cross-browser use.

## Merge policy

`merge` and `syncBundle` first attempt safe **line-oriented** automatic text merges:

- disjoint line edits, identical edits, CRLF preservation and adjacent single-line replacements
  merge cleanly;
- overlapping edits, differing insertions at the same point, binary/NUL/invalid-UTF-8 content,
  deletion-vs-modification and input exceeding 16 MiB, 100,000 lines or edit distance 2,048 fail
  closed as conflicts;
- explicit `resolutions` always override automatic results;
- conflicts never write marker files into the worktree; `error.code = 'MERGE_CONFLICT'` carries
  `error.conflicts = [paths...]`.

Branches/current tip follow the same DAG semantics: fast-forward, three-way merge with
`second_parent`, non-current diverged branches reported for explicit follow-up. Binary and
rename/asset-group policies remain explicit conflict cases. See ADR-020.

## Storage quota and browser compatibility

OPFS write failures abort the writable instead of closing it, and quota errors from OPFS and
IndexedDB are normalized to `error.code = 'STORAGE_QUOTA_EXCEEDED'`. `LocalRepo.capabilities()`
reports `navigator.storage.estimate()` and persistent-storage support; persistence is best-effort
and may be denied or unavailable (Firefox headless can time out on `persist()`).

Verified in OrbStack HTTPS tests:

| Engine | Transport | Notes |
| --- | --- | --- |
| Chrome 159 headless | real HTTPS fetch + RustFS | CDP-driven |
| Firefox 162 headless | real HTTPS fetch + RustFS | geckodriver; `persist()` timed out after 2 s |
| Safari 27 (real app) | real HTTPS fetch + RustFS | SafariDriver could not create a session because “Allow remote automation” is off; runner opened the real app directly |

Safari privacy/storage partitioning, actual quota exhaustion, eviction and multi-tab behavior are
not fully exercised by the local tests.

## Known limits

- The page-open queue stops when the page/worker closes; there is no Background Sync or native
  background worker.
- Gateway uploads are limited by Lo Server `max_body` (8 MiB by default). Presigned uploads avoid
  that server limit, but bundles are still memory-buffered; multipart/streaming/resumable uploads
  are not implemented.
- Presigned browser PUTs do not attach optional S3 SHA-256 metadata under the current host-only
  signature; `LMWB1` manifest/object hashes remain authoritative.
- Real AWS S3, Cloudflare R2, Alibaba OSS and Tencent COS accounts, provider TLS/CORS quirks and
  provider clock skew are unverified; local RustFS and fake S3 are the tested targets.
- OPFS is origin-private and may be cleared under storage pressure/private browsing; export
  bundles for backups.
- No arbitrary local filesystem paths, native processes, sockets, or background execution while
  the page/worker is closed.
- Physical iOS/OHOS device validation remains deferred; Android can use ADB/real device testing,
  and iOS/OHOS have emulator/simulator coverage only.

## Host bridge

`src/host_bridge.js` provides the browser-side OPFS Host bridge with handle-based
read/write/seek/fsync/lock/atomic-replace/close operations and a Promise-based
`call(method, args)` protocol. Run `node bindings/web/tests/host_bridge.mjs` for the Node protocol
test. The typed Rust/WASM adapter (`lo-host-web::wasm_bridge::WebAsyncHost`) forwards into this
bridge and is exported as `host_open_opfs`, `host_read`, `host_write`, `host_size`, `host_fsync`
and `host_close`. OPFS remains `Partial`: synchronous `Host::open_opfs` rejects, while the async
bridge accepts `Partial` and refuses `Unavailable`.
