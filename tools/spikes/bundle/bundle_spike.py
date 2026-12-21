#!/usr/bin/env python3
"""P-1-06 throwaway Bundle prototype: manifest/frames/index/footer with streaming hashes.
Format (all little-endian):
  [manifest frame] = u32 len + json bytes
  [data frames]    = each u32 len + raw bytes (chunked 64KiB), sha256 in index
  [index frame]    = u32 len + json bytes {files:[{path,size,sha256,frames:[{id,offset,length,sha256}]}]}
  [footer]         = magic LOB1 + u64 manifest_offset + u64 manifest_len + u64 index_offset + u64 index_len + u64 total_size + 32-byte sha256(manifest+data+index)
No extraction on verify: paths are validated before writing; traversal/absolute paths rejected.
"""
import argparse, hashlib, json, os, struct, sys
MAGIC=b'LOB1'; CHUNK=64*1024; MAX_FRAME=1024*1024; MAX_MANIFEST=4*1024*1024; MAX_INDEX=16*1024*1024

def die(msg): raise ValueError(msg)
def safe_path(p):
    if not p or p.startswith('/') or '\\' in p or any(part in ('..','') for part in p.split('/')): die(f'unsafe path: {p!r}')
    return p

def write_u32(f, n): f.write(struct.pack('<I', n))
def read_u32(f):
    b=f.read(4)
    if len(b)!=4: die('truncated frame length')
    return struct.unpack('<I', b)[0]

def cmd_create(a):
    # gather revision metadata via public CLI (dump) without touching private files
    import subprocess
    p=subprocess.run([a.lore,'repository','dump','--json'],cwd=a.workdir,text=True,capture_output=True)
    if p.returncode!=0: die('lore repository dump failed: '+p.stdout+p.stderr)
    repo=rev=branch=''; files=[]
    for line in p.stdout.splitlines():
        try: j=json.loads(line)
        except Exception: continue
        if j.get('tagName')=='repositoryDumpBegin':
            repo=j['data'].get('repository',''); rev=j['data'].get('revision','')
        if j.get('tagName')=='repositoryStateDumpNode':
            d=j['data']; td=d.get('typeData','')
            if td.startswith('addr '):
                name=d['name']; safe_path(name); files.append(name)
    st=subprocess.run([a.lore,'status','--scan'],cwd=a.workdir,text=True,capture_output=True)
    for line in st.stdout.splitlines():
        if line.startswith('On branch '): branch=line.split()[2]
    files=sorted(set(files))
    manifest={'bundle_format':'lo-bundle-spike/1','repository_id':repo,'branch':branch or 'main','revision':rev,
              'files':[{'path':f,'size':os.path.getsize(os.path.join(a.workdir,f))} for f in files]}
    manifest['identity_snapshot']={'source':'lore repository dump --json','lore_commit':'8359fdf770ec19e21feff82b3f6698fad0129aeb'}
    mb=json.dumps(manifest,separators=(',',':')).encode()
    if len(mb)>MAX_MANIFEST: die('manifest oversize')
    index={'files':[]}
    h=hashlib.sha256(); total=0; fid=0
    with open(a.out,'wb') as f:
        write_u32(f,len(mb)); f.write(mb); h.update(struct.pack('<I',len(mb))+mb); total+=4+len(mb)
        for fpath in files:
            data=open(os.path.join(a.workdir,fpath),'rb').read()
            frames=[]
            for off in range(0,len(data),CHUNK):
                chunk=data[off:off+CHUNK]; fid+=1
                write_u32(f,len(chunk)); f.write(chunk); h.update(struct.pack('<I',len(chunk))+chunk)
                frames.append({'id':fid,'offset':total+4,'length':len(chunk),'sha256':hashlib.sha256(chunk).hexdigest()})
                total+=4+len(chunk)
            index['files'].append({'path':fpath,'size':len(data),'sha256':hashlib.sha256(data).hexdigest(),'frames':frames})
        ib=json.dumps(index,separators=(',',':')).encode()
        if len(ib)>MAX_INDEX: die('index oversize')
        idx_off=total; write_u32(f,len(ib)); f.write(ib); h.update(struct.pack('<I',len(ib))+ib); total+=4+len(ib)
        digest=h.digest()
        footer=struct.pack('<4sQQQQQ',MAGIC,4,len(mb),idx_off,len(ib),total+76)+digest
        f.write(footer); total+=len(footer)
    print(f'created {a.out} files={len(files)} bytes={total} revision={rev}')

