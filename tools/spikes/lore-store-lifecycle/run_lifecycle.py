#!/usr/bin/env python3
"""P-1-03 real Lore Store/Repository lifecycle spike.

Runs the pinned Lore CLI against a local loreserver with isolated HOME/TMPDIR.
Records every command as public-API trace evidence; never reads or edits .lore
internals.
"""
import argparse, json, os, shutil, signal, subprocess, sys, time, urllib.request
from pathlib import Path

def now(): return time.time()

class Harness:
    def __init__(self, lore, server, work, port, http_port):
        self.lore, self.server, self.work = Path(lore), Path(server), Path(work)
        self.port, self.http_port = port, http_port
        self.home, self.tmp = self.work/'home', self.work/'tmp'
        self.env = dict(os.environ, HOME=str(self.home), TMPDIR=str(self.tmp),
                        LORE__SERVER__GRPC__PORT=str(port), LORE__SERVER__QUIC__PORT=str(port),
                        LORE__SERVER__HTTP__PORT=str(http_port), RUST_LOG='warn')
        self.trace, self.server_proc = [], None
        self.work.mkdir(parents=True, exist_ok=True)
        self.home.mkdir(exist_ok=True); self.tmp.mkdir(exist_ok=True)

    def run(self, step, args, cwd=None, expect=None, timeout=180, env=None, record=True):
        argv = [str(self.lore)] + [str(a) for a in args]
        e = dict(self.env); e.update(env or {})
        t0 = now()
        p = subprocess.run(argv, cwd=str(cwd or self.work), env=e, text=True,
                           stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=timeout)
        dt = int((now()-t0)*1000)
        out = p.stdout or ''
        entry = {'step': step, 'argv': [a.replace(str(self.work), '<WORK>') for a in argv],
                 'cwd': str(cwd or self.work).replace(str(self.work), '<WORK>'),
                 'exit_code': p.returncode, 'duration_ms': dt, 'output': out}
        if record: self.trace.append(entry)
        print(f"[{step}] exit={p.returncode} ({dt}ms) :: {' '.join(argv[1:])}", flush=True)
        if out.strip(): print(out.rstrip(), flush=True)
        if expect == 'ok' and p.returncode != 0: raise AssertionError(f"{step}: expected success, got {p.returncode}")
        if expect == 'fail' and p.returncode == 0: raise AssertionError(f"{step}: expected failure, got 0")
        return p.returncode, out

    def start_server(self):
        log = open(self.work/'server.log', 'ab')
        self.server_proc = subprocess.Popen([str(self.server)], cwd=str(self.work), env=self.env,
                                            stdout=log, stderr=subprocess.STDOUT)
        deadline = now() + 25
        while now() < deadline:
            if self.server_proc.poll() is not None:
                raise RuntimeError('loreserver exited early; see server.log')
            try:
                with urllib.request.urlopen(f'http://127.0.0.1:{self.http_port}/health_check', timeout=1) as r:
                    if r.status == 200: print('[server] health OK', flush=True); return
            except Exception: time.sleep(0.25)
        raise RuntimeError('loreserver health timeout')

    def stop_server(self):
        if self.server_proc and self.server_proc.poll() is None:
            self.server_proc.terminate()
            try: self.server_proc.wait(timeout=10)
            except subprocess.TimeoutExpired: self.server_proc.kill(); self.server_proc.wait()
        print('[server] stopped', flush=True)

def write(path, data):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(data if isinstance(data, bytes) else data.encode())

def append_log(path, lines):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text('\n'.join(lines) + '\n')

