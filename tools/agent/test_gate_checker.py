#!/usr/bin/env python3
"""Gate checker negative/positive tests: failure must block the next phase."""
import json
import tempfile
import unittest
from pathlib import Path

from tools.agent.gate_checker import check_gate


class GateCheckerTest(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = Path(self.tmp.name)
        (self.root / "evidence.log").write_text("non-empty evidence\n")
        self.good = {
            "schema_version": "1.0", "phase_id": "PHASE_TEST", "terminal_state": "passed",
            "evidence_root": "evidence.log", "gate_decision": "PASS",
            "tasks": [{"task_id": "T1", "status": "PASS",
                       "acceptance": [{"criterion": "c1", "status": "PASS"}],
                       "evidence": ["evidence.log"]}],
        }

    def tearDown(self):
        self.tmp.cleanup()

    def _check(self, data):
        path = self.root / "result.json"
        path.write_text(json.dumps(data, ensure_ascii=False))
        return check_gate(path, self.root)

    def test_pass(self):
        self.assertTrue(self._check(self.good)["next_phase_allowed"])

    def test_task_failed_blocks(self):
        data = json.loads(json.dumps(self.good)); data["tasks"][0]["status"] = "FAIL"
        out = self._check(data)
        self.assertFalse(out["ok"]); self.assertFalse(out["next_phase_allowed"])

    def test_missing_evidence_blocks(self):
        data = json.loads(json.dumps(self.good)); data["tasks"][0]["evidence"] = ["missing.log"]
        out = self._check(data)
        self.assertFalse(out["ok"]); self.assertIn("missing evidence", " ".join(out["reasons"]))

    def test_empty_evidence_blocks(self):
        (self.root / "empty.log").write_text("")
        data = json.loads(json.dumps(self.good)); data["tasks"][0]["evidence"] = ["empty.log"]
        out = self._check(data)
        self.assertFalse(out["ok"]); self.assertIn("empty evidence", " ".join(out["reasons"]))

    def test_gate_not_pass_blocks(self):
        data = json.loads(json.dumps(self.good)); data["gate_decision"] = "BLOCKED"
        out = self._check(data)
        self.assertFalse(out["ok"]); self.assertFalse(out["next_phase_allowed"])

    def test_needs_user_input_blocks(self):
        data = json.loads(json.dumps(self.good)); data["terminal_state"] = "needs_user_input"
        out = self._check(data)
        self.assertFalse(out["ok"]); self.assertFalse(out["next_phase_allowed"])


if __name__ == "__main__":
    unittest.main()
