#!/usr/bin/env python3
"""P4-03 backup/restore drill: snapshot, tamper detection, isolated restore, API check."""
import json, os, shutil, signal, socket, subprocess, sys, tempfile, time, urllib.error, urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SERVER = ROOT / 'target/debug/lo-server'
LO = ROOT / 'target/debug/lo'


def run(args, check=True, timeout=60):
    p = subprocess.run(args, cwd=ROOT, text=True, capture_output=True, timeout=timeout)
    if check and p.returncode != 0:
        raise AssertionError(f"command failed {args}: rc={p.returncode}\nstdout={p.stdout}\nstderr={p.stderr}")
    return p


def free_port():
    s = socket.socket(); s.bind(('127.0.0.1', 0)); p = s.getsockname()[1]; s.close(); return p


def http(method, url, token=None, body=None):
    data = None if body is None else json.dumps(body).encode()
    req = urllib.request.Request(url, data=data, method=method)
    if token: req.add_header('Authorization', 'Bearer ' + token)
    if body is not None: req.add_header('Content-Type', 'application/json')
    try:
        with urllib.request.urlopen(req, timeout=5) as r:
            return r.status, json.loads(r.read() or b'{}')
    except urllib.error.HTTPError as e:
        return e.code, json.loads(e.read() or b'{}')


def wait_health(port, timeout=10):
    deadline = time.time() + timeout
    while time.time() < deadline:
        try:
            st, body = http('GET', f'http://127.0.0.1:{port}/health')
            if st == 200: return body
        except Exception:
            pass
        time.sleep(0.05)
    raise AssertionError('health not ready')


def start_server(state_dir, port):
    log = open(str(state_dir) + '.log', 'ab')
    p = subprocess.Popen([str(SERVER), 'serve', '--state-dir', str(state_dir), '--bind', f'127.0.0.1:{port}'],
                         stdout=log, stderr=subprocess.STDOUT)
    wait_health(port)
    return p


def stop(p):
    if p and p.poll() is None:
        p.terminate()
        try: p.wait(timeout=5)
        except subprocess.TimeoutExpired: p.kill(); p.wait()


