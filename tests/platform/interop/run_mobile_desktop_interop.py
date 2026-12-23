#!/usr/bin/env python3
"""Mobile (Android real device) <-> Desktop (packaged macOS lo) interop E2E via a real loreserver."""
import argparse
import hashlib
import json
import os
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
ANDROID_FILE = 'android.txt'
DESKTOP_CONTENT = 'from-desktop-interop'
ANDROID_CONTENT = 'from-android-interop'


def run(args, cwd=None, env=None, timeout=180):
    r = subprocess.run([str(a) for a in args], cwd=cwd, env=env, text=True,
                       capture_output=True, timeout=timeout)
    return r.returncode, r.stdout + r.stderr


def sha256(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def host_ip():
    s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    try:
        s.connect(('8.8.8.8', 80))
        return s.getsockname()[0]
    finally:
        s.close()


def free_ports():
    for _ in range(100):
        with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
            s.bind(('0.0.0.0', 0))
            port = s.getsockname()[1]
        try:
            with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as u:
                u.bind(('0.0.0.0', port))
        except OSError:
            continue
        with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as h:
            h.bind(('0.0.0.0', 0))
            http_port = h.getsockname()[1]
        if http_port != port:
            return port, http_port
    raise RuntimeError('could not allocate free ports')


def wait_health(http_port, timeout=20):
    deadline = time.time() + timeout
    url = f'http://127.0.0.1:{http_port}/health_check'
    last = ''
    while time.time() < deadline:
        try:
            with urllib.request.urlopen(url, timeout=2) as r:
                if r.status == 200:
                    return
        except Exception as e:
            last = str(e)
        time.sleep(0.3)
    raise RuntimeError(f'loreserver health check failed: {last}')


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('--device', default='3acc2e3b')
    ap.add_argument('--adb', default=ADB_DEFAULT)
    ap.add_argument('--loreserver', default='/tmp/lore-target/release/loreserver')
    ap.add_argument('--lore', default='/tmp/lore-target/release/lore')
    ap.add_argument('--desktop-artifact', default=str(DESKTOP_ARTIFACT))
    ap.add_argument('--host-ip', default='')
    ap.add_argument('--keep-temp', action='store_true')
    ap.add_argument('--no-save', action='store_true')
    args = ap.parse_args()
    adb = [args.adb, '-s', args.device]
    for path in (TEST_APK, TARGET_APK, Path(args.loreserver), Path(args.lore), Path(args.desktop_artifact)):
        assert path.exists(), f'missing {path}'
    rc, state = run(adb + ['get-state'], timeout=20)
    assert rc == 0 and state.strip() == 'device', f'Android device unavailable: {state}'
    ip = args.host_ip or host_ip()
    port, http_port = free_ports()
    started_at = time.strftime('%Y-%m-%dT%H:%M:%SZ', time.gmtime())
    tmp = Path(tempfile.mkdtemp(prefix='lo-mobile-desktop-interop-'))
    logs = []
    checks = []

    def check(ok, name):
        checks.append({'name': name, 'passed': bool(ok)})
        logs.append(('PASS ' if ok else 'FAIL ') + name)
        print(('PASS ' if ok else 'FAIL ') + name)
        return ok

    server = None
    try:
        server_dir = tmp / 'server'
        server_dir.mkdir()
        server_home = tmp / 'server-home'
        server_home.mkdir()
        server_env = dict(os.environ,
                          HOME=str(server_home),
                          TMPDIR=str(server_dir),
                          LORE__SERVER__GRPC__PORT=str(port),
                          LORE__SERVER__QUIC__PORT=str(port),
                          LORE__SERVER__HTTP__PORT=str(http_port))
        server_log = server_dir / 'loreserver.log'
        with server_log.open('w') as lf:
            server = subprocess.Popen([args.loreserver], cwd=server_dir, env=server_env,
                                      stdout=lf, stderr=subprocess.STDOUT)
        wait_health(http_port)
        logs.append(f'loreserver started: quic/tcp={port} http={http_port} pid={server.pid}')
        check(True, 'fresh real loreserver starts and /health_check returns 200')

        dist = tmp / 'desktop-dist'
        dist.mkdir()
        with tarfile.open(args.desktop_artifact, 'r:gz') as tf:
            tf.extractall(dist)
        lo = next(dist.glob('*/bin/lo'))
        desktop_home = tmp / 'desktop-home'
        desktop_home.mkdir()
        desktop_env = dict(os.environ,
                           HOME=str(desktop_home),
                           LO_LORE_BIN=str(args.lore),
                           LO_IDENTITY='desktop-interop@localhost',
                           TMPDIR=str(tmp))
        repo_url = f'lore://{ip}:{port}/mobile-desktop-interop-{int(time.time())}'
        desk_repo = tmp / 'desktop-repo'

        def desktop(*a, cwd=desk_repo):
            rc, out = run([lo, '--json', *a], cwd=cwd, env=desktop_env)
            logs.append(f'$ desktop lo {" ".join(a)} -> rc={rc}\n{out.strip()}')
            return rc, out

        rc, out = desktop('init', repo_url, str(desk_repo), cwd=tmp)
        check(rc == 0 and '"ok":true' in out and (Path(desk_repo) / '.lore').exists(),
              'desktop packaged lo init creates interop repository')
        (Path(desk_repo) / DESKTOP_FILE).write_text(DESKTOP_CONTENT)
        rc, out = desktop('stage', DESKTOP_FILE)
        check(rc == 0 and '"ok":true' in out, 'desktop stages interop seed file')
        rc, out = desktop('commit', 'desktop interop seed')
        check(rc == 0 and '"ok":true' in out and 'desktop interop seed' in out,
              'desktop commits interop seed revision')
        rc, out = desktop('push')
        check(rc == 0 and '"ok":true' in out, 'desktop pushes revision to shared loreserver')

        for apk in (TARGET_APK, TEST_APK):
            rc, out = run(adb + ['install', '-r', '-d', '-g', '-t', str(apk)], timeout=180)
            assert rc == 0 and 'Success' in out, f'install failed {apk}: {out}'
        check(True, 'mobile target + instrumentation APKs installed')

        cmd = adb + ['shell', 'am', 'instrument', '-w', '-e', 'phase', 'interop',
                     '-e', 'interop_url', repo_url,
                     '-e', 'interop_desktop_file', DESKTOP_FILE,
                     '-e', 'interop_desktop_content', DESKTOP_CONTENT,
                     '-e', 'interop_android_file', ANDROID_FILE,
                     '-e', 'interop_android_content', ANDROID_CONTENT, RUNNER]
        rc, out = run(cmd, timeout=300)
        logs.append(f'$ adb am instrument phase=interop -> rc={rc}\n{out.strip()}')
        print(out)
        ok = rc == 0 and 'INSTRUMENTATION_RESULT: passed=true' in out
        check(ok, 'mobile clones desktop revision, commits changes, pushes to shared loreserver')

        rc, out = desktop('sync')
        logs.append(f'$ desktop lo sync -> rc={rc}\n{out.strip()}')
        desk_a = Path(desk_repo) / ANDROID_FILE
        desk_d = Path(desk_repo) / DESKTOP_FILE
        check(rc == 0 and '"ok":true' in out and desk_a.exists() and desk_a.read_text() == ANDROID_CONTENT,
              'desktop sync receives android-created revision')
        check(desk_d.exists() and desk_d.read_text() == ANDROID_CONTENT,
              'desktop sync receives mobile update to desktop file')
        rc, out = desktop('log')
        check(rc == 0 and '"ok":true' in out and 'android interop' in out,
              'desktop log records mobile interop commit')

        passed = all(c['passed'] for c in checks)
        summary = {
            'schema_version': '1.0',
            'platforms': {'mobile': 'Android real device (Redmi K30 Pro Zoom Edition, Android 12, arm64)',
                          'desktop': 'macOS arm64 packaged desktop lo artifact'},
            'device': args.device,
            'remote': repo_url,
            'ports': {'lore': port, 'http': http_port},
            'artifacts': {
                'desktop_artifact_sha256': sha256(args.desktop_artifact),
                'target_apk_sha256': sha256(TARGET_APK),
                'test_apk_sha256': sha256(TEST_APK),
            },
            'checks': checks,
            'passed': passed,
            'started_at': started_at,
            'finished_at': time.strftime('%Y-%m-%dT%H:%M:%SZ', time.gmtime()),
        }
        if not args.no_save:
            EVID.mkdir(parents=True, exist_ok=True)
            (EVID / 'mobile-desktop-interop.log').write_text('\n'.join(logs) + '\n')
            (EVID / 'mobile-desktop-interop-summary.json').write_text(json.dumps(summary, indent=2) + '\n')
        print(json.dumps(summary, indent=2))
        return 0 if passed else 1
    finally:
        if server is not None:
            server.terminate()
            try:
                server.wait(timeout=5)
            except subprocess.TimeoutExpired:
                server.kill()
        if not args.keep_temp:
            shutil.rmtree(tmp, ignore_errors=True)
        else:
            print('kept temp dir:', tmp)


if __name__ == '__main__':
    sys.exit(main())
