#!/usr/bin/env python3
"""Local CI dry-run: PR, Mainline, Nightly and Release lanes with clean-env checks."""
import json
import subprocess
import sys
from datetime import datetime, timezone
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent.parent
PYTHON = sys.executable
LO_DEV = str(ROOT / "tools/lo-dev")
LANES = {
    "PR": ([PYTHON, LO_DEV, "check"], [PYTHON, LO_DEV, "test"]),
    "Mainline": ([PYTHON, LO_DEV, "test"],),
    "Nightly": ([PYTHON, LO_DEV, "test-conformance"], [PYTHON, str(ROOT / "tests/conformance/run.py")]),
    "Release": ([PYTHON, LO_DEV, "check"], [PYTHON, LO_DEV, "test"]),
}


def run_lane(name):
    results = []
    for command in LANES[name]:
        proc = subprocess.run(command, cwd=str(ROOT), capture_output=True, text=True, check=False)
        results.append({"command": " ".join(command), "exit_code": proc.returncode,
                        "output_tail": ((proc.stdout or "") + (proc.stderr or ""))[-1000:]})
    return {"lane": name, "ok": all(r["exit_code"] == 0 for r in results), "steps": results}


def main():
    summary = {"kind": "ci-dry-run", "lanes": [run_lane(name) for name in LANES],
               "ok": True, "generated_at": datetime.now(timezone.utc).isoformat()}
    summary["ok"] = all(lane["ok"] for lane in summary["lanes"])
    print(json.dumps(summary, ensure_ascii=False, indent=2))
    return 0 if summary["ok"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
