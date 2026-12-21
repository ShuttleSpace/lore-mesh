#!/usr/bin/env python3
"""P2-06 conflict classification, session durability, resolver/validator and asset groups."""
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]


def run(args, timeout=120):
    p = subprocess.run(args, cwd=ROOT, text=True, capture_output=True, timeout=timeout)
    if p.returncode != 0:
        raise AssertionError(f"command failed {args}: rc={p.returncode}\nstdout={p.stdout}\nstderr={p.stderr}")
    return p


def main():
    for crate in ['lo-diff-core', 'lo-extension-api', 'lo-extension-runtime', 'lo-merge-core']:
        p = run(['cargo', 'test', '-p', crate, '--', '--nocapture'])
        print(p.stdout)
    print('PASS conflict classification/session resume/versioned concurrent decisions/validator failure/'
          'untrusted resolver rejection/binary whole-version/asset-group trusted+approval/CAS revalidation tests')


if __name__ == '__main__':
    main()
