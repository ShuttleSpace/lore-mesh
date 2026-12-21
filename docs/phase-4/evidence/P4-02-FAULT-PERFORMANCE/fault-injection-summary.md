# P4-02 Fault Injection Summary

- Executed scenarios: 6 PASS, 2 BLOCKED/PARTIAL
- Matrix: `fault-injection-matrix.csv`
- Drill log: `recovery-drill.log`
- Covered: crash persistence/restart, retry dedupe, snapshot restore after crash, concurrent CAS, disk full, unknown commit, auth revoke.
- Not fully covered: real network partition and real power-loss/fs-level crash; noted as PARTIAL/BLOCKED.
