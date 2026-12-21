# Execution Lease

Lease fields live on each SQLite `tasks` row (`lease_owner`, `lease_expires`, `lease_outcome`,
`status`, `revision`).

- **Claim**: `BEGIN IMMEDIATE`; succeeds only when no active lease is held. A second claimant
  while the lease is valid receives error `LEASE_HELD` and performs no side effect.
- **Renew**: only the current owner can extend before expiry (`LEASE_EXPIRED` otherwise).
- **Release**: the owner releases (`status=READY`) or the task reaches a terminal status; the
  next claim may proceed.
- **Expiry**: an expired lease is NOT silently granted to a new owner. Claim returns
  `STALE_LEASE_UNRESOLVED`; `wp.resolveStaleLease` requires a non-empty `observed_outcome`
  (reconciled by querying the real operation/store) before clearing the lease and allowing a
  claim. This prevents duplicate side effects and blind replay.
- **Cancel / terminal**: `PASSED`, `NEEDS_USER_INPUT` and `CANCELLED` clear the lease; no new
  claim is accepted.
- Demo/tests use SQLite transactions and an injectable short/negative TTL; no waiting is needed.
