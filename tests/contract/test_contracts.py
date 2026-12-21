#!/usr/bin/env python3
"""Contract source lint, deterministic codegen and compatibility tests."""
from __future__ import annotations

import copy
import json
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
sys.path.insert(0, str(ROOT / "tools/contract-gen"))
import contract_gen  # noqa: E402


def test_lint_and_deterministic() -> None:
    assert contract_gen.lint_sources() == []
    assert contract_gen.generated_content() == contract_gen.generated_content()
    rc = subprocess.run(
        [sys.executable, str(ROOT / "tools/contract-gen/contract_gen.py"), "--check"],
        cwd=ROOT, capture_output=True, text=True,
    )
    assert rc.returncode == 0, rc.stderr


def test_required_fields_extracted() -> None:
    meta = contract_gen.metadata()
    assert meta["required_fields"]["lo-control-plane-v1.yaml:Health"] == ["contract_version", "status"]
    assert "contracts/openapi/lo-control-plane-v1.yaml" in meta["sources"]


def test_compat_rules() -> None:
    baseline = {
        "contract_version": "1.0.0",
        "sources": ["contracts/a.yaml"],
        "required_fields": {"S": ["id", "name"]},
    }
    current = copy.deepcopy(baseline)
    current["required_fields"]["S"].append("optional_field")
    ok, errors = contract_gen.check_compat(current, baseline)
    assert ok and not errors

    removed_field = copy.deepcopy(baseline)
    removed_field["required_fields"]["S"] = ["id"]
    ok, errors = contract_gen.check_compat(removed_field, baseline)
    assert not ok and any("name" in e for e in errors)

    removed_source = copy.deepcopy(baseline)
    removed_source["sources"] = []
    ok, errors = contract_gen.check_compat(removed_source, baseline)
    assert not ok and any("source removed" in e for e in errors)

    major_bump = copy.deepcopy(removed_field)
    major_bump["contract_version"] = "2.0.0"
    ok, errors = contract_gen.check_compat(major_bump, baseline)
    assert ok and not errors


def test_schema_sources_are_versioned() -> None:
    for path in sorted((ROOT / "contracts/json-schema").rglob("*.json")):
        obj = json.loads(path.read_text())
        assert "$schema" in obj, path
        assert "$id" in obj or "x-contract-version" in obj, path


def main() -> int:
    tests = [v for k, v in sorted(globals().items()) if k.startswith("test_") and callable(v)]
    for t in tests:
        t()
    print(f"contract tests passed: {len(tests)}")
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except AssertionError as exc:
        print(f"CONTRACT TEST FAILED: {exc}", file=sys.stderr)
        sys.exit(3)
