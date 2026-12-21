#!/usr/bin/env python3
"""Integration tests: WP lifecycle, lease safety, RPC, gate negative cases."""
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent


class AgentLoopTest(unittest.TestCase):
    def test_demo_loop(self):
        proc = subprocess.run([sys.executable, "-m", "tools.agent.demo_loop"], cwd=ROOT, capture_output=True, text=True, check=False)
        self.assertEqual(proc.returncode, 0, proc.stderr + proc.stdout)
        self.assertIn("agent loop demo passed", proc.stdout)

    def test_rpc_roundtrip(self):
        with tempfile.TemporaryDirectory() as tmp:
            wp = json.loads((ROOT / "work-packages/demo/P0-DEMO-01.json").read_text())
            reqs = [
                {"jsonrpc": "2.0", "id": 1, "method": "wp.create", "params": {"task": wp}},
                {"jsonrpc": "2.0", "id": 2, "method": "wp.claim", "params": {"task_id": wp["id"], "owner": "a", "ttl_seconds": 30}},
                {"jsonrpc": "2.0", "id": 3, "method": "wp.claim", "params": {"task_id": wp["id"], "owner": "b", "ttl_seconds": 30}},
                {"jsonrpc": "2.0", "id": 4, "method": "events.list", "params": {"task_id": wp["id"]}},
                {"jsonrpc": "2.0", "method": "wp.claim", "params": {"task_id": wp["id"], "owner": "c"}},
                {"jsonrpc": "2.0", "id": 5, "method": "nope", "params": {}},
            ]
            proc = subprocess.run(
                [sys.executable, "-m", "tools.agent.rpc", "--db", str(Path(tmp) / "a.sqlite")],
                cwd=ROOT, input="".join(json.dumps(r) + "\n" for r in reqs),
                capture_output=True, text=True, check=False,
            )
            self.assertEqual(proc.returncode, 0, proc.stderr)
            replies = [json.loads(line) for line in proc.stdout.splitlines() if line.strip()]
            self.assertEqual(len(replies), 5)  # notification without id gets no reply
            self.assertEqual(replies[0]["result"]["id"], wp["id"])
            self.assertEqual(replies[1]["result"]["status"], "RUNNING")
            self.assertEqual(replies[2]["error"]["code"], -32000)
            self.assertEqual(replies[3]["result"][0]["type"], "task.claimed")
            self.assertEqual(replies[4]["error"]["code"], -32601)


if __name__ == "__main__":
    unittest.main()
