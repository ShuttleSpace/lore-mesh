# Workspace Layout (P0-01)

Phase 0 monorepo root: `lore-mesh/` with a pinned Rust workspace (`rust-toolchain.toml` channel `1.100.1`, edition 2021).

| Path | Role |
|------|------|
| `crates/lo-domain` | Pure domain model, strong IDs, lifecycles (no platform/SQLite/Tokio) |
| `crates/lo-api` | Application boundary: LoContext, TaskHandle, batch/error/exit/redaction |
| `crates/lo-host` | Host capability contract and opaque resource handles |
| `crates/lo-host-{native,apple,android,ohos,web}` | Platform adapter skeletons |
| `crates/lo-state-store` | SQLite control-state schema/migration/idempotency/events |
| `crates/lo-testkit` | Conformance kit + `lo-conformance` binary |
| `apps/lo-cli` | `lo` CLI skeleton with JSON envelope |
| `bindings/generated/rust` | Generated contract bindings crate |
| `platforms/host-matrix` | Adapter capability report binary |
| `contracts/` | OpenAPI, protobuf, WIT, C header, JSON Schemas, compatibility baseline |
| `tools/` | `lo-dev`, contract generator, architecture checker, Phase -1 spike tools |
| `tests/` | Contract, architecture, conformance, fixtures and Phase -1 tests |

## lo-dev

`tools/lo-dev` is the stable entry point: `doctor`, `setup`, `build [--profile dev|release]`,
`test`, `codegen [--check]`, `arch-check`, `check`, `test-conformance`.
Success emits JSON `{"ok": true, ...}`; failures exit 3 with `{"ok": false, ...}`; usage errors exit 2.
