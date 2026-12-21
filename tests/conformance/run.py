#!/usr/bin/env python3
"""Unified Conformance Kit runner for Phase 0.

Runs the Rust lo-conformance binary (Domain/Host/SDK/Storage mock contracts +
explicit REAL placeholder), validates Evidence Records against the schema
shape, and verifies deterministic fault injection + cleanup.
"""
from __future__ import annotations

import hashlib
import json
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
BINARY = ROOT / "target/debug" / ("lo-conformance.exe" if os.name == "nt" else "lo-conformance")
RESULTS = ROOT / "tests/conformance/results"


def sha256(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def identity_env() -> dict[str, str]:
    env = os.environ.copy()
    commit = "uncommitted"
    try:
        p = subprocess.run(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True, capture_output=True)
        if p.returncode == 0 and p.stdout.strip():
            commit = p.stdout.strip()
    except OSError:
        pass
    toolchain = subprocess.run(["rustc", "--version"], text=True, capture_output=True).stdout.strip() or "unknown"
    lore_sha = "unknown"
    lore_commit = ROOT / "docs/phase-minus-1/lore-baseline/lore-commit.txt"
    if lore_commit.exists():
        lore_sha = lore_commit.read_text().strip() or "unknown"
    env["LO_GIT_COMMIT"] = commit
    env["LO_TOOLCHAIN"] = toolchain
    env["LO_LORE_SHA"] = lore_sha
    return env


def validate_record(record: dict) -> list[str]:
    errors: list[str] = []
    required = {
        "schema_version", "evidence_id", "kind", "source", "case_id", "status",
        "commit", "toolchain", "lore_sha", "runner_version", "started_at",
        "duration_ms", "details", "artifacts",
    }
    if set(record) != required:
        errors.append(f"record keys mismatch: {sorted(record)}")
        return errors
    if record["schema_version"] != "1.0":
        errors.append("schema_version must be 1.0")
    if record["kind"] not in {"MOCK", "REAL"}:
        errors.append(f"bad kind {record['kind']}")
    if record["status"] not in {"PASS", "FAIL", "NOT_RUN", "SKIPPED"}:
        errors.append(f"bad status {record['status']}")
    for key in ("evidence_id", "source", "case_id", "commit", "toolchain", "lore_sha", "runner_version", "started_at"):
        if not isinstance(record[key], str) or not record[key].strip():
            errors.append(f"{key} must be non-empty")
    if not isinstance(record["duration_ms"], int) or record["duration_ms"] < 0:
        errors.append("duration_ms must be non-negative int")
    if record["kind"] == "MOCK" and (
        record["source"].lower().startswith("real-")
        or record["source"].lower().startswith("device-")
        or "lore-real" in record["source"].lower()
    ):
        errors.append("MOCK evidence cannot claim a real source")
    for artifact in record["artifacts"]:
        if not isinstance(artifact, dict) or set(artifact) != {"path", "sha256"}:
            errors.append("bad artifact entry")
        elif len(artifact["sha256"]) != 64 or any(c not in "0123456789abcdef" for c in artifact["sha256"].lower()):
            errors.append("artifact sha256 must be 64 hex chars")
    return errors


def validate_fixtures() -> list[str]:
    errors: list[str] = []
    fixture_dir = ROOT / "tests/fixtures"
    required = ["repo.json", "revisions.json", "fragments.json", "links.json", "bundle.json"]
    for name in required:
        path = fixture_dir / name
        if not path.exists():
            errors.append(f"missing fixture {name}")
            continue
        try:
            data = json.loads(path.read_text())
        except json.JSONDecodeError as exc:
            errors.append(f"invalid fixture JSON {name}: {exc}")
            continue
        if data.get("schema_version") != "1.0":
            errors.append(f"fixture {name} missing schema_version 1.0")
    catalog = ROOT / "docs/phase-0/evidence/P0-09/fixture-catalog.json"
    if catalog.exists():
        cat = json.loads(catalog.read_text())
        for item in cat.get("fixtures", []):
            p = ROOT / item["path"]
            if not p.exists():
                errors.append(f"catalog fixture missing: {item['path']}")
            elif sha256(p) != item["sha256"]:
                errors.append(f"catalog hash mismatch: {item['path']}")
    return errors


def run_runner(env: dict[str, str]) -> tuple[list[dict], str]:
    subprocess.run(["cargo", "build", "--quiet", "-p", "lo-testkit", "--bin", "lo-conformance"], cwd=ROOT, check=True)
    p = subprocess.run([str(BINARY)], cwd=ROOT, env=env, text=True, capture_output=True)
    if p.returncode != 0:
        raise RuntimeError(f"lo-conformance failed ({p.returncode}): {p.stderr}\n{p.stdout}")
    records = [json.loads(line) for line in p.stdout.splitlines() if line.strip()]
    RESULTS.mkdir(parents=True, exist_ok=True)
    (RESULTS / "latest.jsonl").write_text("\n".join(json.dumps(r, sort_keys=True) for r in records) + "\n")
    return records, p.stdout


def main() -> int:
    env = identity_env()
    errors: list[str] = []
    errors.extend(validate_fixtures())
    records, _ = run_runner(env)
    for r in records:
        errors.extend(f"{r.get('case_id')}: {e}" for e in validate_record(r) if isinstance(e, str))
    mock_cases = {r["case_id"]: r for r in records if r["kind"] == "MOCK"}
    for expected in ("domain-task-contract", "host-capability-contract", "sdk-task-handle-contract", "storage-idempotency-contract"):
        rec = mock_cases.get(expected)
        if not rec:
            errors.append(f"missing conformance case {expected}")
        elif rec["status"] != "PASS":
            errors.append(f"case {expected} status {rec['status']}")
    real = [r for r in records if r["kind"] == "REAL"]
    if not real:
        errors.append("missing explicit REAL placeholder record")
    for r in real:
        if r["source"].lower().startswith("real-") and r["status"] != "NOT_RUN":
            errors.append("REAL environment record must not claim PASS in Phase 0")
    if not any(r["kind"] == "MOCK" and "commit" in r and r["commit"] for r in records):
        errors.append("records must carry commit/toolchain/lore_sha")

    # Deterministic fault injection: two runs identical, temp directory cleaned.
    p1 = subprocess.run([str(BINARY), "--fault-demo"], cwd=ROOT, env=env, text=True, capture_output=True, check=True)
    p2 = subprocess.run([str(BINARY), "--fault-demo"], cwd=ROOT, env=env, text=True, capture_output=True, check=True)
    if p1.stdout != p2.stdout:
        errors.append("fault demo is not repeatable")
    demo = json.loads(p1.stdout)
    if not (demo.get("ok") and demo.get("repeatable") and demo.get("cleanup_ok")):
        errors.append(f"fault demo failed: {demo}")
    if (Path(tempfile.gettempdir()) / "lo-fault-demo").exists():
        errors.append("fault demo temp dir was not cleaned")
    if demo.get("failures") != [
        "network:https://fixture.invalid/b:unavailable",
        "fs:fixture-b.bin:full",
        "process:killed",
    ]:
        errors.append(f"unexpected fault failures: {demo.get('failures')}")

    if errors:
        print("CONFORMANCE FAILED:")
        for e in errors:
            print(f" - {e}")
        return 1
    print(f"conformance passed: {len(mock_cases)} MOCK cases, {len(real)} REAL placeholder (NOT_RUN), fault demo repeatable and cleaned")
    print(f"evidence: {RESULTS / 'latest.jsonl'}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
