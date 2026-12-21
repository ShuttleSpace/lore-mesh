# P-1-07 Fault Injection Failure Analysis

## Scope and method
The fault matrix exercises the pinned Lore CLI (`/tmp/lore-target/release/lore`) and local `loreserver`
with isolated HOME/TMPDIR and disposable repositories under `/tmp/lore-fault-work`. The runner is
`tools/spikes/recovery/run_fault_injection.py`; the rerun command used for this evidence was:

```sh
python3 tools/spikes/recovery/run_fault_injection.py \
  --lore /tmp/lore-target/release/lore \
  --server /tmp/lore-target/release/loreserver \
  --workdir /tmp/lore-fault-work \
  --out docs/phase-minus-1/fault-injection \
  --idempotency-bin /tmp/repo_create_idempotency
```

`repo_create_idempotency.c` (in `tools/spikes/recovery/`) was compiled against the Phase -1 C API build:
`cc -I/tmp/lore-target-capi/release -L/tmp/lore-target-capi/release -Wl,-rpath,/tmp/lore-target-capi/release tools/spikes/recovery/repo_create_idempotency.c -llore -o /tmp/repo_create_idempotency`.
No production data or real user repository was touched, and no direct editing of `.lore`/store files was performed.

## Findings

### 1. Disk full (12 MiB HFS image)
- The volume was filled with a ballast file, leaving less than 768 KiB free, while a 4 MiB random file was staged.
- `lore commit` succeeded locally (the local commit record was retained), and the 4 MiB fragment upload failed at `lore push`:
  `[Error] putting fragment to remote: Failed to store fragments, remote error: put: Failed sending command: Server returned error code 3`.
- `lore repository verify` passed after the failure. After removing the ballast, the same `lore push` retried successfully, and a fresh clone (`disk-reread`) contained `2 disk full commit` / `1 disk base`.
- This is a partial-success boundary: local commit durability is preserved; remote publication is retryable and not silently acknowledged.

### 2. Permission revoked on server store
- `chmod -R a-w` on the second server's `lore-server` store caused `lore push` to fail with server error code 3; the local commit remained intact and `repository verify` passed.
- After restoring `u+w`, `lore push` retried successfully and `perm-reread` clone showed `2 perm fault commit` / `1 perm base`.

### 3. Server offline and flush-delay hazard
- While the server was stopped, `lore push` failed; the local commit remained, and a restart + retry succeeded with the commit visible in a fresh clone.
- During harness development, stopping the server immediately (<10 s) after a successful push lost the server's buffered immutable-store write; after restart the clone could not find the freshly pushed content. The server's default immutable-store flush delay is 10 seconds. The final harness waits 12 seconds before graceful server stop for this scenario. **Operational limit:** graceful server shutdown alone does not guarantee persistence within the 10 s flush window; this must be covered by store durability/flush settings and shutdown semantics in later phases.

### 4. Kill during commit/push (outcome unknown)
- `kill_during_commit` (SIGKILL during 96 MiB commit): verify passed, history stayed consistent, retry commit and push succeeded, and file read-back SHA-256 matched the source.
- `kill_during_push` — **PASS (rerun with verified in-flight kill).** After committing a 512 MiB file, the harness spawns `lore push`, waits 50 ms while the process is still alive, and sends SIGKILL (`killed_push_sigkill=True`, `kill_exit=-9`). The push output shows only the start of the publish; a fresh clone (`reread1`) still shows revision 2, so the killed push did not silently publish. Retrying `lore push` exits 0 and publishes revision 3; remote history then shows `3 push race commit / 2 retry after kill / 1 base commit` (revision 2 is the successful retry from the earlier `kill_during_commit` scenario in the same disposable repository, not an early retry of this push). Fragments are already in the remote store after commit (checked: `A/.lore` is ~2.7 MiB while the worktree is ~608 MiB; server store receives immutable packs), so push is the CAS/ref-publish stage; the server's 10 s immutable-store flush delay makes store size an unreliable in-flight indicator. The public `lore_branch_push` API still documents **“This call does not take a cancel yet.”**

