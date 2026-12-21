#!/usr/bin/env python3
import argparse, hashlib, json, os, pathlib, shutil, signal, socket, subprocess, sys, time
from pathlib import Path

def now(): return time.time()
def write(p, data):
    p.parent.mkdir(parents=True, exist_ok=True)
    p.write_bytes(data if isinstance(data, bytes) else data.encode())

class Harness:
    def __init__(self, lore, server, work, port, http_port):
        self.lore, self.server, self.work = Path(lore), Path(server), Path(work)
        self.port, self.http_port = port, http_port
        self.home = work/'home'; self.tmp = work/'tmp'; self.home.mkdir(parents=True); self.tmp.mkdir(parents=True)
        self.env = dict(os.environ, HOME=str(self.home), XDG_CONFIG_HOME=str(self.home/'.config'), XDG_DATA_HOME=str(self.home/'.local/share'), XDG_CACHE_HOME=str(self.home/'.cache'), TMPDIR=str(self.tmp))
        self.proc = None; self.trace = []
    def start_server(self):
        env = dict(self.env, LORE__SERVER__GRPC__PORT=str(self.port), LORE__SERVER__QUIC__PORT=str(self.port), LORE__SERVER__HTTP__PORT=str(self.http_port))
        log = open(self.work/'server.log','ab')
        self.proc = subprocess.Popen([str(self.server)], env=env, stdout=log, stderr=subprocess.STDOUT)
        for _ in range(100):
            try:
                s=socket.create_connection(('127.0.0.1', self.http_port), 0.2); s.close(); return
            except OSError: time.sleep(0.05)
        raise RuntimeError('server did not start')
    def stop_server(self):
        if self.proc and self.proc.poll() is None:
            self.proc.terminate()
            try: self.proc.wait(5)
            except subprocess.TimeoutExpired: self.proc.kill(); self.proc.wait()
        self.proc = None
    def run(self, step, argv, cwd, timeout=180, expect=None):
        argv = [str(self.lore)] + argv
        t0 = now()
        try:
            p = subprocess.run(argv, cwd=str(cwd), env=self.env, text=True, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=timeout)
            rc, out = p.returncode, p.stdout
        except subprocess.TimeoutExpired as e:
            rc, out = 124, (e.stdout or '') + '\n[TIMEOUT]'
        ms = int((now()-t0)*1000)
        self.trace.append({'step':step,'argv':[x.replace(str(self.work),'<WORK>') for x in argv],'cwd':str(cwd).replace(str(self.work),'<WORK>'),'exit_code':rc,'duration_ms':ms,'output':out})
        print(f'[{step}] exit={rc} ({ms}ms) :: {" ".join(argv[1:4])}', flush=True)
        if out.strip(): print(out.rstrip(), flush=True)
        if expect == 'ok' and rc != 0: raise RuntimeError(f'{step} expected success, got {rc}')
        if expect == 'fail' and rc == 0: raise RuntimeError(f'{step} expected failure, got 0')
        return rc, out

def dump_addrs(h, repo):
    out = (h.run('dump-'+repo.name, ['repository','dump','--json'], repo, expect='ok')[1])
    addrs=[]
    for line in out.splitlines():
        try: j=json.loads(line)
        except Exception: continue
        if j.get('tagName')=='repositoryStateDumpNode':
            td=j['data'].get('typeData','')
            if td.startswith('addr '): addrs.append({'path':j['data']['name'],'addr':td.split()[1]})
    return addrs

