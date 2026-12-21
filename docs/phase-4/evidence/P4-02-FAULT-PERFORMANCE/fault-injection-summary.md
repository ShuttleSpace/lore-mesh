# P4-02 Fault Injection Summary

- Executed scenarios: 8 PASS, 1 BLOCKED/PARTIAL
- Matrix: `fault-injection-matrix.csv`
- Drill log: `recovery-drill.log`
- Covered: crash persistence/restart, retry dedupe, snapshot restore after crash, concurrent CAS, disk full, unknown commit, auth revoke.
- Not fully covered: real hardware power loss/filesystem crash; simulated with SIGKILL during active writes and orphan temp file, physical power-cut remains PARTIAL.
