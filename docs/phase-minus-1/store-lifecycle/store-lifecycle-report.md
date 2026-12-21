# P-1-03 — Real Lore Store & Repository Lifecycle Spike Report

- Source kind: `real_lore` (Lore CLI `0.16.2-nightly+local`, commit `8359fdf770ec19e21feff82b3f6698fad0129aeb`)
- Harness: `tools/spikes/lore-store-lifecycle/run_lifecycle.py`
- Trace: `store-api-trace.json` (all commands, argv, cwd, exit code, duration, stdout/stderr)
- Isolation: temporary `HOME`/`TMPDIR` under `/tmp/lore-lifecycle-work`, temporary local `loreserver` on `127.0.0.1:42437`, ephemeral generated remote `lore://127.0.0.1:42437/lifecycle-demo`.
- No `.lore` private files were edited; no production repository or user credential was used.

## Public surface exercised

`lore repository create`, `status --scan`, `stage`, `commit`, `push`, `repository verify`, `clone --use-shared-store`, `shared-store info`, `unstage`, `sync --remote`, `branch create/switch/list`, `history --oneline`, `file write --revision`, `repository reset`, plus `--json` status events. Multi-instance tests use two real instances (`c1`, `c2`) whose stores share the isolated shared store.

## Acceptance results

| Criterion | Result | Evidence |
|---|---|---|
| Lifecycle operations use recorded public API | PASS | All 66 trace steps are public CLI invocations; exit codes stored in `store-api-trace.json`; `repository verify` passed after base/feature/race/crash operations. |
| Two instances share store but stage/worktree do not pollute each other | PASS | `multi-instance-test.log`: `stage_isolation=PASS`, `worktree_isolation_before_sync=PASS`; `status --json` in c1 lists only `one.txt`, c2 only `two.txt`; after c3 push and `sync`, both files materialize. |
| Concurrent Ref update detects CAS race or explicit BLOCKED | PASS | Shared-store stale instance push refused with `Branch has diverged, sync to merge remote changes` (exit 41); two independent clones racing `push` produced exactly one winner and one refusal (`remote_cas_race=PASS`), fresh clone history contains only the winner. |
| Close/restart consistency and reopen | PASS | Server stopped: offline `status --scan`, `history --oneline`, `repository verify` all exit 0; server restarted: `sync --remote` + `repository verify` exit 0; data and history persisted. |

Additional finding: two instances over the same shared store can create independent local revision children of the same parent; the CAS check occurs at `push`, not at local `commit`. This matters to Lo's sync design and is recorded in the API gap register.

## Crash recovery

`crash-recovery-test.log`: 64 MiB random file staged, commit started with `--no-background-flush`, process group SIGKILLed at ~30 ms (`killed_commit_exit=-9`). Reopen: `status --scan` exit 0, `repository verify` exit 0, retry `stage` reports staged state intact, `commit` succeeds, post-commit verify exit 0, `file write --revision latest` byte-identical round-trip (`sha_match=PASS`). No committed data was lost by restart; no cleanup command was used.

## Limitations / gaps

- Lifecycle is exercised through the public CLI rather than the C ABI; C ABI smoke is separately recorded in `../lore-baseline/raw/capi-smoke.log`.
- No disk-full or permission-revocation injection in this task (covered separately by P-1-07).
- Lore public CLI exposes `repository verify fragment` and `repository store immutable query` but no stable sub-fragment checkpoint API; see P-1-04.
