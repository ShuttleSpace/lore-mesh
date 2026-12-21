# P-1-06 — Bundle Clone API Decision

- Decision ID: ADR-004 (see `../final/adr-index.md`)
- Date: 2026-12-20
- Status: accepted as Phase -1 evidence decision; user-approved Option C scope adjustment (m01414) recorded in ADR-004/ADR-008 (no private implementation)
- Owner: Bundle Engineer / Architecture Owner

## Decision

1. **Import bundle into an existing same-identity Replica: SCOPE-ADJUSTED (Option C).** At fixed Lore commit `8359fdf770ec19e21feff82b3f6698fad0129aeb` there is no public CLI/C API to import a bundle preserving Repository/Branch/Revision identity: `lore repository import --help` fails with exit 2 / `unrecognized subcommand 'import'`; `public-api-inventory.json` contains no bundle import symbol. Per the user-approved Option C decision (m01414), V0.1 bundle scope is **export/inspect/verify/transfer only**; import into an existing same-identity Replica is exempted from V0.1. No private Store files are written and IDs/hashes are not rewritten; materializing as new revisions is not adopted.
2. **Clone from a bundle: DEFERRED.** `lore clone --help` accepts `<url> [path]` and has no bundle source; there is no clone-from-bundle public API. Keep URL clone (`lore://...`) as the supported V0.1 path; Bundle Clone is not required for V0.1 per charter and must not be implemented via private Store files.

## Evidence

- `api-probes.log` (CLI probes and help output)
- `bundle-capability.json` (`import_into_existing_same_identity_replica=BLOCKED`, `clone_from_bundle=DEFERRED`)
- `../api-inventory/public-api-inventory.json` (no bundle symbols) and `../api-inventory/symbol-export-list.txt` (no bundle import/clone exports)
- `roundtrip-test.log` / `malformed-input-tests.log` (container prototype capability only)

## Workaround / next steps

- Phase -1 Gate: record the approved Option C scope adjustment (`approved_scope_adjustments`); do not claim identity-preserving import PASS; keep import as BLOCKED at the pinned Lore API and exempt for V0.1.
- If Bundle V1 import remains required for V0.1, user/product must approve a scope adjustment or a public-API-compatible design (e.g., materialize as new revision only — requires identity/history ADR) or wait for a Lore public API; no private Store implementation is allowed.
- Clone remains by remote URL; Bundle Clone stays DEFERRED.

## Detailed import analysis

See `import-to-existing-replica-analysis.md` for the public-API inventory, what Bundle V1 must contain to preserve identity, why the pinned commit blocks true import, and the concrete options (materialize as new revision / wait for public API / scope adjustment).
