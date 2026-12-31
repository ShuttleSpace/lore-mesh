# ADR-022: Browser Background Sync, Multipart Transport, Repository Index Leases and Storage Usage

- Status: accepted (experimental)
- Date: 2026-12-31
- Owners / reviewers: Platform Lead / pending independent review
- Related requirements / tasks: P5-12-WEB-BACKGROUND-SYNC-MULTIPART-STORAGE, ADR-016, ADR-018, ADR-019, ADR-020, ADR-021

## Context

ADR-019 established the browser object-bundle gateway and page-open IndexedDB queue, but
deliberately left closed-page background sync, streaming/multipart/resumable uploads and a
repository-wide mutable index unimplemented. ADR-021 also limited latest discovery to one replica
namespace because concurrent publishers could clobber a mutable index.

The product now needs:

- uploads queued while Lo Server / LAN is unreachable to continue after a Chromium application page
  is closed, without persisting bearer tokens or presigned URLs;
- large browser repositories to export incrementally and upload in verified resumable multipart
  parts;
- a repository-level discovery surface that can see publications from different replicas without
  losing updates;
- a local storage-usage measurement usable by external tooling and persisted as repository
  metadata;
- real, bounded disk tests for quota, private contexts, eviction and multi-tab races instead of
  simulated quota errors only.

## Decision

1. **HttpOnly browser session + Chromium Service Worker Background Sync.**
   `POST /v1/browser-sessions` authenticates the existing bearer identity, requires an explicit
   CORS origin allowlist match, creates a persisted random session token and returns an
   `HttpOnly; Secure; SameSite=None` cookie. Browser-session writes require
   `x-lore-mesh-session: 1`; GET/list parts remain read-only. `GET/DELETE
   /v1/browser-sessions/current` query or revoke the session. The client stores only queue job
   metadata/bytes plus a background configuration referencing its queue DB; it never stores the
   bearer token or a presigned URL.

   `enableBackgroundSync()` first proves that a cookie-authenticated session request works, then
   registers the ES-module Service Worker for Chromium. The worker drains the queue with the
   cookie and re-registers/retries through the `sync` event. Capabilities report the real API
   availability: Chromium gets `service-worker-background-sync-or-indexeddb-queue`; browsers
   without `SyncManager` report `indexeddb-queue-page-open` and an explicit runtime fallback reason.

2. **Bounded streaming export and S3 multipart/resumable uploads.**
   `LocalRepo.exportBundleStream()` reads OPFS objects in bounded chunks and computes incremental
   SHA-256. Staged bundle bytes live in a separate `loremesh-uploads` OPFS root (or memory only
   when OPFS is unavailable). `LoServerClient.uploadMultipartSource()` starts an S3 multipart
   upload, requests per-part presigned PUT URLs, uploads only missing parts, persists part
   etags/sizes in IndexedDB, refreshes a rejected presigned part once, lists parts to reconcile
   ambiguous part responses, and completes only contiguous parts 1..N.

   `lo-remote-objectstore` exposes S3 `CreateMultipartUpload`, `UploadPart`, `ListParts`,
   `CompleteMultipartUpload` and `AbortMultipartUpload`; completion verifies the stored
   `lore-mesh-content-sha256` metadata and size. The gateway records only immutable bundle objects
   as the data source; repeated completion with `NoSuchUpload` reconciles an already-completed
   object by SHA-256 instead of silently duplicating or retrying blindly.

3. **Mutable repository index with ETag CAS and fencing lease.**
   A bucket/prefix remains multi-repository. For browser bundles, each
   `<prefix>/lore-mesh/v1/wasm-repos/<repo_id>/` namespace has:

   - `index.json`: `RepoIndex` schema v1 mapping each replica to its latest immutable bundle
     key, size, optional SHA-256 and timestamp, guarded by ETag `If-Match` /
     `If-None-Match: *` compare-and-swap;
   - `lease.json`: `IndexLease` schema v1 with owner, monotonically increasing fencing token,
     acquire/renew/expiry/release timestamps, guarded by ETag CAS.

   Publishers acquire/renew a lease (default 30 s, bounded 5 min), update the index with CAS
   retries, and release it. Expired/released leases can be taken over with the next fencing token;
   stale owners are rejected. Immutable bundle objects remain authoritative and
   `latest_wasm_bundle_across_replicas` falls back to listing replica namespaces when the index is
   absent. Per-replica latest continues to use provider `LastModified` for compatibility.

