# P0-10 Code Ownership, Layered AGENTS, and Agent Policy Evidence

## CODEOWNERS
- Root: `@lore-mesh-owners`
- Domain/API/platform/persistence/quality/devex areas each have an explicit owner.
- `.github/**`, `CODEOWNERS`, `contracts/**`, `docs/agent-execution/**`, `tools/agent/**`, `work-packages/**` are covered.

## Layered AGENTS.md
- Root `AGENTS.md`: phase order, architecture boundaries, verification/evidence requirements, forbidden actions.
- `crates/AGENTS.md`: layer directions (`lo-api`, `lo-host-*`, `lo-state-store`), no upward dependencies.
- `contracts/AGENTS.md`: backward compatibility rules and generator ownership.
- `tests/AGENTS.md`: machine evidence, no fake PASS, conformance/fault repeatability.
- `docs/AGENTS.md`: evidence must be raw logs plus human-readable summary; no leaked secrets.
- `work-packages/AGENTS.md`: task schema, statuses, allowed paths, blocker handoff.

## Work Package Schema & Validation
- Canonical schema copy: `schemas/work-package/task.schema.json`.
- Validator: `tools/agent/wp_validate.py`; demo result in `wp-validate.log` (both PASS).
- Statuses: NOT_STARTED, READY, RUNNING, REVIEW, PASSED, FAILED, BLOCKED, NEEDS_USER_INPUT, DEFERRED.

## Execution Loop
- Implemented in `tools/agent/{store,rpc,executor,verifier,orchestrator,gate_checker,ci_dry_run,demo_loop}.py`.
- Execution lease prevents duplicate claims (`LEASE_HELD`); expired leases require an observed outcome before reclaim.
- Independent verifier rejects self-approval and empty/missing evidence.
- `NEEDS_USER_INPUT` stops before side effects and writes `handoff.json` (`agent-execution-demo.log`).
- Gate checker blocks the next phase on non-PASS task, failed acceptance, missing/empty evidence, or non-PASS gate (`gate-checker-test.log`).
- Protocol docs: `docs/agent-execution/{README,json-rpc,event-stream,execution-lease,ADR_TEMPLATE,handoff-template}.md`.
