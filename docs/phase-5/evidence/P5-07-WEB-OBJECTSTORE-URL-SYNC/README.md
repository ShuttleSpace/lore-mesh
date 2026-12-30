# P5-07-WEB-OBJECTSTORE-URL-SYNC

Presigned object-store transport for browser `LMWB1` bundles: long-lived cloud credentials stay in
the CLI/trusted signer, while devices exchange bundles through short-lived SigV4 GET/PUT URLs.

## What was implemented

- `lo-remote-objectstore`: SigV4 query-string presigning (`S3Client::presign_object_url_at`) for
  GET/PUT with `1..=604800s` expiry, path/virtual-host endpoints, key prefix and session token.
  `PeerLayout::wasm_bundle_key` adds the browser sibling namespace
  `<prefix>/lore-mesh/v1/wasm-repos/<repo_id>/replicas/<replica_id>/bundles/<name>`, leaving the
  Lore Bundle V1 `/repos/...` namespace and `lo objectstore list/pull` verification untouched.
- `lo objectstore presign --target ... --repo-id ... --replica ... --name ... --method get|put
  --expires <seconds> --kind wasm|bundle` returns a time-limited URL, key and metadata without
  exposing the secret key.
- `bindings/web`: `LocalRepo.publishBundle(url)`, `syncBundleFromUrl(url, options)` and
  `LocalRepo.importBundleFromUrl(url, options)`; `http:`/`https:` validation, URL omitted from
  errors, downloaded bytes verified by LMWB before state changes; `capabilities().presignedUrlSync`
  is `true` while `remoteSync` stays `UNSUPPORTED_NO_BROWSER_GATEWAY`.
- OSS/COS provider defaults fixed to bucket-less service hosts with virtual-host addressing, removing
  the duplicated bucket segment in both signed and presigned URLs.

## Verified

- `objectstore-tests.log`: `cargo test -p lo-remote-objectstore --offline` — 11 unit + 7 integration
  tests pass, including a deterministic presigned GET signature matching an independently computed
  SigV4 reference (`5740fc7d...`), PUT/path-style/prefix/session-token, invalid method/expiry,
  OSS/COS virtual-host hosts without duplicate bucket, and wasm namespace isolation.
- `cli-presign-e2e.log`: `lo objectstore presign` generated PUT/GET URLs against a local fake S3;
  real HTTP `PUT 200` + `GET 200`, byte-identical round trip (`sha256 493518058b...`), both URLs
  carried `X-Amz-Signature=`.
- `wasm-build.log`: `tools/wasm/build_wasm.py` rebuilt `bindings/web/pkg/lo_wasm_bg.wasm`.
- `host-bridge-tests.log`: Node host bridge protocol test passes.
- `browser-wasm.log`: headless Chromium `bindings/web/tests/browser.mjs` —
  `BROWSER_LOCAL_VCS PASS`, `SYNC_PASS` with cross-origin (different port) presigned PUT upload,
  `importBundleFromUrl` into a new local repo, `syncBundleFromUrl` merge, conflict resolution,
  `file://` URL rejection, and all prior merge/worker/bundle scenarios.
- `../P5-08-RUSTFS-OBJECTSTORE-E2E/browser-rustfs.log`: the same Chromium scenario against a real
  local Docker RustFS bucket with bucket CORS and CLI-generated presigned URLs; `publishBundle`,
  `importBundleFromUrl` and `syncBundleFromUrl` all pass end to end.
- `lo-dev-check.log`, `lo-dev-test.log`, `lo-dev-test-conformance.log`,
  `evidence-schema-tests.log`, `wp-validate.log`: repository-level required checks.

## Not verified

- Real AWS S3 / Cloudflare R2 / Alibaba OSS / Tencent COS accounts, real bucket CORS and TLS
  endpoints: no credentials or external network access were provided. The fake S3 server checks the
  presence of presign parameters and enforces CORS headers, while signature correctness is covered by
  the deterministic Rust reference-vector test.
- Browser-side token refresh, bucket listing/"latest" discovery, and background upload: intentionally
  out of scope; callers supply a fresh presigned URL for a known object name.
- Safari/Firefox and OPFS/IndexedDB quota stress remain unverified.

## Usage

```bash
# Device A: get a short-lived PUT URL (credentials stay in the CLI environment)
lo objectstore presign --target s3://my-bucket/offline --provider aws --region us-east-1 \
  --repo-id repo-demo --replica device-a --name snap-1.lmb --method put --expires 900 --kind wasm

# Browser A:
#   const url = "...presigned PUT URL...";
#   await repo.publishBundle(url);

# Device B: get a GET URL for the same object, then in the browser:
#   await peer.syncBundleFromUrl(getUrl, { timestamp: ... });
#   // or for a new local replica:
#   await LocalRepo.importBundleFromUrl(getUrl, { name: 'demo' });
```

The bucket must allow `PUT`/`GET` (including `OPTIONS` preflight for `PUT`) from the Web origin.
Presigned URLs are bearer capabilities for their expiry window; do not log or persist them.

## Status

`REVIEW` — local Rust/CLI/browser evidence complete; independent verification and real-provider
credentials are required before the work package may be marked `PASSED`.
