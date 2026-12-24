#!/usr/bin/env python3
"""Build and run the Swift LoVcs client against a real loreserver on the booted iOS simulator."""
import argparse, json, os, shutil, socket, subprocess, sys, tarfile, tempfile, time, urllib.request
from pathlib import Path
ROOT = Path(__file__).resolve().parents[3]
EVID = ROOT/'docs/phase-5/evidence/P5-01-MOBILE-IOS'
DESKTOP = ROOT/'docs/phase-3/evidence/P3-02-DESKTOP/lore-mesh-0.1.0-darwin-arm64.tar.gz'
DEFAULT_LORE = '/tmp/lore-target/release/lore'
DEFAULT_SERVER = '/tmp/lore-target/release/loreserver'

def run(args, **kw):
    print('+', ' '.join(map(str,args)), flush=True)
    return subprocess.run(args, check=kw.pop('check', True), text=True, capture_output=kw.pop('capture', False), **kw)

def free_port():
    s=socket.socket(); s.bind(('127.0.0.1',0)); p=s.getsockname()[1]; s.close(); return p

def wait_health(port, timeout=20):
    end=time.time()+timeout
    while time.time()<end:
        try:
            with urllib.request.urlopen(f'http://127.0.0.1:{port}/health_check', timeout=2) as r:
                if r.status==200: return
        except Exception: time.sleep(.25)
    raise RuntimeError('loreserver health timeout')

