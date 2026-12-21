#!/usr/bin/env python3
"""Architecture checker self-tests and real workspace boundaries."""
from __future__ import annotations

import datetime as dt
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
sys.path.insert(0, str(ROOT / "tools/architecture-check"))
import check_arch  # noqa: E402


def pkg(name: str, deps: list[str]) -> dict:
    return {"name": name, "dependencies": [{"name": d} for d in deps]}


def base_policy() -> dict:
    return {
        "approved_crates": {
            "A": {"owner": "o", "phase": "Phase 0", "admission_adr": "ADR-1"},
            "B": {"owner": "o", "phase": "Phase 0", "admission_adr": "ADR-1"},
        },
        "allowed_edges": {"A": ["B"], "B": []},
        "forbidden_dependencies": {"*": ["lore"], "A": ["lore"]},
    }


def test_real_workspace() -> None:
    meta = check_arch.load_workspace_metadata()
    policy = check_arch.json.loads((ROOT / "tools/architecture-check/crate-admission-policy.json").read_text())
    sup = check_arch.json.loads((ROOT / "tools/architecture-check/suppressions.json").read_text())
    errors = check_arch.evaluate(meta, policy, sup)
    assert errors == [], errors


def test_cycle_detected() -> None:
    p = base_policy()
    p["allowed_edges"]["B"] = ["A"]
    errors = check_arch.evaluate({"packages": [pkg("A", ["B"]), pkg("B", ["A"])]}, p, [])
    assert any("dependency cycle" in e for e in errors), errors


def test_unapproved_crate_and_edge() -> None:
    p = base_policy()
    errors = check_arch.evaluate({"packages": [pkg("A", ["C"]), pkg("C", [])]}, p, [])
    assert any("unapproved crate" in e for e in errors), errors
    assert any("disallowed internal edge" in e for e in errors), errors


def test_forbidden_lore_dependency() -> None:
    p = base_policy()
    p["allowed_edges"]["A"] = ["lore-core"]
    errors = check_arch.evaluate({"packages": [pkg("A", ["lore-core"]), pkg("B", [])]}, p, [])
    assert any("forbidden Lore dependency" in e for e in errors), errors


def test_suppression_requirements_and_expiry() -> None:
    today = dt.date(2026, 12, 21)
    errors, valid = check_arch.validate_suppressions(
        [{"crate": "A", "dependency": "lore", "owner": "x"}], today
    )
    assert errors and not valid
    errors, valid = check_arch.validate_suppressions(
        [{"crate": "A", "dependency": "lore", "owner": "x", "reason": "r", "expires": "2026-01-01"}], today
    )
    assert errors and not valid
    errors, valid = check_arch.validate_suppressions(
        [{"crate": "A", "dependency": "lore", "owner": "x", "reason": "r", "expires": "2027-01-01"}], today
    )
    assert not errors and ("A", "lore") in valid


def test_valid_suppression_permits_forbidden_edge() -> None:
    p = base_policy()
    p["allowed_edges"]["A"] = ["tokio"]
    p["forbidden_dependencies"]["A"] = ["tokio"]
    meta = {"packages": [pkg("A", ["tokio"]), pkg("B", [])]}
    today = dt.date(2026, 12, 21)
    errors = check_arch.evaluate(meta, p, [], today)
    assert any("forbidden dependency" in e for e in errors)
    sup = [{"crate": "A", "dependency": "tokio", "owner": "owner", "reason": "test", "expires": "2027-01-01"}]
    errors = check_arch.evaluate(meta, p, sup, today)
    assert errors == [], errors


def main() -> int:
    tests = [v for k, v in sorted(globals().items()) if k.startswith("test_") and callable(v)]
    for t in tests:
        t()
    print(f"architecture tests passed: {len(tests)}")
    return 0


if __name__ == "__main__":
    try:
        sys.exit(main())
    except AssertionError as exc:
        print(f"ARCH TEST FAILED: {exc}", file=sys.stderr)
        sys.exit(3)