### 5. CAS conflict / concurrent branch update
- A second clone pushed after the first branch advanced; the stale push was rejected, local history was preserved, and `repository verify` passed. The outcome was known from the rejection, not an unknown state.

### 6. Duplicate ID / idempotency surrogate
- Lore's public branch push surface has no `OperationId` or `RequestHash` option. The closest public API primitive is `lore_repository_create` with a caller-supplied repository ID (`lore.h`; proto documents retry idempotency).
- With repository ID `22222222222222222222222222222222`:
  - Same ID + same name/description retried against a new local path returned success (idempotent).
  - Same ID + different name was rejected with `Some entity that we attempted to create already exists` (`AlreadyExists`-style error).
  - Same ID + same name + **different description** returned success in the pinned build. This differs from the proto comment's byte-for-byte request idempotency wording and is a finding for the Lore API acceptance criteria; it does not cause data loss but means description is not part of the server's duplicate-ID conflict check on this path.

### 7. Cancellation race
- Cooperative cancellation is available for `lore_repository_create` only before the remote request is sent; after the request it takes no cancel. Push has no cooperative cancel API at all.
- `cancel_vs_publish_race` is **PASS as an explicitly labelled SIGKILL surrogate in flight (same run as `kill_during_push`, not a separate run)**. Cooperative cancel is unsupported on branch push, so the scenario reuses the verified in-flight kill from `kill_during_push.log` (`killed_push_sigkill=True`): the remote reread shows the revision absent, and the retry push is idempotent. This remains a surrogate only for cooperative cancellation, which is absent from the public API.

### 8. SQLite corruption / lock conflict (isolated control-state harness)
- **PASS (isolated fixture, user-approved harness).** The task forbids direct modification of the Lore private store, so the approved harness `tests/fault-injection/phase-minus-1/test_sqlite_control_state.py` creates a disposable control-state SQLite fixture (operations, refs, fragments) and a separate disposable remote CAS state; it never opens or writes Lore store files.
- Corruption injection overwrote 512 bytes at offset 0 after INTENT+VERIFY, after remote CAS publish but before the local PUBLISHED record, and during VERIFY. In each run SQLite detected `DatabaseError: file is not a database`; the harness restored a clean backup, marked the operation `OUTCOME_UNKNOWN`, and reconciled by rereading the remote ref. Where the remote ref matched the operation payload the operation resolved as published and was not published twice; where it did not, retry published exactly once. No partial operation state or silent overwrite was observed.
- Lock conflict: an external connection held `BEGIN EXCLUSIVE` while the writer attempted intent; the writer received `SQLITE_BUSY/locked`, no operation row was written, and retry after lock release succeeded (`VERIFIED`). Log: `per-scenario-logs/sqlite_corruption.log`; structured result: `sqlite-control-state-evidence.json`.
- Local fixture performance baseline (intent+verify+publish record, `synchronous=FULL`, 25 samples): p50 ~0.7 ms, p95 ~1.3 ms; this is a Phase -1 baseline only, not a P4-02 performance threshold.

## Cleanup and data-loss check
- Repositories and server stores are created only under disposable `/tmp/lore-fault-work` (and a disposable mounted 12 MiB HFS image).
- Recovery is verified with `lore repository verify` and/or fresh clones; committed revisions reappear after retry and no cleanup step removes committed repository content.
- `sqlite_corruption` and `sqlite_lock_conflict` are PASS on the approved isolated control-state fixture (no Lore store edits); `kill_during_push` and the SIGKILL `cancel_vs_publish_race` surrogate are PASS after a verified in-flight kill rerun (`killed_push_sigkill=True`); duplicate-ID description mismatch, lack of cooperative push cancel/OperationId, and the 10 s graceful-shutdown flush window remain recorded gaps/findings rather than silent passes.
- Independent reviewer previously required the overclaim correction; the corrected rerun and raw logs are recorded here, and no data was deleted to manufacture PASS.
