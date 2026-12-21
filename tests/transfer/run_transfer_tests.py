#!/usr/bin/env python3
"""P2-03 transfer frame, capability scope, flow control and resume tests."""
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]


def run(args, timeout=120):
    p = subprocess.run(args, cwd=ROOT, text=True, capture_output=True, timeout=timeout)
    if p.returncode != 0:
        raise AssertionError(f"command failed {args}: rc={p.returncode}\nstdout={p.stdout}\nstderr={p.stderr}")
    return p


def main():
    # Unit tests cover MAX_FRAME_PAYLOAD, window credit, duplicate frame resume,
    # capability subject/repo/direction/size/TTL/operation binding and compression bombs.
    p = run(['cargo', 'test', '-p', 'lo-sync-engine', '--', '--nocapture'])
    print(p.stdout)
    # Server conformance covers scoped capability tokens, byte limit, expiry,
    # interrupted session resume/dedupe and REGISTERED/REMOTE_CONFIRMED state checks.
    p2 = run(['cargo', 'test', '-p', 'lo-server-core', 'transfer_capability', '--', '--nocapture'])
    print(p2.stdout)
    print('PASS transfer frame payload/window/backpressure/capability/resume/memory-budget/server flow tests')


if __name__ == '__main__':
    main()
