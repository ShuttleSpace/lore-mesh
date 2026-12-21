# P1-02 Command Behavior Matrix

Evidence: `local-vcs-conformance.log` from `python3 tests/local-vcs/run_local_vcs_tests.py` (exit 0, real pinned Lore server + binaries).

| Command | Online | Offline (server stopped) | Notes |
|---|---|---|---|
| `init` | PASS (`lore repository create`) | — | requires reachable server |
| `clone` | PASS | — | creates instance clone |
| `status [--scan]` | PASS | PASS (cache/local worktree) | JSON envelope validated |
| `stage <paths>` | PASS | PASS | path list; multi-instance isolate |
| `commit <msg>` | PASS | PASS (local commit with `--identity lo@localhost`) | history retains local + base commits |
| `diff` | PASS | PASS | local read |
| `log` | PASS | PASS | includes `base commit` and `offline local commit` |
| `show <rev> <file>` | PASS | PASS | content read via Lore public file API |
| `branch create/switch/list` | PASS | — | performed before staging r1/r2-only files (Lore rejects switch with staged state) |
| `branch archive` | PASS (`--dry-run` preview, then `--confirm`) | — | unconfirmed returns `CONFIRMATION_REQUIRED` exit 3 |
| `push` | PASS | — | sync/upload; CAS conflict tested in P1-01 |
| `sync` | supported path | — | adapter maps `lore sync [--remote]`; not separately exercised here |
| `verify` | PASS | — | verifies repository integrity |
| `merge`, `rebase`, `cherry-pick`, `revert`, `branch rename`, `branch copy`, `branch delete` | UNSUPPORTED/DEFERRED — exit 7 `UNSUPPORTED_CAPABILITY` | same | never faked; explicit structured error |

## Notes
- Server is stopped before the offline test; offline local commit, log, diff, and show all pass.
- `lore branch switch` refuses with staged changes; test sequence switches to `feature` before staging instance files. `lo` surfaces Lore errors faithfully.
- `lo` state/cache is written outside the repository (`LO_STATE_DIR` or per-user state dir), not inside `.lo/`.
