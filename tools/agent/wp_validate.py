#!/usr/bin/env python3
"""Minimal offline validator for schemas/work-package/task.schema.json."""
import json
import sys
from pathlib import Path

REQUIRED = [
    "schema_version", "id", "title", "phase", "status", "priority", "risk_level",
    "owner_role", "depends_on", "objective", "scope", "allowed_paths",
    "forbidden_paths", "acceptance_criteria", "verification", "expected_evidence",
    "blocker_policy", "forbidden_actions",
]
STATUSES = {"NOT_STARTED", "READY", "RUNNING", "REVIEW", "PASSED", "FAILED", "BLOCKED", "NEEDS_USER_INPUT", "DEFERRED"}
PRIORITIES = {"P0", "P1", "P2"}
RISKS = {"LOW", "MEDIUM", "HIGH", "CRITICAL"}


def validate_work_package(data):
    errors = []
    if not isinstance(data, dict):
        return ["work package must be an object"]
    for key in REQUIRED:
        if key not in data:
            errors.append(f"missing required field: {key}")
    if data.get("status") not in STATUSES:
        errors.append(f"invalid status: {data.get('status')}")
    if data.get("priority") not in PRIORITIES:
        errors.append(f"invalid priority: {data.get('priority')}")
    if data.get("risk_level") not in RISKS:
        errors.append(f"invalid risk_level: {data.get('risk_level')}")
    for key in ("allowed_paths", "forbidden_paths", "acceptance_criteria", "verification", "expected_evidence", "forbidden_actions"):
        if key in data and not isinstance(data[key], list):
            errors.append(f"{key} must be an array")
    if data.get("schema_version") != "1.0":
        errors.append("schema_version must be 1.0")
    return errors


def main(argv=None):
    argv = sys.argv[1:] if argv is None else argv
    if not argv:
        print("usage: wp_validate.py FILE...", file=sys.stderr)
        return 2
    rc = 0
    for name in argv:
        try:
            data = json.loads(Path(name).read_text())
            errors = validate_work_package(data)
        except Exception as exc:  # noqa: BLE001
            errors = [str(exc)]
        if errors:
            rc = 1
            for error in errors:
                print(f"{name}: {error}", file=sys.stderr)
        else:
            print(f"{name}: valid")
    return rc


if __name__ == "__main__":
    raise SystemExit(main())
