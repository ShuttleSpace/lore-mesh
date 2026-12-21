#!/usr/bin/env python3
"""P0-08 contract tests: machine-readable error/event schemas, CLI JSON
envelopes, stable exit codes, redaction and event replay idempotency."""
from __future__ import annotations

import json
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
FAILURES: list[str] = []


def check(condition: bool, message: str) -> None:
    if not condition:
        FAILURES.append(message)


def load_json(path: Path) -> dict:
    return json.loads(path.read_text())


def test_schemas() -> None:
    error_schema = load_json(ROOT / "contracts/json-schema/errors/api-error.schema.json")
    check(error_schema["$schema"].startswith("http://json-schema.org/draft-07"), "error schema draft")
    required = set(error_schema["required"])
    check(required == {"code", "category", "message", "retryable", "recovery", "correlation_id"}, "error required fields")
    categories = set(error_schema["properties"]["category"]["enum"])
    exit_codes = load_json(ROOT / "contracts/json-schema/errors/exit-codes.json")
    check(set(exit_codes["categories"]) == categories, "exit code categories match error schema")
    check(len(set(exit_codes["categories"].values())) == len(categories), "exit codes are unique per category")

    envelope_schema = load_json(ROOT / "contracts/json-schema/errors/cli-envelope.schema.json")
    check(set(envelope_schema["required"]) == {"schema_version", "ok", "command", "data", "error"}, "cli envelope required fields")
    event_schema = load_json(ROOT / "contracts/events/event-envelope.schema.json")
    expected = {"schema_version", "event_id", "sequence", "kind", "class", "occurred_at", "operation_id", "correlation_id", "payload"}
    check(expected.issubset(set(event_schema["required"])), "event envelope required fields")
    check({"domain", "task", "audit", "progress"} == set(event_schema["properties"]["class"]["enum"]), "event classes")


def run_cli(*args: str) -> tuple[int, str, str]:
    binary = ROOT / "target/debug/lo"
    if not binary.exists():
        subprocess.run(["cargo", "build", "--quiet", "-p", "lo-cli"], cwd=ROOT, check=True)
    p = subprocess.run([str(binary), *args], cwd=ROOT, text=True, capture_output=True)
    return p.returncode, p.stdout, p.stderr


def test_cli_snapshots() -> None:
    code, out, err = run_cli("--json", "version")
    check(code == 0 and err == "", f"version exit/err: {code} {err}")
    env = json.loads(out)
    check(env == {
        "schema_version": "1.0",
        "ok": True,
        "command": "version",
        "data": {"version": "0.1.0", "contract_version": "1.0.0"},
        "error": None,
    }, f"version snapshot: {env}")

    code, out, err = run_cli("--json", "task-status", "RUNNING")
    check(code == 0, "task-status RUNNING exit")
    env = json.loads(out)
    check(env["data"] == {"state": "RUNNING", "terminal": False, "must_query_before_retry": False}, "task-status data")
    check(set(env) == {"schema_version", "ok", "command", "data", "error"}, "envelope keys")

    code, out, err = run_cli("--json", "task-status", "OUTCOME_UNKNOWN")
    env = json.loads(out)
    check(env["data"]["must_query_before_retry"] is True and env["data"]["terminal"] is False, "outcome unknown flags")

    code, out, err = run_cli("--json", "task-status", "BOGUS")
    check(code == 3, f"validation exit code expected 3 got {code}")
    check(out == "", "error output must be on stderr")
    env = json.loads(err)
    check(env["ok"] is False and env["error"]["category"] == "VALIDATION", "validation error envelope")
    check(env["error"]["code"] == "INVALID_TASK_STATE", "validation error code")

    code, out, err = run_cli("--json")
    check(code == 2, f"usage exit code expected 2 got {code}")
    check(json.loads(err)["error"]["code"] == "USAGE_ERROR", "usage error envelope")

    code, out, err = run_cli("--jsonl", "version")
    check(code == 0 and len(out.strip().splitlines()) == 1, "jsonl emits exactly one line")


def test_cargo_contract_tests() -> None:
    for label, args in [
        ("redaction-and-exit-codes", ["cargo", "test", "--quiet", "-p", "lo-api", "redaction_and_exit_codes"]),
        ("event-replay-idempotency", ["cargo", "test", "--quiet", "-p", "lo-state-store", "events_are_append_only_and_replay_idempotent"]),
    ]:
        p = subprocess.run(args, cwd=ROOT, text=True, capture_output=True)
        check(p.returncode == 0, f"{label} failed: {p.stdout}\n{p.stderr}")


def main() -> int:
    test_schemas()
    test_cli_snapshots()
    test_cargo_contract_tests()
    if FAILURES:
        print("P0-08 contract tests FAILED:")
        for f in FAILURES:
            print(f" - {f}")
        return 1
    print("P0-08 contract tests passed: schemas, CLI snapshots, exit codes, redaction, event replay idempotency")
    return 0


if __name__ == "__main__":
    sys.exit(main())
