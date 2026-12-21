#!/usr/bin/env python3
"""Claim -> execute -> independent verify -> status/handoff."""
import json
import shlex
import time
from pathlib import Path

from . import wp_validate
from .executor import LocalExecutor
from .store import Store, StoreError
from .verifier import verify_evidence


def _write_json(path, data):
    Path(path).write_text(json.dumps(data, indent=2, ensure_ascii=False) + "\n")


def _write_events(store, task_id, path):
    events = store.list_events(task_id)
    Path(path).write_text("".join(json.dumps(e, sort_keys=True) + "\n" for e in events))


def _needs_approval(wp, store, task_id):
    if "approval precondition check" in wp.get("verification", []):
        approvals = store.approvals(task_id)
        return not any(a["approved"] for a in approvals)
    return False


def run_work_package(wp_path, db_path, executor_id, verifier_id, evidence_dir, cwd=".", ttl_seconds=300, timeout=120):
    wp = json.loads(Path(wp_path).read_text())
    errors = wp_validate.validate_work_package(wp)
    if errors:
        raise ValueError("; ".join(errors))
    task_id = wp["id"]
    evidence_dir = Path(evidence_dir)
    evidence_dir.mkdir(parents=True, exist_ok=True)
    store = Store(db_path)
    store.put_task(task_id, wp["title"], wp)
    claimed = store.claim(task_id, executor_id, ttl_seconds)
    result = {"task_id": task_id, "status": None, "executor_id": executor_id, "verifier_id": verifier_id,
              "evidence_dir": str(evidence_dir), "claimed_status": claimed["status"]}

    if _needs_approval(wp, store, task_id):
        handoff = {
            "task_id": task_id, "status": "NEEDS_USER_INPUT",
            "missing_inputs": ["explicit user approval for a real external environment"],
            "missing_evidence": [],
            "reason": "Approval precondition not satisfied; no external side effect was attempted.",
            "next_action": "Ask the user to approve the real external environment, or keep the task blocked.",
        }
        _write_json(evidence_dir / "handoff.json", handoff)
        _write_events(store, task_id, evidence_dir / "events.jsonl")
        store.update_status(task_id, "NEEDS_USER_INPUT", actor=executor_id)
        store.append_event(None, task_id, "task.handoff_written", {"path": str(evidence_dir / "handoff.json")})
        _write_events(store, task_id, evidence_dir / "events.jsonl")
        result.update({"status": "NEEDS_USER_INPUT", "handoff": handoff})
        store.close()
        return result

    expected = list(wp.get("expected_evidence", []))
    log_candidates = [n for n in expected if n.endswith(".log") and n not in ("events.jsonl",)]
    executor = LocalExecutor(executor_id, cwd, timeout)
    command_results = []
    for idx, command in enumerate(wp.get("verification", [])):
        log_name = log_candidates[idx] if idx < len(log_candidates) else f"command-{idx + 1}.log"
        result_cmd = executor.run(command, evidence_dir / log_name)
        store.append_event(None, task_id, "task.command_finished", result_cmd)
        command_results.append(result_cmd)

    # Orchestrator-owned artifacts exist before verification, then get their final content.
    _write_events(store, task_id, evidence_dir / "events.jsonl")
    _write_json(evidence_dir / "handoff.json", {"task_id": task_id, "status": "REVIEW", "pending_verification": True})
    verdict = verify_evidence(task_id, executor_id, verifier_id, evidence_dir, expected, command_results)
    store.append_event(None, task_id, "task.verified", verdict)
    handoff = {
        "task_id": task_id,
        "status": "PASSED" if verdict["accepted"] else "FAILED",
        "executor_id": executor_id,
        "verifier_id": verifier_id,
        "verification": verdict,
        "commands": command_results,
        "evidence": [str(evidence_dir / n) for n in expected],
    }
    final_status = "PASSED" if verdict["accepted"] else "FAILED"
    store.update_status(task_id, final_status, actor=verifier_id)
    _write_json(evidence_dir / "handoff.json", handoff)
    _write_events(store, task_id, evidence_dir / "events.jsonl")
    result.update({"status": final_status, "verdict": verdict, "handoff": handoff})
    store.close()
    return result