def _read_footer(f):
    f.seek(0,2); size=f.tell()
    if size<76: die('truncated footer')
    f.seek(size-76); b=f.read(76)
    magic,mo,ml,io,il,total=struct.unpack('<4sQQQQQ',b[:44]); digest=b[44:]
    if magic!=MAGIC: die('bad magic')
    if total!=size or total!=io+4+il+76: die('size/footer mismatch')
    if mo!=4 or io<4+ml or mo+ml>io: die('invalid offsets')
    return mo,ml,io,il,total,digest

def cmd_verify(a):
    with open(a.path,'rb') as f:
        mo,ml,io,il,total,digest=_read_footer(f)
        if ml>MAX_MANIFEST or il>MAX_INDEX: die('manifest/index oversize')
        f.seek(0); data=f.read(io)  # manifest u32 + manifest + data frames
        if len(data)!=io: die('truncated before index')
        f.seek(io); ibuf=f.read(4+il)
        if len(ibuf)!=4+il: die('truncated index')
        if hashlib.sha256(data+ibuf).digest()!=digest: die('bundle hash mismatch')
        f.seek(4); mb=f.read(ml)
        if len(mb)!=ml: die('truncated manifest')
        manifest=json.loads(mb)
        index=json.loads(ibuf[4:])
        if manifest.get('bundle_format')!='lo-bundle-spike/1': die('unsupported format')
        ids=set(); paths=set(); out_files=[]; manifest_paths={x['path']:x for x in manifest.get('files',[])}
        for fe in index.get('files',[]):
            p=safe_path(fe['path'])
            if p in paths: die('duplicate path')
            paths.add(p)
            if p not in manifest_paths: die('index path not in manifest')
            if fe['size']!=manifest_paths[p]['size']: die('size mismatch manifest/index')
            frames=fe.get('frames',[])
            if not frames: die('no frames')
            h=hashlib.sha256(); size=0
            for fr in frames:
                if fr['id'] in ids: die('duplicate frame id')
                ids.add(fr['id'])
                if fr['length']>MAX_FRAME: die('frame oversize')
                if fr['offset']<mo+ml or fr['offset']+fr['length']>io: die('frame out of bounds')
                f.seek(fr['offset']); chunk=f.read(fr['length'])
                if len(chunk)!=fr['length']: die('truncated frame')
                if hashlib.sha256(chunk).hexdigest()!=fr['sha256']: die('frame hash mismatch')
                h.update(chunk); size+=len(chunk)
            if size!=fe['size']: die('file size mismatch')
            if h.hexdigest()!=fe['sha256']: die('file hash mismatch')
            out_files.append((p,h.hexdigest(),size))
        if a.extract:
            os.makedirs(a.extract,exist_ok=True)
            for fe in index['files']:
                dst=os.path.join(a.extract,fe['path']); os.makedirs(os.path.dirname(dst) or a.extract,exist_ok=True)
                with open(dst,'wb') as o:
                    for fr in fe['frames']:
                        f.seek(fr['offset']); o.write(f.read(fr['length']))
        print(json.dumps({'verify':'PASS','repository_id':manifest.get('repository_id'),'branch':manifest.get('branch'),'revision':manifest.get('revision'),'files':out_files}))

def cmd_inspect(a):
    with open(a.path,'rb') as f:
        mo,ml,io,il,total,digest=_read_footer(f)
        f.seek(4); mb=f.read(ml)
        manifest=json.loads(mb); f.seek(io+4); index=json.loads(f.read(il))
        print(json.dumps({'bundle_format':manifest.get('bundle_format'),'repository_id':manifest.get('repository_id'),'branch':manifest.get('branch'),'revision':manifest.get('revision'),'files':len(index.get('files',[])),'frames':sum(len(x.get('frames',[])) for x in index.get('files',[])),'total_size':total,'digest':digest.hex()},indent=2))

def main():
    ap=argparse.ArgumentParser(); sub=ap.add_subparsers(dest='cmd',required=True)
    c=sub.add_parser('create'); c.add_argument('--lore',required=True); c.add_argument('--workdir',required=True); c.add_argument('--out',required=True); c.set_defaults(fn=cmd_create)
    v=sub.add_parser('verify'); v.add_argument('path'); v.add_argument('--extract'); v.set_defaults(fn=cmd_verify)
    i=sub.add_parser('inspect'); i.add_argument('path'); i.set_defaults(fn=cmd_inspect)
    a=ap.parse_args()
    try: a.fn(a)
    except Exception as e: print('ERROR:',e,file=sys.stderr); sys.exit(1)
if __name__=='__main__': main()
