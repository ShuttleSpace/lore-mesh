#!/usr/bin/env python3
"""P4-02 fault-injection drill: crash persistence, retry idempotency, disk-full/unknown recovery, concurrent CAS."""
import csv, json, os, shutil, signal, socket, subprocess, sys, tempfile, threading, time, urllib.error, urllib.request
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
        assert st == 409 and st2 == 200 and 'rev-crash-1' in json.dumps(br), (st, retry, st2, br)
        log_lines.append(f'SIGKILL server after ack; restart served repo and blind retry was rejected CAS_CONFLICT ({st}) without duplicating ref; branches={json.dumps(br)}')
        row('crash-persistence-restart', 'repo with one acknowledged publish', 'SIGKILL server process, restart same state dir, blind retry same body',
            'repo/ref/audit survive; blind retry rejected by CAS and state not duplicated', 'restart health ok; branch rev-crash-1 present; retry 409 CAS_CONFLICT', 'PASS', 1)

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
        stop(p5)

        # Scenario 8: network interruption on upload? covered by transfer API limits in P2 tests; record explicit boundary.
        row('mid-upload-network-partition', 'large bundle upload over HTTP', 'network partition / TCP reset mid-upload',
            'no partial visible object; client retries safely', 'not re-injected in P4-02; P2 transfer tests cover malformed/tampered frames; no real packet-level partition harness',
            'BLOCKED', 0)
        # Scenario 9: process crash during migration/large collection? covered by lo-api/state-store tests; mark partial.
        row('power-loss-filesystem', 'host filesystem/laptop power loss', 'actual unclean filesystem/power loss',
            'WAL/backup recovery with fsync ordering', 'not simulated on real hardware; process SIGKILL and sqlite backup tests passed instead', 'PARTIAL', 0)

        with (OUT / 'fault-injection-matrix.csv').open('w', newline='') as f:
            w = csv.DictWriter(f, fieldnames=list(ROWS[0].keys())); w.writeheader(); w.writerows(ROWS)
        (OUT / 'recovery-drill.log').write_text('\n'.join(log_lines) + '\n')
        passed = sum(1 for r in ROWS if r['result'] == 'PASS')
        blocked = sum(1 for r in ROWS if r['result'] != 'PASS')
        (OUT / 'fault-injection-summary.md').write_text(
            f"# P4-02 Fault Injection Summary\n\n- Executed scenarios: {passed} PASS, {blocked} BLOCKED/PARTIAL\n"
            f"- Matrix: `fault-injection-matrix.csv`\n- Drill log: `recovery-drill.log`\n"
            f"- Covered: crash persistence/restart, retry dedupe, snapshot restore after crash, concurrent CAS, disk full, unknown commit, auth revoke.\n"
            f"- Not fully covered: real network partition and real power-loss/fs-level crash; noted as PARTIAL/BLOCKED.\n")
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
