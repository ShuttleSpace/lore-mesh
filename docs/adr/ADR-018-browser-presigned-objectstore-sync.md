# ADR-018: Browser Bundle Sync via Presigned Object-Store URLs

- Status: accepted (experimental)
- Date: 2026-12-31
- Owners / reviewers: Platform Lead / Architecture Owner
- Related requirements / tasks: P5-07-WEB-OBJECTSTORE-URL-SYNC, ADR-016, ADR-017

## Context

ADR-016 added an S3-compatible object-storage peer for Lore Bundle V1 artifacts, and ADR-017 added
browser-local `LMWB1` bundles with same-`repo_id` merge-based sync. The browser adapter could only
exchange bundles manually (file download/upload). It cannot hold long-lived S3/COS/OSS/R2 credentials,
and there is no browser Lo Server gateway, so an offline device still needs a way to park its bundle in
object storage and let another device fetch it when connectivity returns.

While preparing presigned requests, the default OSS/COS endpoint construction was found to include the
bucket in the host and the path (double bucket) because those providers defaulted to path-style
addressing with bucket-qualified hosts.

## Decision

1. `lo-remote-objectstore` exposes SigV4 query-string presigning
   (`S3Client::presign_object_url` / `presign_object_url_at`) for `GET` and `PUT` with an expiry of
   `1..=604800` seconds, supporting path-style and virtual-host endpoints, key prefixes and session
   tokens. The string-to-sign logic is shared with header-based signing; S3 presigned payload hash is
   `UNSIGNED-PAYLOAD`.
2. `lo objectstore presign` generates a short-lived URL without exposing the secret access key:
   `--method get|put --expires <seconds> --kind wasm|bundle --name <name>`, plus the existing target,
   provider, endpoint/region, repository and replica flags. `--kind wasm` is the default and uses the
   browser namespace; `--kind bundle` presigns a Lore Bundle V1 key.
3. Browser `LMWB1` bundles use a sibling multi-repository namespace:
   `<prefix>/lore-mesh/v1/wasm-repos/<repo_id>/replicas/<replica_id>/bundles/<name>`.
   Lore Bundle V1 keeps `<prefix>/lore-mesh/v1/repos/...`, so `lo objectstore list/pull` (which
   verifies Bundle V1) never mixes with browser bundles. The publish unit remains one immutable
   bundle per `(repo_id, replica_id)`.
4. `bindings/web` adds `LocalRepo.publishBundle(url)` (PUT the verified export),
   `syncBundleFromUrl(url, options)` (GET, LMWB verify, then the ADR-017 sync/merge path) and
   `LocalRepo.importBundleFromUrl(url, options)` (GET + import into a new local repo). Only `http:`
   and `https:` URLs are accepted; error messages omit the URL; no credentials are stored in the page.
   `capabilities().presignedUrlSync` reports this path while `remoteSync` remains
   `UNSUPPORTED_NO_BROWSER_GATEWAY`.
5. Fix OSS/COS provider defaults to bucket-less service hosts with virtual-host addressing
   (`<bucket>.<region>.aliyuncs.com`, `<bucket>.cos.<region>.myqcloud.com`); R2/compatible remain
   path-style with explicit endpoints. This fixes duplicated bucket segments in both signed and
   presigned requests.
6. Presigned URLs are caller-supplied bearer capabilities: the adapter does not list buckets, discover
   "latest" bundles, refresh expired URLs or run background sync. Bucket CORS must allow `PUT`/`GET`
   (with preflight) from the page origin.

## Alternatives considered

- **Long-lived access keys in browser storage**: rejected; XSS persists full object-store access.
- **Presigned POST policies**: rejected for this iteration; presigned PUT is sufficient for bounded
  bundle uploads and simpler to verify.
- **Reusing the Lore Bundle V1 `/bundles/` namespace for LMWB**: rejected; `lo objectstore pull`
  verifies every listed object as Bundle V1, so mixing formats would break that contract.
- **Direct browser Lo Server gateway**: out of scope; Lo Server has no browser bundle endpoint yet.

## Consequences

- Offline workflow: device A `repo.publishBundle(presigned PUT url)`; later device B
  `peer.syncBundleFromUrl(presigned GET url)` or `LocalRepo.importBundleFromUrl(...)`.
- Credentials stay in the CLI/trusted signer; the browser only sees a time-limited URL.
- Bucket CORS and URL delivery are deployment responsibilities; real provider accounts remain
  unverified without credentials.
- Browser signature verification of actual provider responses is not possible in this sandbox; the
  request signing is locked to a deterministic reference vector and exercised through a local fake
  S3/CORS server.

## Verification

- `cargo test -p lo-remote-objectstore --offline` (11 unit + 7 integration tests: presign reference
  signature, path/virtual-host/prefix/session-token, expiry/method validation, OSS/COS host,
  wasm namespace isolation)
- `lo objectstore presign` + local fake S3 PUT/GET round trip (`cli-presign-e2e.log`)
- `node bindings/web/tests/browser.mjs` (`BROWSER_LOCAL_VCS PASS` with cross-origin presigned
  PUT/GET/import/sync in headless Chromium)
- `docs/phase-5/evidence/P5-07-WEB-OBJECTSTORE-URL-SYNC/`

## Supersession note (2026-12-31)

The limitation in Decision 6 that the browser never lists/discover latest, refreshes presigned
URLs or queues uploads is superseded by ADR-019. The namespace isolation, credential boundary and
presigned URL transport decisions remain in force; ADR-021 hardens their object-store boundaries.
