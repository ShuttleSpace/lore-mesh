# P1-02 Multi-Instance Report

Two independent clones (`r1`, `r2`) of the same real Lore repository were created via `lo clone`. After switching branches back to `main`, each instance staged a distinct file without sync:

- `r1` staged `r1-only.txt`; `lo --json status` in r1 showed `r1-only.txt` staged and did not show `r2-only.txt`.
- `r2` staged `r2-only.txt`; `lo --json status` in r2 showed `r2-only.txt` staged and did not show `r1-only.txt`.
- Filesystem check confirmed `r2-only.txt` absent from r1 worktree and present in r2.

Conclusion: staging/worktree state is isolated per local instance; publishing requires explicit push/sync. This matches the architecture rule that the host schedules/coordinates while Lore owns repository history. See `local-vcs-conformance.log` for raw command outputs.
