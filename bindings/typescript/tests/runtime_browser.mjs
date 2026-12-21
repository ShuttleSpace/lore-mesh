import { spawn } from 'node:child_process';
import fs from 'node:fs';
import http from 'node:http';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const root = path.resolve(here, '..', '..', '..');
const dist = path.resolve(here, '..', 'dist');
const chrome = process.env.CHROME_PATH || '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome';
const html = `<!doctype html><html><body><pre id="out">PENDING</pre><script type="module">
import { validateEventEnvelope, CapabilityHandle, sha256Hex, LoClient } from './index.js';
try {
  const good = validateEventEnvelope({schema_version:'1.0',event_id:'e1',sequence:1,kind:'repository.created',class:'domain',occurred_at:new Date().toISOString(),operation_id:null,correlation_id:null,payload:{}});
  const bad = validateEventEnvelope({schema_version:'2.0',event_id:'e1',sequence:1,kind:'repository.created',class:'domain',occurred_at:new Date().toISOString(),operation_id:null,correlation_id:null,payload:{}});
  const cap = new CapabilityHandle({direction:'upload',objects:['a'],max_bytes:10,expires_at:4102444800,capability_token:'tok'});
  const hash = await sha256Hex(new TextEncoder().encode('abc'));
  const client = new LoClient({baseUrl:'https://example.invalid', fetch: async (url) => new Response(JSON.stringify({status:'ok',contract_version:'1.0.0'}), {status:200, headers:{'content-type':'application/json'}})});
  const health = await client.health();
  if (!good || bad || !cap.allows({direction:'upload',objectId:'a',bytes:5}) || cap.allows({direction:'download',objectId:'a'})) throw new Error('logic check failed');
  if (hash !== 'ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad') throw new Error('sha256 mismatch '+hash);
  if (health.status !== 'ok') throw new Error('fake fetch health failed');
  document.getElementById('out').textContent = 'BROWSER_SMOKE PASS';
} catch (e) { document.getElementById('out').textContent = 'BROWSER_SMOKE FAIL ' + (e && e.stack || e); }
</script></body></html>`;
const server = http.createServer((req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1');
  if (url.pathname === '/') { res.writeHead(200, { 'content-type': 'text/html' }); res.end(html); return; }
  const file = path.resolve(dist, '.' + url.pathname);
  if (!file.startsWith(dist) || !fs.existsSync(file) || fs.statSync(file).isDirectory()) { res.writeHead(404); res.end('not found'); return; }
  res.writeHead(200, { 'content-type': file.endsWith('.js') ? 'text/javascript' : 'application/octet-stream' });
  res.end(fs.readFileSync(file));
});
await new Promise((r) => server.listen(0, '127.0.0.1', r));
const port = server.address().port;
const userDir = fs.mkdtempSync(path.join(os.tmpdir(), 'lo-chrome-'));
const log = [];
let passed = false;
try {
  if (!fs.existsSync(chrome)) throw new Error(`Chrome binary not found: ${chrome}`);
  const p = spawn(chrome, ['--headless=new', '--disable-gpu', '--no-sandbox', `--user-data-dir=${userDir}`, '--virtual-time-budget=3000', '--dump-dom', `http://127.0.0.1:${port}/`], { stdio: ['ignore', 'pipe', 'pipe'] });
  let out = '', err = '';
  p.stdout.on('data', (d) => { out += d; });
  p.stderr.on('data', (d) => { err += d; });
  const code = await new Promise((resolve, reject) => {
    const timer = setTimeout(() => { p.kill('SIGKILL'); reject(new Error('chrome timeout')); }, 30000);
    p.on('error', reject);
    p.on('close', (c) => { clearTimeout(timer); resolve(c); });
  });
  if (!out.includes('BROWSER_SMOKE PASS')) throw new Error(`browser smoke failed: status=${code} stdout=${out.slice(-1200)} stderr=${err.slice(0,400)}`);
  passed = true;
  log.push('runtime=chromium-headless browser=Google Chrome');
  log.push('checks=ESM module import, JSON Schema event validator, CapabilityHandle, WebCrypto SHA-256, injected fetch client health');
  log.push('BROWSER_SMOKE PASS');
  console.log(log.join('\n'));
} catch (err) {
  log.push(`BROWSER_SMOKE FAIL: ${err?.message || err}`);
  console.error(log.join('\n'));
  process.exitCode = 1;
} finally {
  server.close();
  fs.rmSync(userDir, { recursive: true, force: true });
  const matrix = {
    schema_version: '1.0', sdk: '@loremesh/sdk', sdk_version: '0.1.0',
    verified_at: new Date().toISOString(),
    runtimes: [
      { runtime: 'node', version: process.version.replace(/^v/, ''), capability: 'remote-control-plane-sdk', status: 'VERIFIED', evidence: 'typescript-sdk-conformance.log' },
      { runtime: 'browser', engine: 'Chromium headless', capability: 'esm-dto-schema-crypto-fetch-smoke', status: passed ? 'VERIFIED_SMOKE' : 'FAILED', evidence: 'browser-runtime-smoke.log' },
      { runtime: 'browser', capability: 'local-vcs-wasm-opfs-indexeddb', status: 'DEFERRED_EXPERIMENTAL', reason: 'Phase 3 WASM/Browser local VCS spike not implemented; requires separate environment and capability proof' },
      { runtime: 'wasm', capability: 'lo-core-wasm', status: 'DEFERRED_EXPERIMENTAL', reason: 'No wasm32 target/toolchain validation and no browser-safe core ABI in Phase 3' },
      { runtime: 'browser', capability: 'sse-network-conformance', status: 'NOT_VERIFIED', reason: 'Lo Server CORS not configured for cross-origin browser test; Node server conformance is VERIFIED' }
    ],
    matrix_policy: 'Only states with real executed evidence are VERIFIED; unverified runtimes remain Experimental/DEFERRED and do not block verified Node SDK.'
  };
  const ev = path.join(root, 'docs/phase-3/evidence/P3-06-TYPESCRIPT-SDK');
  fs.mkdirSync(ev, { recursive: true });
  fs.writeFileSync(path.join(ev, 'browser-runtime-smoke.log'), log.join('\n') + '\n');
  fs.writeFileSync(path.join(ev, 'typescript-runtime-capability-matrix.json'), JSON.stringify(matrix, null, 2) + '\n');
}
