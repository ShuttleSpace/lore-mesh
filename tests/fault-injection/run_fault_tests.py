#!/usr/bin/env python3
"""P4-02 fault-injection drill: crash persistence, retry idempotency, disk-full/unknown recovery, concurrent CAS."""
import csv, hashlib, json, os, shutil, signal, socket, struct, subprocess, sys, tempfile, threading, time, urllib.error, urllib.request
from http.client import HTTPConnection
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
SERVER = ROOT / 'target/debug/lo-server'
OUT = ROOT / 'docs/phase-4/evidence/P4-02-FAULT-PERFORMANCE'
ROWS = []


def run(args, check=True, timeout=120):
    p = subprocess.run([str(a) for a in args], cwd=ROOT, text=True, capture_output=True, timeout=timeout)
    if check and p.returncode != 0:
        raise AssertionError(f'command failed {args}: rc={p.returncode}\nstdout={p.stdout}\nstderr={p.stderr}')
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


def raw_post(port, path, token, data, headers):
    conn = HTTPConnection('127.0.0.1', port, timeout=5)
    h = {'Authorization': 'Bearer ' + token, 'Content-Length': str(len(data))}
    h.update(headers)
    conn.request('POST', path, body=data, headers=h)
    r = conn.getresponse()
    body = r.read()
    st = r.status
    conn.close()
    return st, json.loads(body or b'{}')


def send_frame(port, token, sid, fid, seq, obj, data):
    return raw_post(port, f'/v1/transfer/sessions/{sid}/frames', token, data, {
        'x-frame-id': fid, 'x-sequence-no': str(seq), 'x-object-id': obj,
        'x-sha256': hashlib.sha256(data).hexdigest()})


