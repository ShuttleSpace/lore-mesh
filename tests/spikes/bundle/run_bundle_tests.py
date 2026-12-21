#!/usr/bin/env python3
import argparse, hashlib, json, os, pathlib, shutil, struct, subprocess, sys, tempfile
MAGIC=b'LOB1'; MAX_FRAME=1024*1024
def u32(n): return struct.pack('<I', n)
def build(manifest, index, data_frames, footer_total_override=None):
    # data_frames: list of (id, bytes) referenced by index frame offsets as laid out here
    mb=json.dumps(manifest,separators=(',',':')).encode(); ib=json.dumps(index,separators=(',',':')).encode()
    chunks=[]; h=hashlib.sha256(); total=0
    def add(b):
        nonlocal total; chunks.append(b); h.update(b); total+=len(b)
    add(u32(len(mb))); add(mb)
    for fid,data in data_frames:
        add(u32(len(data))); add(data)
    idx_off=total
    add(u32(len(ib))); add(ib)
    footer=struct.pack('<4sQQQQQ',MAGIC,4,len(mb),idx_off,len(ib),footer_total_override if footer_total_override is not None else total+76)+h.digest()
    return b''.join(chunks)+footer
def run(spike, args):
    p=subprocess.run([sys.executable, str(spike)]+args, text=True, capture_output=True)
    return p.returncode, (p.stdout+p.stderr).strip()
def expect_fail(spike, path, needle, extract=None):
    a=[str(path)]; 
    if extract: a+=['--extract',str(extract)]
    rc,out=run(spike,['verify']+a)
    if needle not in out: raise AssertionError(f'expected {needle!r}, got rc={rc} {out!r}')
    return f'{needle}: PASS ({out.splitlines()[-1]})'
