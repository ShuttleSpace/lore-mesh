# Audit Integrity Report (P2-02)

The server writes a monotonic, hash-chained append-only audit ledger stored in `audit.jsonl`. Every entry records actor, actor kind/device, operation, resource, policy version where applicable, result, operation/correlation trace, sequence number, previous hash and entry hash.

## Checks performed

1. `GET /v1/audit/verify` returns `valid: true` after live identity create, repo create, policy update, approval, denied publish, revoke and admin operations.
2. `persistence_restart_revocation_and_audit_tamper_detection` in `crates/lo-server-core/tests/server_conformance.rs` tampers with a persisted audit record, restarts the server and asserts verification fails (`valid: false`, tampered entry identified).
3. Revoked identity/device tokens and revoked approvers are rejected before CAS publish; rejected operations still follow the audit persistence path (503 `AUDIT_UNAVAILABLE` if audit cannot be written).
4. Catalog persists identities, devices, orgs, teams, repos with stable generated IDs and no Lore revision/fragment content.

Result: PASS. Audit is independent of Lore data and detects tampering after restart.