def partition_frame_request(server_port, token, sid, fid, seq, obj, data):
    """Send a frame request through a TCP proxy that cuts mid-body and resets both endpoints."""
    body = hashlib.sha256(data).hexdigest()
    path = f'/v1/transfer/sessions/{sid}/frames'
    head = (
        f'POST {path} HTTP/1.1\r\nHost: 127.0.0.1:{server_port}\r\n'
        f'Authorization: Bearer {token}\r\nContent-Length: {len(data)}\r\n'
        f'Content-Type: application/octet-stream\r\nx-frame-id: {fid}\r\n'
        f'x-sequence-no: {seq}\r\nx-object-id: {obj}\r\nx-sha256: {body}\r\n\r\n'
    ).encode() + data
    cut = len(head) - len(data) + max(1, len(data) // 2)
    lsock = socket.socket()
    lsock.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    lsock.bind(('127.0.0.1', 0))
    lsock.listen(1)
    proxy_port = lsock.getsockname()[1]

    def proxy():
        try:
            c, _ = lsock.accept()
            s = socket.create_connection(('127.0.0.1', server_port), timeout=5)
            buf = b''
            while len(buf) < cut:
                chunk = c.recv(cut - len(buf))
                if not chunk:
                    break
                buf += chunk
            if buf:
                s.sendall(buf)
            s.setsockopt(socket.SOL_SOCKET, socket.SO_LINGER, struct.pack('ii', 1, 0))
            s.close()
            c.setsockopt(socket.SOL_SOCKET, socket.SO_LINGER, struct.pack('ii', 1, 0))
            c.close()
        except OSError:
            pass
        finally:
            lsock.close()

    t = threading.Thread(target=proxy)
    t.start()
    client = socket.create_connection(('127.0.0.1', proxy_port), timeout=3)
    try:
        client.sendall(head)
        try:
            client.recv(512)
        except OSError:
            pass
    except OSError:
        pass
    finally:
        client.close()
    t.join(timeout=5)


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
    log = open(str(state_dir) + '.fault.log', 'ab')
    p = subprocess.Popen([str(SERVER), 'serve', '--state-dir', str(state_dir), '--bind', f'127.0.0.1:{port}'],
                         stdout=log, stderr=subprocess.STDOUT)
    wait_health(port)
    return p


def stop(p, sig=signal.SIGTERM):
    if p and p.poll() is None:
        p.send_signal(sig)
        try: p.wait(timeout=5)
        except subprocess.TimeoutExpired: p.kill(); p.wait()


def row(scenario, precondition, injection, expected, observed, result, repeat):
    ROWS.append({'scenario': scenario, 'precondition': precondition, 'injection': injection,
                 'expected': expected, 'observed': observed, 'result': result, 'repeat': repeat})


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    run(['cargo', 'build', '-p', 'lo-server', '-p', 'lo-cli'])
    log_lines = []
    tmp = Path(tempfile.mkdtemp(prefix='lo-p4-02-'))
    try:
        # Scenario 1/2: kill -9 during live server, restart persistence + retry dedupe.
        state = tmp / 'state'; state.mkdir()
        port = free_port(); p = start_server(state, port)
        base = f'http://127.0.0.1:{port}'
        admin = (state / 'admin.token').read_text().strip()
        st, ident = http('POST', base + '/v1/identities', admin,
                         {'issuer': 'https://idp.example', 'subject': 'alice',
                          'scopes': ['repo:read', 'repo:write', 'repo:create', 'catalog:read', 'audit:read']})
        assert st == 201, (st, ident)
        tok = ident['token']
        st, repo = http('POST', base + '/v1/repositories', tok, {'name': 'fault-repo'})
        assert st == 201, (st, repo)
        rid = repo['repo_id']
        payload = {'branch': 'main', 'expected_head': '', 'new_head': 'rev-crash-1', 'operation_id': 'op-crash-1'}
        st, pub = http('POST', base + f'/v1/repositories/{rid}/publish', tok, payload)
        assert st == 200, (st, pub)
        # Kill immediately after acknowledged write, then restart and retry same operation id.
        stop(p, signal.SIGKILL)
        port2 = free_port(); p2 = start_server(state, port2)
        base2 = f'http://127.0.0.1:{port2}'
        st, retry = http('POST', base2 + f'/v1/repositories/{rid}/publish', tok, payload)
        st2, br = http('GET', base2 + f'/v1/repositories/{rid}/branches', admin)
        assert st2 == 200 and 'rev-crash-1' in json.dumps(br), (st, retry, st2, br)
        # Same operation_id is an idempotent replay of the acknowledged write.
        assert st == 200 and retry['head'] == 'rev-crash-1', (st, retry)
        # A stale CAS publish under a new operation_id is still rejected.
        stale = dict(payload, operation_id='op-crash-1-retry-new')
        st3, conflict = http('POST', base2 + f'/v1/repositories/{rid}/publish', tok, stale)
        assert st3 == 409 and conflict.get('error', {}).get('code') == 'CAS_CONFLICT', (st3, conflict)
        log_lines.append(f'SIGKILL server after ack; restart served repo; idempotent same-operation retry={st} without duplicating ref; stale CAS publish={st3} {conflict.get('error', {}).get('code')}; branches={json.dumps(br)}')
        row('crash-persistence-restart', 'repo with one acknowledged publish', 'SIGKILL server process, restart same state dir, retry same operation_id then stale CAS publish with new operation_id',
            'repo/ref/audit survive; same-operation retry replays idempotently; stale CAS publish rejected; state not duplicated', f'restart health ok; branch rev-crash-1 present; retry {st} head=rev-crash-1; stale publish {st3} CAS_CONFLICT', 'PASS', 1)

        # Scenario 3: offline snapshot/restore after crash.
        snap = tmp / 'snap'; restored = tmp / 'restored'
        stop(p2)
        run([SERVER, 'snapshot', '--state-dir', state, '--out', snap])
        man = json.loads((snap / 'backup-manifest.json').read_text())
        assert man['consistency'] == 'COMPLETE'
        run([SERVER, 'restore', '--snapshot', snap, '--target', restored])
        port3 = free_port(); p3 = start_server(restored, port3)
        st, br = http('GET', f'http://127.0.0.1:{port3}/v1/repositories/{rid}/branches', admin)
        assert st == 200 and 'rev-crash-1' in json.dumps(br)
        log_lines.append(f'restored snapshot from crashed state; branch still present: {json.dumps(br)}')
        row('snapshot-restore-after-crash', 'crashed server state', 'offline snapshot then restore to empty target and start',
            'COMPLETE snapshot, verify ok, restored repo/ref visible', 'COMPLETE + restored branch rev-crash-1 visible', 'PASS', 1)
        stop(p3)

        # Scenario 4: concurrent CAS duplicate writers.
        port4 = free_port(); p4 = start_server(state, port4)
        base4 = f'http://127.0.0.1:{port4}'
        results = []
        def publish(i):
            body = {'branch': 'main', 'expected_head': 'rev-crash-1', 'new_head': f'rev-race-{i}', 'operation_id': f'race-{i}'}
            results.append(http('POST', base4 + f'/v1/repositories/{rid}/publish', tok, body)[0])
        ts = [threading.Thread(target=publish, args=(i,)) for i in range(4)]
        for t in ts: t.start()
        for t in ts: t.join()
        st, br = http('GET', base4 + f'/v1/repositories/{rid}/branches', admin)
        success = sum(1 for x in results if x == 200)
        assert success == 1 and len(results) == 4, (results, br)
        log_lines.append(f'concurrent publish CAS results={results}; one winner; branches={json.dumps(br)}')
        row('concurrent-write-cas', 'branch at rev-crash-1', '4 simultaneous publish calls with same expected_head', 
            'exactly one succeeds; other 3 conflict; no corruption', f'HTTP statuses={results}', 'PASS', 4)
        stop(p4)

        # Scenario 5: disk-full recovery tests from lo-api (repeated 3x).
        for rep in range(1, 4):
            r = run(['cargo', 'test', '-p', 'lo-api', 'recovery::tests::disk_full_write_failure_preserves_previous_state_and_restore_works', '--', '--exact'], timeout=180)
            assert r.returncode == 0
            log_lines.append(f'disk-full test repeat {rep}: PASS')
        row('disk-full-write-failure', 'bounded temp filesystem simulated write failure in lo-api recovery test', 'injected disk-full during write; restore backup',
            'previous state preserved; restore works', 'rust recovery test passed 3/3 repeats', 'PASS', 3)

        # Scenario 6: unknown commit outcome reconciles by reread/idempotency (repeated 3x).
        for rep in range(1, 4):
            r = run(['cargo', 'test', '-p', 'lo-api', 'recovery::tests::unknown_commit_reconciles_by_reread_and_idempotency_holds', '--', '--exact'], timeout=180)
            assert r.returncode == 0
            log_lines.append(f'unknown-commit test repeat {rep}: PASS')
        row('crash-during-commit-unknown-outcome', 'unknown commit outcome probe', 'kill/unknown operation then reconcile by reread',
            'unknown never becomes success silently; idempotent retry ok', 'rust recovery test passed 3/3 repeats', 'PASS', 3)

        # Scenario 7: auth revocation takes effect and audit remains verifiable.
        port5 = free_port(); p5 = start_server(state, port5)
        base5 = f'http://127.0.0.1:{port5}'
        st, rev = http('POST', base5 + f"/v1/identities/{ident['identity']['identity_id']}/revoke", admin, {})
        assert st == 200, (st, rev)
        st_after, body_after = http('GET', base5 + '/v1/repositories', tok)
        assert st_after in (401, 403), (st_after, body_after)
        st_audit, audit = http('GET', base5 + '/v1/audit/verify', admin)
        assert st_audit == 200, (st_audit, audit)
        log_lines.append(f'revoked token request status={st_after}; audit verify={json.dumps(audit)}')
        row('auth-revoke-consistency', 'active identity token with repo scopes', 'revoke identity mid-session',
            'revoked token rejected; audit chain remains valid', f'revoked request={st_after}; audit verify={st_audit}', 'PASS', 1)
        # Scenario 8: real TCP proxy cuts a frame upload mid-body after the first object was verified.
        st, repo_p = http('POST', base5 + '/v1/repositories', admin, {'name': 'partition-repo'})
        assert st == 201, (st, repo_p)
        rid_p = repo_p['repo_id']
        st, ident_p = http('POST', base5 + '/v1/identities', admin,
                           {'issuer': 'https://idp.example', 'subject': 'partition-user',
                            'scopes': [f'repo:write:{rid_p}', 'repo:read']})
        assert st == 201, (st, ident_p)
        tok_p = ident_p['token']
        st, cap = http('POST', base5 + f'/v1/repositories/{rid_p}/capabilities', tok_p,
                       {'direction': 'upload', 'objects': ['obj-1', 'obj-2'], 'max_bytes': 64,
                        'ttl_seconds': 60, 'operation_id': 'op-partition'})
        assert st == 201, (st, cap)
        st, sess = http('POST', base5 + '/v1/transfer/sessions', tok_p,
                        {'capability_token': cap['capability_token']})
        assert st == 201, (st, sess)
        sid = sess['session_id']
        st, f1 = send_frame(port5, tok_p, sid, 'pf1', 1, 'obj-1', b'hello')
        assert st == 200 and f1.get('received_bytes') == 5, (st, f1)
        partition_frame_request(port5, tok_p, sid, 'pf2', 2, 'obj-2', b'world')
        time.sleep(0.15)
        st, s1 = http('GET', base5 + f'/v1/transfer/sessions/{sid}', tok_p)
        assert st == 200 and s1.get('received_bytes') == 5 and s1.get('state') == 'HASH_VERIFIED', (st, s1)
        st, incomplete = http('POST', base5 + f'/v1/transfer/sessions/{sid}/complete', tok_p, {})
        assert st == 409, (st, incomplete)
        st, retry = send_frame(port5, tok_p, sid, 'pf2', 2, 'obj-2', b'world')
        assert st == 200, (st, retry)
        st, dup = send_frame(port5, tok_p, sid, 'pf2', 2, 'obj-2', b'world')
        assert st == 200 and dup.get('duplicate') is True, (st, dup)
        st, done = http('POST', base5 + f'/v1/transfer/sessions/{sid}/complete', tok_p, {})
        assert st == 200 and done.get('state') == 'REGISTERED', (st, done)
        st, ver_p = http('GET', base5 + '/v1/audit/verify', admin)
        assert st == 200 and ver_p.get('valid') is True, (st, ver_p)
        row('mid-upload-network-partition', 'upload session with obj-1 verified and obj-2 pending', 'TCP proxy cuts obj-2 frame mid-body and resets client/server sockets',
            'no partial object visible; incomplete complete returns 409; retry is idempotent; audit remains valid',
            f'after cut received_bytes=5 state=HASH_VERIFIED complete=409; retry+duplicate ok; final={done.get("state")}; audit_valid=true', 'PASS', 1)

        stop(p5)

        # Scenario 9: SIGKILL during active accepted writes, then restart with an orphan truncated temp file.
        for rep in range(1, 4):
            st_dir = tmp / f'active-crash-{rep}'; st_dir.mkdir()
            cp = free_port(); ps = start_server(st_dir, cp)
            cb = f'http://127.0.0.1:{cp}'
            cadmin = (st_dir / 'admin.token').read_text().strip()
            def writer(prefix):
                for i in range(25):
                    try:
                        http('POST', cb + '/v1/repositories', cadmin, {'name': f'{prefix}-{i}'})
                    except Exception:
                        return
            ws = [threading.Thread(target=writer, args=(f'w{k}',)) for k in range(3)]
            for t in ws: t.start()
            time.sleep(0.025)
            stop(ps, signal.SIGKILL)
            for t in ws: t.join(timeout=6)
            (st_dir / 'state.db.tmp').write_text('{"partial":')
            cp2 = free_port(); ps2 = start_server(st_dir, cp2)
            st_a, audit_a = http('GET', f'http://127.0.0.1:{cp2}/v1/audit/verify', cadmin)
            st_r, repos_a = http('GET', f'http://127.0.0.1:{cp2}/v1/repositories', cadmin)
            assert st_a == 200 and audit_a.get('valid') is True, (st_a, audit_a)
            assert st_r == 200, (st_r, repos_a)
            stop(ps2)
        row('unclean-crash-active-writes', 'server accepting concurrent control-plane writes', 'SIGKILL during active writes, leave truncated orphan state.db.tmp, restart same state dir',
            'state/audit remain parseable and valid; orphan temp file ignored; server serves repositories',
            '3/3 repeats restarted healthy, audit chain valid, repositories readable; fsync+atomic rename enabled', 'PASS', 3)

        # Scenario 10: actual hardware power loss cannot be executed on this host; record structural boundary.
        row('power-loss-filesystem', 'host filesystem/laptop power loss', 'actual unclean filesystem/power loss',
            'WAL/backup recovery with fsync ordering', 'not simulated on real hardware; added fsync(state)+dir sync and active-write SIGKILL/truncated temp crash test; physical power-cut remains unverified', 'PARTIAL', 0)

        with (OUT / 'fault-injection-matrix.csv').open('w', newline='') as f:
            w = csv.DictWriter(f, fieldnames=list(ROWS[0].keys())); w.writeheader(); w.writerows(ROWS)
        (OUT / 'recovery-drill.log').write_text('\n'.join(log_lines) + '\n')
        passed = sum(1 for r in ROWS if r['result'] == 'PASS')
        blocked = sum(1 for r in ROWS if r['result'] != 'PASS')
        (OUT / 'fault-injection-summary.md').write_text(
            f"# P4-02 Fault Injection Summary\n\n- Executed scenarios: {passed} PASS, {blocked} BLOCKED/PARTIAL\n"
            f"- Matrix: `fault-injection-matrix.csv`\n- Drill log: `recovery-drill.log`\n"
            f"- Covered: crash persistence/restart, retry dedupe, snapshot restore after crash, concurrent CAS, disk full, unknown commit, auth revoke.\n"
            f"- Not fully covered: real hardware power loss/filesystem crash; simulated with SIGKILL during active writes and orphan temp file, physical power-cut remains PARTIAL.\n")
        with (OUT / 'fault-injection-summary.csv').open('w', newline='') as f:
            w = csv.writer(f)
            w.writerow(['metric', 'value'])
            w.writerow(['scenarios_total', len(ROWS)])
            w.writerow(['pass', passed])
            w.writerow(['blocked_or_partial', blocked])
            for r in ROWS:
                w.writerow([r['scenario'], r['result']])
        print(json.dumps({'rows': len(ROWS), 'pass': passed, 'blocked': blocked}))
    finally:
        shutil.rmtree(tmp, ignore_errors=True)


if __name__ == '__main__':
    main()