def main():
    ap=argparse.ArgumentParser()
    ap.add_argument('--lore', default=DEFAULT_LORE)
    ap.add_argument('--loreserver', default=DEFAULT_SERVER)
    ap.add_argument('--desktop-artifact', default=str(DESKTOP))
    ap.add_argument('--keep-temp', action='store_true')
    args=ap.parse_args()
    EVID.mkdir(parents=True, exist_ok=True)
    tmp=Path(tempfile.mkdtemp(prefix='lo-ios-vcs-'))
    srv=None; logs=[]
    try:
        dist=tmp/'desktop-dist'; dist.mkdir()
        with tarfile.open(args.desktop_artifact,'r:gz') as tf: tf.extractall(dist)
        lo=next(dist.glob('*/bin/lo'))
        if not Path(args.lore).exists() or not Path(args.loreserver).exists() or not lo.exists():
            raise RuntimeError('missing desktop/lore/loreserver artifacts')
        port=free_port(); http=free_port()
        srv=subprocess.Popen([args.loreserver], cwd=str(tmp),
            env=dict(os.environ, HOME=str(tmp/'srv-home'), TMPDIR=str(tmp),
                     LORE__SERVER__GRPC__PORT=str(port), LORE__SERVER__QUIC__PORT=str(port),
                     LORE__SERVER__HTTP__PORT=str(http),
                     LORE__SERVER__GRPC__HOST='127.0.0.1', LORE__SERVER__HTTP__HOST='127.0.0.1',
                     LORE__SERVER__QUIC__ENABLED='false', RUST_LOG='warn'),
            stdout=open(tmp/'loreserver.log','w'), stderr=subprocess.STDOUT)
        wait_health(http)
        url=f'grpc://127.0.0.1:{port}/ios-vcs-{int(time.time())}'
        sdk=run(['xcrun','--sdk','iphonesimulator','--show-sdk-path'],capture=True).stdout.strip()
        outbin=tmp/'ios_vcs_smoke'
        swiftc=['xcrun','swiftc','-sdk',sdk,'-target','arm64-apple-ios17.0-simulator']
        # Top-level code is only allowed in main.swift, so stage the harness under that name.
        src=tmp/'swift-src'; src.mkdir()
        shutil.copy2(ROOT/'bindings/swift/Sources/Lo/LoVcs.swift', src/'LoVcs.swift')
        shutil.copy2(ROOT/'tests/platform/ios/ios_vcs_smoke.swift', src/'main.swift')
        run(swiftc+[str(src/'LoVcs.swift'),str(src/'main.swift'),'-o',str(outbin)])
        # simctl does not forward the caller environment; SIMCTL_CHILD_* is injected into the child.
        env2=dict(os.environ,
                  SIMCTL_CHILD_LO_VCS_CLI=str(lo), SIMCTL_CHILD_LO_VCS_LORE=args.lore,
                  SIMCTL_CHILD_LO_VCS_URL=url, SIMCTL_CHILD_LO_VCS_HOME=str(tmp/'ios-home'),
                  SIMCTL_CHILD_LO_VCS_WORK=str(tmp/'ios-work'))
        r=run(['xcrun','simctl','spawn','booted',str(outbin)], env=env2, check=False)
        if r.returncode!=0: raise SystemExit(r.returncode)
        logs.append('IOS_VCS_SMOKE PASS transport=grpc via Swift LoVcs(posix_spawn) on booted arm64 iOS simulator')

        # Direct interop with the packaged macOS desktop cli in the same real loreserver.
        desktop_home = tmp/'desktop-home'; desktop_home.mkdir()
        desktop_repo = tmp/'desktop-repo'
        desktop_env = dict(os.environ, HOME=str(desktop_home), LO_LORE_BIN=args.lore,
                           LO_IDENTITY='desktop-interop@localhost', TMPDIR=str(tmp))
        remote = f'grpc://127.0.0.1:{port}/ios-desktop-interop-{int(time.time())}'
        interop_checks = []
        def check_interop(ok, name):
            interop_checks.append({'name': name, 'passed': bool(ok)})
            logs.append(('PASS ' if ok else 'FAIL ') + name)
            print(('PASS ' if ok else 'FAIL ') + name, flush=True)
            return ok
        def desktop(*a, cwd=desktop_repo):
            r = run([lo, '--json', *a], cwd=cwd, env=desktop_env, check=False, capture=True)
            logs.append(f'$ desktop lo {" ".join(a)} -> rc={r.returncode}\n{(r.stdout or "") + (r.stderr or "")}')
            return r.returncode, (r.stdout or '') + (r.stderr or '')
        rc, out = desktop('init', remote, str(desktop_repo), cwd=tmp)
        check_interop(rc == 0 and '"ok":true' in out, 'desktop packaged lo init creates interop repository')
        (desktop_repo/'desktop.txt').write_text('from-desktop-interop\n')
        rc, out = desktop('stage', 'desktop.txt')
        check_interop(rc == 0 and '"ok":true' in out, 'desktop stages interop seed')
        rc, out = desktop('commit', 'desktop interop seed')
        check_interop(rc == 0 and '"ok":true' in out, 'desktop commits interop seed')
        rc, out = desktop('push')
        check_interop(rc == 0 and '"ok":true' in out, 'desktop pushes interop seed')

        interop_src = tmp/'interop-swift-src'; interop_src.mkdir()
        shutil.copy2(ROOT/'bindings/swift/Sources/Lo/LoVcs.swift', interop_src/'LoVcs.swift')
        shutil.copy2(ROOT/'tests/platform/ios/ios_desktop_interop_smoke.swift', interop_src/'main.swift')
        interop_bin = tmp/'ios_desktop_interop'
        run(swiftc+[str(interop_src/'LoVcs.swift'),str(interop_src/'main.swift'),'-o',str(interop_bin)])
        env3 = dict(os.environ,
                    SIMCTL_CHILD_LO_VCS_CLI=str(lo), SIMCTL_CHILD_LO_VCS_LORE=args.lore,
                    SIMCTL_CHILD_LO_VCS_URL=remote, SIMCTL_CHILD_LO_VCS_HOME=str(tmp/'ios-interop-home'),
                    SIMCTL_CHILD_LO_VCS_WORK=str(tmp/'ios-interop-work'),
                    SIMCTL_CHILD_LO_VCS_DESKTOP_FILE='desktop.txt',
                    SIMCTL_CHILD_LO_VCS_DESKTOP_CONTENT='from-desktop-interop',
                    SIMCTL_CHILD_LO_VCS_IOS_FILE='ios.txt',
                    SIMCTL_CHILD_LO_VCS_IOS_CONTENT='from-ios-interop')
        r3 = run(['xcrun','simctl','spawn','booted',str(interop_bin)], env=env3, check=False, capture=True)
        ios_out = (r3.stdout or '') + (r3.stderr or '')
        logs.append(ios_out.strip())
        print(ios_out, end='', flush=True)
        check_interop(r3.returncode == 0 and 'IOS_DESKTOP_INTEROP PASS' in ios_out,
                      'iOS simulator clone/commit/push to shared loreserver')
        rc, out = desktop('sync')
        check_interop(rc == 0 and '"ok":true' in out and (desktop_repo/'ios.txt').exists()
                      and (desktop_repo/'ios.txt').read_text() == 'from-ios-interop\n',
                      'desktop sync receives ios file')
        check_interop((desktop_repo/'desktop.txt').exists()
                      and (desktop_repo/'desktop.txt').read_text() == 'from-ios-interop\n',
                      'desktop sync receives ios update')
        rc, out = desktop('log')
        check_interop(rc == 0 and 'ios interop update' in out, 'desktop log shows ios interop commit')
        desktop_ok = all(c['passed'] for c in interop_checks)
        report={'schema_version':'1.0','scope':'iOS Swift VCS/sync client using bundled-host CLI under booted simulator',
                'passed':desktop_ok,'transport':'grpc','simulator':'booted arm64 iOS simulator',
                'checks':['init','stage','commit','push','clone','commit cloned','push cloned','sync','log'],
                'desktop_interop': {'passed': desktop_ok, 'remote': remote, 'checks': interop_checks,
                                    'desktop': 'packaged macOS darwin-arm64 lo'},
                'evidence':logs}
    finally:
        if srv:
            srv.terminate()
            try: srv.wait(timeout=5)
            except subprocess.TimeoutExpired: srv.kill()
        if not args.keep_temp: shutil.rmtree(tmp, ignore_errors=True)
    (EVID/'ios-vcs-summary.json').write_text(json.dumps(report,indent=2)+'\n')
    (EVID/'ios-vcs.log').write_text('\n'.join(logs)+'\n')
    print(json.dumps(report,indent=2))

if __name__=='__main__': main()
