#!/usr/bin/env python3
"""Regression tests for Stable platform promotion gating."""
import copy
import importlib.util
import json
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
spec = importlib.util.spec_from_file_location("verify_release", ROOT / "tools/release/verify_release.py")
mod = importlib.util.module_from_spec(spec)
spec.loader.exec_module(mod)


def make_fixture(root):
    evidence = root / "evidence/stable.json"
    evidence.parent.mkdir(parents=True)
    evidence.write_text(json.dumps({"status": "STABLE", "checks": ["install", "upgrade"]}))
    return {
        "platforms": [
            {
                "platform": "macos-arm64",
                "support_level": "Stable",
                "stable_gate": "PASS",
                "evidence": ["evidence/stable.json"],
            },
            {
                "platform": "windows-x64",
                "support_level": "Experimental",
                "evidence": ["https://example.invalid/run"],
            },
        ]
    }


def case(name, mutate, expect_error):
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        matrix = make_fixture(root)
        mutate(root, matrix)
        stable, errors = mod.validate_platform_matrix(matrix, root)
        if expect_error:
            assert errors, f"{name}: expected an error"
        else:
            assert not errors, f"{name}: unexpected errors {errors}"
        return stable, errors


def main():
    stable, _ = case("valid", lambda root, m: None, False)
    assert stable == ["macos-arm64"], stable

    case("missing_gate", lambda root, m: m["platforms"][0].pop("stable_gate"), True)
    case("not_run_gate", lambda root, m: m["platforms"][0].update(stable_gate="NOT_RUN"), True)
    case("url_only", lambda root, m: m["platforms"][0].update(evidence=["https://example.invalid/x"]), True)
    case("missing_file", lambda root, m: m["platforms"][0].update(evidence=["evidence/missing.json"]), True)
    case("unknown_level", lambda root, m: m["platforms"][1].update(support_level="Spike"), True)

    def blocked_evidence(root, matrix):
        (root / "evidence/stable.json").write_text(json.dumps({"status": "NOT_RUN"}))

    stable, errors = case("blocked_evidence", blocked_evidence, True)
    assert any("NOT_RUN" in e for e in errors), errors
    print("release gate tests passed: 6")


if __name__ == "__main__":
    main()
