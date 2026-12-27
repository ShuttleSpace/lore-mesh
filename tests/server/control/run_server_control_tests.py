#!/usr/bin/env python3
import base64, hashlib, json, os, shutil, socket, subprocess, sys, tempfile, threading, time, urllib.request, urllib.error
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
import yaml

ROOT = Path(__file__).resolve().parents[3]
LO = ROOT / 'target/debug/lo'
SERVER = ROOT / 'target/debug/lo-server'


def free_port():
    s = socket.socket(); s.bind(('127.0.0.1', 0)); p = s.getsockname()[1]; s.close(); return p


def run(args, check=True, timeout=30):
    p = subprocess.run(args, cwd=ROOT, text=True, capture_output=True, timeout=timeout)
    if check and p.returncode != 0:
        raise AssertionError(f"command failed {args}: rc={p.returncode}\nstdout={p.stdout}\nstderr={p.stderr}")
    return p


def http(method, url, token=None, body=None, headers=None, timeout=5):
    data = None if body is None else json.dumps(body).encode()
    req = urllib.request.Request(url, data=data, method=method)
    if token: req.add_header('Authorization', 'Bearer ' + token)
    if body is not None: req.add_header('Content-Type', 'application/json')
    for k, v in (headers or {}).items(): req.add_header(k, v)
    try:
        with urllib.request.urlopen(req, timeout=timeout) as r:
            raw = r.read()
            return r.status, dict(r.headers), raw
    except urllib.error.HTTPError as e:
        return e.code, dict(e.headers), e.read()



RSA_N_B64 = "twFJqx1Gy7FM9VVP9du1AwMmK7_fovn-_NE4oeUnuPN3etTBp6FelSmiOdQlgQRmMSaoMTApEDB0KwgkAs_T3DJASUVFS6PV1s16h7FR4TdZp4qYQi3czY0Eiiq6240Zvr2qmIom3K9iYBc_XMxsURyazeyueOYafdI-FGRmINW9TFHz1e80ZjX_6ZyJ7oMVjutts4wVjC6Zu-67mDXoakIihWImS1cRk5wsQdA2cBxg6vc7eggFJaL4nKXMFV3I7FpdRR77L6je6i8RMsrZBFlduG4878m-ZI3IBIbsMhXuRWoBPXvdLEfSRnZbHaTKz5YppucVLOkYYLXxW1SS3w"
RSA_D_B64 = "LS--NugVsPnoXLNh-Pz05veCF09bMuyzj01BxIfGlR5YpBWgc3me1wneqpS9ZevmJ8C5yttvaDXumSl7as5SK46k3PKjt5eOl2lJFfQsmYWHN507Fywn1wE427zNQqTGdJh0ZRHHoroTelKDLLC1FhoQB0Snl-aJKAQfm_1mUjjJjm_SP9n5-HQ64leIkvDtm0gNipN-K8tjL4nt9iEZ9sf9gzhNggxwWL-UIm5Stu6ZVB3mHu38LQG8LpOrHDwMsJoh-KKB0w7oZ01iRQci-lL6XGMF2BWClbptteKNzsbCv-4qmRgLGvAZNcvuMkA3KsS_-vp96PnDW_9cQ95ncQ"


def b64url(raw):
    return base64.urlsafe_b64encode(raw).decode().rstrip('=')


def int_b64url(text):
    return int.from_bytes(base64.urlsafe_b64decode(text + '=' * (-len(text) % 4)), 'big')


def sign_rs256(kid, claims):
    def enc(obj):
        return b64url(json.dumps(obj, separators=(',', ':')).encode())
    head = enc({'alg': 'RS256', 'kid': kid, 'typ': 'JWT'})
    body = enc(claims)
    signing = f'{head}.{body}'.encode()
    der = bytes.fromhex('3031300d060960864801650304020105000420') + hashlib.sha256(signing).digest()
    n = int_b64url(RSA_N_B64)
    d = int_b64url(RSA_D_B64)
    width = (n.bit_length() + 7) // 8
    em = b'\x00\x01' + b'\xff' * (width - len(der) - 3) + b'\x00' + der
    sig = pow(int.from_bytes(em, 'big'), d, n).to_bytes(width, 'big')
    return f'{head}.{body}.{b64url(sig)}'


