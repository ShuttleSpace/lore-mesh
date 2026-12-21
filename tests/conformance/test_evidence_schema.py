#!/usr/bin/env python3
"""Evidence Record schema validation tests for P0-09."""
from __future__ import annotations

import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SCHEMA = ROOT / "schemas/evidence-record.schema.json"
RESULTS = ROOT / "tests/conformance/results/latest.jsonl"
FAILURES: list[str] = []


def check(cond: bool, msg: str) -> None:
    if not cond:
        FAILURES.append(msg)


def validate_schema() -> dict:
    schema = json.loads(SCHEMA.read_text())
    check(schema.get("$schema", "").startswith("http://json-schema.org/draft-07"), "schema draft-07")
    required = set(schema.get("required", []))
    expected = {
        "schema_version", "evidence_id", "kind", "source", "case_id", "status",
        "commit", "toolchain", "lore_sha", "runner_version", "started_at",
        "duration_ms", "details", "artifacts",
    }
    check(required == expected, f"required fields mismatch: {required ^ expected}")
    check(set(schema["properties"]["kind"]["enum"]) == {"MOCK", "REAL"}, "kind enum")
    check(set(schema["properties"]["status"]["enum"]) == {"PASS", "FAIL", "NOT_RUN", "SKIPPED"}, "status enum")
    artifact_props = schema["properties"]["artifacts"]["items"]["properties"]
    check("path" in artifact_props and "sha256" in artifact_props, "artifact shape")
    return schema


def validate_record(rec: dict) -> list[str]:
    errors = []
    if rec.get("schema_version") != "1.0":
        errors.append("schema_version")
    if rec.get("kind") not in {"MOCK", "REAL"}:
        errors.append("kind")
    if rec.get("status") not in {"PASS", "FAIL", "NOT_RUN", "SKIPPED"}:
        errors.append("status")
    if not isinstance(rec.get("duration_ms"), int) or rec["duration_ms"] < 0:
        errors.append("duration_ms")
    if not isinstance(rec.get("artifacts"), list):
        errors.append("artifacts")
    else:
        for a in rec["artifacts"]:
            if not (isinstance(a, dict) and set(a) == {"path", "sha256"}):
                errors.append("artifact fields")
            elif len(a["sha256"]) != 64 or any(c not in "0123456789abcdef" for c in a["sha256"].lower()):
                errors.append("artifact sha256")
    if rec.get("kind") == "MOCK" and str(rec.get("source", "")).lower().startswith(("real-", "device-", "lore-real")):
        errors.append("mock-claims-real")
    for key in ("evidence_id", "source", "case_id", "commit", "toolchain", "lore_sha", "runner_version", "started_at"):
        if not isinstance(rec.get(key), str) or not rec[key].strip():
            errors.append(key)
    return errors


def main() -> int:
    validate_schema()
    check(RESULTS.exists(), "conformance results latest.jsonl must exist (run tests/conformance/run.py first)")
    if RESULTS.exists():
        records = [json.loads(line) for line in RESULTS.read_text().splitlines() if line.strip()]
        check(len(records) >= 4, "expected conformance records")
        for rec in records:
            for e in validate_record(rec):
                FAILURES.append(f"{rec.get('case_id')}: {e}")
        kinds = {r.get("kind") for r in records}
        check(kinds == {"MOCK", "REAL"}, f"expected both MOCK and REAL records, got {kinds}")
        real_records = [r for r in records if r.get("kind") == "REAL"]
        check(all(r.get("status") == "NOT_RUN" for r in real_records), "REAL must be NOT_RUN in Phase 0")

    # Negative validation checks on in-memory records.
    base = {
        "schema_version": "1.0", "evidence_id": "ev", "kind": "MOCK", "source": "domain",
        "case_id": "case", "status": "PASS", "commit": "c", "toolchain": "t", "lore_sha": "s",
        "runner_version": "1.0.0", "started_at": "0", "duration_ms": 0, "details": "",
        "artifacts": [],
    }
    check(validate_record(base) == [], "valid base record")
    bad = dict(base)
    bad["kind"] = "MOCK"
    bad["source"] = "real-lore"
    check("mock-claims-real" in validate_record(bad), "MOCK cannot claim real source")
    bad2 = dict(base)
    bad2["artifacts"] = [{"path": "a", "sha256": "xyz"}]
    check("artifact sha256" in validate_record(bad2), "bad artifact hash rejected")

    if FAILURES:
        print("EVIDENCE SCHEMA TESTS FAILED:")
        for f in FAILURES:
            print(f" - {f}")
        return 1
    print("evidence schema tests passed: schema, positive records, MOCK/REAL separation, negative records")
    return 0


if __name__ == "__main__":
    sys.exit(main())
