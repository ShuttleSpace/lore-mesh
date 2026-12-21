# P0-10 CI Matrix (local dry-run)

| Lane | Trigger | Local dry-run command | Expected |
|---|---|---|---|
| PR | `pull_request` | `./tools/lo-dev check` + `tests/contract/test_contracts.py` + WP validation | lint/codegen/arch/contract + WP schema pass |
| Mainline | push to `main` | `./tools/lo-dev check` + `./tools/lo-dev test` + conformance + agent demo | full workspace tests + agent loop PASS |
| Nightly | daily schedule / dispatch | `./tools/lo-dev test-conformance` + `tests/conformance/run.py` | conformance suite + fault repeatability |
| Release | tag `v*` / dispatch | `./tools/lo-dev check` + `./tools/lo-dev test` + `tools/agent/ci_dry_run.py` | clean-env release dry-run |

Workflows live in `.github/workflows/{pr,mainline,nightly,release}.yml`.
Local dry-run summary: `docs/phase-0/evidence/P0-10/ci-dry-run.json` (ok=true, all lanes exit 0).
No credentials, network, or destructive actions are used; SQLite is bundled by `rusqlite`.