def start_external_boundary_mock():
    state = {'kid': 'k1', 'fail': False, 'worm_calls': [], 'discovery_calls': 0, 'jwks_calls': 0}

    class Handler(BaseHTTPRequestHandler):
        def log_message(self, *args):
            pass

        def send_json(self, code, obj):
            raw = json.dumps(obj).encode()
            self.send_response(code)
            self.send_header('Content-Type', 'application/json')
            self.send_header('Content-Length', str(len(raw)))
            self.send_header('Connection', 'close')
            self.end_headers()
            self.wfile.write(raw)

        def do_GET(self):
            base = f'http://127.0.0.1:{self.server.server_port}'
            if self.path == '/.well-known/openid-configuration':
                state['discovery_calls'] += 1
                self.send_json(200, {'issuer': base, 'jwks_uri': base + '/jwks'})
            elif self.path == '/jwks':
                state['jwks_calls'] += 1
                self.send_json(200, {'keys': [{'kty': 'RSA', 'alg': 'RS256', 'use': 'sig', 'kid': state['kid'], 'n': RSA_N_B64, 'e': 'AQAB'}]})
            else:
                self.send_json(404, {'error': 'not found'})

        def do_POST(self):
            length = int(self.headers.get('Content-Length', '0'))
            raw = self.rfile.read(length)
            if self.path == '/worm':
                state['worm_calls'].append({'headers': {k.lower(): v for k, v in self.headers.items()}, 'body': raw.decode()})
                if self.headers.get('Authorization') != 'Bearer worm-test-token':
                    self.send_json(401, {'error': 'worm auth required'})
                elif state['fail']:
                    self.send_json(500, {'error': 'worm unavailable'})
                else:
                    self.send_json(200, {'ok': True})
            else:
                self.send_json(404, {'error': 'not found'})

    srv = ThreadingHTTPServer(('127.0.0.1', 0), Handler)
    threading.Thread(target=srv.serve_forever, daemon=True).start()
    return srv, state, f'http://127.0.0.1:{srv.server_port}'

def wait_health(port, timeout=5):
    deadline = time.time() + timeout
    while time.time() < deadline:
        try:
            st, _, raw = http('GET', f'http://127.0.0.1:{port}/health')
            if st == 200: return json.loads(raw)
        except Exception:
            pass
        time.sleep(0.05)
    raise AssertionError('health not ready')


