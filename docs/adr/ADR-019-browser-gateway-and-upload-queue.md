# ADR-019: Browser Lo Server Gateway, Presigned Refresh and Page-Open Upload Queue

- Status: accepted (experimental)
- Date: 2026-12-31
- Owners / reviewers: Platform Lead / pending independent review
- Related requirements / tasks: P5-10-WEB-REAL-BROWSER-GATEWAY, ADR-016, ADR-017, ADR-018

## Context

The browser adapter could exchange `LMWB1` bundles only through explicit file transfer or
caller-supplied presigned URLs. ADR-017 and ADR-018 deliberately left `remoteSync` unsupported,
left bucket listing/latest discovery, token refresh and background upload unimplemented, and kept
the browser unable to use a configured Lo Server object-store gateway.

The target workflow is: while Lo Server or the LAN is unreachable, a browser replica can keep
working locally; when an authorized Lo Server is reachable, it can discover the newest bundle in a
replica namespace, obtain/refresh short-lived presigned URLs, and upload pending bundles without
placing long-lived object-store credentials in the page.

## Decision

1. `lo-server-core` exposes repository-scoped object-bundle gateway routes:

   - `GET /v1/repositories/{repo_id}/object-bundles/capabilities`
   - `GET /v1/repositories/{repo_id}/object-bundles/{replica_id}/latest`
   - `GET /v1/repositories/{repo_id}/object-bundles/{replica_id}/objects`
   - `POST /v1/repositories/{repo_id}/object-bundles/{replica_id}/presign`
   - `PUT|GET /v1/repositories/{repo_id}/object-bundles/{replica_id}/objects/{name}`

   All routes authenticate with the existing Lo Server bearer identity and repository
   read/write authorization. Uploads are validated as `LMWB1`, constrained by `max_body`, recorded
   in the audit log, and announced as `objectstore.bundle.uploaded` events. Responses carrying
   presigned URLs use `Cache-Control: no-store`; CORS exposes `etag`,
   `x-lore-mesh-content-sha256` and `retry-after`.

2. The object-store backend remains multi-repository: one bucket/prefix hosts many repositories,
   with browser bundles under
   `<prefix>/lore-mesh/v1/wasm-repos/<repo_id>/replicas/<replica_id>/bundles/<name>`. Latest
   discovery is intentionally scoped to one `(repo_id, replica_id)` namespace and selects the
   maximum provider `LastModified` with the key as a deterministic tie-breaker. A device that
   wants to consume another device's publication passes that publisher's `replica_id`; there is no
   implicit scan across all replicas.

3. `bindings/web/src/remote.js` adds `LoServerClient` and `BackgroundUploadQueue`:

   - uses `fetch` streaming rather than `EventSource` because the event stream requires an
     `Authorization: Bearer` header; parses SSE, resumes with `Last-Event-ID`, and reconnects after
     stream close;
   - requests presigned GET/PUT URLs from the gateway, refreshes once on HTTP 401/403, retries a
     failed presigned GET once after obtaining a fresh URL, and never automatically retries a
     presigned PUT whose transport outcome is unknown;
   - treats PUT network failure/timeout or HTTP 408/5xx as `UPLOAD_OUTCOME_UNKNOWN` rather than a
     safe retry, because the object may already exist;
   - persists only job metadata and bundle bytes in IndexedDB. Bearer tokens and presigned URLs are
     never persisted. When the page is open, the queue drains serially, starts automatically,
     retries retryable failures with exponential backoff, and wakes on `online`/visibility events.
     On an unknown outcome it first tries an authorized gateway download and SHA-256 comparison; a
     match completes the job, otherwise the job is marked `blocked` for explicit handling.

4. `LocalRepo` adds `publishToServer`, `syncFromServer` and `importFromServer`. The capability
   contract reflects the implemented path: `remoteSync = 'lo-server-object-bundle-gateway'`,
   `objectStoreGateway = true`, `bucketLatestDiscovery = true`,
   `presignedUrlRefresh = true`, `backgroundUpload = 'indexeddb-in-page-queue'`,
   and `backgroundUploadRequiresOpenPage = true`. `backgroundExecution` remains `false`.

5. Browser Background Sync is not implemented. A Service Worker can be restarted without a page,
   but the current workflow obtains short-lived presigned URLs through an in-page bearer token;
   persisting the token or presigned URL would violate the credential boundary, and there is no
   cookie/refresh-token session design yet.

## Alternatives considered

- **`EventSource` for SSE**: rejected because it cannot attach the required `Authorization`
  header; fetch streaming with an explicit parser is necessary for authenticated Bearer access.
- **Persisting the bearer token or presigned URLs in the queue**: rejected because IndexedDB is
  readable by any successful script on the origin and presigned URLs are bearer capabilities.
- **Automatic PUT retry after timeout/disconnect**: rejected because an upload may have committed;
  reconciliation against the stored SHA-256 is safer than blind retry.
- **Cross-replica latest scan**: rejected for this iteration because replicas are publication
  namespaces and a repository-wide "latest" would hide which device produced a bundle and weaken
  the explicit peer boundary. A future index object can be added without changing the bundle key
  layout.
- **Background Sync via Service Worker now**: rejected pending a secure session-cookie or
  refresh-token design; only Chromium exposes the API, so it would also be non-portable.

## Consequences

- A browser can sync through a configured Lo Server gateway or through gateway-issued presigned
  URLs while keeping long-lived object-store credentials on the server/CLI side.
- The queue survives page reloads and network loss only while the page is open; closing the page
  stops automatic execution. To support closed-page upload, use an HttpOnly SameSite session
  cookie and Service Worker/Background Sync (Chromium-only), or a native/desktop worker that holds
  its own authorized transport.
- Gateway-mediated uploads are bounded by Lo Server `max_body` (8 MiB by default). Presigned PUT
  avoids that server body limit, but the browser currently builds the complete `LMWB1` bundle in
  memory; streaming, multipart and resumable uploads remain future work.
- Presigned browser PUTs do not attach the optional S3 SHA-256 metadata because the current
  presigned URL signs only the host header. Integrity is enforced by the `LMWB1` manifest and
  every-object hash check before import/sync; gateway-mediated uploads do attach the metadata.
- Real AWS S3, Cloudflare R2, Alibaba OSS and Tencent COS accounts remain unverified; the proof is
  local RustFS plus fake S3 and real browser engines.

## Verification

- `docs/phase-5/evidence/P5-10-WEB-REAL-BROWSER-GATEWAY/README.md`
- `docs/phase-5/evidence/P5-10-WEB-REAL-BROWSER-GATEWAY/test-cases.md`
- `bindings/web/tests/remote_unit.mjs`
- `bindings/web/tests/orbstack_scenario.js`
- `tests/platform/web/run_orbstack_web_e2e.mjs`
