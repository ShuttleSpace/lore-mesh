# @loremesh/local-wasm (Experimental)

Lo-free browser local VCS runtime built with Rust/WASM, OPFS and IndexedDB. This is an experimental
browser-only adapter for the local VCS flow. It is **not** a Lore client, does not read or write
Lore native formats, and does not provide remote server sync or the full Lo Server data plane.

## Build and test

```bash
python3 tools/wasm/build_wasm.py
node bindings/web/tests/browser.mjs
```

`build_wasm.py` requires the `wasm32-unknown-unknown` Rust target and `wasm-bindgen` CLI matching
the `wasm-bindgen` crate version (`0.2.130`). The browser test requires Chrome/Chromium; set
`CHROME_PATH` when it is not in a standard location.

## API

`bindings/web/src/index.js` exports `LocalRepo`, storage helpers and `initWasm`.

- `LocalRepo.create(name, options)` / `LocalRepo.open(name)` / `LocalRepo.exists(name)` / `LocalRepo.remove(name)`
- `writeFile`, `readFile`, `readText`, `deleteFile`, `stage`, `stageAll`, `unstage`, `commit`
- `status`, `diff`, `branches`, `createBranch`, `deleteBranch`, `checkout`, `log`, `show`, `showText`, `verify`
- `merge(rev, message, { resolutions, author, timestamp })` — fast-forward or three-way file-level merge;
  conflicts fail closed with `error.code = 'MERGE_CONFLICT'` and `error.conflicts = [paths...]`, then
  retry with `resolutions` (`path -> content | null` to delete).
- `exportBundle`, `exportBundleFile`, `importBundle`, `importFromFile`, `pickBundleFile`
- `syncBundle(input, { resolutions, message, author, timestamp })`, `syncFromFile(file, options)`
- `publishBundle(url)` (HTTP PUT to a presigned URL), `syncBundleFromUrl(url, options)` (GET + verify +
  sync) and `LocalRepo.importBundleFromUrl(url, options)` (GET + import into a new repository)
- `capabilities`, `requestPersistentStorage`

Repository metadata (state, refs, index) is in IndexedDB; object bytes and the materialized worktree
are in OPFS under the origin's private storage, keyed by an origin-local `store_id` so multiple local
replicas of the same logical `repo_id` do not collide. Writes persist objects/worktree before
metadata, and `open()` reconciles the worktree against the recorded state. The bundle format (`LMWB1`)
is a self-contained manifest + object-byte container; import verifies every object hash and referenced
object, and supports export/restore as the backup path. `importBundle` preserves the bundle's
`repo_id` by default (pass `repoId` or `preserveRepoId: false` to create an independent repository).

## Multi-device sync via bundles

Two replicas of the same repository share `repo_id` and exchange `LMWB1` bundles (file export/import;
an offline transport such as object storage can carry the bundle bytes externally). `syncBundle`
verifies the bundle and repository identity, requires a clean worktree, imports missing commits and
objects, then reconciles branches:

- local branch behind remote → fast-forward; local branch ahead → keep local; missing branch → add;
- current branch diverged → three-way merge commit (`second_parent` records the remote tip), with
  explicit file-level conflict resolution (`resolutions`); conflicts fail closed and change nothing;
- other diverged branches are left untouched and reported in `report.diverged_branches` with
  `{ name, local_tip, remote_tip }` so the remote tip can be merged explicitly after checkout;
- the worktree is materialized to the new current branch tree before metadata is persisted.

`log()` walks the full merge DAG (both parents), newest first.

## Object-storage transport via presigned URLs

The browser never holds long-lived object-store credentials. The CLI (or any trusted helper) signs a
short-lived URL with AWS SigV4:

```bash
lo objectstore presign --target s3://my-bucket/offline --provider aws --region us-east-1 \
  --repo-id <repo_id> --replica <replica_id> --name snapshot-1.lmb \
  --method put --expires 900 --kind wasm
```

- Browser `LMWB1` bundles live in a sibling namespace:
  `<prefix>/lore-mesh/v1/wasm-repos/<repo_id>/replicas/<replica_id>/bundles/<name>`; Lore Bundle V1
  stays under `<prefix>/lore-mesh/v1/repos/...`, so `lo objectstore list/pull` verification is unaffected.
- For cross-origin use the bucket must allow `PUT`/`GET` from the page origin (CORS preflight for `PUT`).
  Only `http:`/`https:` URLs are accepted; downloaded bytes are verified by the LMWB manifest/hash checks
  before any state change, and uploads are the verified local export.
- The presigned URL is a bearer capability for its expiry window: do not log or persist it.
  `capabilities().presignedUrlSync` is `true`; `remoteSync` remains `UNSUPPORTED_NO_BROWSER_GATEWAY`.

### Testing against a real S3-compatible endpoint

By default `tests/browser.mjs` uses an in-process fake S3 server. To run the same headless Chromium
scenario against a real S3-compatible service (for example local RustFS with bucket CORS allowing
`PUT`/`GET`/`OPTIONS`), pass the target and endpoint plus test credentials:

```bash
LORE_MESH_E2E_TARGET=s3://lore-mesh-test/prefix \
LORE_MESH_E2E_ENDPOINT=http://127.0.0.1:19000 \
LORE_MESH_E2E_PROVIDER=compatible \
LORE_MESH_AWS_ACCESS_KEY_ID=<local-test-access-key-id> \
LORE_MESH_AWS_SECRET_ACCESS_KEY=<local-test-secret-access-key> \
node tests/browser.mjs
```

The harness signs PUT/GET URLs with `lo objectstore presign` (`--kind wasm`) and passes them into the
browser scenario; no long-lived credential is exposed to the page. Path-style addressing is used for
this test mode. See `docs/phase-5/evidence/P5-08-RUSTFS-OBJECTSTORE-E2E/README.md` for the full run.

## Known limits

- OPFS is origin-private and may be cleared under storage pressure or private browsing. Export
  bundles for backups; `requestPersistentStorage()` is best-effort.
- `showSaveFilePicker`/`showOpenFilePicker` need a user gesture and supported browsers; otherwise
  the implementation falls back to download and file-input.
- No arbitrary local filesystem paths, no native processes, no sockets, no background execution
  when the page/worker is closed.
- No remote Lo Server / Lore gateway; `capabilities().remoteSync` stays
  `UNSUPPORTED_NO_BROWSER_GATEWAY`. Offline multi-device sync is bundle-based (`capabilities().bundleSync`).
- Object-storage sync uses caller-supplied presigned URLs (`capabilities().presignedUrlSync`); the
  browser does not list buckets, discover latest bundles or refresh expired URLs automatically.
- Merge conflicts are file-level and require explicit resolution; there is no line-level conflict
  marker or binary asset-group policy in this adapter yet.
- Safari/Firefox and large-repository/quota stress tests are not verified yet.

## Host bridge

`src/host_bridge.js` provides the browser-side OPFS Host bridge (`createWebHostBridge`, `createOpfsWebHostBridge`, `installWebHostBridge`) with handle-based read/write/seek/fsync/lock/atomic-replace/close operations and a Promise-based `call(method, args)` protocol; run `npm run test:host` for the Node protocol test. The typed Rust/WASM adapter (`lo-host-web::wasm_bridge::WebAsyncHost`) forwards into this bridge and is exported as `host_open_opfs`, `host_read`, `host_write`, `host_size`, `host_fsync` and `host_close`; `npm test` exercises that typed path in headless Chromium. OPFS remains `Partial`: the synchronous `Host::open_opfs` rejects, and the async bridge accepts `Partial` while refusing `Unavailable`.
