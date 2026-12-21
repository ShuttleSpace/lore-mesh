import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const root = path.resolve(here, '..', '..', '..');
const committed = path.resolve(here, '..', 'src', 'generated');
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'lo-ts-gen-'));
const lines = [];
try {
  const before = fs.mkdtempSync(path.join(os.tmpdir(), 'lo-ts-gen-before-'));
  fs.cpSync(committed, before, { recursive: true });
  execFileSync(process.execPath, [path.join(here, 'generate.mjs')], { env: { ...process.env, LO_GEN_OUT: tmp }, stdio: 'pipe' });
  const files = fs.readdirSync(tmp).sort();
  const beforeFiles = fs.readdirSync(before).sort();
  if (JSON.stringify(files) !== JSON.stringify(beforeFiles)) throw new Error(`generated file set drift: ${files} vs ${beforeFiles}`);
  let changed = 0;
  for (const file of files) {
    const a = fs.readFileSync(path.join(tmp, file), 'utf8');
    const b = fs.readFileSync(path.join(before, file), 'utf8');
    if (a !== b) { changed++; lines.push(`DRIFT ${file}`); }
  }
  if (changed) throw new Error(`generated files differ from committed sources: ${changed}`);
  const openapi = fs.readFileSync(path.join(tmp, 'openapi.ts'), 'utf8');
  const schemas = JSON.parse(openapi.match(/export const schemaNames = (\[[^\n]+\]) as const;/)[1]).length;
  const ops = (openapi.match(/^  "[A-Za-z0-9]+": \{ method:/gm) || []).length;
  const events = fs.readFileSync(path.join(tmp, 'events.ts'), 'utf8');
  const frames = fs.readFileSync(path.join(tmp, 'frames.ts'), 'utf8');
  if (schemas !== 28 || ops !== 34) throw new Error(`unexpected generated coverage schemas=${schemas} ops=${ops}`);
  if (!events.includes('validateEventEnvelope') || !frames.includes('validateTransferFrame')) throw new Error('schema validators not generated');
  lines.push(`sources=contracts/openapi/lo-control-plane-v1.yaml,contracts/events/event-envelope.schema.json,contracts/frames/transfer-frame.schema.json`);
  lines.push(`schemas=${schemas} operations=${ops} events_validator=1 frames_validator=1`);
  lines.push(`generated_files=${files.join(',')}`);
  lines.push('GENERATED_CLIENT_DRIFT PASS (0 drift)');
  console.log(lines.join('\n'));
  fs.writeFileSync(path.join(root, 'docs/phase-3/evidence/P3-06-TYPESCRIPT-SDK/generated-client-drift.log'), lines.join('\n') + '\n');
  fs.rmSync(before, { recursive: true, force: true });
} catch (err) {
  lines.push(`GENERATED_CLIENT_DRIFT FAIL: ${err?.message || err}`);
  console.error(lines.join('\n'));
  fs.mkdirSync(path.join(root, 'docs/phase-3/evidence/P3-06-TYPESCRIPT-SDK'), { recursive: true });
  fs.writeFileSync(path.join(root, 'docs/phase-3/evidence/P3-06-TYPESCRIPT-SDK/generated-client-drift.log'), lines.join('\n') + '\n');
  process.exitCode = 1;
} finally {
  fs.rmSync(tmp, { recursive: true, force: true });
}
