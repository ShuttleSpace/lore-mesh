# Bundle V1 — Import into an Existing Replica (Detailed Analysis)

- Status: **SCOPE-ADJUSTED — Option C approved (m01414)**. At pinned Lore commit `8359fdf770ec19e21feff82b3f6698fad0129aeb` identity-preserving import is BLOCKED (no public API); V0.1 bundle scope is export/inspect/verify/transfer only, with import-to-existing-replica exempt and clone deferred.
- Related: `P-1-06`, `FEAS-006`, `BND-001`, `ADR-004`, `bundle-format-spike.md`, `clone-api-decision.md`, `docs/phase-minus-1/api-inventory/api-gap-register.md` (GAP-01)

## 1. What “import into existing same-identity Replica” requires

The Phase -1 acceptance wording means importing a bundle into an already cloned Replica of the same repository such that, after import, the Replica has the bundle's repository identity, branch, revision identity, file tree/content and history semantics. Exact identity preservation is the hard part: it is not enough to copy files.

The prototype bundle (`lo-bundle-spike/1`, see `bundle-format-spike.md`) currently stores only:

- manifest: `bundle_format`, `repository_id`, `branch`, `revision`, `files[].path/size`, `identity_snapshot` (source public CLI dump + fixed Lore commit)
- data frames: 64 KiB max payload chunks of file bytes
- index: per-file size/SHA-256 and frame offsets/lengths/hashes
- footer: 76 bytes (`LOB1`, offsets/lengths, total size, SHA-256 of manifest+data+index)

It does **not** store Lore tree nodes, link nodes, revision DAG parents, author/signature records, fragment addresses, or the source repository's object graph. Therefore the prototype can validate and extract files, but cannot reconstruct a Lore revision byte-for-byte or verify that the imported revision equals the source revision.

## 2. Public API / CLI inventory at the pinned commit

Verified probes (see `api-probes.log`, `public-api-inventory.json`, `symbol-export-list.txt`):

- No `bundle` symbol or `import` command exists in the public C ABI/CLI inventory.
- `lore repository import --help` exits 2 with `error: unrecognized subcommand 'import'`.
- `lore clone --help` accepts `<url> [path]`; it has no bundle source/flag.
- `lore_repository_dump` is diagnostic dump, not an import or restore API.
- Public building blocks that do exist:
  - `lore_repository_create` / `lore_repository_clone` (URL clone only)
  - `lore_revision_tree_load`, `lore_revision_tree_add`, `lore_revision_tree_modify`, `lore_revision_tree_link_add`, `lore_revision_tree_commit`
  - `lore_revision_commit` for staged files
  - `lore_storage_put_file` / `lore_storage_get_file` (content-addressed file storage)
  - `lore_branch_push` / `lore_revision_graph_branch_push` (publish to remote)
  - `lore_revision_graph_branch_create` / `lore_revision_graph_branch_sync`
  - read/inspect APIs such as `lore_file_dump`, `lore_revision_info`, `lore_revision_history`
- None of these accepts a bundle, imports a revision hash, sets a pre-existing revision/Signature, or writes arbitrary private Store records. Revision/tree/commit hashes are produced by Lore from content, parent, metadata, author and time; the public API does not let a client choose/hash an imported revision to equal the source.

## 3. Why true identity-preserving import is BLOCKED

To preserve Repository/Branch/Revision identity without editing private Store files, an import must either:

1. write the source revision/tree/fragment objects and branch ref under their original hashes; or
2. call a public runtime API that performs bundle import/register with those objects.

Neither is available at the pinned commit. Writing `.lore`/Store files directly is forbidden by Phase -1 constraints. Re-hashing IDs or rewriting revision metadata would create a different revision identity and would not satisfy same-identity import. The bundle prototype also lacks the source object graph needed to reconstruct a revision even if a low-level store API existed.

## 4. Feasible alternatives (require explicit user/product decision before implementation)

### Option A — Materialize bundle files as a new revision (not identity-preserving)

Use only public APIs in an existing Replica: validate bundle (limits, paths, frame hashes, footer, optional repository_id check); require a clean working tree / explicit overwrite policy; materialize files into a staging area; call `lore revision_tree_*` or stage+commit to create a **new revision** on the target branch; push via `lore_branch_push` with normal CAS conflict handling; retry idempotently using a locally recorded bundle digest/provenance metadata key.

What is preserved: file bytes/tree content (and modes if mapped), target repository identity, branch name. What is **not** preserved: source revision hash/signature, original author/time/signature, original history DAG, source fragment identities. Concurrent branch updates surface as CAS conflicts; no silent overwrite. If product requirements say “restore the exact revision identity”, Option A does not meet them and would need a requirement/ADR change (e.g., “import creates a new revision with provenance metadata”).

### Option B — Wait for / obtain a public Lore bundle import API

Preferred for spec fidelity. The pinned commit has no such API; a later Lore version or a public API addition could expose bundle import/restore and preserve identity. Until then Bundle V1 import remains blocked rather than inventing private-store behavior.

### Option C — Scope adjustment: bundle is transfer/export only for V0.1

Approve scope adjustment dropping import-to-existing-replica (and keeping bundle clone deferred); V0.1 sync uses URL clone/push/pull. This clears FEAS-006/BND-001 only through an explicit user-approved adjustment, not by claiming PASS.

## 5. What is missing in the current bundle format for a future real V1

- History DAG/revision records: parents, author identity, timestamps, signatures, metadata, branch/ref history.
- Lore tree node objects and link rows (links referencing other repositories also need closure policy; a bundle without referenced repos is incomplete).
- File modes/symlinks, empty directories if Lore represents them, large-file fragment strategy beyond 64 KiB spike frames.
- Fragment/link closure graph and integrity binding to the source Lore commit/runtime version.
- Import protocol: preflight, target state validation (repository/branch/revision match), atomic staging/publish, idempotent retry key, CAS conflict behavior, partial failure recovery and garbage collection.
- Security: path traversal already rejected in prototype; also symlink escape, decompression/frame bombs, disk quota, hash verification before extraction, bundle authenticity/signature.

## 6. What evidence would be needed to change BLOCKED → PASS

- A public API/CLI at the pinned commit that accepts a bundle (or explicit approval of Option A/C with updated requirements and ADR), plus
- tests proving: import into an existing Replica; same repository/branch/revision identity if claimed; clean and dirty target behavior; CAS conflict; idempotent retry; interruption recovery; malformed bundle rejection; link/fragment closure; large-file handling; no private Store modifications.

## 7. Approved decision (m01414)

The user approved **Option C**: V0.1 bundle scope is export/inspect/verify/transfer only; identity-preserving import into an existing Replica is exempt from V0.1, and Bundle Clone remains DEFERRED. At the pinned Lore API, import remains technically BLOCKED with no public API; this is not claimed as implemented. No private Store implementation or fake identity rewrite is permitted. Option A/B remain future options only if scope changes later. Evidence: `bundle-capability.json`, this file, `../final/adr-index.md` ADR-004/ADR-008, `../final/phase-result.json` `approved_scope_adjustments`.
