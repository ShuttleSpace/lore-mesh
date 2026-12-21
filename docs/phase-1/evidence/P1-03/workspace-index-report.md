# P1-03 Workspace Index Report

## Result
PASS — `python3 tests/workspace/run_workspace_tests.py` exited 0 on 2026-12-21; 38 assertions passed (`path-conformance.log`).

## Verified Behaviors
- Explicit first `lo scan --repo <ws>` (and first `lo status`) performs a full scan, returns `full_scan=true`, `persisted=true`, and writes the cache outside the repository at `LO_STATE_DIR/cache/workspace-index.txt`; no `.lo` directory is created in the workspace.
- Paths are normalized to repository-relative forward-slash form; symlinks are indexed as `symlink` and reported as `Symlink` issues without following; FIFO/special files are indexed as `special` and reported as `SpecialFile`.
- A subsequent plain `scan`/`status` is a no-op cache load (`full_scan=false`, `persisted=false`) and does not pick up a newly added file; explicit `--scan`/`--full` refreshes and includes it.
- Corrupt cache is detected and rebuilt (`rebuilt=true`, `full_scan=true`), restoring entries.
- Lost-event/stale-entry scenario: removing a file without a watcher event leaves the cached entry until explicit `--full` rescan removes it (documented conservative fallback; watcher overflow triggers rebuild).
- Case collision: this macOS APFS volume is case-insensitive so two names differing only by case cannot coexist; the synthetic unit test `workspace::tests::case_collision_detected_and_incremental_dropped_event_rebuild` verifies duplicate lowercase-key detection is reported as an issue rather than silently overwriting an entry. The real test verifies `Case.txt` is indexed and a collision attempt does not overwrite it.
- Commit race: covered by `lo_api::workspace::tests::commit_race_aborts_and_guarded_commit_creates_revision` (`cargo test -p lo-api workspace::tests`): an external revision change during commit aborts, and `commit_guarded_with_hook` creates a revision after re-checking the expected revision.

## Logs
- `path-conformance.log`: full CLI/unit trace including outputs and 38 PASS lines.
- `watcher-recovery.log`: watcher/no-op/cache/lost-event/corrupt-cache checks (filtered from the same run).

## Limitations
- Real filesystem watcher events are simulated by direct cache/event state transitions in tests; the CLI has no background daemon yet, so "watch" means index-state event handling plus explicit consistency rescan. `shortcut: no background filesystem watcher daemon in P1, add when long-lived workspace sessions start`.
