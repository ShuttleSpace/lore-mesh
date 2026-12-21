#!/usr/bin/env python3
"""P4-01 security gate evidence generator: tests, fuzz corpus, SBOM, licenses, OSV, signing status."""
import hashlib, json, os, platform, re, subprocess, sys, urllib.request
from collections import Counter
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
OUT = ROOT / 'docs/phase-4/evidence/P4-01-SECURITY-CONFORMANCE'


def run(args, cwd=ROOT, timeout=300, env=None):
    return subprocess.run(args, cwd=cwd, text=True, capture_output=True, timeout=timeout, env=env)


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    build = run(['cargo', 'build', '-p', 'lo-cli', '-p', 'lo-server'])
    if build.returncode != 0:
        print(build.stdout, build.stderr); sys.exit(1)

    sec = run([sys.executable, 'tests/security/run_security_tests.py'], timeout=300)
    (OUT / 'security-suite.log').write_text(sec.stdout + sec.stderr)
    fuzz = run([sys.executable, 'tests/fuzz/test_parser_frame_bundle.py'], timeout=300)
    (OUT / 'fuzz-regression.log').write_text(fuzz.stdout + fuzz.stderr)
    print('security suite rc', sec.returncode, 'fuzz corpus rc', fuzz.returncode)

    meta = run(['cargo', 'metadata', '--format-version', '1', '--locked'], timeout=120)
    if meta.returncode != 0:
        raise SystemExit('cargo metadata failed: ' + meta.stderr)
    md = json.loads(meta.stdout)
    packages = []
    seen = set()
    for p in md['packages']:
        key = (p['name'], p['version'])
        if key in seen: continue
        seen.add(key)
        lic = p.get('license')
        src = p.get('source') or 'workspace/path'
        if not lic and src == 'workspace/path':
            root_toml = (ROOT / 'Cargo.toml').read_text()
            m = re.search(r'(?ms)^\[workspace\.package\]\s*.*?^license\s*=\s*"([^"]+)"', root_toml)
            lic = m.group(1) if m else None
        packages.append({
            'name': p['name'], 'version': p['version'],
            'license': lic or 'UNKNOWN',
            'source': src,
        })
    node_pkgs = []
    lock = ROOT / 'bindings/typescript/package-lock.json'
    nm = ROOT / 'bindings/typescript/node_modules'
    if lock.exists():
        lj = json.loads(lock.read_text())
        for path, info in lj.get('packages', {}).items():
            if not path or not info.get('version'): continue
            name = path.split('node_modules/')[-1]
            lic = info.get('license') or 'UNKNOWN'
            pj = ROOT / 'bindings/typescript' / path / 'package.json'
            if pj.exists():
                try: lic = json.loads(pj.read_text()).get('license') or lic
                except Exception: pass
            node_pkgs.append({'name': name, 'version': info.get('version'), 'license': lic if isinstance(lic, str) else json.dumps(lic), 'source': 'npm'})

    # OSV vulnerability query (package name/version only; no source or secrets sent).
    vuln_result = {'queried': False, 'vulnerabilities': [], 'error': None}
    try:
        queries = [{'package': {'ecosystem': 'crates.io', 'name': p['name']}, 'version': p['version']}
                   for p in packages if p['source'].startswith('registry+')]
        req = urllib.request.Request('https://api.osv.dev/v1/querybatch',
                                     data=json.dumps({'queries': queries}).encode(), method='POST',
                                     headers={'Content-Type': 'application/json'})
        with urllib.request.urlopen(req, timeout=30) as r:
            data = json.loads(r.read())
        vuln_result['queried'] = True
        for q, res in zip(queries, data.get('results', [])):
            for v in res.get('vulns', []):
                vuln_result['vulnerabilities'].append({'package': q['package']['name'], 'version': q['version'], 'id': v.get('id')})
    except Exception as e:
        vuln_result['error'] = str(e)

    restricted = []
    unknown = []
    allowed = re.compile(r'^(Apache-2\.0|MIT|BSD-[23]-Clause|ISC|Unicode-3\.0|Unlicense|Zlib|MPL-2\.0|CC0-1\.0|BSL-1\.0|0BSD|MIT-0|WTFPL|CDLA-Permissive-2\.0)(\s+(OR|AND)\s+.*)?$')
    for p in packages + node_pkgs:
        lic = p['license']
        if lic in ('UNKNOWN', ''):
            unknown.append(p)
        elif re.search(r'AGPL|GPL-[23]|SSPL|Commons Clause', lic) and not re.search(r'(MIT|Apache-2\.0|BSD)', lic):
            restricted.append(p)
    license_counts = Counter(p['license'] for p in packages + node_pkgs)

    # SPDX-like SBOM
    spdx_pkgs = []
    for i, p in enumerate(packages + node_pkgs, 1):
        spdx_pkgs.append({
            'SPDXID': f'SPDXRef-Package-{i}', 'name': p['name'], 'versionInfo': p['version'],
            'downloadLocation': 'NOASSERTION' if p['source'] == 'workspace/path' else 'https://registry.npmjs.org/',
            'filesAnalyzed': False,
            'licenseConcluded': 'NOASSERTION' if p['license'] == 'UNKNOWN' else p['license'],
            'licenseDeclared': 'NOASSERTION' if p['license'] == 'UNKNOWN' else p['license'],
            'externalRefs': [{'referenceCategory': 'PACKAGE-MANAGER', 'referenceType': 'purl',
                              'referenceLocator': (f"pkg:npm/{p['name']}@{p['version']}" if p['source'] == 'npm' else f"pkg:cargo/{p['name']}@{p['version']}")}]
        })
    sbom = {
        'spdxVersion': 'SPDX-2.3', 'dataLicense': 'CC0-1.0', 'SPDXID': 'SPDXRef-DOCUMENT',
        'name': 'lore-mesh-v0.1', 'documentNamespace': 'https://loremesh.dev/sbom/v0.1',
        'creationInfo': {'created': '2026-12-21T00:00:00Z', 'creators': ['Tool: tools/security/security_gate.py']},
        'packages': spdx_pkgs,
        'relationships': [{'spdxElementId': 'SPDXRef-DOCUMENT', 'relationshipType': 'DESCRIBES',
                           'relatedSpdxElement': p['SPDXID']} for p in spdx_pkgs],
        'comment': 'License data from cargo metadata and installed node_modules package.json; OSV query results stored separately.'
    }
    (OUT / 'sbom.json').write_text(json.dumps(sbom, indent=2) + '\n')
    (OUT / 'vulnerability-scan.json').write_text(json.dumps(vuln_result, indent=2) + '\n')

    lic_lines = ['# P4-01 License and Dependency Report', '',
                 f'- Cargo packages: {len(packages)}', f'- Node runtime packages: {len(node_pkgs)}',
                 f'- Unknown license: {len(unknown)}', f'- Restricted/needs-review licenses: {len(restricted)}', '',
                 '## License counts', '']
    for lic, n in sorted(license_counts.items(), key=lambda kv: (-kv[1], kv[0])):
        lic_lines.append(f'- {lic}: {n}')
    lic_lines += ['', '## Needs review', '']
    for p in restricted + unknown:
        lic_lines.append(f"- {p['name']} {p['version']}: {p['license']}")
    if not restricted and not unknown:
        lic_lines.append('- None')
    (OUT / 'license-report.md').write_text('\n'.join(lic_lines) + '\n')

    phase_result = ROOT / 'docs/phase-4/final/phase-result.json'
    signing_deferral = None
    if phase_result.is_file():
        data = json.loads(phase_result.read_text())
        signing_deferral = next((a for a in data.get('approved_scope_adjustments', [])
                                 if a.get('scope') == 'release-signing' and a.get('approved_by') == 'user'), None)
    if signing_deferral:
        signing = {
            'status': 'DEFERRED_APPROVED_INTERNAL_RC',
            'reason': 'Release artifact signing deferred to final unified production hardening by user-approved scope adjustment; checksum/manifest-only unsigned internal RC only, not a public production release.',
            'approval_id': signing_deferral.get('id'),
            'public_release_allowed': False,
            'evidence': ['docs/phase-4/final/phase-result.json#approved_scope_adjustments', 'tools/release/build_desktop_release.py writes sha256 + RELEASE_MANIFEST only']
        }
    else:
        signing = {
            'status': 'NOT_CONFIGURED',
            'reason': 'No Apple Developer ID / Windows Authenticode / release signing credential provided in this environment; artifacts are reproducible checksum-only, not release-signed.',
            'evidence': ['tools/release/build_desktop_release.py writes sha256 + RELEASE_MANIFEST only']
        }
    (OUT / 'artifact-signature-status.json').write_text(json.dumps(signing, indent=2) + '\n')

    security_ok = sec.returncode == 0 and fuzz.returncode == 0 and len(restricted) == 0 and len(unknown) == 0 and vuln_result['queried'] and len(vuln_result['vulnerabilities']) == 0
    report = [
        '# P4-01 Security, Permission, Extension and Supply-Chain Gate Report', '',
        f'- Date: 2026-12-21', f'- Host: {platform.system()} {platform.machine()}',
        f'- Security suite: {"PASS" if sec.returncode == 0 else "FAIL"} (`security-suite.log`)',
        f'- Fuzz corpus regression: {"PASS" if fuzz.returncode == 0 else "FAIL"} (`fuzz-regression.log`; deterministic 34 bundle corpus + 5 malformed HTTP/frame requests, not coverage-guided)',
        f'- SBOM: generated (`sbom.json`), Cargo={len(packages)} Node={len(node_pkgs)}',
        f'- License report: {"PASS (no unknown/restricted)" if not restricted and not unknown else "NEEDS_REVIEW"} (`license-report.md`)',
        f'- Vulnerability scan (OSV crates.io batch): {"PASS (0 findings)" if vuln_result["queried"] and not vuln_result["vulnerabilities"] else ("FAIL" if vuln_result["queried"] else "NOT_RUN")} (`vulnerability-scan.json`)',
        f'- Artifact signing: {signing["status"]} (`artifact-signature-status.json`)',
        '- Build provenance: local `RELEASE_MANIFEST.json` + sha256 from desktop release; no hardware-backed signing/attestation service.',
        '',
        '## Gate',
        f'- Independent automated checks overall: {"PASS" if security_ok else "BLOCKED / NEEDS_USER_INPUT"}',
        f'- Release scope: {"unsigned checksum-only internal RC allowed by user approval; public production release still requires signing and deferred risk closure" if signing_deferral else "signed release required; blocker remains"}',
        '- Threat coverage is limited to the implemented security suite + malformed corpus regression; third-party penetration test deferred by user-approved scope adjustment (SA-4-02).'
    ]
    (OUT / 'security-gate-report.md').write_text('\n'.join(report) + '\n')
    print(json.dumps({'security_suite': sec.returncode, 'fuzz': fuzz.returncode, 'unknown_licenses': len(unknown),
                      'restricted_licenses': len(restricted), 'vulns': len(vuln_result['vulnerabilities']),
                      'osv_queried': vuln_result['queried'], 'security_ok': security_ok}))


if __name__ == '__main__':
    main()
