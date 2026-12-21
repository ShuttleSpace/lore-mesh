#!/usr/bin/env python3
"""End-to-end WP lifecycle demo plus lease/verifier/gate negative checks."""
import json
import tempfile
import time
from pathlib import Path

from .gate_checker import check_gate
from .orchestrator import run_work_package
from .store import Store, StoreError
from .verifier import verify_evidence

ROOT = Path(__file__).resolve().parent.parent.parent


def expect_error(fn, code):
    try:
        fn()
    except StoreError as exc:
        assert exc.code == code, f"expected {code}, got {exc.code}: {exc.message}"
        return
    raise AssertionError(f"expected StoreError {code}")


def main():
    lines = []
    with tempfile.TemporaryDirectory(prefix="lo-agent-demo-") as tmp:
        tmp = Path(tmp)
        db = tmp / "agent.sqlite"
        store = Store(db)

        # 1. Duplicate claim prevention and stale-lease outcome requirement.
        wp = json.loads((ROOT / "work-packages/demo/P0-DEMO-01.json").read_text())
        store.put_task("LEASE-1", "lease test", {"id": "LEASE-1"})
        store.claim("LEASE-1", "agent-a", ttl_seconds=60)
        expect_error(lambda: store.claim("LEASE-1", "agent-b", ttl_seconds=60), "LEASE_HELD")
        lines.append("lease duplicate claim rejected: LEASE_HELD")
        store.conn.execute("UPDATE tasks SET lease_expires=? WHERE id=?", (time.time() - 1, "LEASE-1"))
        expect_error(lambda: store.claim("LEASE-1", "agent-b", ttl_seconds=60), "STALE_LEASE_UNRESOLVED")
        store.resolve_stale_lease("LEASE-1", "supervisor", "observed: no process started")
        claimed = store.claim("LEASE-1", "agent-b", ttl_seconds=60)
        assert claimed["lease_owner"] == "agent-b"
        lines.append("stale lease blocked until observed outcome recorded, then reclaimed")

        # 2. Self-approval and empty evidence rejected.
        ev = tmp / "empty-verifier"
        ev.mkdir()
        (ev / "handoff.json").write_text("")
        verdict = verify_evidence("T", "agent-a", "agent-a", ev, ["handoff.json"], [])
        assert not verdict["accepted"] and any("self-approval" in r for r in verdict["reasons"])
        assert any("empty evidence" in r for r in verdict["reasons"])
        lines.append("self-approval and empty evidence rejected")

        # 3. Demo PASS lifecycle (P0-DEMO-01).
        out1 = tmp / "evidence-01"
        res1 = run_work_package(ROOT / "work-packages/demo/P0-DEMO-01.json", db, "agent-executor", "independent-verifier", out1, cwd=ROOT)
        assert res1["status"] == "PASSED", res1
        lines.append("P0-DEMO-01 PASSED with independent verifier and non-empty evidence")

        # 4. NEEDS_USER_INPUT stops without side effects (P0-DEMO-02).
        out2 = tmp / "evidence-02"
        res2 = run_work_package(ROOT / "work-packages/demo/P0-DEMO-02.json", db, "agent-executor", "independent-verifier", out2, cwd=ROOT)
        assert res2["status"] == "NEEDS_USER_INPUT", res2
        assert (out2 / "handoff.json").is_file()
        lines.append("P0-DEMO-02 NEEDS_USER_INPUT handoff written")

        # 5. Gate negative/positive cases.
        good = {"schema_version": "1.0", "phase_id": "PHASE_X", "terminal_state": "passed",
                "evidence_root": str(tmp), "gate_decision": "PASS",
                "tasks": [{"task_id": "T1", "status": "PASS", "acceptance": [{"criterion": "c", "status": "PASS"}],
                           "evidence": [str(out1 / "contract-test.log")]}]}
        good_path = tmp / "good.json"
        good_path.write_text(json.dumps(good))
        assert check_gate(good_path, ROOT)["next_phase_allowed"] is True

        for label, mutate in [
            ("task not PASS", lambda d: d["tasks"][0].update(status="FAIL")),
            ("missing evidence", lambda d: d["tasks"][0].update(evidence=["does-not-exist.log"])),
            ("gate blocked", lambda d: d.update(gate_decision="BLOCKED")),
            ("task acceptance FAIL", lambda d: d["tasks"][0]["acceptance"][0].update(status="FAIL")),
        ]:
            bad = json.loads(json.dumps(good))
            mutate(bad)
            bad_path = tmp / "bad.json"
            bad_path.write_text(json.dumps(bad))
            summary = check_gate(bad_path, ROOT)
            assert summary["ok"] is False and summary["next_phase_allowed"] is False, (label, summary)
            lines.append(f"gate negative test passed: {label}")
        lines.append("agent loop demo passed")
        store.close()

    print("\n".join(lines))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
