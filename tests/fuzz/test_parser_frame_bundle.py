#!/usr/bin/env python3
"""P4-01 deterministic malformed bundle/HTTP corpus regression (not a coverage-guided fuzzer)."""
import json, os, random, shutil, socket, subprocess, sys, tempfile, time, urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
LO = ROOT / 'target/debug/lo'
SERVER = ROOT / 'target/debug/lo-server'


def run(args, check=False, timeout=30):
    p = subprocess.run(args, cwd=ROOT, text=True, capture_output=True, timeout=timeout)
    if check and p.returncode != 0:
        raise AssertionError(f"failed {args}: {p.returncode}\n{p.stdout}\n{p.stderr}")
    return p


def free_port():
    s = socket.socket(); s.bind(('127.0.0.1', 0)); p = s.getsockname()[1]; s.close(); return p


def main():
    run(['cargo', 'build', '-p', 'lo-cli', '-p', 'lo-server'], check=True)
    tmp = Path(tempfile.mkdtemp(prefix='lo-fuzz-'))
    try:
        obj = tmp / 'obj.bin'; obj.write_bytes(b'hello-fuzz-seed' * 16)
        valid = tmp / 'valid.lobundle'
        run([str(LO), '--json', 'bundle', 'export', '--output', str(valid), '--bundle-id', 'fuzz-seed',
             '--object', f'obj/a={obj}', '--new-head', 'rev-1'], check=True)
        raw = valid.read_bytes()
        rng = random.Random(1337)
        cases = []
        for cut in [0, 1, 4, 8, 16, len(raw)//2, len(raw)-1]:
            cases.append(('truncate-%d' % cut, raw[:cut]))
        for _ in range(24):
            b = bytearray(raw)
            pos = rng.randrange(len(b)); b[pos] ^= 1 << rng.randrange(8)
            cases.append(('bitflip-%d' % len(cases), bytes(b)))
        cases.append(('append-junk', raw + b'JUNKJUNKJUNK'))
        cases.append(('all-zero', b'\x00' * len(raw)))
        cases.append(('random-bytes', bytes(rng.randrange(256) for _ in range(len(raw)))))
        rejected = 0
        for name, data in cases:
            p = tmp / f'{name}.lobundle'; p.write_bytes(data)
            r = run([str(LO), '--json', 'bundle', 'verify', '--input', str(p)])
            out = (r.stdout or '') + (r.stderr or '')
            assert 'panicked' not in out and r.returncode >= 0, (name, r.returncode, out)
            if r.returncode != 0:
                rejected += 1
            # importing malformed bundle must not create refs/objects
            target = tmp / f'repo-{name}'
            ri = run([str(LO), '--json', 'bundle', 'import', '--input', str(p), '--repo', str(target),
                      '--branch', 'refs/heads/main', '--new-head', 'rev-bad'])
            iout = (ri.stdout or '') + (ri.stderr or '')
            assert 'panicked' not in iout and ri.returncode >= 0, (name, ri.returncode, iout)
            if ri.returncode != 0:
                assert not (target / 'refs').exists() or not any((target / 'refs').rglob('*')), (name, list((target).rglob('*')))
        assert rejected == len(cases), (rejected, len(cases))
        print(f'PASS {len(cases)} malformed/truncated/mutated bundles rejected without panic or partial import')

        # HTTP malformed frame/request corpus against live server
        state = tmp / 'state'; state.mkdir(); port = free_port()
        srv = subprocess.Popen([str(SERVER), 'serve', '--state-dir', str(state), '--bind', f'127.0.0.1:{port}'],
                               stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        try:
            deadline = time.time() + 10
            while time.time() < deadline:
                try:
                    with urllib.request.urlopen(f'http://127.0.0.1:{port}/health', timeout=1) as r:
                        if r.status == 200: break
                except Exception: time.sleep(0.05)
            requests = [
                b'GARBAGE\r\n\r\n',
                b'GET / HTTP/1.1\r\nHost: x\r\nContent-Length: nope\r\n\r\n',
                b'POST /v1/transfer/sessions HTTP/1.1\r\nHost: x\r\nContent-Length: 3\r\n\r\n{bad',
                b'GET ' + b'/a' * 4000 + b' HTTP/1.1\r\nHost: x\r\n\r\n',
                b'POST /v1/identities HTTP/1.1\r\nHost: x\r\nContent-Length: 2\r\n\r\n[]',
            ]
            for i, req in enumerate(requests):
                s = socket.create_connection(('127.0.0.1', port), timeout=3)
                s.sendall(req)
                try: resp = s.recv(4096)
                except Exception: resp = b''
                s.close()
                assert srv.poll() is None, (i, 'server died')
                assert b' 200 ' not in resp.split(b'\r\n', 1)[0] + b'\r\n' or i == 4, (i, resp[:200])
            with urllib.request.urlopen(f'http://127.0.0.1:{port}/health', timeout=2) as r:
                assert r.status == 200
            print(f'PASS {len(requests)} malformed HTTP/frame requests handled without server death')
        finally:
            if srv.poll() is None:
                srv.terminate()
                try: srv.wait(timeout=5)
                except subprocess.TimeoutExpired: srv.kill(); srv.wait()
        print('PASS fuzz corpus regression complete')
    finally:
        shutil.rmtree(tmp, ignore_errors=True)


if __name__ == '__main__':
    main()
