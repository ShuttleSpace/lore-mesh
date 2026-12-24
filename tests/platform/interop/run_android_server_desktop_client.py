#!/usr/bin/env python3
"""Reverse interop: Android real device hosts loreserver, desktop packaged lo operates on it."""
import argparse
import hashlib
import json
import os
import re
import shutil
import socket
import subprocess
import sys
import tarfile
import tempfile
import time
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
EVID = ROOT / 'docs/phase-5/evidence/P5-01-MOBILE-ANDROID'
ADB_DEFAULT = str(Path.home() / 'Library/Android/sdk/platform-tools/adb')
TEST_APK = ROOT / 'platforms/android/build/lo-android-test.apk'
TARGET_APK = ROOT / 'platforms/android/build/lo-android-target.apk'
DESKTOP_ARTIFACT = ROOT / 'docs/phase-3/evidence/P3-02-DESKTOP/lore-mesh-0.1.0-darwin-arm64.tar.gz'
RUNNER = 'com.loremesh.loandroid.demo.test/com.loremesh.loandroid.demo.test.LoInstrumentation'
DESKTOP_FILE = 'desktop.txt'
DESKTOP_CONTENT = 'from-desktop-via-android-server'


def run(args, cwd=None, env=None, timeout=180):
    r = subprocess.run([str(a) for a in args], cwd=cwd, env=env, text=True,
                       capture_output=True, timeout=timeout)
    return r.returncode, r.stdout + r.stderr


def wait_health(host, http_port, timeout=45):
    url = f'http://{host}:{http_port}/health_check'
    deadline = time.time() + timeout
    last = ''
    while time.time() < deadline:
        try:
            with urllib.request.urlopen(url, timeout=2) as r:
                if r.status == 200:
                    return
        except Exception as e:
            last = str(e)
        time.sleep(0.4)
    raise RuntimeError(f'Android loreserver health check failed: {last}')


