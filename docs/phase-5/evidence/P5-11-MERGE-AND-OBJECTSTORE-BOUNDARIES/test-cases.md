# P5-11 Test Cases: Merge Policy and Object-Store Boundaries

- Recorded: 2026-12-31
- Scope: P5-11-MERGE-AND-OBJECTSTORE-BOUNDARIES
- Result legend: `PASS` = executed with non-empty evidence; `DEFERRED` = requires external
  provider/hardware or a product decision.
- Work-package status remains `REVIEW`.

## Merge Cases

| ID | Assertions | Result / evidence |
| --- | --- | --- |
| MERGE-001 | Non-overlapping line edits from two branches merge cleanly; identical edits merge; CRLF endings are preserved; adjacent single-line replacements from opposite sides merge. | PASS / `wasm-tests.log`, `browser-wasm.log` |
| MERGE-002 | Overlapping edits and differing insertions at the same position fail closed with structured conflict metadata; no worktree mutation occurs on failure. | PASS / `wasm-tests.log`, `browser-wasm.log` |
| MERGE-003 | Binary/NUL/invalid UTF-8 fail as `binary`; files over 16 MiB, 100,000 lines or 2,048 edit distance fail as `limit`; deletion-vs-modification remains conflict. | PASS / `wasm-tests.log` |
| MERGE-004 | Local `merge` and `syncBundle` attempt safe automatic text merge; explicit `resolutions` override the automatic result. | PASS / `wasm-tests.log`, `browser-wasm.log` |

## Object-Store Boundary Cases

| ID | Assertions | Result / evidence |
| --- | --- | --- |
| OS-BOUND-001 | `ListObjectsV2` requests the bucket path, follows `NextContinuationToken` over 1,000 objects, and parses `LastModified`; path-style and virtual-host modes are covered. | PASS / `objectstore-tests.log` |
| OS-BOUND-002 | `403 RequestTimeTooSkewed` with a server date within seven days adjusts the request timestamp and retries once; outside-bound/invalid dates do not silently alter signing. | PASS / `objectstore-tests.log` |
| OS-BOUND-003 | GET/HEAD transport failures retry once; PUT transport failure is attempted only once to preserve uncertain-write semantics. | PASS / `objectstore-tests.log` |
| OS-BOUND-004 | `endpoint` is used for server requests while `presign_endpoint` is used for browser URLs without leaking the internal host; key prefix/path-style remain consistent. | PASS / `objectstore-tests.log`, `server-gateway-tests.log` |
| OS-BOUND-005 | Repository/replica/name segments reject `.`/`..`, slashes, empty values, overlong names and surrounding whitespace before any key/signature is built. | PASS / `objectstore-tests.log` |
| OS-BOUND-006 | One bucket/prefix isolates multiple repositories and isolates `wasm-repos` from `repos`; latest selects the newest object within the requested replica and uses deterministic key tie-breaking. | PASS / `objectstore-tests.log` |
| OS-BOUND-007 | Gateway uses strict repository authorization, `LMWB1` magic validation, public presign URLs, no-store responses, audit and SSE upload events. | PASS / `server-gateway-tests.log`, `browser-wasm.log` |

## Gates

| ID | Assertions | Result / evidence |
| --- | --- | --- |
| GATE-001 | `check_arch.py`, `lo-dev check`, `lo-dev test`, `lo-dev test-conformance`, evidence schema and WP validation pass. | PASS / logs in this directory |

## Deferred

| ID | Case | Reason / follow-up |
| --- | --- | --- |
| DEF-MERGE-001 | Conflict-marker files, AST-aware merge, rename/copy detection, binary asset-group merge. | Product policy and parser scope are not defined; current behavior deliberately fails closed for explicit resolution. |
| DEF-OS-001 | Real AWS/R2/OSS/COS TLS, CORS, clock skew and quirks. | No authorized cloud credentials supplied; local RustFS/fake S3 only. |
| DEF-OS-002 | Multipart/streaming uploads for very large bundles. | Current browser bundle export and gateway/presigned uploads are memory-buffered and bounded by body/provider limits. |
