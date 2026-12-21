#!/usr/bin/env python3
"""Measure quiesced backup RPO observation and restore RTO on this host (macOS/local)."""
import json, os, platform, shutil, socket, subprocess, sys, tempfile, time, urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SERVER = ROOT / 'target/debug/lo-server'


def free_port():
    s = socket.socket(); s.bind(('127.0.0.1', 0)); p = s.getsockname()[1]; s.close(); return p


def http(method, url, token=None, body=None):
    data = None if body is None else json.dumps(body).encode()
    req = urllib.request.Request(url, data=data, method=method)
    if token: req.add_header('Authorization', 'Bearer ' + token)
    if body is not None: req.add_header('Content-Type', 'application/json')
    with urllib.request.urlopen(req, timeout=5) as r:
        return r.status, json.loads(r.read() or b'{}')


def wait_health(port, timeout=10):
    end = time.perf_counter() + timeout
    while time.perf_counter() < end:
        try:
            if http('GET', f'http://127.0.0.1:{port}/health')[0] == 200: return
        except Exception: time.sleep(0.02)
    raise RuntimeError('health timeout')


def start(state, port):
    p = subprocess.Popen([str(SERVER), 'serve', '--state-dir', str(state), '--bind', f'127.0.0.1:{port}'],
                         stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    wait_health(port)
    return p


def stop(p):
    if p and p.poll() is None:
        p.terminate()
        try: p.wait(timeout=5)
        except subprocess.TimeoutExpired: p.kill(); p.wait()


def dir_bytes(d):
    return sum(f.stat().st_size for f in Path(d).rglob('*') if f.is_file())


def main():
    out_path = Path(sys.argv[1] if len(sys.argv) > 1 else ROOT / 'docs/phase-4/evidence/P4-03-BACKUP-DR/rpo-rto-measurement.json')
    out_path.parent.mkdir(parents=True, exist_ok=True)
    subprocess.run(['cargo', 'build', '-p', 'lo-server'], cwd=ROOT, check=True, capture_output=True)
    tmp = Path(tempfile.mkdtemp(prefix='lo-rpo-rto-'))
    state = tmp / 'state'; state.mkdir()
    port = free_port()
    p = start(state, port)
    base = f'http://127.0.0.1:{port}'
    try:
        admin = (state / 'admin.token').read_text().strip()
        for i in range(10):
            http('POST', base + '/v1/identities', admin, {'issuer': 'https://idp.example', 'subject': f'u{i}', 'scopes': ['repo:read', 'repo:write', 'repo:create']})
            http('POST', base + '/v1/repositories', admin, {'name': f'r{i}'})
    finally:
        stop(p)
    cycles = []
    for i in range(3):
        snap = tmp / f'snap{i}'
        t0 = time.perf_counter()
        r = subprocess.run([str(SERVER), 'snapshot', '--state-dir', str(state), '--out', str(snap)], text=True, capture_output=True, check=True)
        backup_s = time.perf_counter() - t0
        target = tmp / f'restored{i}'
        t1 = time.perf_counter()
        subprocess.run([str(SERVER), 'restore', '--snapshot', str(snap), '--target', str(target)], text=True, capture_output=True, check=True)
        t2 = time.perf_counter()
        subprocess.run([str(SERVER), 'verify', '--state-dir', str(target)], text=True, capture_output=True, check=True)
        t3 = time.perf_counter()
        port2 = free_port()
        p2 = start(target, port2)
        t4 = time.perf_counter()
        stop(p2)
        cycles.append({
            'iteration': i + 1,
            'backup_seconds': round(backup_s, 4),
            'restore_seconds': round(t2 - t1, 4),
            'verify_seconds': round(t3 - t2, 4),
            'server_start_health_seconds': round(t4 - t3, 4),
            'rto_seconds': round((t2 - t1) + (t3 - t2) + (t4 - t3), 4),
            'snapshot_bytes': dir_bytes(snap),
        })
    # Observe RPO window: write after snapshot, no new snapshot, then restore and confirm that write is absent.
    snap_last = tmp / 'snap2'
    snap_manifest = json.loads((snap_last / 'backup-manifest.json').read_text())
    port3 = free_port()
    p3 = start(state, port3)
    base3 = f'http://127.0.0.1:{port3}'
    try:
        admin = (state / 'admin.token').read_text().strip()
        t_write = time.time()
        st, _ = http('POST', base3 + '/v1/repositories', admin, {'name': 'after-last-snapshot'})
        assert st == 201
    finally:
        stop(p3)
    restored_check = tmp / 'rpo-check'
    subprocess.run([str(SERVER), 'restore', '--snapshot', str(snap_last), '--target', str(restored_check)], text=True, capture_output=True, check=True)
    port4 = free_port()
    p4 = start(restored_check, port4)
    try:
        admin4 = (restored_check / 'admin.token').read_text().strip()
        st, repos = http('GET', f'http://127.0.0.1:{port4}/v1/repositories', admin4)
        names = [r['name'] for r in repos.get('items', [])]
        assert 'after-last-snapshot' not in names, names
    finally:
        stop(p4)
    result = {
        'schema_version': '1.0',
        'measured_on': {'os': platform.system(), 'arch': platform.machine(), 'python': platform.python_version()},
        'method': 'quiesced lo-server snapshot/restore/verify + server health start; no private store copying',
        'cycles': cycles,
        'rpo': {
            'model': 'offline/quiesced snapshot; writes after last successful snapshot are not captured',
            'observed_lost_write_window_seconds': round(t_write - snap_manifest['created_at'], 3),
            'observed_after_snapshot_write_absent_in_restore': True,
            'note': 'RPO is the operator snapshot interval, not zero; this drill measures the observed exposure of one post-snapshot write.'
        },
        'rto': {
            'max_measured_seconds': max(c['rto_seconds'] for c in cycles),
            'median_measured_seconds': sorted(c['rto_seconds'] for c in cycles)[1],
            'scope': 'restore local state + manifest verification + isolated server health; excludes DNS/LB/operator approval'
        },
        'limits': ['Local single-host measurement only; not a cross-platform guarantee.', 'State includes control-plane JSON/audit; no large binary/blob repository data was present in this drill.']
    }
    out_path.write_text(json.dumps(result, indent=2) + '\n')
    print(json.dumps(result, indent=2))
    shutil.rmtree(tmp, ignore_errors=True)


if __name__ == '__main__':
    main()
