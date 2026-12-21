#!/usr/bin/env python3
"""P4-04 host full-chain E2E plus cross-platform evidence aggregation."""
import json, platform, subprocess, sys, time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
OUT = ROOT / 'docs/phase-4/evidence/P4-04-RC-RELEASE'
STEPS = [
    ('deterministic_checks', [sys.executable, 'tools/lo-dev', 'check']),
    ('conflict_session', [sys.executable, 'tests/conflict/run_conflict_tests.py']),
    ('sync_engine', [sys.executable, 'tests/sync/run_sync_tests.py']),
    ('bundle_v1', [sys.executable, 'tests/bundle/run_bundle_tests.py']),
    ('backup_restore', [sys.executable, 'tests/operations/test_backup_restore.py']),
    ('fault_injection', [sys.executable, 'tests/fault-injection/run_fault_tests.py']),
]


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    log = []
    results = []
    ok = True
    for name, cmd in STEPS:
        start = time.time()
        p = subprocess.run(cmd, cwd=ROOT, text=True, capture_output=True, timeout=600)
        status = 'PASS' if p.returncode == 0 else 'FAIL'
        results.append({'step': name, 'command': ' '.join(cmd), 'exit_code': p.returncode, 'status': status,
                        'seconds': round(time.time() - start, 2)})
        log.append(f'===== {name} rc={p.returncode} =====\n{p.stdout}\n{p.stderr}\n')
        if p.returncode != 0:
            ok = False
            break
    (OUT / 'e2e-host.log').write_text('\n'.join(log))
    matrix = {
        'schema_version': '1.0', 'host': f"{platform.system().lower()}-{platform.machine().lower()}",
        'generated_at': '2026-12-21', 'host_results': results,
        'platforms': {
            'macos-arm64': {'status': 'PASS_HOST_E2E' if ok else 'FAIL_HOST_E2E',
                            'evidence': ['docs/phase-4/evidence/P4-04-RC-RELEASE/e2e-host.log']},
            'windows-x64': {'status': 'CI_TEST_ONLY', 'evidence': ['https://github.com/ShuttleSpace/lore-mesh/actions/runs/50729393081'],
                            'note': 'GitHub Actions CI test matrix PASS; no packaged install/E2E/perf on Windows host.'},
            'linux-x64': {'status': 'CI_TEST_ONLY', 'evidence': ['https://github.com/ShuttleSpace/lore-mesh/actions/runs/50729393081'],
                          'note': 'GitHub Actions CI test matrix PASS; no packaged install/E2E/perf on Linux host.'},
            'android-arm64': {'status': 'PARTIAL_REAL_DEVICE', 'evidence': ['docs/phase-3/evidence/P3-04-ANDROID/android-device-matrix.json'],
                              'note': 'Real device JNI/SAF PASS from Phase 3; local VCS/sync/bundle loop NOT_IMPLEMENTED/BLOCKED.'},
            'ios-simulator': {'status': 'PARTIAL_SIMULATOR', 'evidence': ['docs/phase-3/evidence/P3-03-IOS/ios-sdk-conformance.log'],
                              'note': 'Simulator SDK lifecycle/cancel PASS; full app E2E not present.'},
            'ios-device': {'status': 'BLOCKED', 'evidence': ['docs/phase-3/evidence/P3-03-IOS/ios-device-probe.log'],
                           'note': 'No physical iOS device/signing/provisioning.'}},
        'host_e2e_ok': ok,
    }
    (OUT / 'cross-platform-e2e-matrix.json').write_text(json.dumps(matrix, indent=2) + '\n')
    print(json.dumps({'host_e2e_ok': ok, 'steps': results}))
    return 0 if ok else 1


if __name__ == '__main__':
    raise SystemExit(main())
