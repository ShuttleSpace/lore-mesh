# P5-11 Merge and Object-Store Boundary Evidence

- Recorded: 2026-12-31
- Scope: safe line-oriented browser merge, S3-compatible list/pagination/clock/retry boundaries,
  internal/public endpoint separation and namespace validation.
- Status: `REVIEW`; independent verification is still required before promotion to `PASSED`.

## Implemented Boundaries

### Merge

`lo-wasm` exposes `merge_plan`, `sync_merge_plan` and `merge_text`. `LocalRepo.merge` and
`syncBundle` automatically merge safe three-way UTF-8 text edits while retaining explicit
resolution precedence and fail-closed behavior for:

- overlapping hunks and ambiguous same-position insertions;
- binary, NUL or invalid UTF-8 content;
- deletion-vs-modification, directory/link conflicts and rename cases;
- files over 16 MiB, more than 100,000 lines, or edit distance over 2,048.

Non-overlapping edits, identical edits, CRLF preservation and adjacent single-line replacements
merge cleanly. No conflict-marker files are written.

### Object-store peer

`lo-remote-objectstore` now covers:

- `ListObjectsV2` continuation-token pagination beyond 1,000 objects;
- `LastModified` parsing and deterministic latest selection inside a
  `(repo_id, replica_id)` namespace;
- `403 RequestTimeTooSkewed` clock-offset correction (within seven days) with one retry;
- one transport retry for GET/HEAD, no automatic retry for PUT;
- separate internal `endpoint` and browser-facing `presign_endpoint`;
- strict 1..200 ASCII segment validation with no traversal or surrounding whitespace;
- distinct `wasm-repos` and Lore Bundle V1 `repos` namespaces under a multi-repository
  bucket/prefix.

See `docs/adr/ADR-020-browser-line-merge-policy.md` and
`docs/adr/ADR-021-objectstore-boundary-hardening.md`.

## Evidence

- `wasm-tests.log`: `cargo test -p lo-wasm --offline`
- `objectstore-tests.log`: `cargo test -p lo-remote-objectstore --offline`
- `server-gateway-tests.log`: targeted gateway conformance
- `browser-wasm.log`: browser local VCS `write/read/merge/worker/sync` regression
- repository gates under this directory

## Limits

- Merge is line-oriented, not AST/parser-aware; rename/copy detection and binary asset-group
  merge policy remain deferred.
- Real cloud provider behavior (AWS S3, Cloudflare R2, Alibaba OSS, Tencent COS) remains unverified
  without credentials; local RustFS and fake S3 are the tested targets.
- Large browser bundles are memory-buffered; streaming/multipart/resumable transport is deferred.
- The browser presigned PUT does not attach optional S3 SHA-256 metadata under the current
  host-only signature; `LMWB1` manifest/object hashes remain authoritative.

## Addendum 2026-12-31 — P5-12 superseding coverage

Added by implementation agent Codex; independent reviewer: pending.

The merged evidence for streaming OPFS export, S3 multipart/resumable uploads, a mutable
repository index with ETag CAS + fencing lease, bounded real-disk browser tests and native storage
usage metadata is recorded in `../P5-12-WEB-BACKGROUND-SYNC-MULTIPART-STORAGE/README.md`
(`bounded-storage-result.json`, `objectstore-tests.log`, `server-conformance.log`, `cli-tests.log`).
The original P5-11 limits and results above remain unchanged; real cloud providers, full
browser-process background wakeup and physical devices remain unverified.
