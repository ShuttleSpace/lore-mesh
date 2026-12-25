#!/usr/bin/env python3
import json, os, shutil, socket, subprocess, sys, tempfile, time, urllib.request, urllib.error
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
