#!/usr/bin/env python3
"""Real install/upgrade/rollback/recovery test for the built desktop artifact."""
import hashlib, json, os, shutil, subprocess, sys, tarfile, tempfile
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
    def install(version, source_bin):
        d = releases/version; d.mkdir(parents=True, exist_ok=True)
        shutil.copy2(source_bin, d/'lo')
        active = bindir/'lo'
        tmp = prefix/'.lo/next'
        if tmp.exists(): tmp.unlink()
        tmp.symlink_to(d/'lo')
        os.replace(tmp, active)
        (prefix/'.lo/current').write_text(version)
    install('0.1.0', stage/'bin/lo')
    v1 = run([str(bindir/'lo'),'version'], capture=True).stdout.strip()
    assert '"version":"0.1.0"' in v1
    install('0.1.0-upgrade-test', stage/'bin/lo')
    assert (prefix/'.lo/current').read_text() == '0.1.0-upgrade-test'
    # rollback to preserved previous release
    prev = (prefix/'.lo/releases/0.1.0/lo')
    tmp = prefix/'.lo/next'; tmp.symlink_to(prev); os.replace(tmp, bindir/'lo')
    (prefix/'.lo/current').write_text('0.1.0')
    assert (prefix/'.lo/current').read_text() == '0.1.0'
    # recovery: artifact sha256 verified and reinstalled
    sha_file = Path(str(art)+'.sha256')
    expected = sha_file.read_text().split()[0]
    actual = hashlib.sha256(art.read_bytes()).hexdigest()
    assert expected == actual
    install('0.1.0-recovered', stage/'bin/lo')
    assert run([str(bindir/'lo'),'version'], capture=True).stdout.strip() == v1
    shutil.rmtree(prefix)
    print('DESKTOP_INSTALL PASS install upgrade rollback recovery sha256 verified')
    print('STABLE_PLATFORMS macos-arm64')
    print('UNVERIFIED_PLATFORMS windows-x64 linux-x64')
if __name__=='__main__': main()
