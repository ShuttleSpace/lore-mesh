#!/usr/bin/env python3
"""P2-04 sync plan, remote coordination, CAS, link closure and partial results."""
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]


def run(args, timeout=120):
    p = subprocess.run(args, cwd=ROOT, text=True, capture_output=True, timeout=timeout)
    if p.returncode != 0:
        raise AssertionError(f"command failed {args}: rc={p.returncode}\nstdout={p.stdout}\nstderr={p.stderr}")
    return p


def main():
    p = run(['cargo', 'test', '-p', 'lo-sync-engine', '--', '--nocapture'])
    print(p.stdout)
    p2 = run(['cargo', 'test', '-p', 'lo-sync-engine', '--test', 'two_client_e2e', '--', '--nocapture'])
    print(p2.stdout)
    print('PASS sync plan stale/CAS/link closure/divergence/two-client/partial-success/cancel/outcome-unknown tests')


if __name__ == '__main__':
    main()
