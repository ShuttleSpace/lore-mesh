# P5-12 Test Cases: Background Sync, Multipart, Index Leases and Storage Usage

- Recorded: 2026-12-31
- Scope: P5-12-WEB-BACKGROUND-SYNC-MULTIPART-STORAGE
- Result legend: `PASS` = executed with non-empty machine evidence; `DEFERRED` = requires an
  external provider, browser capability or final physical-device pass.
- Work-package status remains `REVIEW`; these cases do not self-promote the task to `PASSED`.

## Background Sync

| ID | Assertions | Result / evidence |
| --- | --- | --- |
| BG-001 | Browser session endpoint requires an allowed Origin and bearer identity, returns HttpOnly/Secure/SameSite=None cookie, enforces `x-lore-mesh-session: 1` for writes, and supports query/revocation. | PASS / `server-conformance.log`, `run.log` |
| BG-002 | Chrome creates a durable background queue job while its page is open; after closing the application page target, the Service Worker sync event uploads the bundle, removes the job, and updates the repository index. | PASS / `chrome-result.json` (`background_closed_page`), `browser-results.json` |
| BG-003 | Firefox reports `background-sync-unsupported` and uses the page-open queue rather than claiming closed-page execution. | PASS as fallback / `firefox-result.json` |
| BG-004 | Real Safari reports `browser-session-cookie-unavailable` (`UNAUTHENTICATED` for the cross-site session probe) and uses the page-open queue; SafariDriver is unavailable because remote automation is disabled. | PASS as fallback / `safari-result.json`, `run.log` |
| BG-005 | Browser capability detection reflects `SyncManager` availability and does not promise closed-page execution on unsupported engines. | PASS / `orbstack_scenario.js`, `*-result.json` |

## Streaming, Multipart and Resume

| ID | Assertions | Result / evidence |
| --- | --- | --- |
| MP-001 | OPFS streaming export emits a valid LMWB1 bundle with incremental SHA-256 and does not require a full in-memory chunk array. | PASS / `browser-wasm.log`, `remote-client-tests.log` |
| MP-002 | Multipart upload of a 180 KiB repository payload with 64 KiB parts uses at least 3 parts, finishes with matching SHA-256, and updates the mutable index. | PASS / all `*-result.json` |
| MP-003 | Resume lists already uploaded parts, skips them, refreshes an expired part URL once, and completes; an interrupted bucket upload can be resumed from persisted part state. | PASS / `remote-client-tests.log`, `objectstore-tests.log` |
| MP-004 | Repeated multipart completion after `NoSuchUpload` reconciles the existing bundle by SHA-256 instead of duplicating uploads or blindly retrying. | PASS / all `*-result.json`, `server-conformance.log` |
| MP-005 | An ambiguous part PUT lists parts to reconcile; confirmed-absent parts can be retried, unknown outcomes remain resumable/blocked according to the queue policy. | PASS / `remote-client-tests.log`, `server-conformance.log` |
| MP-006 | S3 peer supports Create/UploadPart/ListParts/Complete/Abort and rejects namespace mismatch, invalid part numbers and non-contiguous completion. | PASS / `objectstore-tests.log` |

## Mutable Index and Leases

| ID | Assertions | Result / evidence |
| --- | --- | --- |
| IDX-001 | Index writes use ETag `If-Match` / `If-None-Match: *`; stale or duplicate create loses CAS and cannot overwrite a concurrent update. | PASS / `objectstore-tests.log` |
| IDX-002 | Lease acquire/renew/release works; a second active owner is rejected; expired/released lease takeover increments the fencing token; stale owners fail update/renew. | PASS / `objectstore-tests.log`, `server-conformance.log`, `*-result.json` |
| IDX-003 | Cross-replica latest prefers the mutable index; when absent it falls back to listing replica bundle namespaces with deterministic ordering. | PASS / `objectstore-tests.log`, `server-conformance.log`, `*-result.json` |
| IDX-004 | Index entries are validated to remain inside `(repo_id, replica_id, name)` namespace and cannot point to traversal keys. | PASS / `objectstore-tests.log`, `server-conformance.log` |
| IDX-005 | Browser and CLI upload paths continue updating per-replica latest and preserve immutable bundle bytes. | PASS / `*-result.json`, `server-conformance.log` |

