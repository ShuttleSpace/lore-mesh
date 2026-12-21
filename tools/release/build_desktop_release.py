#!/usr/bin/env python3
"""Build a traceable desktop release artifact (V0.1: macOS arm64 host)."""
import hashlib, json, os, platform, shutil, subprocess, sys, tarfile, tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
def run(args, **kw):
    print('+', ' '.join(map(str, args)), flush=True)
    return subprocess.run(args, cwd=kw.pop('cwd', ROOT), check=True, text=True, capture_output=kw.pop('capture', False), **kw)
def sha(p):
    h=hashlib.sha256()
    with open(p,'rb') as f:
        for b in iter(lambda:f.read(1<<20), b''): h.update(b)
    return h.hexdigest()
def git_ref():
    try: return subprocess.check_output(['git','rev-parse','HEAD'],cwd=ROOT,text=True).strip()
    except Exception: return 'uncommitted-workspace'
def main():
    out = Path(sys.argv[1] if len(sys.argv)>1 else ROOT/'dist/desktop').resolve()
    out.mkdir(parents=True, exist_ok=True)
    run(['cargo','build','--release','--bin','lo'])
    binary = ROOT/'target/release/lo'
    assert binary.exists(), binary
    lo_version = json.loads(run([str(binary),'version'], capture=True).stdout)['version']
    rustc = run(['rustc','--version'], capture=True).stdout.strip()
    cargo_lock = ROOT/'Cargo.lock'
    lock_pkgs=[]
    if cargo_lock.exists():
        import re
        txt=cargo_lock.read_text()
        for m in re.finditer(r'name = "([^"]+)"\nversion = "([^"]+)"', txt):
            lock_pkgs.append({'name':m.group(1),'version':m.group(2)})
    plat = f"{platform.system().lower()}-{platform.machine().lower()}"
    stage = out/f'lore-mesh-{lo_version}-{plat}'
    if stage.exists(): shutil.rmtree(stage)
    (stage/'bin').mkdir(parents=True)
    shutil.copy2(binary, stage/'bin/lo')
    manifest = {
      'schema_version':'1.0','artifact_type':'desktop-release','version':lo_version,
      'target':{'os':platform.system(),'arch':platform.machine(),'triple':plat},
      'source':{'git_commit':git_ref(),'lore':'lo-mesh workspace'},
      'toolchain':{'rustc':rustc,'cargo':'cargo','python':platform.python_version()},
      'sbom':{'format':'spdx-lite-cargo-lock','packages':len(lock_pkgs),'components':lock_pkgs},
      'files':{'bin/lo':{'sha256':sha(binary),'bytes':binary.stat().st_size}},
      'install_strategy':'install binary to <prefix>/bin/lo; keep previous release under <prefix>/.lo/releases/<version>; upgrade atomically via symlink swap; rollback restores previous symlink target',
      'upgrade_rollback':'release manager stores current/previous symlink targets and metadata; rollback switches active symlink to previous target; recovery reinstall from preserved artifact',
    }
    (stage/'RELEASE_MANIFEST.json').write_text(json.dumps(manifest,indent=2)+'\n')
    tar_path = out/f'lore-mesh-{lo_version}-{plat}.tar.gz'
    with tarfile.open(tar_path,'w:gz') as tf:
        tf.add(stage, arcname=stage.name)
    digest = sha(tar_path)
    (out/f'lore-mesh-{lo_version}-{plat}.tar.gz.sha256').write_text(f'{digest}  {tar_path.name}\n')
    print(json.dumps({'artifact':str(tar_path),'sha256':digest,'platform':plat,'version':lo_version}))
if __name__=='__main__': main()
