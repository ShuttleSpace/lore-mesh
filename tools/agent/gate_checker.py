#!/usr/bin/env python3
"""Check a phase result plus raw evidence. Non-zero exit blocks the next phase."""
import json
import sys
from pathlib import Path

REQUIRED = ["schema_version", "phase_id", "terminal_state", "tasks", "gate_decision", "evidence_root"]
TERMINAL = {"passed", "needs_user_input", "in_progress", "failed"}
TASK_STATUS = {"PASS", "FAIL", "NOT_RUN", "BLOCKED", "SKIPPED"}
GATES = {"PASS", "BLOCKED", "NEEDS_USER_INPUT", "FAIL"}


def check_gate(result_path, root="."):
    root = Path(root).resolve()
    reasons = []
    try:
        result = json.loads(Path(result_path).read_text())
    except Exception as exc:  # noqa: BLE001
        return {"ok": False, "gate": "FAIL", "next_phase_allowed": False, "reasons": [f"invalid result JSON: {exc}"]}
    for key in REQUIRED:
        if key not in result:
            reasons.append(f"missing field: {key}")
    if result.get("terminal_state") not in TERMINAL:
        reasons.append(f"invalid terminal_state: {result.get('terminal_state')}")
    if result.get("gate_decision") not in GATES:
        reasons.append(f"invalid gate_decision: {result.get('gate_decision')}")
    tasks = result.get("tasks", [])
    if not isinstance(tasks, list) or not tasks:
        reasons.append("tasks must be a non-empty list")
    for task in tasks if isinstance(tasks, list) else []:
        tid = task.get("task_id", "<unknown>")
        if task.get("status") not in TASK_STATUS:
            reasons.append(f"{tid}: invalid task status {task.get('status')}")
        elif task.get("status") != "PASS":
            reasons.append(f"{tid}: status is {task.get('status')}")
        for item in task.get("acceptance", []) if isinstance(task.get("acceptance"), list) else []:
            if item.get("status") != "PASS":
                reasons.append(f"{tid}: acceptance not PASS: {item.get('criterion')}")
        evidence = task.get("evidence", [])
        if not isinstance(evidence, list) or not evidence:
            reasons.append(f"{tid}: no evidence listed")
        for rel in evidence if isinstance(evidence, list) else []:
            path = (root / rel).resolve()
            if not path.is_file():
                reasons.append(f"{tid}: missing evidence file {rel}")
            elif path.stat().st_size == 0:
                reasons.append(f"{tid}: empty evidence file {rel}")
    if result.get("gate_decision") != "PASS":
        reasons.append(f"gate_decision is {result.get('gate_decision')}")
    if result.get("terminal_state") != "passed":
        reasons.append(f"terminal_state is {result.get('terminal_state')}")
    ok = not reasons
    return {"ok": ok, "gate": "PASS" if ok else (result.get("gate_decision", "FAIL") if isinstance(result, dict) else "FAIL"),
            "next_phase_allowed": ok, "reasons": reasons}


def main(argv=None):
    argv = sys.argv[1:] if argv is None else argv
    if not argv:
        print("usage: gate_checker.py RESULT_JSON [ROOT]", file=sys.stderr)
        return 2
    root = argv[1] if len(argv) > 1 else "."
    summary = check_gate(argv[0], root)
    print(json.dumps(summary, ensure_ascii=False))
    return 0 if summary["ok"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