def main():
    run(['cargo', 'build', '-p', 'lo-cli', '-p', 'lo-server'])
    tmp = Path(tempfile.mkdtemp(prefix='lo-p2-01-'))
    proc_fg = None
    try:
        # init
        r = json.loads(run([str(LO), '--json', 'server', 'init', '--data-dir', str(tmp/'srv')]).stdout)['data']
        assert r['initialized'] and Path(r['config']).exists()
        assert (tmp/'srv'/'data').is_dir() and (tmp/'srv'/'logs').is_dir()
        print('PASS server init layout/config')

        port = free_port()
        r = json.loads(run([str(LO), '--json', 'server', 'start', '--data-dir', str(tmp/'srv'), '--listen', f'127.0.0.1:{port}']).stdout)['data']
        assert r['started'] and r['pid'] > 0 and r['bind'] == f'127.0.0.1:{port}'
        pid = r['pid']
        health = wait_health(port)
        assert health['status'] == 'ok' and health['contract_version'] == '1.0.0'
        print(f'PASS real server process start pid={pid} health={health}')

        st = json.loads(run([str(LO), '--json', 'server', 'status', '--data-dir', str(tmp/'srv'), '--listen', f'127.0.0.1:{port}']).stdout)['data']
        assert st['running'] and st['reachable'] and st['pid'] == pid
        print('PASS server status identity/readiness')

        doctor = json.loads(run([str(LO), '--json', 'server', 'doctor', '--data-dir', str(tmp/'srv'), '--listen', f'127.0.0.1:{port}']).stdout)['data']
        assert doctor['binary']['present'] and doctor['config_ok'] and doctor['data_dir_writable'] and doctor['server']['running']
        print(f'PASS server doctor {doctor}')

        # logs reveals admin token for API calls
        logs = json.loads(run([str(LO), '--json', 'server', 'logs', '--data-dir', str(tmp/'srv')]).stdout)['data']
        token = None
        for tok in logs['content'].replace('(', ' ').replace(')', ' ').split():
            if tok.startswith('lo_admin_'):
                token = tok.strip(','); break
        assert token, logs['content']
        print('PASS server logs exposes runtime log and admin token')

        # OpenAPI parity static vs runtime (paths and methods)
        base = f'http://127.0.0.1:{port}'
        st, _, raw = http('GET', base + '/openapi.json')
        assert st == 200
        runtime = json.loads(raw)
        static = yaml.safe_load((ROOT/'contracts/openapi/lo-control-plane-v1.yaml').read_text())
        runtime_paths = {p: set(v.keys()) for p, v in runtime['paths'].items()}
        static_paths = {p: set(v.keys()) for p, v in static['paths'].items()}
        assert runtime_paths == static_paths, (runtime_paths.keys() ^ static_paths.keys(), runtime_paths, static_paths)
        assert runtime['info']['title'] == static['info']['title']
        print(f'PASS OpenAPI parity paths={len(static_paths)} operations={sum(len(v) for v in static_paths.values())}')

        # Server task run endpoint executes through HostTaskExecutor
        st, _, raw = http('POST', base + '/v1/tasks', token=token, body={'task_id': 'srv-task-echo'})
        assert st in (200, 201), raw
        for job, expected in [('echo', 'COMPLETED'), ('fail', 'FAILED_PERMANENT'), ('unknown', 'OUTCOME_UNKNOWN')]:
            tid = 'srv-task-' + job
            st, _, raw = http('POST', base + '/v1/tasks', token=token, body={'task_id': tid})
            assert st in (200, 201), raw
            st, _, raw = http('POST', base + f'/v1/tasks/{tid}/run', token=token, body={'job': job})
            assert st == 200, (st, raw)
            obj = json.loads(raw)
            assert obj['state'] == expected, (job, obj)
        st, _, raw = http('POST', base + '/v1/tasks', token=token, body={'task_id': 'srv-task-bg'})
        assert st in (200, 201), raw
        st, _, raw = http('POST', base + '/v1/tasks/srv-task-bg/run', token=token, body={'job': 'echo', 'background': True})
        assert st == 200, (st, raw)
        bg = json.loads(raw)
        assert bg['state'] in ('RUNNING', 'COMPLETED'), bg
        deadline = time.time() + 5
        while time.time() < deadline:
            st, _, raw = http('GET', base + '/v1/tasks/srv-task-bg', token=token)
            assert st == 200, (st, raw)
            bg = json.loads(raw)
            if bg['state'] == 'COMPLETED':
                break
            time.sleep(0.05)
        assert bg['state'] == 'COMPLETED', bg
        st, _, raw = http('POST', base + '/v1/tasks/srv-task-echo/run', token=token, body={'job': 'echo'})
        assert st == 409, (st, raw)
        print('PASS server task run echo/fail/unknown, background submission, and terminal rejection')

        # Real API + SSE replay with Last-Event-ID
        st, _, raw = http('POST', base + '/v1/repositories', token=token, body={'name': 'p2-e2e'})
        assert st == 201, raw
        repo_id = json.loads(raw)['repo_id']
        req = (f'GET /v1/events/stream?since=0 HTTP/1.1\r\nHost: localhost\r\nAuthorization: Bearer {token}\r\n'
               f'Last-Event-ID: 0\r\nConnection: close\r\n\r\n').encode()
        s = socket.create_connection(('127.0.0.1', port), timeout=4)
        s.sendall(req)
        data = b''
        deadline = time.time() + 4
        while b'\n\n' not in data and time.time() < deadline:
            chunk = s.recv(4096)
            if not chunk: break
            data += chunk
        s.close()
        text = data.decode('utf-8', 'replace')
        assert 'text/event-stream' in text and 'id: evt-1' in text and 'repository.created' in text, text
        print('PASS SSE replay/live headers and Last-Event-ID')

        # Host / proxy header handling: forwarded headers do not bypass routing or break API
        st, _, raw = http('GET', base + '/health', headers={'Host': 'evil.example', 'X-Forwarded-For': '203.0.113.9', 'X-Forwarded-Host': 'evil.example'})
        assert st == 200 and json.loads(raw)['status'] == 'ok'
        st, _, raw = http('GET', base + '/v1/nope', token=token, headers={'X-Forwarded-For': '203.0.113.9'})
        assert st == 404 and json.loads(raw)['error']['code'] == 'NOT_FOUND'
        print('PASS proxy/host header routing and JSON error envelope')

        # HTTP/2 prior-knowledge is rejected cleanly; HTTP/2 is expected at trusted reverse proxy
        s = socket.create_connection(('127.0.0.1', port), timeout=3)
        s.sendall(b'PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n')
        s.settimeout(2)
        try:
            h2 = s.recv(4096)
        except socket.timeout:
            h2 = b''
        s.close()
        assert h2 == b'' or h2.startswith((b'HTTP/1.1 400', b'HTTP/1.1 404')), h2
        assert http('GET', base + '/health')[0] == 200
        print('PASS HTTP/2 boundary documented: proxy terminates H2, direct preface rejected without crash')

        # Secure config/TLS rejection at process level
        st_port = free_port()
        bad = subprocess.run([str(SERVER), 'serve', '--state-dir', str(tmp/'bad'), '--bind', f'0.0.0.0:{st_port}'], cwd=ROOT, text=True, capture_output=True, timeout=5)
        assert bad.returncode != 0 and 'allow-public' in (bad.stderr + bad.stdout), bad
        bad2 = subprocess.run([str(SERVER), 'serve', '--state-dir', str(tmp/'bad2'), '--bind', f'0.0.0.0:{st_port}', '--allow-public'], cwd=ROOT, text=True, capture_output=True, timeout=5)
        assert bad2.returncode != 0 and 'TLS certificate/key or explicit trusted reverse proxies' in (bad2.stderr + bad2.stdout), bad2
        print('PASS secure bind/TLS mandate rejects unauthenticated public binding')

        # Reverse-proxy trusted binding starts and serves
        proxy_port = free_port()
        proxy = subprocess.Popen([str(SERVER), 'serve', '--state-dir', str(tmp/'proxy'), '--bind', f'0.0.0.0:{proxy_port}', '--allow-public', '--trusted-proxy', '127.0.0.1'], cwd=ROOT, stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True)
        try:
            wait_health(proxy_port)
            assert http('GET', f'http://127.0.0.1:{proxy_port}/version')[0] == 200
        finally:
            proxy.terminate(); proxy.wait(timeout=5)
        print('PASS trusted reverse-proxy public binding')

        st = json.loads(run([str(LO), '--json', 'server', 'stop', '--data-dir', str(tmp/'srv'), '--listen', f'127.0.0.1:{port}']).stdout)['data']
        assert st['stopped'] and st['pid'] == pid
        time.sleep(0.2)
        st2 = json.loads(run([str(LO), '--json', 'server', 'status', '--data-dir', str(tmp/'srv'), '--listen', f'127.0.0.1:{port}']).stdout)['data']
        assert st2['running'] is False
        print('PASS server stop identity verification and status stopped')

        # stop refuses mismatched PID identity
        (tmp/'srv'/'server.pid').write_text(str(os.getpid()))
        p = run([str(LO), '--json', 'server', 'stop', '--data-dir', str(tmp/'srv')], check=False)
        assert p.returncode != 0 and 'PID_IDENTITY_MISMATCH' in p.stderr, (p.stdout, p.stderr)
        (tmp/'srv'/'server.pid').unlink()
        print('PASS stop refuses PID identity mismatch')

        # Foreground run really serves
        fg_port = free_port()
        proc_fg = subprocess.Popen([str(LO), 'server', 'run', '--foreground', '--data-dir', str(tmp/'fg'), '--listen', f'127.0.0.1:{fg_port}'], cwd=ROOT, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        wait_health(fg_port)
        assert http('GET', f'http://127.0.0.1:{fg_port}/version')[0] == 200
        proc_fg.terminate(); proc_fg.wait(timeout=5); proc_fg = None
        print('PASS foreground run serves real API')

        # SIGTERM triggers graceful shutdown and process exits cleanly
        sig_port = free_port()
        proc_sig = subprocess.Popen([str(SERVER), 'serve', '--state-dir', str(tmp/'sigterm'), '--bind', f'127.0.0.1:{sig_port}'], cwd=ROOT, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        try:
            wait_health(sig_port)
            proc_sig.terminate()
            rc = proc_sig.wait(timeout=5)
            assert rc == 0, f'server SIGTERM exit code {rc}'
        finally:
            if proc_sig.poll() is None:
                proc_sig.kill()
                proc_sig.wait(timeout=5)
        print('PASS SIGTERM graceful shutdown exits cleanly')

        # External OIDC discovery/JWKS + HTTP WORM deployment boundary with a real server process
        worm_srv, worm_state, boundary_base = start_external_boundary_mock()
        proc_ext = None
        try:
            ext_port = free_port()
            env = os.environ.copy()
            admin_ext = 'lo_admin_external_boundary_test'
            env['LO_ADMIN_TOKEN'] = admin_ext
            env['LO_WORM_AUTH'] = 'Bearer worm-test-token'
            proc_ext = subprocess.Popen([
                str(SERVER), 'serve', '--state-dir', str(tmp/'external'), '--bind', f'127.0.0.1:{ext_port}',
                '--audit-worm-url', boundary_base + '/worm', '--audit-worm-retention-secs', '86400',
                '--audit-worm-auth-env', 'LO_WORM_AUTH',
                '--oidc-issuer', boundary_base, '--oidc-audience', 'lo-api',
            ], cwd=ROOT, env=env, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE, text=True)
            try:
                wait_health(ext_port)
            except Exception:
                proc_ext.terminate()
                _, err = proc_ext.communicate(timeout=5)
                raise AssertionError(f'external boundary server failed: {err}')
            ext_base = f'http://127.0.0.1:{ext_port}'
            st, _, raw = http('POST', ext_base + '/v1/identities', token=admin_ext, body={
                'issuer': boundary_base, 'subject': 'alice', 'scopes': ['events:read']})
            assert st == 201, raw
            alice_id = json.loads(raw)['identity']['identity_id']
            st, _, raw = http('POST', ext_base + '/v1/identities', token=admin_ext, body={
                'issuer': boundary_base, 'subject': 'bob', 'scopes': ['events:read']})
            assert st == 201, raw
            bob_id = json.loads(raw)['identity']['identity_id']
            now_s = int(time.time())
            tok_alice = sign_rs256('k1', {'iss': boundary_base, 'aud': 'lo-api', 'sub': 'alice', 'iat': now_s - 5, 'nbf': now_s - 5, 'exp': now_s + 300})
            st, _, raw = http('GET', ext_base + '/v1/whoami', token=tok_alice)
            assert st == 200 and json.loads(raw)['subject'] == 'alice', raw
            bad_aud = sign_rs256('k1', {'iss': boundary_base, 'aud': 'other-api', 'sub': 'alice', 'exp': now_s + 300})
            st, _, raw = http('GET', ext_base + '/v1/whoami', token=bad_aud)
            assert st == 401, raw
            assert worm_state['worm_calls'], 'startup checkpoint must reach WORM'
            call = worm_state['worm_calls'][0]
            assert call['headers'].get('x-worm-mode') == 'COMPLIANCE'
            assert call['headers'].get('x-worm-retention-seconds') == '86400'
            assert call['headers'].get('x-worm-idempotency-key')
            checkpoint = json.loads(call['body'])
            assert checkpoint.get('signature') and checkpoint.get('seq') == 0
            print('PASS external OIDC discovery/JWKS and HTTP WORM deployment boundary')

            # Unknown kid triggers discovery/JWKS refresh; revoked identity fails closed online.
            worm_state['kid'] = 'k2'
            tok_bob = sign_rs256('k2', {'iss': boundary_base, 'aud': 'lo-api', 'sub': 'bob', 'iat': now_s - 5, 'nbf': now_s - 5, 'exp': now_s + 300})
            st, _, raw = http('GET', ext_base + '/v1/whoami', token=tok_bob)
            assert st == 200 and json.loads(raw)['subject'] == 'bob', raw
            assert worm_state['discovery_calls'] >= 2 and worm_state['jwks_calls'] >= 2
            st, _, raw = http('POST', ext_base + f'/v1/identities/{bob_id}/revoke', token=admin_ext, body={})
            assert st == 200, raw
            st, _, raw = http('GET', ext_base + '/v1/whoami', token=tok_bob)
            assert st == 403 and json.loads(raw)['error']['code'] == 'ACCOUNT_REVOKED', raw
            print('PASS OIDC unknown-kid refresh and online revocation fail closed')

            # WORM outage must block critical audit operations.
            worm_state['fail'] = True
            st, _, raw = http('POST', ext_base + '/v1/audit/rotate-key', token=admin_ext, body={})
            assert st == 503 and json.loads(raw)['error']['code'] == 'AUDIT_ANCHOR_UNAVAILABLE', raw
            print('PASS HTTP WORM outage blocks audit key rotation')

            # Fresh startup fails closed when the WORM sink rejects the startup checkpoint.
            p = subprocess.run([
                str(SERVER), 'serve', '--state-dir', str(tmp/'wormfail'), '--bind', f'127.0.0.1:{free_port()}',
                '--audit-worm-url', boundary_base + '/worm', '--audit-worm-retention-secs', '3600',
                '--audit-worm-auth-env', 'LO_WORM_AUTH',
            ], cwd=ROOT, env=env, text=True, capture_output=True, timeout=10)
            assert p.returncode != 0 and 'audit WORM anchor unavailable' in p.stderr, (p.returncode, p.stderr)
            print('PASS startup fails closed when HTTP WORM unavailable')
        finally:
            if proc_ext is not None and proc_ext.poll() is None:
                proc_ext.terminate()
                try:
                    proc_ext.wait(timeout=5)
                except Exception:
                    proc_ext.kill()
                    proc_ext.wait(timeout=5)
            worm_srv.shutdown()
            worm_srv.server_close()
        print('ALL P2-01 SERVER CONTROL TESTS PASSED')
    finally:
        if proc_fg is not None:
            proc_fg.terminate()
            try: proc_fg.wait(timeout=5)
            except Exception: proc_fg.kill()
        # best-effort cleanup of any leftover managed server
        try:
            run([str(LO), '--json', 'server', 'stop', '--data-dir', str(tmp/'srv')], check=False)
        except Exception:
            pass
        shutil.rmtree(tmp, ignore_errors=True)

if __name__ == '__main__':
    main()
