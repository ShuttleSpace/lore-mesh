# P1-01 Public API Call Trace

Pinned Lore baseline: `8359fdf770ec19e21feff82b3f6698fad0129aeb` (binary reports `0.16.2-nightly+local`). Capability map: `adapter-capability-map.json` (generated from `lo --json capabilities`). Conformance log: `adapter-conformance.log` (script `tests/adapter/run_adapter_tests.py`, exit 0).

## Adapter call mapping (all through public `lore` CLI, no private store access)
| Lo capability | Public Lore invocation | Result observed in conformance run |
|---|---|---|
| repository.init | `lore repository create <url> --description <text>` | PASS, created repo |
| repository.open | `lore status --json` | PASS, validates worktree |
| repository.clone | `lore clone <url> <target> [--branch <b>]` | PASS, cloned r2/r3 |
| workspace.status | `lore status [--scan] --json` | PASS, JSON status + revision |
| vcs.stage | `lore stage <paths...>` | PASS |
| vcs.commit | `lore commit --identity <id> <message>` (default `lo@localhost`, override `LO_IDENTITY`) | PASS, committed revision 1/2 |
| vcs.diff | `lore diff` | PASS |
| vcs.log | `lore history --oneline` | PASS |
| vcs.show | `lore file write --revision <rev> --path <file> --output <tmp>` then local read | PASS |
| branch.list/create/switch/archive | `lore branch list|create|switch|archive ...` | PASS (exercise in P1-02 local VCS) |
| vcs.push | `lore push` | PASS; stale child push rejected as conflict |
| vcs.sync | `lore sync [--remote]` | Supported path (exercise in local VCS/P1-02) |
| repository.verify | `lore repository verify` | PASS |
| fragment.query | `lore repository store immutable query <address> --recurse --local --json` | Supported path (manual/adapter test) |
| branch.rename/copy/delete, merge, rebase, cherry-pick, revert | none — capability map `UNSUPPORTED`/`DEFERRED` | Adapter returns structured `UNSUPPORTED_CAPABILITY` (exit 7); never faked |

## Key negative trace: CAS/conflict
1. r2 commits and pushes `remote child` to server branch `main` (revision 2).
2. r3, cloned before that push, commits `stale child` locally (also revision 2 on a diverged parent).
3. `lo --json push` in r3 → exit 5, envelope error `{"code":"CONFLICT","category":"CONFLICT","message":"Lore CAS/conflict: ... The branch's latest revision has moved on; sync ...","retryable":false,"recovery":"refresh_and_retry"}`.
4. `lo verify` in r3 succeeds and `a.txt` still contains remote value `one\n`; remote history is not overwritten.

## Isolation checks
- `crates/lo-lore-adapter/src/lib.rs` contains no `rusqlite`, `lore-store`, or `.lore/` references; adapter Cargo.toml depends only on workspace crates/std.
- Adapter exposes no partition ACL bypass flag; server enforces permissions.
- All stderr/stdout from subprocesses are captured and returned as structured command output or error; secrets are redacted at CLI boundary (P0-08 contract tests).

## Missing/unsupported honesty
Unsupported operations remain declared `UNSUPPORTED`/`DEFERRED` in the capability map and are rejected before invoking Lore.