def main():
    run(['cargo', 'build', '-p', 'lo-server', '-p', 'lo-cli'])
    tmp = Path(tempfile.mkdtemp(prefix='lo-p4-03-'))
    srv = tmp / 'server-state'; srv.mkdir()
    p1 = start_server(srv, free_port())
    port1 = int([a for a in p1.args if a.startswith('127.0.0.1:')][0].split(':')[1])
    base = f'http://127.0.0.1:{port1}'
    try:
        admin = (srv / 'admin.token').read_text().strip()
        st, ident = http('POST', base + '/v1/identities', admin,
                         {'issuer': 'https://idp.example', 'subject': 'alice',
                          'scopes': ['repo:read', 'repo:write', 'repo:create', 'catalog:read', 'audit:read']})
        assert st == 201, (st, ident)
        tok, iid = ident['token'], ident['identity']['identity_id']
        st, repo = http('POST', base + '/v1/repositories', tok, {'name': 'dr-repo'})
        assert st == 201, (st, repo)
        rid = repo['repo_id']
        st, pub = http('POST', base + f'/v1/repositories/{rid}/publish', tok,
                       {'branch': 'main', 'expected_head': '', 'new_head': 'rev-dr-1', 'operation_id': 'dr-1'})
        assert st == 200, (st, pub)
        st, br = http('GET', base + f'/v1/repositories/{rid}/branches', admin)
        assert st == 200, (st, br)
        assert json.dumps(br).find('rev-dr-1') >= 0, br
        print('PASS pre-backup repo/ref/identity/token operational')
    finally:
        stop(p1)

    snap1 = tmp / 'snap1'
    out = run([str(SERVER), 'snapshot', '--state-dir', str(srv), '--out', str(snap1)])
    m = json.loads(out.stdout)
    assert m['consistency'] == 'COMPLETE', m
    manifest = json.loads((snap1 / 'backup-manifest.json').read_text())
    assert manifest['schema_version'] == '1.0' and len(manifest['files']) >= 6
    assert any(f['path'] == 'events.jsonl' for f in manifest['files'])
    comps = {c['name']: c for c in manifest['components']}
    assert comps['control-plane']['consistency'] == 'COMPLETE', manifest
    assert comps['repository-blobs']['consistency'] == 'NOT_INCLUDED' and comps['repository-blobs'].get('reason'), manifest
    assert run([str(SERVER), 'verify', '--state-dir', str(snap1)]).returncode == 0
    print('PASS snapshot COMPLETE with checksum manifest, component scope and audit verification')

    # Corrupt source state/audit, snapshot must be marked INCOMPLETE, restore must refuse.
    bad_src = tmp / 'bad-src'; shutil.copytree(srv, bad_src)
    with open(bad_src / 'audit.jsonl', 'a') as f:
        f.write('{"tampered":true}\n')
    bad_snap = tmp / 'bad-snap'
    p = run([str(SERVER), 'snapshot', '--state-dir', str(bad_src), '--out', str(bad_snap)], check=False)
    assert p.returncode != 0, p.stdout
    bm = json.loads((bad_snap / 'backup-manifest.json').read_text())
    assert bm['consistency'] == 'INCOMPLETE' and bm.get('reason'), bm
    p = run([str(SERVER), 'restore', '--snapshot', str(bad_snap), '--target', str(tmp / 'should-not-exist')], check=False)
    assert p.returncode != 0, p.stdout
    assert not (tmp / 'should-not-exist').exists()
    # Tampering with a COMPLETE snapshot after the fact must fail checksum verification.
    tampered = tmp / 'tampered'; shutil.copytree(snap1, tampered)
    with open(tampered / 'state.db', 'ab') as f: f.write(b' ')
    p = run([str(SERVER), 'restore', '--snapshot', str(tampered), '--target', str(tmp / 'tampered-target')], check=False)
    assert p.returncode != 0, p.stdout
    print('PASS inconsistent/tampered snapshots rejected; INCOMPLETE manifest recorded')

    restored = tmp / 'restored-state'
    rr = run([str(SERVER), 'restore', '--snapshot', str(snap1), '--target', str(restored)])
    assert json.loads(rr.stdout)['verified'] is True
    # Partitioned control entities live in SQLite domain_aggregates inside state.db;
    # verify the snapshot/restore path copied and validated them with the main DB.
    import sqlite3
    con = sqlite3.connect(restored / 'state.db')
    try:
        assert con.execute('PRAGMA integrity_check').fetchone()[0] == 'ok'
        repo_aggs = con.execute(
            "SELECT state_json FROM domain_aggregates WHERE kind='control.repo' AND aggregate_id=?", (rid,)
        ).fetchall()
        assert repo_aggs and 'dr-repo' in repo_aggs[0][0], repo_aggs
        id_aggs = con.execute(
            "SELECT state_json FROM domain_aggregates WHERE kind='control.identity' AND aggregate_id=?", (iid,)
        ).fetchall()
        assert id_aggs and 'alice' in id_aggs[0][0], id_aggs
    finally:
        con.close()
    p2 = start_server(restored, free_port())
    port2 = int([a for a in p2.args if a.startswith('127.0.0.1:')][0].split(':')[1])
    base2 = f'http://127.0.0.1:{port2}'
    try:
        st, repos = http('GET', base2 + '/v1/repositories', tok)
        assert st == 200 and any(r['repo_id'] == rid for r in repos.get('items', [])), (st, repos)
        st, br = http('GET', base2 + f'/v1/repositories/{rid}/branches', admin)
        assert st == 200 and 'rev-dr-1' in json.dumps(br), (st, br)
        st, ver = http('GET', base2 + '/v1/audit/verify', admin)
        assert st == 200 and ver.get('valid') is True, (st, ver)
        st, pub2 = http('POST', base2 + f'/v1/repositories/{rid}/publish', tok,
                        {'branch': 'main', 'expected_head': 'rev-dr-1', 'new_head': 'rev-dr-2', 'operation_id': 'dr-2'})
        assert st == 200, (st, pub2)
        st, br2 = http('GET', base2 + f'/v1/repositories/{rid}/branches', admin)
        assert st == 200 and 'rev-dr-2' in json.dumps(br2), (st, br2)
        print('PASS isolated restore serves stored repo/ref/identity/permissions and valid audit chain; post-restore publish accepted')
    finally:
        stop(p2)
    # old token still works only where identity/state restored; API is usable
    print('PASS restore drill complete')
    shutil.rmtree(tmp, ignore_errors=True)


if __name__ == '__main__':
    main()
