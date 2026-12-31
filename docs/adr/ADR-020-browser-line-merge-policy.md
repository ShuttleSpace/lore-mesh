# ADR-020: Safe Browser Line-Oriented Text Merge Policy

- Status: accepted (experimental)
- Date: 2026-12-31
- Owners / reviewers: Platform Lead / pending independent review
- Related requirements / tasks: P5-11-MERGE-AND-OBJECTSTORE-BOUNDARIES, ADR-017

## Context

ADR-017 added fast-forward and three-way file-level merge with explicit conflict resolution, but
any file changed on both sides was treated as a conflict. That is safe but unnecessarily strict
for ordinary text files, and it prevents the browser adapter from completing the common
non-overlapping edit case during local merge or multi-device bundle sync.

## Decision

1. `lo-wasm` exposes `merge_text(base, ours, theirs)` and returns a JSON result with status
   `clean`, `conflict`, `binary` or `limit`. Text is split with `split_inclusive('\n')` so existing
   CRLF/LF line endings are preserved.
2. A bounded Myers line diff computes hunks for each side. The edit-distance bound is 2,048; files
   larger than 16 MiB or more than 100,000 lines fail closed with status `limit`. NUL bytes and
   invalid UTF-8 fail closed as `binary`.
3. Equal replacement blocks are split into per-line hunks. This permits adjacent single-line edits
   from opposite sides to merge while still rejecting overlapping edits, differing insertions at
   the same position, and insertions strictly inside an opposite-side replacement.
4. Identical changes cleanly merge. Files changed on both sides and outside the auto-merge bounds
   remain normal merge conflicts. Deletion-vs-modification, binary files, path/link conflicts and
   all other non-text cases are left fail-closed for explicit resolution.
5. `LocalRepo.merge` and `syncBundle` request a merge plan from WASM, attempt safe line merges for
   eligible three-way text paths, and pass the resulting object hashes to the existing merge
   engine. Explicit `options.resolutions` always take precedence over automatic results. If any
   path remains conflicting, the core merge still fails with `MERGE_CONFLICT` and changes nothing.
6. No conflict-marker files are written into the worktree; conflict output is structured metadata
   (`base_start`, `base_end`, `ours`, `theirs`, `replacement_lines`), and resolution remains
   explicit.

## Alternatives considered

- **Parser-aware semantic merge**: rejected for this iteration because it requires language
  grammars, a broader dependency surface and a staging model for unresolved hunks.
- **Git-style conflict markers in the worktree**: rejected because the adapter has no partial
  staged-conflict state and markers risk being committed accidentally.
- **Unlimited Myers diff**: rejected because pathological inputs can consume unbounded time and
  memory; bounded fail-closed behavior keeps the browser responsive.
- **Auto-merging binary or deletion/modification cases**: rejected because there is no safe
  general rule without a product policy.

## Consequences

- Non-overlapping line edits from two browser replicas merge automatically during local merge and
  bundle sync, including CRLF files and identical edits.
- Large, binary or ambiguous inputs remain safe conflicts rather than risking silent corruption.
- The limits are deliberately conservative; larger files fall back to whole-file explicit
  resolution instead of failing the entire operation.
- Merge quality is line-oriented, not AST-aware, and rename/copy detection is still absent.

## Verification

- `cargo test -p lo-wasm --offline`
- `node bindings/web/tests/browser.mjs` (`MERGE_PASS`)
- `docs/phase-5/evidence/P5-10-WEB-REAL-BROWSER-GATEWAY/test-cases.md`
