# ADR-017: Browser WASM Merge and Bundle-Based Multi-Device Sync

- Status: accepted (experimental)
- Date: 2026-12-30
- Owners / reviewers: Platform Lead / Architecture Owner
- Related requirements / tasks: P5-06-WEB-VERSIONING-SYNC, ADR-009, ADR-015, ADR-016

## Context

The browser local VCS (`lo-wasm` + `bindings/web`) only supported linear commits, branch creation and
checkout, and whole-repository bundle import into a *new* repository. It had no merge, no branch
deletion, no guard against checkout overwriting uncommitted work, and no way for two devices holding
the same repository to reconcile diverged histories. `importBundle` regenerated `repo_id` by default
and OPFS was keyed by `repo_id`, so two local replicas of one repository could neither be identified
as the same repository nor coexist in one origin.

Phase 3 kept Browser WASM local VCS Experimental and left remote sync unverified. ADR-016 defines
object storage as a multi-repository peer for Lore Bundle V1 artifacts; the browser adapter uses its
own `LMWB1` bundle format and has no browser gateway to Lo Server or direct object-storage access.

## Decision

1. Extend `lo-wasm` commits with an optional `second_parent` (merge commits). Linear commits keep the
   exact same serialized `CommitBody` (the field is skipped when `None`), so existing commit IDs and
   `loremesh-wasm-bundle-v1` bundles remain valid.
2. Add `merge_core(state, rev, message, author, timestamp, resolutions_json)` with:
   - fast-forward when the current tip is an ancestor of the target;
   - lowest-common-ancestor three-way file-level merge otherwise;
   - fail-closed conflicts (`merge conflict: <paths>`) with explicit per-path resolutions
     (content hash or `null` deletion), validated so resolutions for non-conflicting paths are rejected;
   - uncommitted-work guard: merge and branch switch refuse to overwrite a dirty worktree;
     checkout of the current branch is a no-op and preserves local edits.
3. Add `delete_branch_core` (refuses the current branch and missing branches) and make `log_core`
   traverse the full merge DAG (both parents), newest first.
4. Add `import_bundle_state_core(local, incoming, ...)` for same-repository bundle sync:
   - require matching `repo_id` and a clean worktree;
   - union commits (fail on content/id mismatch);
   - reconcile all branches: add missing, fast-forward behind tips, keep ahead tips, three-way merge
     the current branch when diverged, and report other diverged branches (`name`, `local_tip`,
     `remote_tip`) without rewriting them;
   - return a structured `{state, report}` (`up_to_date | fast_forward | merged`, imported count,
     added/fast-forwarded/diverged branches).
5. In `bindings/web`, `LocalRepo` gains `merge`, `deleteBranch`, `syncBundle`, `syncFromFile`, explicit
   resolution preparation, worktree materialization and dirty-worktree guards. `importBundle` preserves
   the bundle's `repo_id` by default (`repoId` / `preserveRepoId: false` opt out).
6. OPFS object/worktree directories are keyed by a per-origin `store_id` in IndexedDB metadata
   (falling back to `repo_id` for existing records), while `repo_id` remains the logical repository
   identity shared by replicas.
7. Keep `capabilities().remoteSync = 'UNSUPPORTED_NO_BROWSER_GATEWAY'`. Add `bundleSync: true` to
   report the actually implemented offline path; do not claim Lo Server or object-storage gateway sync.

## Alternatives considered

- **Line-level conflict markers in the worktree**: rejected for now; it needs a parser-aware merge and
  a staging model for unresolved files. Explicit whole-file resolution is safe, deterministic and
  sufficient for the Experimental adapter.
- **Auto-merging non-current branches during sync**: rejected; it would create history on branches the
  user is not working on. Those branches are reported in `diverged_branches` for explicit checkout/merge.
- **Direct browser access to S3/R2/OSS/COS**: rejected for this iteration because long-lived provider
  credentials in a browser, bucket CORS and SigV4 in WASM are a separate security/transport decision.
- **Namespace OPFS by `repo_id`**: rejected; it blocks multiple local replicas of the same logical
  repository and makes same-origin peer simulation impossible.

## Consequences

- Offline multi-device workflow: export `.lmb` on device A, deliver bytes however available (file,
  object-storage upload/download, etc.), `syncBundle` on device B, export back when convenient.
- Existing bundles/states remain readable; new merge commits carry `second_parent` and merge DAGs
  are visible in `log()`.
- Conflicts are detected before any state/worktree mutation and require explicit resolution; non-current
  branch divergence is visible in the sync report rather than silently discarded.
- The adapter is still Lore-free and Experimental: no line-level merge, no Lore compatibility, no
  browser Lo Server/object-store transport.

## Verification

- `cargo test -p lo-wasm --offline` (7 unit tests: merge/FF/conflicts/resolution, dirty guards,
  branch delete, DAG log, sync merge/FF/branch add/identity/dirty rejection)
- `CARGO_NET_OFFLINE=true python3 tools/wasm/build_wasm.py`
- `node bindings/web/tests/host_bridge.mjs`
- `node bindings/web/tests/browser.mjs` (`BROWSER_LOCAL_VCS PASS`, including `SYNC_PASS`)
- `docs/phase-5/evidence/P5-06-WEB-VERSIONING-SYNC/`

## Supersession note (2026-12-31)

Decision 7's `remoteSync` status and the file-level-only merge explanation are extended by
ADR-019 (browser gateway/queue) and ADR-020 (safe line-oriented text merge). The original
file-level safety and explicit conflict-resolution contract remain in force.
