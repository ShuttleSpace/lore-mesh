#!/usr/bin/env python3
"""Local no-shell executor with bounded timeout and captured logs."""
import os
import shlex
import subprocess
import time
from pathlib import Path


def run_argv(argv, cwd, log_path, timeout=120, env=None):
    parts = argv if isinstance(argv, list) else shlex.split(argv)
    if not parts:
        raise ValueError("empty command")
    log_path = Path(log_path)
    log_path.parent.mkdir(parents=True, exist_ok=True)
    start = time.time()
    try:
        proc = subprocess.run(
            parts, cwd=str(cwd), env=env, capture_output=True, text=True,
            timeout=timeout, check=False,
        )
        output = (proc.stdout or "") + (proc.stderr or "")
        exit_code = proc.returncode
        timed_out = False
    except subprocess.TimeoutExpired as exc:
        output = (exc.stdout or "") + (exc.stderr or "") if isinstance(exc.stdout, str) else ""
        exit_code = 124
        timed_out = True
    duration = time.time() - start
    log_path.write_text(output)
    return {
        "argv": parts, "cwd": str(cwd), "exit_code": exit_code,
        "timed_out": timed_out, "duration_seconds": round(duration, 4),
        "log": str(log_path), "output_bytes": len(output.encode()),
    }


class LocalExecutor:
    def __init__(self, actor, cwd, timeout=120):
        self.actor = actor
        self.cwd = Path(cwd)
        self.timeout = timeout

    def run(self, argv, log_path):
        return run_argv(argv, self.cwd, log_path, self.timeout)
