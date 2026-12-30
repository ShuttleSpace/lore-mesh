# P5-08-RUSTFS-OBJECTSTORE-E2E

Local Docker RustFS (`rustfs/rustfs:latest`) validation of object storage as a lore-mesh peer,
covering both native CLI and browser (WASM) ends.

## Granularity

- Backend: **multi-repository** — one bucket/prefix hosts many repositories.
- Lore Bundle namespace: `<prefix>/lore-mesh/v1/repos/<repo_id>/replicas/<replica_id>/bundles/<name>`.
- Browser LMWB1 namespace: `<prefix>/lore-mesh/v1/wasm-repos/<repo_id>/replicas/<replica_id>/bundles/<name>`.
- Sync unit: one immutable bundle object per `(repo_id, replica_id, name)`.

## Root cause fixed during real RustFS testing

The in-process fake S3 previously accepted any `GET` with `list-type=2`, which masked a protocol bug:
`S3Client::list_objects` built path-style URLs as `/bucket/prefix/?list-type=2...` because the key
prefix was folded into the object path. Real S3/RustFS requires the bucket-level path
`/bucket?list-type=2&prefix=...` (and `/?list-type=2&prefix=...` for virtual-hosted buckets).

Changes in `crates/lo-remote-objectstore/src/s3.rs`:

- `execute_bucket` / `bucket_path` issue ListObjectsV2 at the bucket path; object `key_prefix` is only
  applied to object operations and to the `prefix` query parameter.
- `status_error` maps 404 `NoSuchKey` (or an explicit `<Key>`) to `NotFound`, while `NoSuchBucket` /
  `NoSuchVersion` stay `Status` errors with code and message instead of an empty message.
- `head_object` treats a missing object (`NotFound` or a bodyless HTTP 404, as S3 HEAD returns) as
  `Ok(None)`.
- Unit tests assert exact path-style and virtual-hosted list request lines plus RustFS-style XML,
  and the integration fake store now asserts the real list path shape.

## What was verified

- `rustfs-service.log`: Docker container `loremesh-rustfs` running `rustfs/rustfs:latest` on
  `127.0.0.1:19000` (S3 API) / `127.0.0.1:19001` (console); bucket `lore-mesh-test` exists, CORS allows
  `GET/PUT/HEAD` with `*` origin/headers, and resulting object keys are listed via `mc ls`.
- `cli-rustfs-e2e.log`: native CLI header-signed requests against RustFS:
  - `lo bundle export` → 648-byte bundle, sha256 `d5de7d13...`.
  - `lo objectstore push` the same bundle to `repo-1` and `repo-2`; `list` returns one object per
    repo with distinct keys (multi-repo isolation).
  - `lo objectstore pull` discovers and verifies `demo.lbundle` (`bundle_verified=true`), and sha256
    matches the local bundle.
  - Missing object returns `OBJECT_STORE_ERROR: The specified key does not exist.`; missing bucket
    returns `object store returned HTTP 404 (NoSuchBucket): The specified bucket does not exist`.
  - Presigned bundle PUT + GET executed with `curl` → HTTP 200/200, byte-identical sha256.
  - Presigned wasm PUT (`--kind wasm`) lands under `wasm-repos/...`, and `lo objectstore list` for
    the Lore bundle namespace still reports only the 2 bundle objects (namespace isolated).
- `browser-rustfs.log`: headless Chromium (WASM `LocalRepo`) with real CLI-generated presigned URLs
  pointing at RustFS:
  - `publishBundle` PUT to RustFS, `LocalRepo.importBundleFromUrl` GET + verify,
  - `syncBundleFromUrl` three-way merge, conflict resolution, and branch sync,
  - all existing browser local-VCS / worker / OPFS / IndexedDB checks still pass.
- `objectstore-tests.log`: `cargo test -p lo-remote-objectstore --offline` — 15 unit + 7 integration
  tests pass (including the new list-path and 404 mapping regressions).
- `lo-dev-check.log`, `lo-dev-test.log`, `lo-dev-test-conformance.log`,
  `evidence-schema-tests.log`, `wp-validate.log`: repository-level required checks.
- The default fake-S3 browser regression was refreshed at
  `../P5-07-WEB-OBJECTSTORE-URL-SYNC/browser-wasm.log` and still passes.

## Not verified

- Real AWS S3 / Cloudflare R2 / Alibaba OSS / Tencent COS accounts, TLS endpoints and provider-specific
  quirks (RustFS is a local S3-compatible service, not those cloud providers).
- Android / iOS / macOS / OHOS native bindings object-store APIs: only the native CLI and Web/WASM
  currently expose object-store sync.
- ListObjectsV2 pagination beyond 1000 objects and presigned URL clock skew on real providers.
- Safari / Firefox and OPFS / IndexedDB quota stress.

## Reproduce

```bash
# 1. Start local RustFS (synthetic local test credentials only)
docker run -d --name loremesh-rustfs \
  -p 127.0.0.1:19000:9000 -p 127.0.0.1:19001:9001 \
  -e RUSTFS_ACCESS_KEY=<local-test-access-key-id> \
  -e RUSTFS_SECRET_KEY=<local-test-secret-access-key> \
  -e RUSTFS_VOLUMES=/data -v /tmp/loremesh-rustfs-data:/data \
  rustfs/rustfs:latest
MC_CONFIG_DIR=/tmp/mc-config-loremesh mc alias set rustfs-local \
  http://127.0.0.1:19000 <local-test-access-key-id> <local-test-secret-access-key>
MC_CONFIG_DIR=/tmp/mc-config-loremesh mc mb rustfs-local/lore-mesh-test

# 2. CLI signed + presigned E2E (see cli-rustfs-e2e.log for exact commands)
export LORE_MESH_AWS_ACCESS_KEY_ID=<local-test-access-key-id>
export LORE_MESH_AWS_SECRET_ACCESS_KEY=<local-test-secret-access-key>
lo objectstore push --target s3://lore-mesh-test/p5-08-e2e --provider compatible \
  --endpoint http://127.0.0.1:19000 --path-style \
  --repo-id repo-1 --replica replica-a --input demo.lbundle --name demo.lbundle

# 3. Web/WASM headless Chromium against RustFS
LORE_MESH_E2E_TARGET=s3://lore-mesh-test/prefix \
LORE_MESH_E2E_ENDPOINT=http://127.0.0.1:19000 \
node bindings/web/tests/browser.mjs
```

The browser test uses `LORE_MESH_E2E_TARGET` + `LORE_MESH_E2E_ENDPOINT` to switch from its built-in
fake S3 server to real CLI-presigned URLs; without those env vars it keeps the original offline
fake-S3 behavior.

## Status

`REVIEW` — local RustFS CLI/Web evidence complete; independent verification and real cloud provider
credentials are still required before the work package may be marked `PASSED`.

Cross-work-package test-case register (including deferred physical-device and cloud-provider cases):
`docs/phase-5/evidence/P5-09-MOBILE-OBJECTSTORE/test-cases.md`.

## Addendum (P5-09, 2026-12-31)

Mobile object-store wrappers and emulator/device evidence were subsequently added in
`docs/phase-5/evidence/P5-09-MOBILE-OBJECTSTORE/`: Android real device, iOS simulator, and OHOS
emulator passed against the same local Docker RustFS. Physical iOS/OHOS devices and real cloud
providers remain unverified.
