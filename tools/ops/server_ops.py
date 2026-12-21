#!/usr/bin/env python3
"""Wrap official lo-server snapshot/restore/verify commands for operations."""
import argparse, json, subprocess, sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SERVER = ROOT / 'target/debug/lo-server'


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('action', choices=['backup', 'restore', 'verify'])
    ap.add_argument('--state-dir')
    ap.add_argument('--out')
    ap.add_argument('--snapshot')
    ap.add_argument('--target')
    a = ap.parse_args()
    subprocess.run(['cargo', 'build', '-p', 'lo-server'], cwd=ROOT, check=True, capture_output=True)
    if a.action == 'backup':
        if not a.state_dir or not a.out: ap.error('backup needs --state-dir and --out')
        args = [str(SERVER), 'snapshot', '--state-dir', a.state_dir, '--out', a.out]
        r = subprocess.run(args, cwd=ROOT, text=True)
        sys.exit(r.returncode)
    if a.action == 'restore':
        if not a.snapshot or not a.target: ap.error('restore needs --snapshot and --target (empty/new path)')
        r = subprocess.run([str(SERVER), 'restore', '--snapshot', a.snapshot, '--target', a.target], cwd=ROOT, text=True)
        sys.exit(r.returncode)
    target = a.snapshot or a.state_dir
    if not target: ap.error('verify needs --snapshot or --state-dir')
    r = subprocess.run([str(SERVER), 'verify', '--state-dir', target], cwd=ROOT, text=True)
    sys.exit(r.returncode)


if __name__ == '__main__':
    main()
