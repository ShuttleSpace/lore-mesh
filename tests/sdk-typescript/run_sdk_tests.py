#!/usr/bin/env python3
import subprocess, sys
from pathlib import Path
ROOT = Path(__file__).resolve().parents[2]
TS = ROOT / 'bindings/typescript'
def run(args, **kw):
    print('+', ' '.join(map(str, args)), flush=True)
    p = subprocess.run(args, cwd=kw.pop('cwd', TS), **kw)
    if p.returncode != 0: sys.exit(p.returncode)
run(['npm', 'install', '--no-audit', '--no-fund', '--ignore-scripts'])
run(['node', 'tools/generate.mjs'])
run(['node', 'tools/check_drift.mjs'])
run(['npx', 'tsc', '-p', 'tsconfig.json'])
run(['node', 'tests/conformance.mjs'])
run(['node', 'tests/runtime_browser.mjs'])
run(['node', 'tools/write_release_manifest.mjs'])
print('PASS typescript SDK full conformance suite')