def main():
    ap=argparse.ArgumentParser(); ap.add_argument('--spike',default='tools/spikes/bundle/bundle_spike.py')
    ap.add_argument('--lore',default='/tmp/lore-target/release/lore'); ap.add_argument('--workdir',required=True)
    ap.add_argument('--out',default='docs/phase-minus-1/bundle'); a=ap.parse_args()
    out=pathlib.Path(a.out); out.mkdir(parents=True,exist_ok=True); tmp=pathlib.Path(tempfile.mkdtemp(prefix='bundle-test-'))
    spike=pathlib.Path(a.spike).resolve(); work=pathlib.Path(a.workdir).resolve()
    bundle=tmp/'ok.lob'; rc,co=run(spike,['create','--lore',a.lore,'--workdir',str(work),'--out',str(bundle)]); assert rc==0, co
    rc,ins=run(spike,['inspect',str(bundle)]); assert rc==0, ins; info=json.loads(ins)
    ext=tmp/'extract'; rc,ver=run(spike,['verify',str(bundle),'--extract',str(ext)]); assert rc==0, ver
    # Compare every extracted file to worktree (exclude .lore) and identity from dump
    src_files={str(p.relative_to(work)) for p in work.rglob('*') if p.is_file() and '.lore' not in p.parts}
    ext_files={str(p.relative_to(ext)) for p in ext.rglob('*') if p.is_file()}
    assert src_files==ext_files, f'src={src_files} ext={ext_files}'
    for rel in sorted(src_files):
        assert hashlib.sha256((work/rel).read_bytes()).hexdigest()==hashlib.sha256((ext/rel).read_bytes()).hexdigest(), rel
    lines=[f'create exit=0: {co}', f'inspect exit=0: {ins}', f'verify exit=0: {ver}',
           f'roundtrip_files={len(src_files)} roundtrip_HASH_MATCH=PASS repository_id={info["repository_id"]} revision={info["revision"]}']
    (out/'roundtrip-test.log').write_text('\n'.join(lines)+'\n')
    # malformed synthetic bundles
    base_manifest={'bundle_format':'lo-bundle-spike/1','repository_id':'r','branch':'main','revision':'rev','files':[{'path':'ok.txt','size':2}]}
    okdata=b'hi'; okidx={'files':[{'path':'ok.txt','size':2,'sha256':hashlib.sha256(okdata).hexdigest(),'frames':[{'id':1,'offset':0,'length':2,'sha256':hashlib.sha256(okdata).hexdigest()}]}]}
    # build() computes offsets internally; patch frame offset to manifest+4 = 4+len(manifest)+4
    mb=json.dumps(base_manifest,separators=(',',':')).encode(); off=4+len(mb)+4; okidx['files'][0]['frames'][0]['offset']=off
    good=build(base_manifest,okidx,[(1,okdata)])
    m=[]
    cases={}
    cases['truncated']=good[:50]; cases['bad_magic']=good[:-76]+b'XXXX'+good[-72:]
    # data hash mismatch: flip a byte in the data region and keep footer digest
    bad=bytearray(good); bad[off]^=0xff; cases['hash_mismatch']=bytes(bad)
    # traversal
    trav_m={'bundle_format':'lo-bundle-spike/1','repository_id':'r','branch':'main','revision':'rev','files':[{'path':'../evil','size':2}]}
    trav_i={'files':[{'path':'../evil','size':2,'sha256':hashlib.sha256(okdata).hexdigest(),'frames':[{'id':1,'offset':0,'length':2,'sha256':hashlib.sha256(okdata).hexdigest()}]}]}
    trav_i['files'][0]['frames'][0]['offset']=4+len(json.dumps(trav_m,separators=(',',':')).encode())+4
    cases['path_traversal']=build(trav_m,trav_i,[(1,okdata)])
    # oversize frame length
    big=b'z'*(MAX_FRAME+1); ov_i={'files':[{'path':'ok.txt','size':len(big),'sha256':hashlib.sha256(big).hexdigest(),'frames':[{'id':1,'offset':0,'length':len(big),'sha256':hashlib.sha256(big).hexdigest()}]}]}
    ov_m=dict(base_manifest); ov_m['files']=[{'path':'ok.txt','size':len(big)}]
    ov_i['files'][0]['frames'][0]['offset']=4+len(json.dumps(ov_m,separators=(',',':')).encode())+4
    cases['oversize_frame']=build(ov_m,ov_i,[(1,big)])
    # duplicate frame id across two files
    dup_m={'bundle_format':'lo-bundle-spike/1','repository_id':'r','branch':'main','revision':'rev','files':[{'path':'a.txt','size':2},{'path':'b.txt','size':2}]}
    mo=4+len(json.dumps(dup_m,separators=(',',':')).encode())+4
    dup_i={'files':[{'path':'a.txt','size':2,'sha256':hashlib.sha256(okdata).hexdigest(),'frames':[{'id':1,'offset':mo,'length':2,'sha256':hashlib.sha256(okdata).hexdigest()}]},{'path':'b.txt','size':2,'sha256':hashlib.sha256(okdata).hexdigest(),'frames':[{'id':1,'offset':mo+4+2,'length':2,'sha256':hashlib.sha256(okdata).hexdigest()}]}]}
    cases['duplicate_frame_id']=build(dup_m,dup_i,[(1,okdata),(1,okdata)])
    expected={'truncated':'truncated footer','bad_magic':'bad magic','hash_mismatch':'bundle hash mismatch','path_traversal':'unsafe path','oversize_frame':'frame oversize','duplicate_frame_id':'duplicate frame id'}
    mal_lines=[]
    for name,data in cases.items():
        p=tmp/(name+'.lob'); p.write_bytes(data)
        ex=tmp/('ex_'+name)
        mal_lines.append(f'{name}: '+expect_fail(spike,p,expected[name], ex if name=='path_traversal' else None))
        if name=='path_traversal': assert not (tmp/'evil').exists() and not (ex.parent/'evil').exists()
    (out/'malformed-input-tests.log').write_text('All malformed bundles rejected before extraction\n'+'\n'.join(mal_lines)+'\n')
    # clone API / import API probes (public CLI)
    p=subprocess.run([a.lore,'repository','import','--help'],text=True,capture_output=True)
    import_exists=p.returncode==0
    p2=subprocess.run([a.lore,'clone','--help'],text=True,capture_output=True)
    (out/'api-probes.log').write_text(f'lore repository import --help exit={p.returncode}\n{p.stdout}{p.stderr}\nlore clone --help exit={p2.returncode}\n{p2.stdout[:1200]}\n')
    cap={'bundle_format':'lo-bundle-spike/1','create':'PASS','inspect':'PASS','verify':'PASS','roundtrip':'PASS',
         'malformed_tests':{'truncated':'PASS','bad_magic':'PASS','hash_mismatch':'PASS','path_traversal':'PASS','oversize_frame':'PASS','duplicate_frame_id':'PASS'},
         'import_into_existing_same_identity_replica':'BLOCKED' if not import_exists else 'UNEXPECTED_PUBLIC_API',
         'import_blocker':'Public CLI/C API exposes no bundle import preserving Repository/Branch/Revision identity; `lore repository import` does not exist. Content can only be materialized as new revisions/files.',
         'clone_from_bundle':'DEFERRED','clone_decision':'No formal bundle clone API in fixed Lore commit; `lore clone` accepts remote URLs only. Deferred to later phase/API gap; clone by URL remains the supported path.',
         'source_evidence':'docs/phase-minus-1/api-inventory/public-api-inventory.json has no bundle symbol/command; bundle script uses repository dump/status public CLI only.',
         'api_gaps':['no bundle import API preserving identity','no clone-from-bundle API','no public fragment-level transfer state machine']}
    (out/'bundle-capability.json').write_text(json.dumps(cap,indent=2)+'\n')
    print('bundle tests OK:', out)
if __name__=='__main__': main()