4. **Storage usage is a measured metadata attribute, not an estimate.**
   `lo storage [path]` measures logical file bytes for `.lore`, worktree (excluding `.lore`) and
   per-repository Lo control state, then persists the result under repository aggregate
   `storage_usage` using CAS. A shared `LO_STATE_DIR` is reported separately with
   `included_in_total=false` because bytes cannot be attributed to one repository; explicit
   `--db` / `LO_STATE_DB` is `scope=custom` and included. Browser
   `LocalRepo.storageUsage()` reports OPFS objects/worktree plus UTF-8 metadata bytes and writes
   `metadata.storage_usage` without conflating browser `navigator.storage.estimate()` with
   repository attribution.

5. **Real-disk testing is bounded and disposable.**
   The quota/isolation/eviction race test launches a fresh Chrome profile, enforces a 64 MiB
   profile limit, overrides origin quota to 2 MiB via CDP, caps quota probing at 8 MiB, uses a
   disposable incognito browser context for private-context isolation, and calls
   `Storage.clearDataForOrigin` for eviction. It asserts real `QuotaExceededError` normalization,
   no partial bytes, clean repository failure after eviction, and exactly one upload under two-tab
   queue contention. The temporary profile is removed and its measured size is recorded.

## Alternatives considered

- **Persist bearer/presigned capabilities for a service worker**: rejected because IndexedDB and
  browser storage are readable by any script on the origin; an HttpOnly cookie keeps the
  background credential out of page script.
- **Assume Background Sync everywhere**: rejected because Firefox has no `SyncManager` and Safari
  did not provide a usable cross-site HttpOnly cookie in the tested real app. A page-open queue is
  the honest fallback.
- **Cross-replica listing only**: rejected for product discovery because it cannot identify the
  newest publication across replicas efficiently or deterministically. A CAS-guarded index plus
  lease is bounded and keeps immutable objects as recovery source.
- **Single large presigned PUT**: rejected for large repositories because it forces full-bundle
  memory buffering and loses progress on interruption. Multipart part state is persisted and
  reconciled.
- **True filesystem quota exhaustion in CI**: rejected because it risks host disk health and is
  non-hermetic. CDP quota override plus a hard profile cap exercises the real browser quota path
  without filling the host.

## Consequences

- Chromium can continue queued uploads after the application page target closes; Firefox/Safari
  retain the page-open queue and report that limitation. The proof uses CDP
  `ServiceWorker.dispatchSyncEvent` after closing the page target, not a browser-process-exit
  wakeup test.
- Mutation is limited to mutable index/lease objects; immutable bundle bytes are never modified.
  S3-compatible providers must honor conditional PUT semantics for the index/lease; RustFS/fake S3
  are verified, while real cloud provider behavior remains a deployment validation item.
- Multipart part sizes default to 5 MiB and are bounded to 5 GiB per part / 10,000 parts; JSON
  gateway control requests remain bounded by Lo Server `max_body`.
- Storage usage is logical file bytes, not allocated block usage. Shared state cannot be
  attributed to one repository; explicit database overrides are included as custom state.
- The P5-12 work package remains `REVIEW` until independent verification; no claim is made for
  AWS/R2/OSS/COS, Safari/Firefox background execution, full browser-process wakeup, or physical
  iOS/OHOS devices.

## Verification

- `cargo test -p lo-remote-objectstore --offline`
- `cargo test -p lo-server-core --offline`
- `cargo test -p lo-cli --offline`
- `python tests/cli/run_cli_tests.py`
- `node bindings/web/tests/{browser,remote_unit,host_bridge}.mjs`
- `node bindings/web/tests/bounded_storage.mjs`
- `tests/platform/web/run_orbstack_web_e2e.mjs` with Chrome, Firefox and Safari evidence
- `docs/phase-5/evidence/P5-12-WEB-BACKGROUND-SYNC-MULTIPART-STORAGE/`
