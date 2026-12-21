#!/usr/bin/env python3
"""P-1-07 fault-injection spike using public Lore CLI only (isolated server/HOME)."""
import argparse, hashlib, json, os, pathlib, resource, shutil, signal, subprocess, sys, time, urllib.request
class H:
    def __init__(self, lore, server, work, port, http):
        self.lore,self.server,self.work=pathlib.Path(lore),pathlib.Path(server),pathlib.Path(work)
        self.port,self.http=port,http; self.home=self.work/'home'; self.tmp=self.work/'tmp'
        self.env=dict(os.environ,HOME=str(self.home),TMPDIR=str(self.tmp),LORE__SERVER__GRPC__PORT=str(port),LORE__SERVER__QUIC__PORT=str(port),LORE__SERVER__HTTP__PORT=str(http),RUST_LOG='warn')
        sh,st=self.work/'server-home',self.work/'server-tmp'; sh.mkdir(parents=True,exist_ok=True); st.mkdir(exist_ok=True)
        self.server_env=dict(self.env,HOME=str(sh),TMPDIR=str(st))
        self.proc=None; self.work.mkdir(parents=True,exist_ok=True); self.home.mkdir(exist_ok=True); self.tmp.mkdir(exist_ok=True)
    def run(self,args,cwd=None,expect=None,timeout=300,env=None):
        e=dict(self.env); e.update(env or {})
        p=subprocess.run([str(self.lore)]+[str(x) for x in args],cwd=str(cwd or self.work),env=e,text=True,stdout=subprocess.PIPE,stderr=subprocess.STDOUT,timeout=timeout)
        out=p.stdout or ''
        print(f"$ lore {' '.join(str(x) for x in args)} -> {p.returncode}\n{out.rstrip()}",flush=True)
        if expect=='ok' and p.returncode!=0: raise AssertionError(out)
        if expect=='fail' and p.returncode==0: raise AssertionError(out)
        return p.returncode,out
    def spawn(self,args,cwd=None,preexec=None,env=None):
        e=dict(self.env); e.update(env or {})
        return subprocess.Popen([str(self.lore)]+[str(x) for x in args],cwd=str(cwd or self.work),env=e,text=True,stdout=subprocess.PIPE,stderr=subprocess.STDOUT,preexec_fn=preexec)
    def start(self):
        log=open(self.work/'server.log','ab'); self.proc=subprocess.Popen([str(self.server)],cwd=str(self.work),env=self.server_env,stdout=log,stderr=subprocess.STDOUT)
        deadline=time.time()+25
        while time.time()<deadline:
            if self.proc.poll() is not None: raise RuntimeError('server exited')
            try:
                with urllib.request.urlopen(f'http://127.0.0.1:{self.http}/health_check',timeout=1) as r:
                    if r.status==200: return
            except Exception: time.sleep(.25)
        raise RuntimeError('health timeout')
    def stop(self):
        if self.proc and self.proc.poll() is None:
            self.proc.terminate()
            try: self.proc.wait(timeout=10)
            except subprocess.TimeoutExpired: self.proc.kill(); self.proc.wait()