def device_ip(adb):
    rc, out = run(adb + ['shell', 'ip', '-4', 'addr', 'show', 'wlan0'], timeout=20)
    m = re.search(r'inet (\d+\.\d+\.\d+\.\d+)', out)
    if not m:
        raise RuntimeError(f'could not determine Android wlan IP: {out}')
    return m.group(1)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('--device', default='3acc2e3b')
    ap.add_argument('--adb', default=ADB_DEFAULT)
    ap.add_argument('--lore', default='/tmp/lore-target/release/lore')
    ap.add_argument('--desktop-artifact', default=str(DESKTOP_ARTIFACT))
    ap.add_argument('--secret', default='reverse-interop')
    ap.add_argument('--keep-temp', action='store_true')
    args = ap.parse_args()
    adb = [args.adb, '-s', args.device]
    for p in (TEST_APK, TARGET_APK, Path(args.lore), Path(args.desktop_artifact)):
        assert p.exists(), f'missing {p}'
    rc, state = run(adb + ['get-state'], timeout=20)
    assert rc == 0 and state.strip() == 'device', f'Android device unavailable: {state}'
    dev_grpc_port, dev_http_port = 52131, 52132
    rc, fwd_grpc = run(adb + ['forward', 'tcp:0', f'tcp:{dev_grpc_port}'], timeout=20)
    assert rc == 0 and fwd_grpc.strip().isdigit(), f'adb forward grpc failed: {fwd_grpc}'
    rc, fwd_http = run(adb + ['forward', 'tcp:0', f'tcp:{dev_http_port}'], timeout=20)
    assert rc == 0 and fwd_http.strip().isdigit(), f'adb forward http failed: {fwd_http}'
    grpc_port, http_port = int(fwd_grpc.strip()), int(fwd_http.strip())
    tmp = Path(tempfile.mkdtemp(prefix='lo-android-server-desktop-'))
    started = time.strftime('%Y-%m-%dT%H:%M:%SZ', time.gmtime())
    logs = []
    checks = []
    instr = None
    try:
        for apk in (TARGET_APK, TEST_APK):
            rc, out = run(adb + ['install', '-r', '-d', '-g', '-t', str(apk)], timeout=180)
            assert rc == 0 and 'Success' in out, f'install failed {apk}: {out}'
        checks.append({'name': 'mobile target + instrumentation APKs installed', 'passed': True})

        cmd = adb + ['shell', 'am', 'instrument', '-w',
                     '-e', 'phase', 'serve',
                     '-e', 'server_grpc_port', str(dev_grpc_port),
                     '-e', 'server_http_port', str(dev_http_port),
                     '-e', 'server_wait_seconds', '150', RUNNER]
        instr = subprocess.Popen(cmd, text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        wait_health('127.0.0.1', http_port, timeout=60)
        checks.append({'name': 'Android app-hosted real loreserver responds on device LAN IP', 'passed': True})
        logs.append(f'Android loreserver health OK via adb forward localhost:{http_port} -> device:{dev_http_port}')

        dist = tmp / 'desktop-dist'; dist.mkdir()
        with tarfile.open(args.desktop_artifact, 'r:gz') as tf:
            tf.extractall(dist)
        lo = next(dist.glob('*/bin/lo'))
        home = tmp / 'desktop-home'; home.mkdir()
        env = dict(os.environ, HOME=str(home), LO_LORE_BIN=str(args.lore),
                   LO_IDENTITY='desktop-reverse@localhost', TMPDIR=str(tmp))
        repo = tmp / 'desktop-repo'
        url = f'grpc://127.0.0.1:{grpc_port}/reverse-interop-{int(time.time())}'
        def desktop(*a, cwd=repo):
            rc, out = run([str(lo), '--json', *a], cwd=str(cwd), env=env, timeout=120)
            logs.append(f'$ desktop lo {" ".join(a)} -> rc={rc}\n{out.strip()}')
            return rc, out
        rc, out = desktop('init', url, str(repo), cwd=tmp)
        checks.append({'name': 'desktop packaged lo initializes repository on Android-hosted server', 'passed': rc == 0 and '"ok":true' in out})
        (repo / DESKTOP_FILE).write_text(DESKTOP_CONTENT)
        rc, out = desktop('stage', DESKTOP_FILE)
        checks.append({'name': 'desktop stages file against Android-hosted server', 'passed': rc == 0 and '"ok":true' in out})
        rc, out = desktop('commit', 'desktop reverse interop')
        checks.append({'name': 'desktop commits revision against Android-hosted server', 'passed': rc == 0 and '"ok":true' in out})
        rc, out = desktop('push')
        checks.append({'name': 'desktop pushes revision to Android-hosted server', 'passed': rc == 0 and '"ok":true' in out})
        clone = tmp / 'desktop-clone'
        rc, out = desktop('clone', url, str(clone), cwd=tmp)
        ok_clone = rc == 0 and '"ok":true' in out and (clone / DESKTOP_FILE).exists() and (clone / DESKTOP_FILE).read_text() == DESKTOP_CONTENT
        checks.append({'name': 'desktop clones and verifies file from Android-hosted server', 'passed': ok_clone})
    finally:
        if instr is not None:
            instr.terminate()
            try: instr.wait(timeout=10)
            except subprocess.TimeoutExpired: instr.kill()
        for pkg in ('com.loremesh.loandroid.demo.test', 'com.loremesh.loandroid.demo'):
            run(adb + ['shell', 'am', 'force-stop', pkg], timeout=20)
        for lp, dp in ((grpc_port, dev_grpc_port), (http_port, dev_http_port)):
            run(adb + ['forward', '--remove', f'tcp:{lp}'], timeout=20)
        if not args.keep_temp:
            shutil.rmtree(tmp, ignore_errors=True)

    passed = all(c['passed'] for c in checks)
    summary = {
        'schema_version': '1.0',
        'scope': 'Reverse mobile/desktop interop: Android real device hosts real loreserver; packaged macOS desktop lo initializes/stages/commits/pushes/clones',
        'passed': passed,
        'started_at_utc': started,
        'device': args.device,
        'device_ip': device_ip(adb),
        'transport': 'grpc via adb forward TCP (QUIC disabled; device LAN inbound was filtered)',
        'server': {'grpc_port': grpc_port, 'http_port': http_port,
                   'binary': 'libloreserver_cli.so packaged in test APK'},
        'checks': checks,
        'limitations': ['Real physical-device test; server lifecycle is bounded by instrumentation runner and app process; iOS/OHOS clients remain separate tasks.'],
    }
    EVID.mkdir(parents=True, exist_ok=True)
    (EVID / 'android-server-desktop-client.log').write_text('\n'.join(logs) + '\n')
    (EVID / 'android-server-desktop-client-summary.json').write_text(json.dumps(summary, indent=2) + '\n')
    print(json.dumps(summary, indent=2))
    sys.exit(0 if passed else 1)

if __name__ == '__main__':
    main()
