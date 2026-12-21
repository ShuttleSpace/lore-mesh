#!/usr/bin/env python3
"""Machine-checkable evidence checks for Phase -1 Gate review."""
from __future__ import annotations

import glob
import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
FINAL = ROOT / "docs/phase-minus-1/final"
PHASE_RESULT = FINAL / "phase-result.json"
MATRIX = FINAL / "capability-matrix.json"
TASKS = ROOT / "lo-engineering-design/work-packages/phase-minus-1/tasks"
REQUIREMENTS = ROOT / "lo-engineering-design/contracts/requirements.json"
SCHEMA = ROOT / "lo-engineering-design/schemas/phase-result.schema.json"

ERRORS: list[str] = []


def fail(msg: str) -> None:
    ERRORS.append(msg)


def require(cond: bool, msg: str) -> None:
    if not cond:
        fail(msg)


def load_json(path: Path):
    require(path.is_file(), f"missing JSON file: {path.relative_to(ROOT)}")
    if not path.is_file():
        return None
    try:
        return json.loads(path.read_text(encoding="utf-8"))
    except Exception as exc:  # malformed evidence is a gate failure
        fail(f"malformed JSON {path.relative_to(ROOT)}: {exc}")
        return None


def require_nonempty(path: Path, label: str | None = None) -> None:
    label = label or str(path.relative_to(ROOT))
    require(path.is_file(), f"missing file: {label}")
    if path.is_file():
        require(path.stat().st_size > 0, f"empty file: {label}")


def validate_schema(obj, schema: dict, where: str) -> None:
    """Small JSON-Schema subset validator for the checked-in schema."""
    if "type" in schema:
        allowed = schema["type"] if isinstance(schema["type"], list) else [schema["type"]]
        type_ok = False
        for t in allowed:
            if t == "object" and isinstance(obj, dict): type_ok = True
            if t == "array" and isinstance(obj, list): type_ok = True
            if t == "string" and isinstance(obj, str): type_ok = True
            if t == "integer" and isinstance(obj, int) and not isinstance(obj, bool): type_ok = True
            if t == "null" and obj is None: type_ok = True
        if not type_ok:
            fail(f"{where}: expected {allowed}, got {type(obj).__name__}")
            return
    if "enum" in schema and obj not in schema["enum"]:
        fail(f"{where}: value {obj!r} not in {schema['enum']}")
        return
    if isinstance(obj, dict):
        for key in schema.get("required", []):
            require(key in obj, f"{where}: missing required field {key}")
        props = schema.get("properties", {})
        if schema.get("additionalProperties") is False:
            for key in obj:
                require(key in props, f"{where}: unexpected field {key}")
        for key, sub in props.items():
            if key in obj:
                validate_schema(obj[key], sub, f"{where}.{key}")
    if isinstance(obj, list) and "items" in schema:
        for i, item in enumerate(obj):
            validate_schema(item, schema["items"], f"{where}[{i}]")


def require_glob(pattern: str, label: str) -> None:
    matches = sorted(Path(p) for p in glob.glob(str(ROOT / pattern), recursive=True))
    matches = [p for p in matches if p.is_file() and p.stat().st_size > 0]
    require(bool(matches), f"missing non-empty evidence match: {label} ({pattern})")


