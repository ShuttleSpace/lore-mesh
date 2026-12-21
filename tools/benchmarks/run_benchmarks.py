#!/usr/bin/env python3
"""P4-02 local baseline benchmark for desktop host (bundle export/verify/import)."""
import json, os, platform, shutil, subprocess, sys, tempfile, time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
LO = ROOT / 'target/debug/lo'
OUT = ROOT / 'docs/phase-4/evidence/P4-02-FAULT-PERFORMANCE/performance-baseline.json'
CAPS_MS = {'bundle_export': 5000, 'bundle_verify': 3000, 'bundle_import': 5000}


def run(args, check=True, timeout=120):
    p = subprocess.run([str(a) for a in args], cwd=ROOT, text=True, capture_output=True, timeout=timeout)
    if check and p.returncode != 0:
        raise AssertionError(f'{args}: {p.returncode}\n{p.stdout}\n{p.stderr}')
    return p


def main():
    update = '--check-only' not in sys.argv
    run(['cargo', 'build', '-p', 'lo-cli'], check=True)
    tmp = Path(tempfile.mkdtemp(prefix='lo-bench-'))
    try:
        objs = []
        payload = os.urandom(64 * 1024)
        for i in range(50):
            p = tmp / f'obj-{i}.bin'; p.write_bytes(payload[:max(1, len(payload) - i)])
            objs += ['--object', f'obj/{i}={p}']
        bundle = tmp / 'dataset.lobundle'
        samples = {'bundle_export': [], 'bundle_verify': [], 'bundle_import': []}
        total_bytes = 0
        for it in range(3):
            out = tmp / f'dataset-{it}.lobundle'
            t = time.perf_counter()
            run([LO, '--json', 'bundle', 'export', '--output', out, '--bundle-id', f'bench-{it}'] + objs + ['--new-head', f'rev-{it}'])
            samples['bundle_export'].append((time.perf_counter() - t) * 1000)
            total_bytes = out.stat().st_size
            t = time.perf_counter()
            run([LO, '--json', 'bundle', 'verify', '--input', out])
            samples['bundle_verify'].append((time.perf_counter() - t) * 1000)
            repo = tmp / f'repo-{it}'
            t = time.perf_counter()
            run([LO, '--json', 'bundle', 'import', '--input', out, '--repo', repo, '--branch', 'refs/heads/main', '--new-head', f'rev-{it}'])
            samples['bundle_import'].append((time.perf_counter() - t) * 1000)
        med = lambda xs: sorted(xs)[len(xs) // 2]
        host = f"{platform.system().lower()}-{platform.machine().lower()}"
        metrics = {}
        for k, xs in samples.items():
            metrics[k] = {
                'samples_ms': [round(x, 2) for x in xs],
                'median_ms': round(med(xs), 2),
                'absolute_cap_ms': CAPS_MS[k],
                'within_absolute_cap': med(xs) <= CAPS_MS[k],
            }
        previous = None
        if OUT.exists():
            previous = json.loads(OUT.read_text())
        regressions = []
        historical = {}
        if previous and previous.get('host') == host and previous.get('dataset', {}).get('objects') == len(objs):
            for k, m in metrics.items():
                prev_med = previous['metrics'][k]['median_ms']
                limit = prev_med * 2.5 + 50.0
                historical[k] = {'previous_median_ms': prev_med, 'regression_limit_ms': round(limit, 2),
                                 'within_historical_limit': m['median_ms'] <= limit}
                if m['median_ms'] > limit:
                    regressions.append(f'{k}: {m["median_ms"]}ms > historical limit {limit:.2f}ms')
        else:
            for k, m in metrics.items():
                historical[k] = {'previous_median_ms': None, 'note': 'baseline first recorded run; absolute caps apply'}
        cap_fail = [k for k, m in metrics.items() if not m['within_absolute_cap']]
        result = {
            'schema_version': '1.0', 'task_id': 'P4-02-FAULT-PERFORMANCE', 'generated_at': '2026-12-21',
            'host': host, 'toolchain': {'rustc': run(['rustc', '--version']).stdout.strip(), 'python': platform.python_version()},
            'dataset': {'objects': len(objs), 'object_bytes_each': len(payload), 'bundle_bytes': total_bytes},
            'metrics': metrics, 'historical_baseline': historical,
            'absolute_caps_pass': not cap_fail, 'historical_regression_pass': not regressions,
            'regressions': regressions,
            'platform_matrix': {
                'macos-arm64': 'MEASURED on this host (desktop)',
                'android-arm64': 'BLOCKED: no Android performance harness/benchmark APK for local VCS/sync/bundle loop',
                'ios-arm64': 'BLOCKED: no physical iOS device/signing and no iOS benchmark harness',
                'windows-x64': 'BLOCKED: no runner',
                'linux-x64': 'BLOCKED: no runner (CI ubuntu runner exists but no approved standard device baseline)',
            },
            'limits': ['Debug-ish local build? binary is cargo build debug; captured as baseline for this host.', 'No network/battery/CPU/memory measurements in this baseline.']
        }
        if update:
            OUT.parent.mkdir(parents=True, exist_ok=True)
            OUT.write_text(json.dumps(result, indent=2) + '\n')
        print(json.dumps({'host': host, 'medians_ms': {k: v['median_ms'] for k, v in metrics.items()},
                          'cap_fail': cap_fail, 'regressions': regressions, 'written': str(OUT)}))
        if cap_fail or regressions:
            sys.exit(1)
    finally:
        shutil.rmtree(tmp, ignore_errors=True)


if __name__ == '__main__':
    main()
