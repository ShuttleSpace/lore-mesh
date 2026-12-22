# Dependency Rules (P0-03)

Architecture check is implemented by `tools/architecture-check/check_arch.py` and run via
`python3 tools/architecture-check/check_arch.py` or `./tools/lo-dev arch-check`.

## Rules

1. **Allowed workspace** — members are exactly the 13 approved crates in
   `tools/architecture-check/crate-admission-policy.json`; new crates require owner, phase and admission ADR.
2. **Layer DAG edges** — `lo-domain` has no dependencies; `lo-host → lo-domain`;
   `lo-api → {lo-domain, lo-host}`; host adapters → `lo-host`; `lo-state-store → {lo-domain, lo-api}`;
   `lo-cli` and `lo-testkit` → their approved dependencies; `host-matrix` → host adapters only.
3. **Forbidden dependencies** — no workspace crate may depend on Lore internals (`lore`, `lore-core`,
   `lore-store`, `lore-internal`) or `tokio`; `lo-domain` additionally forbids SQLite/serde/UI stacks.
4. **Suppressions** — `tools/architecture-check/suppressions.json` is empty; no bypasses are active.
5. **Crate admission** — policy file records owner, phase and ADR for each approved crate. A crate not
   listed fails the check; a new direct dependency must be added to `allowed_edges` and justified by ADR.

Last run: `architecture check passed: 13 workspace crates` (see `architecture-check.log`).

6. **Standard compression** — `lo-bundle` may depend on `zstd` (`=0.13.3`) under ADR-010 for the standard Zstandard bundle stream; decoding stays bounded and `zstd-raw` remains readable.

7. **Direct TLS** — `lo-server-core` may depend on `rustls` and `rustls-pemfile` under ADR-011 for direct TLS termination; public bind without TLS still requires explicit trusted-proxy configuration.