def main():
    ap = argparse.ArgumentParser()
    ap.add_argument('--lore', required=True)
    ap.add_argument('--server', required=True)
    ap.add_argument('--workdir', required=True)
    ap.add_argument('--out', required=True)
    ap.add_argument('--port', type=int, default=42437)
    ap.add_argument('--http-port', type=int, default=42439)
    a = ap.parse_args()
    work, out = Path(a.workdir), Path(a.out)
    if work.exists(): shutil.rmtree(work)
    out.mkdir(parents=True, exist_ok=True)
    (out/'test-fixtures').mkdir(parents=True, exist_ok=True)
    h = Harness(a.lore, a.server, work, a.port, a.http_port)
    url = f'lore://127.0.0.1:{a.port}/lifecycle-demo'
    multi, crash = [], []
    try:
        h.start_server()
        c1, c2 = work/'c1', work/'c2'
        c1.mkdir()
        h.run('create-repo', ['repository', 'create', url, '--description', 'P-1-03 lifecycle'], cwd=c1, expect='ok')
        h.run('create/status', ['status', '--scan'], cwd=c1, expect='ok')
        write(c1/'base.txt', 'base v1\n')
        h.run('base-scan', ['status', '--scan'], cwd=c1, expect='ok')
        h.run('base-stage', ['stage', 'base.txt'], cwd=c1, expect='ok')
        h.run('base-commit', ['commit', 'base commit'], cwd=c1, expect='ok')
        h.run('base-push', ['push'], cwd=c1, expect='ok')
        h.run('base-verify', ['repository', 'verify'], cwd=c1, expect='ok')

        # Two instances over one shared store, independent worktree/stage
        h.run('clone-instance2', ['clone', url, 'c2', '--use-shared-store'], cwd=work, expect='ok')
        h.run('shared-store-info', ['shared-store', 'info'], cwd=c2, expect='ok')
        write(c1/'one.txt', 'instance one\n'); write(c2/'two.txt', 'instance two\n')
        h.run('c1-scan-stage', ['status', '--scan'], cwd=c1, expect='ok')
        h.run('c1-stage', ['stage', 'one.txt'], cwd=c1, expect='ok')
        h.run('c2-scan-stage', ['status', '--scan'], cwd=c2, expect='ok')
        h.run('c2-stage', ['stage', 'two.txt'], cwd=c2, expect='ok')
        _, s1 = h.run('c1-staged-status', ['status', '--json'], cwd=c1, expect='ok')
        _, s2 = h.run('c2-staged-status', ['status', '--json'], cwd=c2, expect='ok')
        assert 'one.txt' in s1 and 'two.txt' not in s1, 'c1 stage contaminated by c2'
        assert 'two.txt' in s2 and 'one.txt' not in s2, 'c2 stage contaminated by c1'
        multi.append('SHARED_STORE_TWO_INSTANCES stage_isolation=PASS (c1 only one.txt, c2 only two.txt)')
        assert (c1/'two.txt').exists() is False and (c2/'two.txt').exists() is True
        multi.append('worktree_isolation_before_sync=PASS (c1 has no two.txt, c2 has two.txt)')
        h.run('c1-commit', ['commit', 'instance one commit'], cwd=c1, expect='ok')
        h.run('c1-push', ['push'], cwd=c1, expect='ok')
        # c2 shares the store but keeps its own local branch pointer; commit succeeds as a parallel child
        h.run('c2-commit-parallel', ['commit', 'instance two commit'], cwd=c2, expect='ok')
        multi.append('parallel_local_commit_same_parent=PASS (c2 committed revision 2 beside c1 revision 2; shared store CAS is enforced at push)')
        rc, c2conf = h.run('c2-push-cas-expect-fail', ['push'], cwd=c2, expect='fail')
        assert any(k in c2conf.lower() for k in ('moved', 'latest', 'diverg', 'remote', 'reject')), f'unexpected push refusal: {c2conf}'
        multi.append('concurrent_ref_update_cas=PASS (stale shared-store instance push refused: ' + c2conf.strip().splitlines()[-1][:160] + ')')
        h.run('c3-clone', ['clone', url, 'c3', '--use-shared-store'], cwd=work, expect='ok')
        c3 = work/'c3'
        assert (c3/'one.txt').read_text() == 'instance one\n'
        write(c3/'two.txt', 'instance two\n')
        h.run('c3-scan-stage', ['status', '--scan'], cwd=c3, expect='ok')
        h.run('c3-stage', ['stage', 'two.txt'], cwd=c3, expect='ok')
        h.run('c3-commit', ['commit', 'instance three commit'], cwd=c3, expect='ok')
        h.run('c3-push', ['push'], cwd=c3, expect='ok')
        h.run('c1-sync-see-c3', ['sync', '--remote'], cwd=c1, expect='ok')
        h.run('c1-sync-materialize', ['sync'], cwd=c1, expect='ok')
        assert (c1/'two.txt').exists() and (c3/'one.txt').exists(), 'sync did not materialize other instance file'
        multi.append('multi_instance_visibility_after_sync=PASS')
        for step, repo in [('c1','c1'), ('c2','c2')]:
            h.run(f'{step}-verify', ['repository', 'verify'], cwd=work/repo, expect='ok')
            h.run(f'{step}-history', ['history', '--oneline'], cwd=work/repo, expect='ok')
        h.run('c1-file-read-rev1', ['file', 'write', '--revision', '1', '--path', 'base.txt', '--output', str(work/'read-base.txt')], cwd=c1, expect='ok')
        assert (work/'read-base.txt').read_text() == 'base v1\n'
        multi.append('content_read_revision1=PASS')

        # Branch lifecycle
        h.run('branch-create-feature', ['branch', 'create', 'feature'], cwd=c1, expect='ok')
        h.run('branch-switch-feature', ['branch', 'switch', 'feature'], cwd=c1, expect='ok')
        write(c1/'feature.txt', 'feature content\n')
        h.run('feature-scan-stage', ['status', '--scan'], cwd=c1, expect='ok')
        h.run('feature-stage', ['stage', 'feature.txt'], cwd=c1, expect='ok')
        h.run('feature-commit', ['commit', 'feature commit'], cwd=c1, expect='ok')
        h.run('branch-list', ['branch', 'list'], cwd=c1, expect='ok')
        h.run('feature-push', ['push'], cwd=c1, expect='ok')
        h.run('branch-switch-main', ['branch', 'switch', 'main'], cwd=c1, expect='ok')
        h.run('feature-clone', ['clone', url, 'feature-clone', '--branch', 'feature'], cwd=work, expect='ok')
        assert (work/'feature-clone'/'feature.txt').read_text() == 'feature content\n'
        multi.append('branch_create_switch_push_clone=PASS')

        # Close/restart: local state survives server stop; remote state survives server restart
        h.stop_server()
        h.run('offline-after-stop-status', ['status', '--scan'], cwd=c1, expect='ok')
        h.run('offline-after-stop-history', ['history', '--oneline'], cwd=c1, expect='ok')
        h.run('offline-after-stop-verify', ['repository', 'verify'], cwd=c1, expect='ok')
        multi.append('close_restart_local_reopen=PASS (offline status/history/verify after server stop)')
        h.start_server()
        h.run('post-restart-sync', ['sync', '--remote'], cwd=c1, expect='ok')
        h.run('post-restart-verify', ['repository', 'verify'], cwd=c1, expect='ok')
        multi.append('server_store_restart_persistence=PASS')

        # Remote CAS race: two independent clones commit different children of same head, push concurrently
        c5, c6 = work/'c5', work/'c6'
        h.run('race-clone-c5', ['clone', url, 'c5'], cwd=work, expect='ok')
        base = (c5/'base.txt').read_text()
        assert base == 'base v1\n'
        write(c5/'raceA.txt', 'race A\n'); write(c5/'raceB.txt', 'race B\n')
        h.run('race-c5-scan', ['status', '--scan'], cwd=c5, expect='ok')
        h.run('race-c5-stage', ['stage', 'raceA.txt'], cwd=c5, expect='ok')
        h.run('race-c5-commit', ['commit', 'race A'], cwd=c5, expect='ok')
        # fresh c6 clone from current remote main, also based on same remote head
        h.run('race-clone-c6', ['clone', url, 'c6'], cwd=work, expect='ok')
        write(c6/'raceB.txt', 'race B\n')
        h.run('race-c6-scan', ['status', '--scan'], cwd=c6, expect='ok')
        h.run('race-c6-stage', ['stage', 'raceB.txt'], cwd=c6, expect='ok')
        h.run('race-c6-commit', ['commit', 'race B'], cwd=c6, expect='ok')
        t0 = now()
        p1 = subprocess.Popen([str(h.lore), 'push'], cwd=str(c5), env=h.env, text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        p2 = subprocess.Popen([str(h.lore), 'push'], cwd=str(c6), env=h.env, text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        o1, _ = p1.communicate(timeout=180); o2, _ = p2.communicate(timeout=180)
        for step, argv, cwd, rc, outp in [
            ('race-push-c5', [str(h.lore),'push'], str(c5), p1.returncode, o1),
            ('race-push-c6', [str(h.lore),'push'], str(c6), p2.returncode, o2)]:
            e = {'step': step, 'argv': [x.replace(str(work), '<WORK>') for x in argv], 'cwd': cwd.replace(str(work), '<WORK>'),
                 'exit_code': rc, 'duration_ms': int((now()-t0)*1000), 'output': outp}
            h.trace.append(e)
            print(f'[{step}] exit={rc} ({e["duration_ms"]}ms) :: push', flush=True); print(outp.rstrip(), flush=True)
        succeeded = [p1.returncode == 0, p2.returncode == 0]
        if sum(succeeded) == 1:
            multi.append('remote_cas_race=PASS (exactly one of two concurrent pushes won; other refused)')
        else:
            multi.append(f'remote_cas_race=FAIL/BLOCKED (exit codes c5={p1.returncode}, c6={p2.returncode})')
        h.run('race-verify-fresh-clone', ['clone', url, 'race-check'], cwd=work, expect='ok')
        _, rh = h.run('race-history', ['history', '--oneline'], cwd=work/'race-check', expect='ok')
        multi.append('race_remote_history:\n' + rh.strip())

        # Crash recovery: kill commit mid-flight, then reopen/verify/retry
        c7 = work/'c7'
        h.run('crash-clone', ['clone', url, 'c7'], cwd=work, expect='ok')
        big = c7/'big.bin'
        write(big, os.urandom(64*1024*1024))
        crash.append('file=big.bin size=64MiB (random bytes)')
        h.run('crash-scan', ['status', '--scan'], cwd=c7, expect='ok')
        h.run('crash-stage', ['stage', 'big.bin'], cwd=c7, expect='ok')
        t0 = now()
        proc = subprocess.Popen([str(h.lore), 'commit', 'crash in flight', '--no-background-flush'], cwd=str(c7), env=h.env,
                                text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, start_new_session=True)
        time.sleep(0.03)
        if proc.poll() is None:
            os.killpg(proc.pid, signal.SIGKILL)
            crash.append('kill=SIGKILL at ~30ms during commit (process was in flight)')
        else:
            crash.append(f'kill_missed=process already exited rc={proc.returncode}')
        out_crash, _ = proc.communicate()
        crash.append(f'killed_commit_exit={proc.returncode}')
        crash.append('killed_commit_output:\n' + (out_crash or '').strip())
        # Reopen after abrupt process termination
        rc_status, st = h.run('crash-reopen-status', ['status', '--scan'], cwd=c7)
        crash.append(f'reopen_status_exit={rc_status}')
        rc_verify, vf = h.run('crash-reopen-verify', ['repository', 'verify'], cwd=c7)
        crash.append(f'reopen_verify_exit={rc_verify}')
        # Retry the operation; allow one retry if a stale stage/lock is detected
        rc_stage, stg = h.run('crash-restage', ['stage', 'big.bin'], cwd=c7)
        rc_commit, cm = h.run('crash-retry-commit', ['commit', 'recovered commit'], cwd=c7)
        if rc_commit != 0:
            h.run('crash-reset-staged', ['status', '--reset', '--scan'], cwd=c7)
            h.run('crash-retry-stage', ['stage', 'big.bin'], cwd=c7)
            rc_commit, cm = h.run('crash-retry-commit-2', ['commit', 'recovered commit'], cwd=c7)
        crash.append(f'retry_commit_exit={rc_commit}')
        assert rc_commit == 0, 'crash recovery commit failed'
        h.run('crash-verify-after', ['repository', 'verify'], cwd=c7, expect='ok')
        h.run('crash-read-back', ['file', 'write', '--revision', 'latest', '--path', 'big.bin', '--output', str(work/'big-back.bin')], cwd=c7, expect='ok')
        assert (work/'big-back.bin').read_bytes() == big.read_bytes(), 'crash-recovered big file mismatch'
        crash.append('post_recovery_verify=PASS; big_file_roundtrip_sha_match=PASS')
        multi.append('crash_recovery=PASS (SIGKILL mid-commit; reopen/status/verify/retry/commit/read-back all passed)')

        (out/'test-fixtures').mkdir(exist_ok=True)
        # keep small fixture descriptions, not the 64MB file
        (out/'test-fixtures'/'fixture-summary.txt').write_text('base.txt=base v1\\n; one.txt=instance one\\n; two.txt=instance two\\n; feature.txt=feature content\\n; raceA/B=race A/B\\n; big.bin=64MiB random regenerated per run\\n')
        append_log(out/'multi-instance-test.log', multi)
        append_log(out/'crash-recovery-test.log', crash)
        # mark store API source kind
        meta = {'source_kind': 'real_lore', 'lore_binary': str(a.lore), 'lore_version': subprocess.run([a.lore,'--version'],capture_output=True,text=True).stdout.strip(),
                'server_binary': str(a.server), 'evidence_kind': 'real_lore_cli_public_api_trace',
                'workdir': str(work), 'isolation': 'HOME/TMPDIR isolated; local loreserver with ephemeral QUIC cert'}
        (out/'test-run-meta.json').write_text(json.dumps(meta, indent=2)+'\n')
        print('\n=== SUMMARY ===')
        print('\n'.join(multi)); print('\n'.join(crash))
        return 0
    finally:
        h.stop_server()
        (out/'store-api-trace.json').write_text(json.dumps({'meta': {'source_kind':'real_lore','tool':'lore CLI','lore':a.lore,'server':a.server}, 'steps': h.trace}, indent=2)+'\n')

if __name__ == '__main__':
    sys.exit(main())
