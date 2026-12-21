#!/usr/bin/env python3
"""P2-02 identity, catalog, ACL, approval and audit integration tests."""
import json, socket, subprocess, tempfile, time, urllib.request, urllib.error, shutil
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
LO = ROOT / 'target/debug/lo'


def run(args, check=True, timeout=120):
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


def wait_health(port, timeout=5):
    deadline = time.time() + timeout
    while time.time() < deadline:
        try:
            st, body = http('GET', f'http://127.0.0.1:{port}/health')
            if st == 200: return body
        except Exception:
            pass
        time.sleep(0.05)
    raise AssertionError('health not ready')


def main():
    run(['cargo', 'build', '-p', 'lo-cli', '-p', 'lo-server'])
    tmp = Path(tempfile.mkdtemp(prefix='lo-p2-02-'))
    port = free_port()
    base = f'http://127.0.0.1:{port}'
    try:
        run([str(LO), '--json', 'server', 'start', '--data-dir', str(tmp/'srv'), '--listen', f'127.0.0.1:{port}'])
        wait_health(port)
        log = (tmp/'srv'/'logs'/'server.log').read_text()
        admin = next(t.strip(',()') for t in log.replace('(', ' ').replace(')', ' ').split() if t.startswith('lo_admin_'))
        # unauthenticated denied
        st, body = http('GET', base + '/v1/repositories')
        assert st == 401, (st, body)
        print('PASS unauthenticated request denied (401)')
        # identity create + token works
        st, ident = http('POST', base + '/v1/identities', admin, {'issuer': 'https://idp.example', 'subject': 'alice', 'scopes': ['repo:read', 'repo:write', 'catalog:read', 'audit:read']})
        assert st == 201, (st, ident)
        tok = ident['token']; iid = ident['identity']['identity_id']
        st, who = http('GET', base + '/v1/whoami', tok)
        assert st == 200 and who['subject'] == 'alice', (st, who)
        print('PASS OIDC issuer+subject identity authentication')
        # repo + ACL scope denial for wrong scope identity
        st, repo = http('POST', base + '/v1/repositories', admin, {'name': 'sec-repo'})
        assert st == 201
        st, ro = http('POST', base + '/v1/identities', admin, {'issuer': 'https://idp.example', 'subject': 'reader', 'scopes': ['repo:read']})
        assert st == 201
        st, _ = http('POST', base + '/v1/repositories', ro['token'], {'name': 'nope'})
        assert st == 403, st
        print('PASS RBAC scope denial (repo:read cannot create repo)')
        # policy + approval flow; insufficient approval rejected
        repo_id = repo['repo_id']
        st, pol = http('PUT', base + f'/v1/repositories/{repo_id}/policies/main', admin, {'required_approvals': 2, 'protected': True, 'policy_version': 1})
        assert st == 200, (st, pol)
        st, ap = http('POST', base + f'/v1/repositories/{repo_id}/approvals', admin, {'branch': 'main', 'revision': 'rev-1', 'expires_at': int(time.time()) + 300})
        assert st == 201, (st, ap)
        st, pub = http('POST', base + f'/v1/repositories/{repo_id}/publish', admin, {'branch': 'main', 'expected_head': 'rev-0', 'new_head': 'rev-1', 'policy_version': 1, 'approval_ids': [ap['approval_id']]})
        assert st == 409 and pub['error']['code'] == 'CAS_CONFLICT', (st, pub)
        # With matching expected head but only one approval for required=2:
        st, pub = http('POST', base + f'/v1/repositories/{repo_id}/publish', admin, {'branch': 'main', 'expected_head': '', 'new_head': 'rev-1', 'policy_version': 1, 'approval_ids': [ap['approval_id']]})
        assert st == 403 and pub['error']['code'] == 'APPROVAL_REQUIRED', (st, pub)
        print('PASS branch protection requires CAS head and distinct approvals (403 APPROVAL_REQUIRED)')
        # revoke identity token immediately rejected
        st, _ = http('POST', base + f'/v1/identities/{iid}/revoke', admin, {})
        assert st == 200
        st, body = http('GET', base + '/v1/whoami', tok)
        assert st == 403 and body['error']['code'] == 'ACCOUNT_REVOKED', (st, body)
        print('PASS revocation immediately denies old token (403 ACCOUNT_REVOKED)')
        # audit chain valid and tamper-evident via Rust tests; verify live
        st, ver = http('GET', base + '/v1/audit/verify', admin)
        assert st == 200 and ver.get('valid') is True, (st, ver)
        print('PASS audit ledger verify valid=true')
        # Rust conformance suite: policy approval binding revocation race/tamper persistence
        p = run(['cargo', 'test', '-p', 'lo-server-core', '--', '--nocapture'])
        print(p.stdout)
        print('PASS Rust authz/ACL/revoke-race/audit-tamper/persistence conformance tests')
    finally:
        run([str(LO), '--json', 'server', 'stop', '--data-dir', str(tmp/'srv')], check=False)
        shutil.rmtree(tmp, ignore_errors=True)


if __name__ == '__main__':
    main()
