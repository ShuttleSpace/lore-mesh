#!/usr/bin/env python3
"""Run Android real-device SDK + mobile E2E tests and record evidence."""
import argparse, hashlib, json, subprocess, sys, time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
EVID = ROOT / 'docs/phase-5/evidence/P5-01-MOBILE-ANDROID'
ADB_DEFAULT = str(Path.home() / 'Library/Android/sdk/platform-tools/adb')
TARGET = 'platforms/android/build/lo-android-target.apk'
TEST = 'platforms/android/build/lo-android-test.apk'
PKG = 'com.loremesh.loandroid.demo'
RUNNER = 'com.loremesh.loandroid.demo.test/com.loremesh.loandroid.demo.test.LoInstrumentation'


def run(args, timeout=180):
    r = subprocess.run(args, text=True, capture_output=True, timeout=timeout)
    return r.returncode, r.stdout + r.stderr


def sha(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('--device', default='3acc2e3b')
    ap.add_argument('--adb', default=ADB_DEFAULT)
    ap.add_argument('--remote', default='lore://192.168.8.102:41337')
    ap.add_argument('--no-save', action='store_true')
    args = ap.parse_args()
    adb = [args.adb, '-s', args.device]
    rc, out = run(adb + ['get-state'])
    assert rc == 0 and 'device' in out, f'Android device unavailable: {out}'
    for apk in (TARGET, TEST):
        assert (ROOT / apk).exists(), f'missing {apk}; run LO_ANDROID_MOBILE=1 python3 platforms/android/build_android.py'
    EVID.mkdir(parents=True, exist_ok=True)
    logs = {}
    summary = {'schema_version': '1.0', 'device': args.device, 'remote': args.remote,
               'apks': {Path(p).name: sha(ROOT / p) for p in (TARGET, TEST)},
               'checks': [], 'started_at': time.strftime('%Y-%m-%dT%H:%M:%SZ', time.gmtime())}
    rc, prop = run(adb + ['shell', 'getprop', 'ro.product.model; getprop', 'ro.build.version.release; uname -m'])
    summary['device_info'] = prop.strip().splitlines()
    base_http = args.remote.replace('lore://', 'http://').rsplit(':', 1)[0] + ':41339/health_check'
    rc, health = run(['curl', '-s', '-o', '/dev/null', '-w', '%{http_code}', base_http], timeout=15)
    summary['server_health_http'] = health.strip()
    assert health.strip() == '200', f'loreserver not reachable for {args.remote}: {health} {rc}'

    for apk in (TARGET, TEST):
        rc, out = run(adb + ['install', '-r', '-d', '-g', '-t', str(ROOT / apk)], timeout=180)
        assert rc == 0 and 'Success' in out, f'install failed for {apk}: {out}'
    for phase in ('jni', 'grant', 'verify', 'mobile'):
        if phase == 'verify':
            run(adb + ['shell', 'am', 'force-stop', PKG])
        if phase == 'mobile':
            run(adb + ['logcat', '-c'])
        cmd = adb + ['shell', 'am', 'instrument', '-w', '-e', 'phase', phase]
        if phase == 'mobile':
            cmd += ['-e', 'remote', args.remote]
        cmd += [RUNNER]
        rc, out = run(cmd, timeout=240)
        logs[phase] = out
        ok = rc == 0 and 'INSTRUMENTATION_RESULT: passed=true' in out
        summary['checks'].append({'phase': phase, 'passed': ok, 'exit_code': rc})
        print(f'[{phase}] ' + ('PASS' if ok else 'FAIL'))
        if not ok:
            print(out[-3000:])
    if 'mobile' in logs:
        rc, logcat = run(adb + ['logcat', '-d', '-s', 'LO_ANDROID:V'])
        logs['mobile-logcat'] = logcat
    summary['finished_at'] = time.strftime('%Y-%m-%dT%H:%M:%SZ', time.gmtime())
    summary['passed'] = all(c['passed'] for c in summary['checks'])
    if not args.no_save:
        for name, text in logs.items():
            (EVID / f'android-real-device-{name}.log').write_text(text)
        (EVID / 'android-device-e2e-summary.json').write_text(json.dumps(summary, indent=2) + '\n')
    print(json.dumps(summary, indent=2))
    sys.exit(0 if summary['passed'] else 1)


if __name__ == '__main__':
    main()
