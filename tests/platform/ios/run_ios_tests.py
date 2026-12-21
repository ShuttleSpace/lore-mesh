#!/usr/bin/env python3
"""Build iOS simulator Rust lib + Swift smoke, run on booted simulator; probe real device."""
import json, subprocess, sys, tempfile, os, glob
from pathlib import Path
ROOT = Path(__file__).resolve().parents[3]
def run(args, **kw):
    print('+', ' '.join(map(str,args)), flush=True)
    return subprocess.run(args, check=kw.pop('check', True), text=True, capture_output=kw.pop('capture', False), **kw)
def main():
    ev = ROOT/'docs/phase-3/evidence/P3-03-IOS'; ev.mkdir(parents=True, exist_ok=True)
    tc = Path.home()/'.rustup/toolchains/1.99.1-aarch64-apple-darwin'
    env = dict(os.environ, RUSTC=str(tc/'bin/rustc'))
    r = subprocess.run([str(tc/'bin/cargo'),'build','--manifest-path',str(ROOT/'Cargo.toml'),'-p','lo-ffi','--target','aarch64-apple-ios-sim','--release'], cwd='/tmp', text=True, capture_output=True, env=env)
    (ev/'ios-simulator-rust-build.log').write_text(r.stdout+r.stderr)
    assert r.returncode == 0, r.stderr[-1000:]
    lib = ROOT/'target/aarch64-apple-ios-sim/release/liblo_ffi.a'
    assert lib.exists()
    sdk = run(['xcrun','--sdk','iphonesimulator','--show-sdk-path'], capture=True).stdout.strip()
    outbin = ev/'ios_smoke_sim'
    cmd = ['xcrun','swiftc','-sdk',sdk,'-target','arm64-apple-ios17.0-simulator','-I',str(ROOT/'bindings/swift/Sources/Lo/include'), str(ROOT/'tests/platform/ios/ios_smoke.swift'), str(lib), '-o', str(outbin)]
    b = run(cmd, check=False)
    if b.returncode != 0:
        print('SIMULATOR_BUILD FAILED'); sys.exit(1)
    # run binary inside booted simulator if available
    sims = run(['xcrun','simctl','list','devices','booted'], capture=True).stdout
    if 'Booted' not in sims:
        print('NEEDS_USER_INPUT no booted iOS simulator'); sys.exit(2)
    run(['xcrun','simctl','spawn','booted',str(outbin)])
    # real device probe
    dev = subprocess.run(['xcrun','xctrace','list','devices'], text=True, capture_output=True).stdout
    (ev/'ios-device-probe.log').write_text(dev)
    physical = [l for l in dev.splitlines() if 'iOS' in l and 'Simulator' not in l and 'iPhone' in l or ('iPad' in l and 'Simulator' not in l)]
    report = {
      'simulator_build':'PASS','simulator_runtime':'PASS on booted arm64 iOS simulator',
      'device_e2e':'NEEDS_USER_INPUT' if not physical else 'DEVICE_AVAILABLE',
      'device_probe_lines':physical[:5],
      'file_authorization_revoke_lifecycle':'NOT_VERIFIED_NEEDS_USER_INPUT_AND_APP_LIFECYCLE_IMPLEMENTATION',
      'support_level':'EXPERIMENTAL'
    }
    (ev/'ios-capability-report.json').write_text(json.dumps(report,indent=2)+'\n')
    print('IOS_SMOKE_RESULT', json.dumps(report))
if __name__=='__main__': main()
