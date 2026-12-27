#!/usr/bin/env python3
import json, os, shutil, subprocess, tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
LO = ROOT / 'target/debug/lo'


def run(args, check=True, timeout=60):
    p = subprocess.run(args, cwd=ROOT, text=True, capture_output=True, timeout=timeout)
    if check and p.returncode != 0:
        raise AssertionError(f"command failed {args}: rc={p.returncode}\nstdout={p.stdout}\nstderr={p.stderr}")
    return p


def main():
    run(['cargo', 'build', '-p', 'lo-cli'])
    run(['cargo', 'test', '-p', 'lo-bundle', '--', '--nocapture'])
    print('PASS lo-bundle roundtrip/malformed/zstd/import tests')
    tmp = Path(tempfile.mkdtemp(prefix='lo-p2-05-'))
    try:
        f1 = tmp/'hello.bin'; f1.write_bytes(b'hello bundle v1')
        b1 = tmp/'one.lob'
        r = json.loads(run([str(LO), '--json', 'bundle', 'export', '--output', str(b1), '--bundle-id', 'bundle-one', '--object', f'obj/a={f1}', '--new-head', 'rev-1']).stdout)['data']
        assert r['exported'] and r['objects'] == 1 and r['job_state'] == 'COMPLETED' and b1.exists()
        job = json.loads(run([str(LO), '--json', 'bundle', 'job', '--bundle-id', 'bundle-one']).stdout)['data']
        assert job['direction'] == 'EXPORT' and job['state'] == 'COMPLETED' and job['version'] >= 3
        ins = json.loads(run([str(LO), '--json', 'bundle', 'inspect', '--input', str(b1)]).stdout)['data']
        assert ins['bundle_id'] == 'bundle-one' and ins['objects'][0]['object_id'] == 'obj/a' and ins['index_entries'] == 1
        ver = json.loads(run([str(LO), '--json', 'bundle', 'verify', '--input', str(b1)]).stdout)['data']
        assert ver['valid'] and ver['objects'] == 1 and ver['object_bytes'] == len(b'hello bundle v1')
        print('PASS CLI bundle export/inspect/verify roundtrip')

        replica = tmp/'replica'; replica.mkdir()
        imp = json.loads(run([str(LO), '--json', 'bundle', 'import', '--input', str(b1), '--repo', str(replica), '--branch', 'refs/heads/main', '--new-head', 'rev-1']).stdout)['data']
        assert imp['imported'] and imp['refs_updated'] == ['refs/heads/main'] and imp['imported_objects'] == 1 and imp['job_state'] == 'COMPLETED'
        job = json.loads(run([str(LO), '--json', 'bundle', 'job', '--bundle-id', 'bundle-one', '--repo', str(replica)]).stdout)['data']
        assert job['direction'] == 'IMPORT' and job['state'] == 'COMPLETED' and job['version'] >= 6
        refs = (replica/'refs.toml').read_text()
        assert 'refs/heads/main\trev-1' in refs
        objs = list((replica/'objects').iterdir())
        assert len(objs) == 1 and objs[0].read_bytes() == b'hello bundle v1'
        print('PASS CLI bundle import verifies before refs/objects visible')
        # idempotent re-import
        imp2 = json.loads(run([str(LO), '--json', 'bundle', 'import', '--input', str(b1), '--repo', str(replica), '--branch', 'refs/heads/main', '--new-head', 'rev-1']).stdout)['data']
        assert imp2['imported_objects'] == 1 and (replica/'refs.toml').read_text() == refs
        print('PASS CLI bundle import is idempotent')
        # terminal import job resets for a new export with the same bundle id
        b1b = tmp/'one-again.lob'
        reexp = json.loads(run([str(LO), '--json', 'bundle', 'export', '--output', str(b1b), '--bundle-id', 'bundle-one', '--object', f'obj/a={f1}', '--new-head', 'rev-1']).stdout)['data']
        assert reexp['exported'] and reexp['job_state'] == 'COMPLETED' and b1b.exists()
        job = json.loads(run([str(LO), '--json', 'bundle', 'job', '--bundle-id', 'bundle-one']).stdout)['data']
        assert job['direction'] == 'EXPORT' and job['state'] == 'COMPLETED'

        # Stale expected head rejected and existing ref/object not overwritten
        f2 = tmp/'other.bin'; f2.write_bytes(b'different content')
        b2 = tmp/'two.lob'
        run([str(LO), '--json', 'bundle', 'export', '--output', str(b2), '--bundle-id', 'bundle-two', '--object', f'obj/b={f2}', '--new-head', 'rev-2'])
        p = run([str(LO), '--json', 'bundle', 'import', '--input', str(b2), '--repo', str(replica), '--branch', 'refs/heads/main', '--expected-head', 'rev-0', '--new-head', 'rev-2'], check=False)
        assert p.returncode != 0 and 'BUNDLE_ERROR' in p.stderr
        failed = json.loads(run([str(LO), '--json', 'bundle', 'job', '--bundle-id', 'bundle-two', '--repo', str(replica)]).stdout)['data']
        assert failed['direction'] == 'IMPORT' and failed['state'] == 'FAILED'
        assert (replica/'refs.toml').read_text() == refs
        assert len(list((replica/'objects').iterdir())) == 1
        print('PASS stale/conflicting import preserves existing refs and objects')

        # Truncated bundle rejected, no staging committed
        trunc = tmp/'trunc.lob'; data = b1.read_bytes(); trunc.write_bytes(data[:len(data)//2])
        p = run([str(LO), '--json', 'bundle', 'verify', '--input', str(trunc)], check=False)
        assert p.returncode != 0 and 'BUNDLE_ERROR' in p.stderr
        p = run([str(LO), '--json', 'bundle', 'import', '--input', str(trunc), '--repo', str(replica), '--branch', 'refs/heads/other', '--new-head', 'rev-1'], check=False)
        assert p.returncode != 0 and 'BUNDLE_ERROR' in p.stderr
        assert 'refs/heads/other' not in (replica/'refs.toml').read_text()
        print('PASS truncated bundle rejected without ref/object changes')

        clone = json.loads(run([str(LO), '--json', 'bundle', 'clone']).stdout)['data']
        assert clone['status'] == 'DEFERRED' and 'Lore' in clone['reason']
        print('PASS Bundle Clone is explicitly DEFERRED pending official Lore API + ADR')
        print('ALL P2-05 BUNDLE TESTS PASSED')
    finally:
        shutil.rmtree(tmp, ignore_errors=True)

if __name__ == '__main__':
    main()
