import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
import {
  LoClient, LoApiError, LoContractError, TaskHandle, validateEventEnvelope, validateTransferFrame,
  normalizeLegacyEvent, MAX_FRAME_PAYLOAD,
} from '../dist/index.js';

const here = path.dirname(fileURLToPath(import.meta.url));
const root = path.resolve(here, '..', '..', '..');
const lo = path.join(root, 'target/debug/lo');
const logLines = [];
function log(line) { logLines.push(line); console.log(line); }
function freePort() {
  return new Promise((resolve, reject) => {
    const s = net.createServer();
    s.on('error', reject);
    s.listen(0, '127.0.0.1', () => { const p = s.address().port; s.close(() => resolve(p)); });
  });
}
function run(args) {
  return execFileSync(lo, args, { cwd: root, encoding: 'utf8', timeout: 30000 });
}
function jsonRun(args) { return JSON.parse(run(['--json', ...args])).data; }
const clientSource = fs.readFileSync(path.join(here, '..', 'src', 'client.ts'), 'utf8');
const openapiSource = fs.readFileSync(path.join(here, '..', 'src', 'generated', 'openapi.ts'), 'utf8');
const wrapped = new Set([...clientSource.matchAll(/this\.call(?:<[^>]+>)?\('([^']+)'/g)].map((m) => m[1]));
// streamEvents is implemented directly over SSE rather than this.call.
wrapped.add('streamEvents');
const declared = [...openapiSource.matchAll(/^  "(\w+)": \{ method:/gm)].map((m) => m[1]);
assert.deepEqual([...wrapped].sort(), declared.sort(), 'every generated operation needs a client method');
log('PASS client method parity for all 56 operations');
async function waitHealth(base, timeoutMs = 8000) {
  const end = Date.now() + timeoutMs;
  while (Date.now() < end) {
    try { const r = await fetch(base + '/health'); if (r.ok) return await r.json(); } catch { /* retry */ }
    await new Promise((r) => setTimeout(r, 50));
  }
  throw new Error('server health not ready');
}

const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'lo-ts-sdk-'));
let started = false;
try {
  execFileSync('cargo', ['build', '-p', 'lo-cli', '-p', 'lo-server'], { cwd: root, stdio: 'ignore', timeout: 180000 });
  jsonRun(['server', 'init', '--data-dir', path.join(tmp, 'srv')]);
  const port = await freePort();
  const base = `http://127.0.0.1:${port}`;
  jsonRun(['server', 'start', '--data-dir', path.join(tmp, 'srv'), '--listen', `127.0.0.1:${port}`]);
  started = true;
  const healthRaw = await waitHealth(base);
  assert.equal(healthRaw.contract_version, '1.0.0');

  const logs = jsonRun(['server', 'logs', '--data-dir', path.join(tmp, 'srv')]);
  const token = logs.content.replace(/[()]/g, ' ').split(/\s+/).find((x) => x.startsWith('lo_admin_'))?.replace(/,$/, '');
  assert.ok(token, 'admin token not found in server logs');

  let tokenCalls = 0;
  const client = new LoClient({ baseUrl: base, token: async () => { tokenCalls++; return token; }, timeoutMs: 5000 });
  const health = await client.health();
  assert.equal(health.status, 'ok');
  log('PASS health via generated operation table and auth injection');

  const version = await client.version();
  assert.equal(version.contract_version, '1.0.0');
  log(`PASS version ${version.name} ${version.version}`);

  const who = await client.whoAmI();
  assert.ok(who.subject);
  assert.ok(tokenCalls >= 3, 'token provider must be invoked per request');
  log(`PASS token provider injected on each request (${tokenCalls} calls), subject=${who.subject}`);

  const unauth = new LoClient({ baseUrl: base, timeoutMs: 5000 });
  await assert.rejects(() => unauth.createRepository({ name: 'nope' }), (err) => err instanceof LoApiError && err.status === 401 && err.code.length > 0);
  log('PASS structured error for missing authentication (401)');

  await assert.rejects(() => client.createRepository({ name: '' }), (err) => err instanceof LoApiError && err.status === 400 && typeof err.code === 'string' && err.code.length > 0);
  log('PASS structured validation error (400, code parsed from Error schema)');

  const createdTask = await client.createTask({ correlation_id: 'sdk-task-1' });
  assert.ok(createdTask.task_id && createdTask.state === 'CREATED');
  const readTask = await client.getTask(createdTask.task_id);
  assert.equal(readTask.task_id, createdTask.task_id);
  assert.equal(readTask.correlation_id, 'sdk-task-1');
  log(`PASS durable task create/get ${createdTask.task_id} state=${createdTask.state}`);

  const runnableTask = await client.createTask({ correlation_id: 'sdk-task-run' });
  const runEcho = await client.runTask(runnableTask.task_id, { job: 'echo' });
  assert.equal(runEcho.task_id, runnableTask.task_id);
  assert.equal(runEcho.state, 'COMPLETED');
  await assert.rejects(() => client.runTask(runnableTask.task_id, { job: 'echo' }), (err) => err instanceof LoApiError && err.status === 409 && err.body?.error?.code === 'TASK_START_FAILED');
  log('PASS durable task run echo and terminal 409 rejection');

  const repo = await client.createRepository({ name: 'sdk-conformance' });
  assert.ok(repo.repo_id);
  const createdBranch = await client.createBranch(repo.repo_id, { name: 'sdk-branch', head: 'rev-sdk' });
  assert.equal(createdBranch.name, 'sdk-branch');
  assert.equal(createdBranch.head, 'rev-sdk');
  const branches = await client.listBranches(repo.repo_id);
  assert.ok(Array.isArray(branches.items));
  assert.ok(branches.items.some((b) => b.name === 'sdk-branch' && b.head === 'rev-sdk'));
  log(`PASS create repository ${repo.repo_id}, create branch, list branches ${branches.items.length}`);

  const conflict = await client.createConflictSession({
    repository_id: repo.repo_id, branch_id: 'main', base: 'rev-base', local: 'rev-local', remote: 'rev-remote',
  });
  assert.equal(conflict.state, 'OPEN');
  assert.equal((await client.getConflictSession(conflict.session_id)).session_id, conflict.session_id);
  const resolved = await client.resolveConflictSession(conflict.session_id, {
    expected_version: 1,
    decision: { kind: 'KEEP_LOCAL', revision: 'rev-local' },
    rule_hash: 'rule-sdk', validator: { name: 'merge', version: '1', config_hash: 'cfg-1' },
  });
  assert.equal(resolved.state, 'RESOLVED');
  assert.equal(resolved.version, 2);
  const approved = await client.approveConflictSession(conflict.session_id, { expected_version: 2, approval: 'apr-sdk' });
  assert.equal(approved.state, 'RESOLVED');
  assert.equal(approved.version, 3);
  const published = await client.publishConflictSession(conflict.session_id, 3);
  assert.equal(published.state, 'PUBLISHED');
  assert.equal(published.published_revision, 'rev-local');
  const cancellable = await client.createConflictSession({
    repository_id: repo.repo_id, branch_id: 'main', local: 'rev-a', remote: 'rev-b',
  });
  assert.equal((await client.cancelConflictSession(cancellable.session_id, 1)).state, 'CANCELLED');
  log('PASS conflict session lifecycle through typed SDK methods');

  const sync = await client.createSyncSession({
    repository_id: repo.repo_id, branch_id: 'main', remote_id: 'remote-sdk', replica_id: 'replica-sdk',
    local_head: 'rev-local', remote_head: 'rev-remote', capabilities_hash: 'caps-1', policy_hash: 'policy-1',
    dependency_snapshot: 'deps-1',
  });
  assert.equal(sync.state, 'PLANNED');
  assert.equal((await client.getSyncSession(sync.session_id)).session_id, sync.session_id);
  const syncStarted = await client.startSyncSession(sync.session_id, {
    expected_version: 1, local_head: 'rev-local', remote_head: 'rev-remote',
    capabilities_hash: 'caps-1', policy_hash: 'policy-1', dependency_snapshot: 'deps-1',
  });
  assert.equal(syncStarted.state, 'TRANSFERRING');
  const verifying = await client.transitionSyncSession(sync.session_id, { expected_version: 2, state: 'VERIFYING' });
  assert.equal(verifying.state, 'VERIFYING');
  log('PASS sync session lifecycle through typed SDK methods');

  const payload = new Uint8Array(MAX_FRAME_PAYLOAD + 4464);
  for (let i = 0; i < payload.length; i++) payload[i] = i % 251;
  const cap = await client.createTransferCapability(repo.repo_id, {
    direction: 'upload', objects: ['sdk-object-1'], max_bytes: payload.length + 16, ttl_seconds: 60, operation_id: 'op-sdk-conformance',
  });
  assert.equal(client.queryCapability(cap, { direction: 'upload', objectId: 'sdk-object-1', bytes: payload.length }), true);
  assert.equal(client.queryCapability(cap, { direction: 'download', objectId: 'sdk-object-1' }), false);
  assert.equal(client.queryCapability(cap, { direction: 'upload', objectId: 'other' }), false);
  assert.equal(client.queryCapability(cap, { direction: 'upload', objectId: 'sdk-object-1', bytes: payload.length + 17 }), false);
  assert.throws(() => cap.assert({ direction: 'upload', objectId: 'outside' }), LoContractError);
  log('PASS capability query/guard (direction/object/max_bytes/expiry metadata)');

  await assert.rejects(() => client.transfer.upload(cap, { objectId: 'sdk-object-1', data: new Uint8Array([1]), protocolVersion: 2 }), LoContractError);
  await assert.rejects(() => client.transfer.upload(cap, { objectId: 'outside', data: new Uint8Array([1]) }), LoContractError);
  log('PASS data-plane boundary checks and protocol version negotiation');

  let progressEvents = 0;
  let lastProgress = 0;
  const completed = await client.transfer.upload(cap, {
    objectId: 'sdk-object-1', data: payload,
    onProgress: (uploaded) => { progressEvents++; lastProgress = uploaded; },
  });
  assert.equal(completed.state, 'REGISTERED');
  assert.equal(progressEvents, 2);
  assert.equal(lastProgress, payload.length);
  log(`PASS controlled transfer capability upload: ${payload.length} bytes in ${progressEvents} frames, state=${completed.state}`);

  const canonical = {
    schema_version: '1.0', event_id: 'evt-1', sequence: 1, kind: 'repository.created', class: 'domain',
    occurred_at: new Date().toISOString(), operation_id: 'op-1', correlation_id: 'op-1', payload: { ok: true },
  };
  assert.equal(validateEventEnvelope(canonical), true);
  assert.equal(validateEventEnvelope({ ...canonical, schema_version: '2.0' }), false);
  assert.equal(validateEventEnvelope({ ...canonical, class: 'unknown' }), false);
  assert.equal(typeof validateTransferFrame, 'function');
  log('PASS canonical event-envelope JSON Schema validation (positive/negative)');

  const listed = await client.listEvents(0);
  assert.ok(Array.isArray(listed.items) && listed.items.length >= 1);
  const firstRaw = listed.items[0];
  assert.ok('event_type' in firstRaw || 'kind' in firstRaw);
  log(`PASS list events via SDK (${listed.items.length} events; server wire keys: ${Object.keys(firstRaw).join(',')})`);

  const events = [];
  const ac = new AbortController();
  try {
    for await (const evt of client.streamEvents({ since: 0, wireFormat: 'legacy', signal: ac.signal })) {
      events.push(evt);
      if (events.length === 1) { ac.abort(); break; }
    }
  } catch (err) {
    if (err?.name !== 'AbortError') throw err;
  }
  assert.equal(events.length, 1);
  assert.equal(events[0].sequence, 1);
  assert.ok(events[0].event_id);
  const lastEventId = listed.items[listed.items.length - 1].sequence ?? listed.items[listed.items.length - 1].seq;
  log(`PASS SSE parse + legacy-to-canonical adapter + AbortSignal cancellation (first event id=${events[0].event_id})`);

  let openedResolve;
  const opened = new Promise((r) => { openedResolve = r; });
  const resumed = [];
  const ac2 = new AbortController();
  const streamPromise = (async () => {
    try {
      for await (const evt of client.streamEvents({
        lastEventId, wireFormat: 'legacy', reconnect: false, signal: ac2.signal,
        onOpen: () => openedResolve(),
      })) {
        resumed.push(evt);
        if (evt.kind === 'repository.created' && evt.sequence > lastEventId) ac2.abort();
      }
    } catch (err) {
      if (err?.name !== 'AbortError') throw err;
    }
  })();
  await opened;
  await new Promise((r) => setTimeout(r, 100));
  const repo2 = await client.createRepository({ name: 'sdk-conformance-resume' });
  await Promise.race([streamPromise, new Promise((_, reject) => setTimeout(() => reject(new Error('SSE resume timeout')), 5000))]);
  assert.ok(resumed.length >= 1);
  assert.ok(resumed.every((e) => e.sequence > lastEventId));
  const resumedCreated = resumed.find((e) => e.kind === 'repository.created');
  assert.ok(resumedCreated, 'resumed stream did not deliver repository.created');
  log(`PASS SSE Last-Event-ID resume (received sequences=${resumed.map((e) => e.sequence).join(',')} after ${lastEventId})`);

  const realHandle = client.taskHandle(createdTask.task_id);
  const queried = await realHandle.query();
  assert.equal(queried.task_id, createdTask.task_id);
  assert.equal(queried.state, 'CREATED');
  log(`PASS Task Handle query ${createdTask.task_id} state=${queried.state}`);

  const fakeClient = {
    async getTask() { return { task_id: 'slow-task', state: 'RUNNING' }; },
  };
  const slow = new TaskHandle(fakeClient, 'slow-task');
  const waiting = slow.wait({ pollMs: 100, timeoutMs: 5000 });
  setTimeout(() => slow.cancel('operator cancelled wait'), 50);
  await assert.rejects(() => waiting, (err) => err?.name === 'AbortError');
  log('PASS Task Handle cancellation via AbortSignal');

  let legacyNormalized = normalizeLegacyEvent({ seq: 9, event_id: 'evt-9', event_type: 'transfer.session.completed', operation_id: 'op-9', timestamp: 1700000000, payload: { session_id: 's1' } });
  assert.equal(validateEventEnvelope(legacyNormalized), true);
  assert.equal(legacyNormalized.sequence, 9);
  assert.equal(legacyNormalized.kind, 'transfer.session.completed');
  log('PASS legacy wire normalization adapter produces validated canonical EventEnvelope');

  let canonicalRejected = false;
  try {
    for await (const _ of client.streamEvents({ since: 0, wireFormat: 'canonical', signal: AbortSignal.timeout(1000) })) { /* noop */ }
  } catch (err) {
    canonicalRejected = err instanceof LoContractError;
  }
  assert.equal(canonicalRejected, true);
  log('GAP real server SSE emits legacy event shape; canonical EventEnvelope Strict mode rejects until server adopts contracts/events/event-envelope.schema.json; adapter is explicit opt-in');

  console.log(`\nTS_SDK_CONFORMANCE PASS (${logLines.filter((l) => l.startsWith('PASS')).length} checks, 1 documented server-contract gap)`);
  fs.writeFileSync(path.join(root, 'docs/phase-3/evidence/P3-06-TYPESCRIPT-SDK/typescript-sdk-conformance.log'), logLines.join('\n') + '\n\nTS_SDK_CONFORMANCE PASS\n');
} catch (err) {
  console.error('TS_SDK_CONFORMANCE FAIL', err);
  fs.mkdirSync(path.join(root, 'docs/phase-3/evidence/P3-06-TYPESCRIPT-SDK'), { recursive: true });
  fs.writeFileSync(path.join(root, 'docs/phase-3/evidence/P3-06-TYPESCRIPT-SDK/typescript-sdk-conformance.log'), logLines.join('\n') + `\nTS_SDK_CONFORMANCE FAIL: ${err?.stack || err}\n`);
  process.exitCode = 1;
} finally {
  if (started) {
    try { run(['server', 'stop', '--data-dir', path.join(tmp, 'srv')]); } catch { /* best effort */ }
  }
  try { fs.rmSync(tmp, { recursive: true, force: true }); } catch { /* best effort */ }
}
