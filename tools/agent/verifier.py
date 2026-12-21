#!/usr/bin/env python3
"""Independent evidence verifier: rejects self-approval and empty evidence."""
from pathlib import Path


def verify_evidence(task_id, executor_id, verifier_id, evidence_dir, expected_evidence, command_results):
    reasons = []
    if not verifier_id or not executor_id:
        reasons.append("executor_id and verifier_id are required")
    elif verifier_id == executor_id:
        reasons.append("self-approval rejected: verifier must differ from executor")
    evidence_dir = Path(evidence_dir)
    if not evidence_dir.is_dir():
        reasons.append(f"missing evidence directory: {evidence_dir}")
    for name in expected_evidence:
        path = evidence_dir / name
        if not path.is_file():
            reasons.append(f"missing expected evidence: {name}")
        elif path.stat().st_size == 0:
            reasons.append(f"empty evidence: {name}")
    if not command_results:
        reasons.append("no command results recorded")
    for result in command_results:
        if result.get("exit_code") != 0:
            reasons.append(f"command failed: {result.get('argv')} exit={result.get('exit_code')}")
        log = Path(result.get("log", ""))
        if not log.is_file() or log.stat().st_size == 0:
            reasons.append(f"empty or missing command log: {log}")
    return {"task_id": task_id, "executor_id": executor_id, "verifier_id": verifier_id,
            "independent": bool(verifier_id and executor_id and verifier_id != executor_id),
            "accepted": not reasons, "reasons": reasons}
