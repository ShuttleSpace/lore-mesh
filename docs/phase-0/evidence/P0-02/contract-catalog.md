# Contract Catalog (P0-02)

Contract sources live under `contracts/`; `tools/contract-gen/contract_gen.py` deterministically
regenerates `bindings/generated/{catalog.json,contract-manifest.json,rust/src/lib.rs}`.

| Source | Kind | Purpose |
|--------|------|---------|
| `contracts/openapi/lo-control-plane-v1.yaml` | OpenAPI | Control plane operations |
| `contracts/protobuf/lo_data_plane.proto` | Protobuf | Data plane task/stream messages |
| `contracts/wit/lo-extension.wit` | WIT | Extension ABI |
| `contracts/c/lo_public.h` | C header | Public C ABI |
| `contracts/events/event-envelope.schema.json` | JSON Schema | Event envelope |
| `contracts/json-schema/errors/api-error.schema.json` | JSON Schema | API error envelope |
| `contracts/json-schema/errors/cli-envelope.schema.json` | JSON Schema | CLI JSON output envelope |
| `contracts/json-schema/errors/exit-codes.json` | JSON Schema | Exit code catalog |
| `contracts/lore-capability-map/requirement-api-evidence.csv` | CSV map | Lore capability traceability |
| `contracts/compat/baseline-v1.json` | Baseline | Compatibility baseline |

## Generation and lint

- `python3 tools/contract-gen/contract_gen.py --check` verifies sources match manifest and generated crates (no drift).
- `tests/contract/test_contracts.py` validates JSON contract lint, catalog/manifest presence, compat baseline, traceability CSV and generated binding determinism.
- `tests/contract/test_p0_08.py` validates CLI snapshots, error catalog and event replay idempotency.
- `tools/contract-gen/contract_gen.py` updates generated outputs; generated files are never hand-edited.
