# AGENTS.md — contracts/

- Contract files under `contracts/` are sources of truth; `bindings/generated/` is generated output.
- Every JSON contract/schema must include `$schema` and `$id` or `x-contract-version` (contract lint).
- After editing a contract run `python tools/contract-gen/contract_gen.py` and commit regenerated
  outputs; verify with `python tools/contract-gen/contract_gen.py --check`.
- Do not break `contracts/compat/baseline-v1.json`; update compatibility only with an ADR and owner review.
- Keep `contracts/lore-capability-map/requirement-api-evidence.csv` traceable to requirements/evidence.
