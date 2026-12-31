# ADR-021: Object-Store Peer Boundary Hardening

- Status: accepted (experimental)
- Date: 2026-12-31
- Owners / reviewers: Platform Lead / pending independent review
- Related requirements / tasks: P5-11-MERGE-AND-OBJECTSTORE-BOUNDARIES, ADR-016, ADR-018

## Context

ADR-016 established a multi-repository object-storage peer with immutable bundle objects and
per-replica namespaces. Real S3-compatible behavior exposed boundary cases that a small fake
server did not: `ListObjectsV2` pagination, clock-skew rejection, transport retries, different
internal and browser-facing endpoints, and path/name validation.

## Decision

1. **Granularity stays explicit.** A bucket plus prefix is multi-repository; each repository owns a
   namespace and each replica owns a sub-namespace. The publish unit is one immutable verified
   bundle object per `(repo_id, replica_id, name)`. Browser `LMWB1` bundles live under
   `wasm-repos/...` and Lore Bundle V1 under `repos/...` so CLI verification never mixes formats.
2. **Listing is complete and prefix-scoped.** `ListObjectsV2` follows `NextContinuationToken` until
   `IsTruncated` is false, passes continuation tokens as query parameters, and keeps the request at
   the bucket path for path-style endpoints. Latest discovery selects provider
   `LastModified` with a deterministic key tie-breaker inside the requested replica namespace.
3. **Signing and transport endpoints are separated.** `endpoint` is used by the server/CLI for
   object-store requests; optional `presign_endpoint` is used only when generating browser-facing
   URLs, while preserving path/virtual-host and key-prefix semantics.
4. **Clock skew is corrected conservatively.** On `403 RequestTimeTooSkewed`, the client reads the
   server `x-amz-date` or `Date` header, applies an offset only when within seven days, persists it
   in the client instance, and retries the request once. A second skew failure is returned.
5. **Retry rules preserve uncertain writes.** GET/HEAD transport failures retry once; PUT transport
   failures are never automatically retried because the write may have succeeded. Presigned GET
   retries once with a fresh URL; presigned PUT surfaces `UPLOAD_OUTCOME_UNKNOWN`.
6. **Segments fail closed.** Repository, replica and bundle-name segments must be 1..200 ASCII
   alphanumerics/`-`/`_`/`.` with no surrounding whitespace, no `.`/`..`, and no `/`. This applies
   before both signed and presigned object keys are constructed.
7. **Presigned uploads remain content-verified.** Gateway-mediated uploads record
   `x-amz-meta-lore-mesh-content-sha256`; direct browser presigned PUTs cannot attach that metadata
   under the current host-only signature. The bundle's manifest and every-object hash verification
   remain the authoritative integrity check, and the gateway computes a hash on download.

## Alternatives considered

- **A mutable `latest` index object**: rejected because concurrent publishers could clobber it and
  it adds coordination; listing ordered by `LastModified` is sufficient within a replica.
- **Automatic PUT retry**: rejected because it can overwrite a concurrently published object or
  create ambiguous audit/event state.
- **Require SHA metadata on presigned objects**: rejected because the current presigned URL signs
  only the host header; adding unsigned `x-amz-*` headers is not portable across providers. The
  verified bundle format already covers the integrity boundary.
- **Retry all transport failures**: rejected because only safe reads have a clear idempotent retry
  contract; writes require reconciliation.

## Consequences

- Buckets with more than 1,000 objects and clients with modest clock offsets work without changing
  the bundle layout.
- Ambiguous writes are visible to callers/queues instead of being silently duplicated.
- Provider-specific quirks beyond the tested RustFS/fake S3 path (for example unusual
  `LastModified` formatting or presign CORS behavior) remain to be validated with real accounts.
- Browser presigned uploads are memory-buffered and do not set S3 metadata; this is documented as
  an integrity/transport limitation rather than hidden.

## Verification

- `cargo test -p lo-remote-objectstore --offline`
- `cargo test -p lo-server-core --test server_conformance objectstore_gateway --offline`
- `docs/phase-5/evidence/P5-10-WEB-REAL-BROWSER-GATEWAY/test-cases.md`
