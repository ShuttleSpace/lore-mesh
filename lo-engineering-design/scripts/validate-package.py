#!/usr/bin/env python3
"""Validate the static Lo engineering package without external dependencies."""
from pathlib import Path
import json, sys
ROOT = Path(__file__).resolve().parents[1]
required_docs = [
    'AGENTS.md','README.md','docs/00-engineering-charter.md','docs/01-decision-register.md',
    'docs/02-architecture.md','docs/03-domain-state.md','docs/04-protocol-contracts.md',
    'docs/05-security-extensions.md','docs/06-platform-release.md','docs/07-phases-and-gates.md',
    'docs/08-quality-operations.md','docs/09-agent-execution.md','docs/10-open-verifications.md',
    'docs/11-v2.1-reconciliation.md','docs/12-requirement-traceability.md','source/LORE_MESH_SPEC_V2.1.md',
    'contracts/requirements.json',
    'schemas/work-package.schema.json','schemas/phase-result.schema.json','schemas/evidence-record.schema.json',
    'roadmap/implementation-dag.json'
]
errors=[]
for rel in required_docs:
    p=ROOT/rel
    if not p.is_file() or p.stat().st_size == 0: errors.append(f'MISSING_OR_EMPTY: {rel}')
ids={}
manifest_files=list((ROOT/'work-packages').rglob('tasks/*.json'))
for p in manifest_files:
    if p.name == 'README.json': continue
    try: d=json.loads(p.read_text())
    except Exception as e:
        errors.append(f'INVALID_JSON: {p.relative_to(ROOT)}: {e}'); continue
    for k in ['id','title','phase','status','depends_on','forbidden_actions','forbidden_paths','acceptance_criteria','verification','expected_evidence']:
        if k not in d: errors.append(f'MISSING_FIELD {k}: {p.relative_to(ROOT)}')
    tid=d.get('id')
    if tid in ids: errors.append(f'DUPLICATE_ID: {tid}')
    ids[tid]=p
    md=p.with_suffix('.md')
    if not md.is_file() or md.stat().st_size == 0: errors.append(f'MISSING_TASK_MD: {md.relative_to(ROOT)}')
    if d.get('status') != 'NOT_STARTED': errors.append(f'UNEXPECTED_INITIAL_STATUS: {tid}={d.get("status")}')
# Check task dependency references (allow named gates and cross-phase prerequisites).
all_ids=set(ids)
known_gates={'GATE_MINUS_1','GATE_0','GATE_1','GATE_2','GATE_3','GATE_4'}
for tid,p in ids.items():
    d=json.loads(p.read_text())
    for dep in d.get('depends_on',[]):
        if dep not in all_ids and dep not in known_gates:
            errors.append(f'UNKNOWN_DEPENDENCY: {tid} -> {dep}')
# Validate requirement traceability: every Work Package references registered IDs.
try:
    req_doc=json.loads((ROOT/'contracts/requirements.json').read_text())
    req_map={x['id']:x['work_package'] for x in req_doc.get('requirements',[])}
    for tid,p in ids.items():
        d=json.loads(p.read_text())
        if not d.get('requirements'):
            errors.append(f'MISSING_REQUIREMENT_TRACE: {tid}')
        for rid in d.get('requirements',[]):
            if rid not in req_map: errors.append(f'UNKNOWN_REQUIREMENT: {tid} -> {rid}')
            elif req_map[rid] != tid: errors.append(f'REQUIREMENT_OWNER_MISMATCH: {rid} -> {req_map[rid]} (expected {tid})')
    if set(req_map.values()) != all_ids:
        errors.append('REQUIREMENT_WORK_PACKAGE_COVERAGE_MISMATCH')
except Exception as e:
    errors.append(f'INVALID_REQUIREMENT_CATALOG: {e}')

# Validate JSON syntax for roadmap and schemas.
for rel in ['roadmap/implementation-dag.json','schemas/work-package.schema.json','schemas/phase-result.schema.json','schemas/evidence-record.schema.json']:
    try: json.loads((ROOT/rel).read_text())
    except Exception as e: errors.append(f'INVALID_JSON: {rel}: {e}')
# Ensure expected task counts exist.
counts={
 'phase-minus-1':len(list((ROOT/'work-packages/phase-minus-1/tasks').glob('*.json'))),
 'phase-0':len(list((ROOT/'work-packages/phase-0/tasks').glob('*.json'))),
 'implementation':len(list((ROOT/'work-packages/implementation/tasks').glob('*.json')))
}
if counts != {'phase-minus-1':8,'phase-0':10,'implementation':21}:
    errors.append(f'UNEXPECTED_TASK_COUNTS: {counts}')
if errors:
    print('PACKAGE_VALIDATION: FAIL')
    print('\n'.join(errors))
    sys.exit(1)
print('PACKAGE_VALIDATION: PASS')
print(f'TASK_MANIFESTS: {len(manifest_files)}')
print('TASK_COUNTS: ' + ', '.join(f'{k}={v}' for k,v in counts.items()))
print(f'FILES: {sum(1 for p in ROOT.rglob("*") if p.is_file())}')
