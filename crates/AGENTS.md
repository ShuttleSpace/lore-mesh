# AGENTS.md — crates/

- Respect `tools/architecture-check/crate-admission-policy.json`; new crates or edges need an ADR
  and an update to the policy.
- `lo-domain`: pure Rust only; no SQLite, serde, Tokio, UI, platform crates or Lore internals.
- `lo-host`: capability descriptors and opaque handles only; no `Path` at the contract boundary and
  no assumed POSIX rename/foreground behavior.
- `lo-api`: depends only on `lo-domain` and `lo-host`; no global/static state; errors follow the API
  error schema and exit-code catalog.
- `lo-state-store`: control state only; migrations must be transactional, backup before migration,
  verify integrity, and keep `events` append-only.
- `lo-testkit`: conformance cases must distinguish MOCK vs REAL; REAL must never report PASS without
  an authorized real environment.
- Run `cargo test -p <crate>` plus `python tools/architecture-check/check_arch.py`.