## Bounded Real-Disk Storage Tests

| ID | Assertions | Result / evidence |
| --- | --- | --- |
| DISK-001 | Disposable Chrome profile has a hard 64 MiB bound; measured profile is below the bound and removed after the test. | PASS / `bounded-storage-result.json` (`profile_bytes=3,362,683`, `profile_removed=true`) |
| DISK-002 | With CDP origin quota override 2 MiB, a streamed OPFS write triggers real `QuotaExceededError`, normalizes to `STORAGE_QUOTA_EXCEEDED`, aborts with zero partial bytes, and attempts no more than 8 MiB. | PASS / `bounded-storage-result.json` |
| DISK-003 | A disposable private/incognito browser context is isolated from normal repository metadata and leaves no private data after disposal. | PASS / `bounded-storage-result.json` (`isolation`) |
| DISK-004 | `Storage.clearDataForOrigin` removes repository metadata, OPFS repositories, staged uploads, and queued jobs; reopening fails cleanly. | PASS / `bounded-storage-result.json` (`eviction`) |
| DISK-005 | Two tabs race one queued upload through IndexedDB claims; exactly one server upload occurs, tab B skips, and the queue is empty afterward. | PASS / `bounded-storage-result.json` (`multi_tab`) |

## Local Storage Usage

| ID | Assertions | Result / evidence |
| --- | --- | --- |
| USG-001 | `lo storage [path]` reports logical `.lore`, worktree and control-state files/bytes and matches the schema. | PASS / `cli-tests.log` |
| USG-002 | Shared `LO_STATE_DIR` is reported with `included_in_total=false` and is not attributed to one repository. | PASS / `cli-tests.log` |
| USG-003 | Per-repository state is included; explicit `--db` / `LO_STATE_DB` is `scope=custom` and included. | PASS / `cli-tests.log` |
| USG-004 | Usage result is persisted as repository aggregate `metadata.storage_usage` with an advancing aggregate version. | PASS / `cli-tests.log`, `docs/phase-1/evidence/P1-04/json-schema-report.json` |
| USG-005 | Browser `LocalRepo.storageUsage()` reports OPFS/worktree/metadata logical bytes and updates repository metadata. | PASS / `bounded-storage-result.json` (`metadata_has_usage=true`) |

## Required Gates

| ID | Assertions | Result / evidence |
| --- | --- | --- |
| GATE-001 | `check_arch.py`, `lo-dev check`, `lo-dev test`, `lo-dev test-conformance`, evidence schema and work-package validation pass. | PASS / logs in this directory |

## Deferred and External Validation

| ID | Case | Why not run here | Follow-up |
| --- | --- | --- | --- |
| DEF-001 | Background Sync after the entire browser process exits or OS reboot. | CDP verifies page-target closure while the browser process/worker remains alive; OS-level wakeup scheduling is outside this harness. | Test with an uninstrumented Chromium profile and host-level restart, or ship a native/desktop background worker. |
| DEF-002 | Firefox/Safari closed-page background execution. | Firefox has no `SyncManager`; Safari real-app cross-site cookie probe returned `UNAUTHENTICATED` and SafariDriver automation is disabled. | Product decision: native background worker or browser-specific architecture; retain honest page-open fallback until then. |
| DEF-003 | Real AWS S3, Cloudflare R2, Alibaba OSS, Tencent COS behavior. | No authorized provider credentials/endpoints supplied. | Use minimal-permission temporary test buckets to verify conditional PUT, multipart, CORS, TLS, presign and clock skew, then revoke. |
| DEF-004 | OS-pressure eviction and storage partitioning. | Bounded origin `clearDataForOrigin` and incognito isolation were tested; filling host disk or OS pressure is intentionally out of bounds. | Use a disposable VM/disk image with a fixed small volume if OS-pressure eviction is required. |
| DEF-005 | Physical iOS/OHOS devices. | No physical devices; user requested deferring physical-device validation to the final pass. Android can use ADB. | Run final physical-device pass with ADB/device builds after web/object-store work stabilizes. |