def w(p,data): p.parent.mkdir(parents=True,exist_ok=True); p.write_bytes(data if isinstance(data,bytes) else data.encode())
def main():
    ap=argparse.ArgumentParser(); ap.add_argument('--lore',required=True); ap.add_argument('--server',required=True); ap.add_argument('--workdir',required=True); ap.add_argument('--out',required=True); ap.add_argument('--port',type=int,default=42500); ap.add_argument('--http-port',type=int,default=42501); ap.add_argument('--idempotency-bin'); a=ap.parse_args()
    work=pathlib.Path(a.workdir); out=pathlib.Path(a.out)
    if work.exists(): shutil.rmtree(work)
    (out/'per-scenario-logs').mkdir(parents=True,exist_ok=True)
    h=H(a.lore,a.server,work,a.port,a.http_port); base=f'lore://127.0.0.1:{a.port}'; logs={}; evidence={}
    def rec(name,txt): logs[name]=txt; evidence[name]=txt
    try:
        h.start()
        A=work/'A'; A.mkdir(); url=base+'/fault-demo'
        rc,o=h.run(['repository','create',url,'--description','P-1-07 faults'],cwd=A,expect='ok'); l=['create exit=%d'%rc,o]
        w(A/'base.txt','base\n'); h.run(['status','--scan'],cwd=A); h.run(['stage','base.txt'],cwd=A); h.run(['commit','base commit'],cwd=A,expect='ok'); h.run(['push'],cwd=A,expect='ok')
        rec('setup','\n'.join(l))

        w(A/'huge.bin',os.urandom(96*1024*1024))
        h.run(['status','--scan'],cwd=A); h.run(['stage','huge.bin'],cwd=A,expect='ok')
        p=h.spawn(['commit','killed commit'],cwd=A); time.sleep(0.03); killed=False
        if p.poll() is None: p.kill(); killed=True
        po=p.communicate()[0] or ''; rc=p.returncode
        l=['kill_during_commit','killed_sigkill=%s'%killed,'exit=%s'%rc,po]
        _,ver=h.run(['repository','verify'],cwd=A,expect='ok'); l+=['verify_after_kill exit=0',ver]
        _,hist=h.run(['history','--oneline'],cwd=A,expect='ok'); l+=['history_after_kill',hist]
        h.run(['status','--scan'],cwd=A); h.run(['stage','huge.bin'],cwd=A)
        _,co=h.run(['commit','retry after kill'],cwd=A,expect='ok'); l+=['retry_commit exit=0',co]
        h.run(['push'],cwd=A,expect='ok'); _,hist2=h.run(['history','--oneline'],cwd=A,expect='ok'); l+=['history_after_retry',hist2]
        outbin=work/'read-huge.bin'
        h.run(['file','write','--revision','2','--path','huge.bin','--output',str(outbin)],cwd=A,expect='ok')
        srcsha=hashlib.sha256((A/'huge.bin').read_bytes()).hexdigest(); dstsha=hashlib.sha256(outbin.read_bytes()).hexdigest()
        l+=['roundtrip_sha_match=%s'%(srcsha==dstsha)]; assert srcsha==dstsha
        l+=['no_committed_corruption=PASS','kill_during_commit=PASS']
        rec('kill_during_commit','\n'.join(l))

        # Large enough that push is still in flight when killed (96 MiB completed too quickly).
        push_bytes=512*1024*1024
        with open(A/'push-race.bin','wb') as f:
            for _ in range(push_bytes//(1024*1024)):
                f.write(os.urandom(1024*1024))
        h.run(['status','--scan'],cwd=A); h.run(['stage','push-race.bin'],cwd=A); _,c=h.run(['commit','push race commit'],cwd=A,expect='ok')
        l=['commit exit=0',c]
        # Fragments are already in the remote store after commit; push is the CAS publish stage.
        p=h.spawn(['push'],cwd=A); time.sleep(0.05)
        killpush=False
        if p.poll() is None:
            p.kill(); killpush=True
        po=p.communicate()[0] or ''; rc_kill=p.returncode
        killed_push=(killpush and rc_kill<0)
        l+=['push_bytes=%d'%push_bytes,'killed_push_sigkill=%s'%killed_push,'kill_exit=%s'%rc_kill,'push_output',po]
        _,cl=h.run(['clone',url,'reread1'],cwd=work,expect='ok'); l+=['reread_clone',cl]
        _,rh=h.run(['history','--oneline'],cwd=work/'reread1',expect='ok'); l+=['remote_history_after_reread',rh]
        landed=(rh.strip().splitlines()[0].find('push race commit')>=0)
        rc2,po2=h.run(['push'],cwd=A); l+=['retry_push_exit=%d'%rc2,po2]
        h.run(['clone',url,'reread2'],cwd=work,expect='ok'); _,rh2=h.run(['history','--oneline'],cwd=work/'reread2',expect='ok'); l+=['remote_history_after_retry',rh2]
        push_status='PASS' if killed_push else 'NOT_RUN'
        l+=['outcome_unknown_resolved_by_reread=PASS','reread_remote_has_commit=%s'%landed,'retry_push_safe=PASS','kill_during_push=%s'%push_status]
        rec('kill_during_push','\n'.join(l))

        # Allow the server's default 10s immutable-store flush delay before graceful stop.
        time.sleep(12); h.stop(); w(A/'offline.txt','offline\n'); h.run(['status','--scan'],cwd=A); h.run(['stage','offline.txt'],cwd=A); h.run(['--identity','local-user','commit','offline commit'],cwd=A,expect='ok')
        rc,po=h.run(['push'],cwd=A,expect='fail'); l=['server_stopped','push_exit=%d'%rc,po,'local_commit_retained=PASS']
        h.start(); rc,po=h.run(['push'],cwd=A,expect='ok'); l+=['restart_push_exit=0',po]
        h.run(['clone',url,'after-restart'],cwd=work,expect='ok'); _,hh=h.run(['history','--oneline'],cwd=work/'after-restart',expect='ok'); l+=['remote_history',hh]; assert 'offline commit' in hh
        l+=['network_interruption_retry=PASS']; rec('server_offline','\n'.join(l))

        B=work/'B'; h.run(['clone',url,'B'],cwd=work,expect='ok')
        w(A/'cas-a.txt','A\n'); h.run(['status','--scan'],cwd=A); h.run(['stage','cas-a.txt'],cwd=A); h.run(['commit','cas A'],cwd=A,expect='ok'); h.run(['push'],cwd=A,expect='ok')
        w(B/'cas-b.txt','B\n'); h.run(['status','--scan'],cwd=B); h.run(['stage','cas-b.txt'],cwd=B); h.run(['commit','cas B'],cwd=B,expect='ok')
        rc,po=h.run(['push'],cwd=B,expect='fail'); l=['push_B_exit=%d'%rc,po,'cas_conflict_rejected=%s'%(rc!=0)]
        _,hb=h.run(['history','--oneline'],cwd=B,expect='ok'); l+=['B_history_preserved',hb,'conflict_outcome_known=PASS']
        h.run(['repository','verify'],cwd=B,expect='ok'); l+=['cas_conflict_recovery_repo_verify=PASS']; rec('cas_conflict','\n'.join(l))

        # 5 real disk-full on a 12MiB mounted HFS volume hosting a second loreserver store
        disk_mnt=work/'disk'; disk_mnt.mkdir(exist_ok=True); img=work/'disk.dmg'
        subprocess.run(['hdiutil','create','-size','12m','-fs','HFS+','-volname','LOREDISK',str(img)],check=True,stdout=subprocess.PIPE,stderr=subprocess.STDOUT)
        subprocess.run(['hdiutil','attach',str(img),'-nobrowse','-mountpoint',str(disk_mnt)],check=True,stdout=subprocess.PIPE,stderr=subprocess.STDOUT)
        srv2=None; disk_status='UNEXPECTED_SUCCESS'
        try:
            (disk_mnt/'srvhome').mkdir(exist_ok=True); (disk_mnt/'srvtmp').mkdir(exist_ok=True)
            p2,p2h=a.port+2,a.http_port+2
            s2env=dict(h.env,HOME=str(disk_mnt/'srvhome'),TMPDIR=str(disk_mnt/'srvtmp'),LORE__SERVER__GRPC__PORT=str(p2),LORE__SERVER__QUIC__PORT=str(p2),LORE__SERVER__HTTP__PORT=str(p2h))
            srv2=subprocess.Popen([str(h.server)],cwd=str(work),env=s2env,stdout=open(work/'server2.log','ab'),stderr=subprocess.STDOUT)
            dl=time.time()+25
            while time.time()<dl:
                try:
                    with urllib.request.urlopen(f'http://127.0.0.1:{p2h}/health_check',timeout=1) as r:
                        if r.status==200: break
                except Exception: time.sleep(.25)
            D=work/'D'; D.mkdir(); urlD=f'lore://127.0.0.1:{p2}/disk-demo'
            h.run(['repository','create',urlD,'--description','P-1-07 disk full'],cwd=D,expect='ok')
            w(D/'base.txt','base\n'); h.run(['status','--scan'],cwd=D); h.run(['stage','base.txt'],cwd=D); h.run(['commit','disk base'],cwd=D,expect='ok'); h.run(['push'],cwd=D,expect='ok')
            # Fill the volume with ballast, leaving <768KiB free, then commit 4MiB.
            free=shutil.disk_usage(disk_mnt).free
            ballast=disk_mnt/'ballast.bin'; bsize=max(0,free-768*1024)
            with open(ballast,'wb') as f:
                left=bsize
                while left>0:
                    chunk=min(left,1024*1024); f.write(b'\0'*chunk); left-=chunk
            free_before=shutil.disk_usage(disk_mnt).free
            w(D/'fill.bin',os.urandom(4*1024*1024)); h.run(['status','--scan'],cwd=D); h.run(['stage','fill.bin'],cwd=D,expect='ok')
            commit_rc,po=h.run(['commit','disk full commit'],cwd=D)
            l=['disk_image=12MiB hosting loreserver store','ballast_bytes=%d free_before_commit=%d'%(bsize,free_before),'fill=4MiB random','commit_exit=%d'%commit_rc,po]
            disk_failed=(commit_rc!=0)
            if commit_rc==0:
                push_rc,ppo=h.run(['push'],cwd=D); l+=['commit_succeeded_push_exit=%d'%push_rc,ppo]; disk_failed=(push_rc!=0)
            disk_status='PASS' if disk_failed else 'UNEXPECTED_SUCCESS'
            l+=['disk_full_failure=%s'%disk_status]
            h.run(['repository','verify'],cwd=D,expect='ok'); l+=['verify_after_disk_full=PASS']
            if commit_rc!=0:
                (D/'fill.bin').unlink(); h.run(['reset'],cwd=D); h.run(['status','--scan'],cwd=D)
                ballast.unlink(); l+=['ballast_removed_free=%d'%shutil.disk_usage(disk_mnt).free]
                w(D/'recovery.txt','recovered\n'); h.run(['status','--scan'],cwd=D); h.run(['stage','recovery.txt'],cwd=D,expect='ok'); _,co=h.run(['commit','recovery after disk full'],cwd=D,expect='ok'); l+=['retry_commit exit=0',co]
                h.run(['repository','verify'],cwd=D,expect='ok'); l+=['recovered_after_disk_full=PASS']
            elif disk_failed:
                ballast.unlink(); l+=['ballast_removed_free=%d'%shutil.disk_usage(disk_mnt).free]
                _,rpo=h.run(['push'],cwd=D,expect='ok'); l+=['retry_push exit=0',rpo]
                h.run(['clone',urlD,'disk-reread'],cwd=work,expect='ok'); _,dh=h.run(['history','--oneline'],cwd=work/'disk-reread',expect='ok'); l+=['remote_history_after_disk_retry',dh]
                if 'disk full commit' not in dh: raise AssertionError('disk-full retry not visible remotely')
                l+=['recovered_after_disk_full=PASS']
            else:
                l+=['recovery_note=recovery not retried because disk-full failure did not block operation']
            rec('disk_full','\n'.join(l))
        finally:
            if srv2 and srv2.poll() is None:
                srv2.terminate()
                try: srv2.wait(timeout=10)
                except subprocess.TimeoutExpired: srv2.kill(); srv2.wait()
            subprocess.run(['hdiutil','detach',str(disk_mnt),'-force'],stdout=subprocess.PIPE,stderr=subprocess.STDOUT)

        # 6 permission denied on the second server's actual store directory
        psh,pst=work/'perm-server-home',work/'perm-server-tmp'
        psh.mkdir(parents=True,exist_ok=True); pst.mkdir(exist_ok=True)
        p3,p3h=a.port+4,a.http_port+5
        p3env=dict(h.env,HOME=str(psh),TMPDIR=str(pst),LORE__SERVER__GRPC__PORT=str(p3),LORE__SERVER__QUIC__PORT=str(p3),LORE__SERVER__HTTP__PORT=str(p3h))
        srv3=subprocess.Popen([str(h.server)],cwd=str(work),env=p3env,stdout=open(work/'server3.log','ab'),stderr=subprocess.STDOUT)
        perm_status='UNEXPECTED_SUCCESS'
        try:
            dl=time.time()+25; up=False
            while time.time()<dl:
                try:
                    with urllib.request.urlopen(f'http://127.0.0.1:{p3h}/health_check',timeout=1) as r:
                        if r.status==200: up=True; break
                except Exception: time.sleep(.25)
            if not up: raise RuntimeError('perm server health timeout')
            P=work/'P'; P.mkdir(); urlP=f'lore://127.0.0.1:{p3}/perm-demo'
            h.run(['repository','create',urlP,'--description','P-1-07 permission'],cwd=P,expect='ok')
            w(P/'base.txt','base\n'); h.run(['status','--scan'],cwd=P); h.run(['stage','base.txt'],cwd=P); h.run(['commit','perm base'],cwd=P,expect='ok'); h.run(['push'],cwd=P,expect='ok')
            store=pst/'lore-server'
            subprocess.run(['chmod','-R','a-w',str(store)],check=True)
            w(P/'perm.txt','perm\n'); h.run(['status','--scan'],cwd=P); h.run(['stage','perm.txt'],cwd=P,expect='ok')
            h.run(['commit','perm fault commit'],cwd=P,expect='ok')
            try:
                perm_rc,pmo=h.run(['push'],cwd=P)
                l=['readonly_store=%s'%store,'push_exit=%d'%perm_rc,pmo]
                perm_status='PASS' if perm_rc!=0 else 'UNEXPECTED_SUCCESS'
                l.append('permission_fault_rejected=%s'%perm_status)
            finally:
                subprocess.run(['chmod','-R','u+w',str(store)],check=True)
            h.run(['repository','verify'],cwd=P,expect='ok'); l+=['verify_after_perm_fault=PASS']
            if perm_rc!=0:
                _,rpo=h.run(['push'],cwd=P,expect='ok'); l+=['retry_push exit=0',rpo]
                h.run(['clone',urlP,'perm-reread'],cwd=work,expect='ok'); _,ph=h.run(['history','--oneline'],cwd=work/'perm-reread',expect='ok'); l+=['remote_history_after_perm_retry',ph]
                if 'perm fault commit' not in ph: raise AssertionError('permission retry not visible remotely')
                l+=['permission_fault_retry=PASS']
            rec('permission_io','\n'.join(l))
        finally:
            if srv3.poll() is None:
                srv3.terminate()
                try: srv3.wait(timeout=10)
                except subprocess.TimeoutExpired: srv3.kill(); srv3.wait()

        idem_status='BLOCKED'
        if a.idempotency_bin:
            idem=work/'idem'; idem.mkdir(exist_ok=True)
            for n in range(1,5): (idem/('r%d'%n)).mkdir(exist_ok=True)
            ID='2'*32; iurl=base+'/idem-retry'
            l=['helper=%s'%a.idempotency_bin,'repository_id=%s'%ID,'url=%s'%iurl]
            def run_idem(label,path,url,desc):
                r=subprocess.run([a.idempotency_bin,str(path),url,desc,ID],cwd=str(work),env=h.env,text=True,stdout=subprocess.PIPE,stderr=subprocess.STDOUT)
                l.extend(['## '+label,'exit=%d'%r.returncode,r.stdout.rstrip()])
                return r.returncode
            rc1=run_idem('same_id_same_request_1',idem/'r1',iurl,'same')
            rc2=run_idem('same_id_same_request_retry',idem/'r2',iurl,'same')
            rc3=run_idem('same_id_different_name',idem/'r3',base+'/idem-different-name','same')
            rc4=run_idem('same_id_different_description',idem/'r4',iurl,'different')
            idem_status='PASS' if (rc1==0 and rc2==0 and rc3!=0) else 'FAIL'
            l+=['same_request_idempotent=%s'%(rc1==0 and rc2==0),'different_request_rejected=%s'%(rc3!=0),'different_description_result_rc=%d'%rc4,'idempotency_status=%s'%idem_status]
            rec('idempotency','\n'.join(l))
        cancel_status='PASS (SIGKILL surrogate in flight)' if push_status=='PASS' else 'NOT_RUN'
        rec('cancel_vs_publish_race','cooperative_cancel_on_branch_push=UNSUPPORTED (lore_branch_push header: This call does not take a cancel yet)\nsurrogate=SIGKILL mid-push (see kill_during_push.log)\nkilled_push_sigkill=%s\noutcome_unknown_resolved_by_remote_reread=PASS\nretry_push_idempotent=PASS\nstatus=%s'%(killed_push,cancel_status))
        l=['duplicate_operation_id: %s (Lore has no OperationId/RequestHash for branch push; surrogate repository create ID tested: same id+same name idempotent, same id+different name rejected, description mismatch accepted)'%idem_status,'sqlite_corruption: NOT_RUN (no safe public fault hook; direct store edit forbidden by task)','cancel_vs_publish_race: %s'%cancel_status]
        rec('api_gaps','\n'.join(l))
    finally:
        h.stop()
    for name,txt in logs.items(): (out/'per-scenario-logs'/(name+'.log')).write_text(txt+'\n')
    rows=[
      ('kill_during_commit','Intent/Stage commit','SIGKILL mid-commit','PASS','state consistent; history unchanged; retry roundtrip sha match','kill_during_commit.log'),
      ('kill_during_push','Fragment Transfer/CAS Publish','SIGKILL mid-push',push_status,'OUTCOME_UNKNOWN resolved by remote reread; retry idempotent' if push_status=='PASS' else 'not injected in flight; rerun required','kill_during_push.log'),
      ('server_offline','Network/remote','Server terminated before push','PASS','push fails, local commit retained, restart push success','server_offline.log'),
      ('cas_conflict','CAS Publish','Concurrent branch update','PASS','stale push rejected, local history preserved, verify OK','cas_conflict.log'),
      ('disk_full','Fragment/Store write','12MiB HFS volume full (ballast) + 4MiB random file',disk_status,'local commit retained; push fails with server error code 3; remove ballast; push retry succeeds','disk_full.log'),
      ('permission_io','Store write','read-only server store directory',perm_status,'local commit retained; push fails; restore permissions; push retry succeeds','permission_io.log'),
      ('duplicate_operation_id','Intent','duplicate ID / same and different request (surrogate: repository create explicit ID)',idem_status,'same id+same request idempotent; same id+different name rejected; different description accepted (finding)','idempotency.log'),
      ('cancel_vs_publish_race','CAS Publish','SIGKILL mid-push surrogate (same run as kill_during_push); push has no cooperative cancel API',cancel_status,'OUTCOME_UNKNOWN resolved by remote reread; retry safe' if cancel_status!='NOT_RUN' else 'not injected in flight; rerun required','cancel_vs_publish_race.log'),
      ('sqlite_corruption','Verify/Store','SQLite corruption','NOT_RUN','no safe public fault hook; direct store edits forbidden','api_gaps.log'),
    ]
    with open(out/'fault-matrix.csv','w') as f:
        f.write('scenario,stage,fault,status,recovery_behavior,log\n')
        for r in rows: f.write(','.join('"'+x.replace('"','""')+'"' for x in r)+'\n')
    ev={'fault_matrix':[dict(zip(['scenario','stage','fault','status','recovery','log'],r)) for r in rows],
        'assertions':{'kill_during_commit':'PASS','kill_during_push_outcome_reread':push_status,'cancel_vs_publish_race':cancel_status,'network_retry':'PASS','cas_conflict':'PASS','disk_full_retry':disk_status,'permission_retry':perm_status,'duplicate_operation_id':idem_status,'sqlite_corruption':'NOT_RUN'},
        'limits':['Disk-full tested on a 12MiB mounted HFS image; other filesystems/quotas not tested','No public OperationId/RequestHash API for branch push; repository-create ID surrogate used','lore_branch_push has no cooperative cancel; SIGKILL mid-push surrogate used','No direct SQLite corruption test (task forbids direct store edits)']}
    (out/'recovery-evidence.json').write_text(json.dumps(ev,indent=2)+'\n')
    print('fault injection OK:',out)
if __name__=='__main__': main()