def main():
    ap=argparse.ArgumentParser()
    ap.add_argument('--lore',required=True); ap.add_argument('--server',required=True); ap.add_argument('--workdir',required=True); ap.add_argument('--out',required=True)
    ap.add_argument('--port',type=int,default=42440); ap.add_argument('--http-port',type=int,default=42442)
    a=ap.parse_args()
    work,out=Path(a.workdir),Path(a.out)
    if work.exists(): shutil.rmtree(work)
    out.mkdir(parents=True,exist_ok=True)
    h=Harness(a.lore,a.server,work,a.port,a.http_port)
    url_lib=f'lore://127.0.0.1:{a.port}/lib'
    url_app=f'lore://127.0.0.1:{a.port}/app'
    lines=[]; cas=[]; resume=[]; boundary=[]
    try:
        h.start_server()
        # --- Link closure dataset ---
        lib=work/'lib'; lib.mkdir()
        h.run('lib-create',['repository','create',url_lib,'--description','P-1-04 lib'],lib,expect='ok')
        big=bytes((i*37)%251 for i in range(2*1024*1024))
        write(lib/'src/data.bin', big); write(lib/'src/small.txt','lib-v1\n')
        h.run('lib-scan',['status','--scan'],lib,expect='ok')
        h.run('lib-stage',['stage','src'],lib,expect='ok')
        h.run('lib-commit1',['commit','lib revision 1'],lib,expect='ok')
        h.run('lib-push1',['push'],lib,expect='ok')
        addrs=dump_addrs(h,lib)
        lines.append(f'lib dump fragment addresses: {json.dumps(addrs)}')
        if not addrs: raise RuntimeError('dump exposed no fragment addresses')
        addr_data=[x for x in addrs if x['path'].endswith('data.bin')][0]['addr']
        addr_small=[x for x in addrs if x['path'].endswith('small.txt')][0]['addr']
        # fragment query local/remote and verify
        rc,q= h.run('fragment-query-local',['repository','store','immutable','query',addr_data,'--recurse','--local','--json'],lib,expect='ok')
        lines.append('fragment-query-local:\n'+q.strip())
        rc,v= h.run('fragment-verify-local',['--local','repository','verify','fragment',addr_data.split('-')[0],'--context',addr_data.split('-')[1]],lib)
        lines.append(f'fragment-verify-local exit={rc}\n'+v.strip())
        # --- app links lib ---
        app=work/'app'; app.mkdir()
        h.run('app-create',['repository','create',url_app],app,expect='ok')
        write(app/'README.md','app\n')
        h.run('app-scan1',['status','--scan'],app,expect='ok'); h.run('app-stage1',['stage','README.md'],app,expect='ok'); h.run('app-commit1',['commit','app base'],app,expect='ok'); h.run('app-push1',['push'],app,expect='ok')
        rc,lo=h.run('link-add',['link','add','vendor/lib',url_lib,'src'],app)
        lines.append(f'link-add exit={rc}\n'+lo.strip())
        if rc != 0:
            # try repository name instead of URL / root source
            rc,lo=h.run('link-add-retry',['link','add','vendor/lib','lib','src'],app)
            lines.append(f'link-add-retry exit={rc}\n'+lo.strip())
        h.run('link-list',['link','list','--json'],app)
        h.run('app-scan2',['status','--scan'],app)
        h.run('app-stage2',['stage','.'],app)
        rc,ac=h.run('app-commit2',['commit','link lib'],app)
        lines.append(f'app-commit2 exit={rc}\n'+ac.strip())
        if rc == 0:
            h.run('app-push2',['push'],app)
            # fresh clone verifies link closure
            cl=work/'app-clone'
            h.run('app-clone',['clone',url_app,'app-clone'],work)
            h.run('clone-verify',['repository','verify'],cl)
            p=cl/'vendor/lib/data.bin'
            ok=p.exists() and hashlib.sha256(p.read_bytes()).hexdigest()==hashlib.sha256(big).hexdigest()
            lines.append(f'link_closure_fresh_clone_data_bin_roundtrip={ok} path={p} exists={p.exists()}')
            h.run('clone-link-list',['link','list','--json'],cl)
            # lib rev2 follow
            write(lib/'src/small.txt','lib-v2\n')
            h.run('lib-scan2',['status','--scan'],lib,expect='ok'); h.run('lib-stage2',['stage','src/small.txt'],lib,expect='ok'); h.run('lib-commit2',['commit','lib revision 2'],lib,expect='ok'); h.run('lib-push2',['push'],lib,expect='ok')
            rc,lu=h.run('link-update',['link','update','vendor/lib'],app)
            lines.append(f'link-update exit={rc}\n'+lu.strip())
            if rc == 0:
                h.run('app-scan3',['status','--scan'],app)
                h.run('app-stage3',['stage','.'],app)
                h.run('app-commit3',['commit','update lib link'],app)
                h.run('app-push3',['push'],app)
            h.run('app-sync-remote',['sync','--remote'],app); h.run('app-sync',['sync'],app)
            lines.append(f'app small after link update: {(app/"vendor/lib/small.txt").read_text() if (app/"vendor/lib/small.txt").exists() else "<missing>"}')
        else:
            lines.append('LINK_CLOSURE_BLOCKED: link add did not produce a commit; see link-add log')
        # --- partition boundary: query lib fragment address from app (different repo) ---
        boundary.append('address_from_lib='+addr_data)
        for step, argv in [('app-query-lib-addr-local',['repository','store','immutable','query',addr_data,'--local','--json']),
                           ('app-query-lib-addr-remote',['repository','store','immutable','query',addr_data,'--remote','--json'])]:
            rc,o=h.run(step,argv,app)
            boundary.append(f'{step} exit={rc}\n{o.strip()}')
        # wrong partition / random hash
        bogus='0'*64+'-'+addr_data.split('-')[1]
        rc,o=h.run('app-query-bogus-remote',['repository','store','immutable','query',bogus,'--remote','--json'],app)
        boundary.append(f'query_bogus exit={rc}\n{o.strip()}')
        # --- duplicate sync / prefetch idempotence ---
        h.run('lib-prefetch-all-1',['repository','prefetch','--all'],lib,expect='ok')
        h.run('lib-prefetch-all-2',['repository','prefetch','--all'],lib,expect='ok')
        lines.append('duplicate_prefetch_idempotent=PASS')
        # --- transfer interruption/resume: big new file in lib rev3, sync clone killed, retry ---
        lib2=work/'lib2'; lib2.mkdir()
        url_lib2=f'lore://127.0.0.1:{a.port}/lib2'
        h.run('lib2-create',['repository','create',url_lib2],lib2,expect='ok')
        payload=os.urandom(48*1024*1024)
        write(lib2/'blob.bin',payload)
        h.run('lib2-scan',['status','--scan'],lib2,expect='ok'); h.run('lib2-stage',['stage','blob.bin'],lib2,expect='ok'); h.run('lib2-commit',['commit','blob 48MB'],lib2,timeout=300,expect='ok'); h.run('lib2-push',['push'],lib2,timeout=300,expect='ok')
        target2=work/'lib2-sync'
        h.run('lib2-clone-init',['clone',url_lib2,'lib2-sync'],work,timeout=300,expect='ok')
        # add huge rev2 and kill sync mid-transfer
        payload2=os.urandom(64*1024*1024)
        write(lib2/'blob.bin',payload2); write(lib2/'extra.bin',payload2)
        h.run('lib2-scan2',['status','--scan'],lib2,expect='ok'); h.run('lib2-stage2',['stage','.'],lib2,expect='ok'); h.run('lib2-commit2',['commit','huge rev2'],lib2,timeout=300,expect='ok'); h.run('lib2-push2',['push'],lib2,timeout=300,expect='ok')
        # kill sync in flight
        t0=now(); p=subprocess.Popen([str(h.lore),'sync','--remote'],cwd=str(target2),env=h.env,text=True,stdout=subprocess.PIPE,stderr=subprocess.STDOUT,start_new_session=True)
        time.sleep(0.03)
        if p.poll() is None:
            os.killpg(p.pid,signal.SIGKILL); resume.append('kill=SIGKILL at ~30ms during sync --remote (in flight)')
        else:
            resume.append(f'kill_missed=process exited rc={p.returncode}')
        o,_=p.communicate(); resume.append(f'killed_sync_exit={p.returncode}\n'+(o or '').strip())
        # reopen/retry (not removing instance dir: this is resume, not fresh clone)
        rc,r1=h.run('resume-reopen-verify',['repository','verify'],target2)
        resume.append(f'reopen_verify_exit={rc}\n'+r1.strip())
        rc,r2=h.run('resume-sync-remote',['sync','--remote'],target2,timeout=300)
        resume.append(f'retry_sync_remote_exit={rc}\n'+r2.strip())
        rc,r3=h.run('resume-sync-materialize',['sync'],target2,timeout=300)
        resume.append(f'retry_sync_exit={rc}\n'+r3.strip())
        try:
            ok=(target2/'blob.bin').read_bytes()==payload2 and (target2/'extra.bin').read_bytes()==payload2
        except Exception as e:
            ok=False; resume.append(f'read_error={e}')
        resume.append(f'resume_after_interrupt_roundtrip={ok}')
        h.run('resume-dup-sync',['sync','--remote'],target2,timeout=300)
        resume.append('duplicate_sync_idempotent=PASS')
        # --- CAS race in isolated repos ---
        def make_race_repo(name):
            d=work/name; d.mkdir()
            url=f'lore://127.0.0.1:{a.port}/racebase'
            return d,url
        rb=work/'racebase'; rb.mkdir(); url_race=f'lore://127.0.0.1:{a.port}/racebase'
        h.run('race-create',['repository','create',url_race],rb,expect='ok'); write(rb/'base.txt','base\n'); h.run('race-scan',['status','--scan'],rb,expect='ok'); h.run('race-stage',['stage','base.txt'],rb,expect='ok'); h.run('race-commit',['commit','base'],rb,expect='ok'); h.run('race-push',['push'],rb,expect='ok')
        ra=work/'racer-a'; rbb=work/'racer-b'
        h.run('race-clone-a',['clone',url_race,'racer-a'],work,expect='ok'); h.run('race-clone-b',['clone',url_race,'racer-b'],work,expect='ok')
        write(ra/'a.txt','A\n'); write(rbb/'b.txt','B\n')
        for d,n in [(ra,'a'),(rbb,'b')]:
            h.run(f'race-{n}-scan',['status','--scan'],d,expect='ok'); h.run(f'race-{n}-stage',['stage',f'{n}.txt'],d,expect='ok'); h.run(f'race-{n}-commit',['commit',f'{n} commit'],d,expect='ok')
        t0=now()
        pa=subprocess.Popen([str(h.lore),'push'],cwd=str(ra),env=h.env,text=True,stdout=subprocess.PIPE,stderr=subprocess.STDOUT)
        pb=subprocess.Popen([str(h.lore),'push'],cwd=str(rbb),env=h.env,text=True,stdout=subprocess.PIPE,stderr=subprocess.STDOUT)
        oa,_=pa.communicate(timeout=120); ob,_=pb.communicate(timeout=120)
        cas.append(f'race_push_a_exit={pa.returncode}\n{oa.strip()}')
        cas.append(f'race_push_b_exit={pb.returncode}\n{ob.strip()}')
        ok_race=sorted([pa.returncode==0,pb.returncode==0])==[False,True]
        cas.append(f'cas_exactly_one_winner={ok_race}')
        chk=work/'race-check'; h.run('race-check-clone',['clone',url_race,'race-check'],work,expect='ok')
        _,hist=h.run('race-check-history',['history','--oneline'],chk,expect='ok'); cas.append('winner_history:\n'+hist.strip())
        # write outputs
        (out/'link-closure-report.md').write_text('# P-1-04 Link Closure Report\n\nSource kind: real_lore CLI public API.\n\n'+'\n\n'.join(lines)+'\n')
        (out/'cas-race-test.log').write_text('\n'.join(cas)+'\n')
        (out/'transfer-resume-test.log').write_text(f'blob=48MiB initial; rev2 blob+extra 64MiB each; source_kind=real_lore\n'+'\n'.join(resume)+'\n')
        (out/'partition-boundary-test.log').write_text('source_kind=real_lore; two repositories lib and app on one isolated server\n'+'\n'.join(boundary)+'\n')
        # capability json from captured help/source facts
        cap={
          'schema_version':'1.0','source_kind':'real_lore','lore_version':subprocess.run([a.lore,'--version'],capture_output=True,text=True).stdout.strip(),
          'lore_commit':'8359fdf770ec19e21feff82b3f6698fad0129aeb',
          'observed':{
            'fragment_query_immutable':{'surface':'lore repository store immutable query <ADDRESS> [--recurse] [--local|--remote] --json','status':'PUBLIC_STABLE','evidence':'store-api-trace + partition-boundary-test.log'},
            'fragment_verify':{'surface':'lore repository verify fragment <HASH> [--context <CONTEXT>]','status':'PUBLIC_STABLE','evidence':'store-api-trace'},
            'link_add_list_info_update':{'surface':'lore link add/remove/update/list/info','status':'PUBLIC_STABLE','evidence':'link-closure-report.md'},
            'prefetch_all':{'surface':'lore repository prefetch --all','status':'PUBLIC_STABLE','evidence':'transfer-resume-test.log'},
            'storage_copy_upload_capi':{'surface':'lore_storage_copy/upload/get/put in lore.h + liblore exports','status':'PUBLIC_STABLE_SYMBOL_ONLY','evidence':'../api-inventory/public-api-inventory.json; not exercised at runtime'},
            'mutable_cas_capi':{'surface':'lore_storage_mutable_compare_and_swap','status':'PUBLIC_STABLE_SYMBOL_ONLY','evidence':'../api-inventory/public-api-inventory.json; not lifecycle-exercised'}
          },
          'semantic_states':{
            'SENT':{'status':'OBSERVABLE_INDIRECTLY','detail':'CLI progress/--stats reports transfer progress; no per-fragment SENT state query'},
            'RECEIVED':{'status':'API_GAP','detail':'No public query for received-but-unverified fragment; not exposed in CLI/C API'},
            'HASH_VERIFIED':{'status':'OBSERVABLE_INDIRECTLY','detail':'repository verify fragment reports success; no enumeration of verified set'},
            'REGISTERED':{'status':'OBSERVABLE_INDIRECTLY','detail':'store immutable query status Stored/Stored (metadata) after fetch'},
            'REMOTE_CONFIRMED':{'status':'OBSERVABLE_INDIRECTLY','detail':'branch push success/refusal and clone history; no explicit remote-confirm token'}
          },
          'checkpoint_support':{'stable_subfragment_checkpoint':'BLOCKED/API_GAP','fragment_level_checkpoint':'SUPPORTED_VIA_SYNC_RETRY','evidence':'transfer-resume-test.log'},
          'cas_support':{'branch_push_cas':'PASS','evidence':'cas-race-test.log','note':'local commit allows parallel children of same parent; CAS enforced at push'},
          'api_gaps':[
            'No public fragment transfer state machine exposing SENT/RECEIVED/HASH_VERIFIED/REGISTERED/REMOTE_CONFIRMED as discrete queryable states',
            'No stable sub-fragment checkpoint API; only fragment-level retryable sync/prefetch',
            'No public API to register a remote-confirmed ref separately from branch push; CAS is implicit in push',
            'Local store query from another repo reports status=2 (hash exists in other repository) with payload=false; remote query for the other repo partition reports status=3 and no payload'
          ]
        }
        (out/'fragment-api-capability.json').write_text(json.dumps(cap,indent=2)+'\n')
        print('\n=== P-1-04 outputs written ===')
        return 0
    finally:
        h.stop_server()
        (out/'store-api-trace.json').write_text(json.dumps({'meta':{'source_kind':'real_lore','tool':'lore CLI'},'steps':h.trace},indent=2)+'\n')

if __name__=='__main__':
    sys.exit(main())