def main() -> int:
    task_map = {}
    for task_id in [f"P-1-{n:02d}" for n in range(1, 9)]:
        path = TASKS / f"{task_id}.json"
        task = load_json(path)
        if task:
            task_map[task_id] = task
            require(task.get("status") != "NOT_STARTED", f"{task_id}.json status still NOT_STARTED")
            allowed = {"NOT_STARTED", "READY", "RUNNING", "REVIEW", "PASSED", "FAILED", "BLOCKED", "NEEDS_USER_INPUT", "DEFERRED"}
            require(task.get("status") in allowed, f"{task_id}.json invalid status {task.get('status')!r}")

    expected = {
        "P-1-01": [
            ("docs/phase-minus-1/lore-baseline/baseline-report.md", False),
            ("docs/phase-minus-1/lore-baseline/lore-commit.txt", False),
            ("docs/phase-minus-1/toolchain-manifest.json", False),
            ("docs/phase-minus-1/dependency-inventory.json", False),
            ("docs/phase-minus-1/lore-baseline/build-probe-*.log", True),
        ],
        "P-1-02": [
            ("docs/phase-minus-1/api-inventory/public-api-inventory.json", False),
            ("docs/phase-minus-1/api-inventory/symbol-export-list.txt", False),
            ("docs/phase-minus-1/api-inventory/api-gap-register.md", False),
            ("contracts/lore-capability-map/requirement-api-evidence.csv", False),
            ("docs/phase-minus-1/api-inventory/probe-build-logs/*.log", True),
        ],
        "P-1-03": [
            ("docs/phase-minus-1/store-lifecycle/store-lifecycle-report.md", False),
            ("docs/phase-minus-1/store-lifecycle/store-api-trace.json", False),
            ("docs/phase-minus-1/store-lifecycle/multi-instance-test.log", False),
            ("docs/phase-minus-1/store-lifecycle/crash-recovery-test.log", False),
            ("docs/phase-minus-1/store-lifecycle/test-fixtures/*", True),
        ],
        "P-1-04": [
            ("docs/phase-minus-1/fragment-cas/fragment-api-capability.json", False),
            ("docs/phase-minus-1/fragment-cas/link-closure-report.md", False),
            ("docs/phase-minus-1/fragment-cas/cas-race-test.log", False),
            ("docs/phase-minus-1/fragment-cas/transfer-resume-test.log", False),
            ("docs/phase-minus-1/fragment-cas/partition-boundary-test.log", False),
        ],
        "P-1-05": [
            ("docs/phase-minus-1/host-spikes/desktop-host-report.md", False),
            ("docs/phase-minus-1/host-spikes/android-device-report.md", False),
            ("docs/phase-minus-1/host-spikes/ios-device-report.md", False),
            ("docs/phase-minus-1/host-spikes/device-matrix.json", False),
            ("docs/phase-minus-1/host-spikes/raw-logs/*.log", True),
        ],
        "P-1-06": [
            ("docs/phase-minus-1/bundle/bundle-format-spike.md", False),
            ("docs/phase-minus-1/bundle/bundle-capability.json", False),
            ("docs/phase-minus-1/bundle/roundtrip-test.log", False),
            ("docs/phase-minus-1/bundle/malformed-input-tests.log", False),
            ("docs/phase-minus-1/bundle/clone-api-decision.md", False),
        ],
        "P-1-07": [
            ("docs/phase-minus-1/fault-injection/fault-matrix.csv", False),
            ("docs/phase-minus-1/fault-injection/recovery-evidence.json", False),
            ("docs/phase-minus-1/fault-injection/failure-analysis.md", False),
            ("docs/phase-minus-1/fault-injection/per-scenario-logs/*.log", True),
        ],
        "P-1-08": [
            ("docs/phase-minus-1/final/capability-matrix.json", False),
            ("docs/phase-minus-1/final/go-no-go.md", False),
            ("docs/phase-minus-1/final/adr-index.md", False),
            ("docs/phase-minus-1/final/independent-review.md", False),
            ("docs/phase-minus-1/final/phase-result.json", False),
            ("scripts/check-phase-minus-1.py", False),
        ],
    }
    for task_id, specs in expected.items():
        for pattern, is_glob in specs:
            if is_glob:
                require_glob(pattern, f"{task_id} evidence")
            else:
                require_nonempty(ROOT / pattern, f"{task_id} evidence: {pattern}")

    result = load_json(PHASE_RESULT)
    schema = load_json(SCHEMA)
    if result and schema:
        validate_schema(result, schema, "phase-result")
    if result:
        tasks = result.get("tasks", [])
        got_ids = [t.get("task_id") for t in tasks]
        require(got_ids == [f"P-1-{n:02d}" for n in range(1, 9)], "phase-result tasks must be P-1-01..P-1-08 in order")
        for t in tasks:
            tid = t.get("task_id")
            ev = t.get("evidence", [])
            require(bool(ev), f"{tid}: phase-result evidence is empty")
            for path in ev:
                require_nonempty(ROOT / path, f"{tid} phase-result evidence: {path}")
            for a in t.get("acceptance", []):
                if a.get("status") in {"FAIL", "NOT_RUN", "SKIPPED"}:
                    fail(f"{tid}: acceptance not complete: {a.get('criterion')} -> {a.get('status')}")
            tj = task_map.get(tid)
            if tj:
                mapping = {"PASS": {"PASSED"}, "FAIL": {"FAILED"}, "BLOCKED": {"BLOCKED", "NEEDS_USER_INPUT"}, "SKIPPED": {"BLOCKED"}, "NOT_RUN": {"BLOCKED"}}
                allowed_statuses = mapping.get(t.get("status"), {t.get("status")})
                require(tj.get("status") in allowed_statuses, f"{tid}: task json status {tj.get('status')} incompatible with phase-result status {t.get('status')}")
        ir = result.get("independent_review")
        require(bool(ir), "phase-result independent_review is empty")
        if ir:
            require_nonempty(ROOT / ir, "independent_review")
        require(result.get("gate_decision") != "PASS" or result.get("terminal_state") == "passed",
                "gate PASS requires terminal_state passed")
        require(result.get("terminal_state") != "passed" or result.get("gate_decision") == "PASS",
                "terminal_state passed requires gate PASS")

    matrix = load_json(MATRIX)
    reqs = load_json(REQUIREMENTS)
    if matrix:
        require(matrix.get("phase_id") == "PHASE_MINUS_1", "matrix phase_id must be PHASE_MINUS_1")
        caps = matrix.get("capabilities", [])
        require(bool(caps), "matrix capabilities empty")
        seen = set()
        for c in caps:
            rid = c.get("requirement_id")
            require(bool(rid), "matrix capability missing requirement_id")
            require(rid not in seen, f"duplicate matrix requirement {rid}")
            seen.add(rid)
            require(c.get("status") in {"PASS", "BLOCKED", "DEFERRED"}, f"{rid}: invalid status {c.get('status')!r}")
            ev = c.get("evidence", [])
            require(bool(ev), f"{rid}: evidence list empty")
            for path in ev:
                require_nonempty(ROOT / path, f"{rid} matrix evidence: {path}")
        if reqs:
            expected_ids = {r["id"] for r in reqs.get("requirements", [])}
            require(seen == expected_ids, f"matrix requirement ids mismatch: missing={sorted(expected_ids-seen)} extra={sorted(seen-expected_ids)}")
        feas = [c for c in caps if str(c.get("requirement_id", "")).startswith("FEAS-")]
        require(len(feas) == 8, "matrix must contain FEAS-001..FEAS-008")
        nonpass = [c.get("requirement_id") for c in feas if c.get("status") != "PASS"]
        gate = matrix.get("gate_decision")
        if result:
            require(gate == result.get("gate_decision"), "matrix gate_decision != phase-result gate_decision")
            require(gate == "PASS" or result.get("terminal_state") != "passed", "non-PASS gate must not have terminal_state passed")
        if nonpass:
            require(gate != "PASS", f"gate PASS illegal with blocked FEAS capabilities: {nonpass}")

    for p in [FINAL / "go-no-go.md", FINAL / "adr-index.md"]:
        require_nonempty(p)
    ir_path = FINAL / "independent-review.md"
    if ir_path.is_file() and ir_path.stat().st_size > 0:
        text = ir_path.read_text(encoding="utf-8", errors="replace").lower()
        require("gate" in text, "independent-review must discuss Gate -1")
        require(any(w in text for w in ("pass", "blocked", "needs_user_input", "fail")), "independent-review missing verdict")
        require("raw" in text or "evidence" in text, "independent-review must reference raw evidence inspection")

    if ERRORS:
        print(f"CHECK FAILED ({len(ERRORS)} issue(s)):")
        for e in ERRORS:
            print(f"  - {e}")
        return 1
    print("CHECK PASSED: Phase -1 evidence, schema, matrix and gate consistency verified")
    return 0


if __name__ == "__main__":
    sys.exit(main())
