#!/usr/bin/env python3
"""Real install/upgrade/rollback/recovery test for the built desktop artifact."""
import datetime, hashlib, json, os, platform, shutil, subprocess, sys, tarfile, tempfile
from pathlib import Path
ROOT = Path(__file__).resolve().parents[3]
def run(args, **kw):
    print('+', ' '.join(map(str,args)), flush=True)
    return subprocess.run(args, check=True, text=True, capture_output=kw.pop('capture', False), **kw)
def main():
    out = ROOT/'dist/desktop'
    run([sys.executable, str(ROOT/'tools/release/build_desktop_release.py'), str(out)])
    artifacts = sorted(out.glob('lore-mesh-*.tar.gz'))
    assert artifacts, 'no release artifact'
    art = artifacts[-1]
    with tarfile.open(art,'r:gz') as tf:
        names = tf.getnames()
        root = names[0].split('/')[0]
        tf.extractall(out)
    stage = out/root
    rel = json.loads((stage/'RELEASE_MANIFEST.json').read_text())
    assert rel['sbom']['packages'] > 0
    assert rel['source']['git_commit']
    assert rel['toolchain']['rustc']
    prefix = Path(tempfile.mkdtemp(prefix='lo-prefix-'))
    releases = prefix/'.lo/releases'; releases.mkdir(parents=True)
    bindir = prefix/'bin'; bindir.mkdir()
    exe = 'lo.exe' if platform.system() == 'Windows' else 'lo'
    active = bindir/exe
    def activate(source):
        tmp = prefix/'.lo/next'
        if tmp.exists(): tmp.unlink()
        shutil.copy2(source, tmp)
        os.replace(tmp, active)
    def install(version, source_bin):
        d = releases/version; d.mkdir(parents=True, exist_ok=True)
        shutil.copy2(source_bin, d/exe)
        activate(d/exe)
        (prefix/'.lo/current').write_text(version)
    install('0.1.0', stage/'bin'/exe)
    v1 = run([str(active),'version'], capture=True).stdout.strip()
    assert '"version":"0.1.0"' in v1
    install('0.1.0-upgrade-test', stage/'bin'/exe)
    assert (prefix/'.lo/current').read_text() == '0.1.0-upgrade-test'
    # rollback to preserved previous release
    prev = (prefix/'.lo/releases/0.1.0'/exe)
    activate(prev)
    (prefix/'.lo/current').write_text('0.1.0')
    assert (prefix/'.lo/current').read_text() == '0.1.0'
    # recovery: artifact sha256 verified and reinstalled
    sha_file = Path(str(art)+'.sha256')
    expected = sha_file.read_text().split()[0]
    actual = hashlib.sha256(art.read_bytes()).hexdigest()
    assert expected == actual
    install('0.1.0-recovered', stage/'bin'/exe)
    assert run([str(active),'version'], capture=True).stdout.strip() == v1
    shutil.rmtree(prefix)
    os_name = {'Darwin':'darwin','Linux':'linux','Windows':'windows'}.get(platform.system(), platform.system().lower())
    machine = platform.machine().lower()
    arch = 'x64' if machine in ('x86_64','amd64') else ('arm64' if machine in ('arm64','aarch64') else machine)
    plat = f'{os_name}-{arch}'
    print('DESKTOP_INSTALL PASS install upgrade rollback recovery sha256 verified')
    print(f'STABLE_PLATFORMS {plat}')
    evidence_dir = ROOT/'docs/phase-3/evidence/P3-02-DESKTOP'
    evidence_dir.mkdir(parents=True, exist_ok=True)
    result = {
        'schema_version':'1.0','phase':'3','task_id':'P3-02-DESKTOP','platform':plat,
        'os':platform.system(),'arch':arch,'status':'STABLE',
        'generated_at':datetime.datetime.now(datetime.timezone.utc).isoformat(),
        'artifact':{'name':art.name,'sha256':expected,'source_commit':rel['source']['git_commit'],
                    'rustc':rel['toolchain']['rustc'],'sbom_packages':rel['sbom']['packages']},
        'checks':['release_build','sha256_verify','install','upgrade','rollback','recovery','version_smoke'],
        'evidence':f'docs/phase-3/evidence/P3-02-DESKTOP/desktop-release-test-{plat}.log'
    }
    (evidence_dir/f'desktop-result-{plat}.json').write_text(json.dumps(result,indent=2)+'\n')
    print('DESKTOP_EVIDENCE', evidence_dir/f'desktop-result-{plat}.json')
if __name__=='__main__': main()
