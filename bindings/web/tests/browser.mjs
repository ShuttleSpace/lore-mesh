import { spawn } from 'node:child_process';
import fs from 'node:fs';
import http from 'node:http';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const webRoot = path.resolve(here, '..');
function findChrome() {
  const candidates = [
    process.env.CHROME_PATH,
    '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',
    '/usr/bin/google-chrome',
    '/usr/bin/google-chrome-stable',
    '/usr/bin/chromium',
    '/usr/bin/chromium-browser',
    process.env.PROGRAMFILES ? `${process.env.PROGRAMFILES}\\Google\\Chrome\\Application\\chrome.exe` : null,
  ].filter(Boolean);
  return candidates.find((candidate) => fs.existsSync(candidate));
}
const chrome = findChrome();

const MIME = {
  '.html': 'text/html',
  '.js': 'text/javascript',
  '.mjs': 'text/javascript',
  '.wasm': 'application/wasm',
  '.json': 'application/json',
};

const html = `<!doctype html><html><head><meta charset="utf-8"><title>Lo WASM local VCS</title></head><body><pre id="out">PENDING</pre><script type="module">
window.runScenario = async function(phase) {
  const out = document.getElementById('out');
  try {
    const mod = await import('./src/index.js');
    const { LocalRepo } = mod;
    const enc = new TextEncoder();
    const dec = new TextDecoder();
    if (phase === 'write') {
      const caps = await LocalRepo.capabilities();
      if (!caps.localVcs || caps.remoteSync !== 'UNSUPPORTED_NO_BROWSER_GATEWAY' || !caps.persistence.includes('opfs') || !caps.persistence.includes('indexeddb')) throw new Error('capability contract mismatch');
      const { callHost, createWebHostBridge } = await import('./src/index.js');
      const mem = new Map();
      const root = {
        async readFile(path) { if (!mem.has(path)) { const e = new Error('not found'); e.name = 'NotFoundError'; throw e; } return mem.get(path).slice(); },
        async writeFile(path, bytes) { mem.set(path, bytes.slice()); },
        async atomicWrite(path, bytes) { mem.set(path, bytes.slice()); },
      };
      const hostBridge = createWebHostBridge({ root });
      globalThis.__loremeshHostBridge = hostBridge;
      globalThis.loHostCall = (method, args) => hostBridge.call(method, args);
      const handle = await callHost('open', ['opfs://mem/bridge.txt', true, true]);
      await callHost('write', [handle.opaque_id, 0, new Uint8Array([104, 105])]);
      await callHost('fsync', [handle.opaque_id]);
      if (await callHost('size', [handle.opaque_id]) !== 2) throw new Error('wasm host bridge size failed');
      const bridgeBytes = await callHost('read', [handle.opaque_id, 0, 2]);
      if (Array.from(bridgeBytes).join(',') !== '104,105') throw new Error('wasm host bridge read failed');
      await callHost('close', [handle.opaque_id]);
      await LocalRepo.remove('browser-demo');
      await LocalRepo.remove('browser-imported');
      const repo = await LocalRepo.create('browser-demo', { author: 'browser-e2e', repoId: 'repo-browser-demo' });
      if ((await repo.requestPersistentStorage()) !== true && (await repo.requestPersistentStorage()) !== false) throw new Error('persist result type');
      await repo.writeFile('a.txt', 'hello\\n');
      await repo.writeFile('dir/b.txt', 'nested\\n');
      let status = repo.status();
      if (status.untracked.length !== 2 || status.clean) throw new Error('untracked status failed ' + JSON.stringify(status));
      await repo.stageAll();
      status = repo.status();
      if (status.staged.length !== 2 || status.unstaged.length !== 0) throw new Error('staged status failed ' + JSON.stringify(status));
      const first = await repo.commit('first commit', { timestamp: 1700000000 });
      if (!first || first.message !== 'first commit') throw new Error('first commit missing');
      if (!repo.status().clean) throw new Error('not clean after commit');
      await repo.createBranch('feature');
      await repo.checkout('feature');
      await repo.writeFile('a.txt', 'hello feature\\n');
      await repo.writeFile('dir/c.txt', 'three\\n');
      await repo.deleteFile('dir/b.txt');
      const diff = repo.diff();
      if (diff.length !== 3) throw new Error('diff count failed ' + JSON.stringify(diff));
      await repo.stage('a.txt');
      await repo.stage('dir/c.txt');
      await repo.stage('dir/b.txt');
      const second = await repo.commit('feature commit', { timestamp: 1700000100 });
      if (second.parent !== first.id) throw new Error('parent mismatch');
      await repo.checkout('main');
      if (await repo.readText('a.txt') !== 'hello\\n') throw new Error('checkout main content failed');
      if (await repo.readText('dir/b.txt') !== 'nested\\n') throw new Error('checkout main b failed');
      let featureMissing = false;
      try { await repo.readFile('dir/c.txt'); } catch (e) { featureMissing = true; }
      if (!featureMissing) throw new Error('stale feature file survived checkout');
      const log = repo.log();
      if (log.length !== 1 || log[0].message !== 'first commit') throw new Error('log failed');
      const verify = await repo.verify();
      if (!verify.ok || verify.objects !== 4) throw new Error('verify failed ' + JSON.stringify(verify));
      let badPath = false;
      try { await repo.writeFile('../escape', 'x'); } catch { badPath = true; }
      if (!badPath) throw new Error('path traversal accepted');
      const bundle = await repo.exportBundle();
      if (bundle.length < 32) throw new Error('bundle too small');
      const corrupted = new Uint8Array(bundle);
      corrupted[corrupted.length - 1] ^= 0xff;
      let corruptRejected = false;
      try { await LocalRepo.importBundle(corrupted, { name: 'bad-import' }); } catch { corruptRejected = true; }
      if (!corruptRejected) throw new Error('corrupted bundle accepted');
      const file = new File([bundle], 'browser-demo.lmb', { type: 'application/octet-stream' });
      const imported = await LocalRepo.importFromFile(file, { name: 'browser-imported', repoId: 'repo-browser-imported', author: 'import-e2e' });
      if (await imported.readText('a.txt') !== 'hello\\n') throw new Error('import content failed');
      const importedLog = imported.log();
      if (importedLog.length !== 1 || importedLog[0].message !== 'first commit') throw new Error('import log failed');
      const exported = await imported.exportBundleFile('browser-demo-export.lmb');
      if (!exported || exported.bytes <= 32) throw new Error('export file fallback failed');
      out.textContent = 'WRITE_PASS ' + JSON.stringify({ caps: caps.adapter, objects: verify.objects, bundleBytes: bundle.length, fileMethod: exported.method });
      return out.textContent;
    }
    if (phase === 'read') {
      const repo = await LocalRepo.open('browser-demo');
      if (await repo.readText('a.txt') !== 'hello\\n') throw new Error('reloaded content failed');
      if (repo.log()[0].message !== 'first commit') throw new Error('reloaded log failed');
      const imported = await LocalRepo.open('browser-imported');
      if ((await imported.verify()).ok !== true) throw new Error('reimported verify failed');
      await imported.checkout('feature');
      if (await imported.readText('a.txt') !== 'hello feature\\n') throw new Error('reloaded bundle feature missing');
      out.textContent = 'READ_PASS';
      return out.textContent;
    }
    throw new Error('unknown phase ' + phase);
  } catch (err) {
    out.textContent = 'FAIL ' + (err && err.stack || err);
    return out.textContent;
  }
};
</script></body></html>`;

function freePort() {
  return new Promise((resolve, reject) => {
    const server = net.createServer();
    server.on('error', reject);
    server.listen(0, '127.0.0.1', () => {
      const port = server.address().port;
      server.close(() => resolve(port));
    });
  });
}

const server = http.createServer((req, res) => {
  const url = new URL(req.url, 'http://127.0.0.1');
  if (url.pathname === '/') {
    res.writeHead(200, { 'content-type': 'text/html' });
    res.end(html);
    return;
  }
  const file = path.resolve(webRoot, '.' + url.pathname);
  if (!file.startsWith(webRoot) || !fs.existsSync(file) || fs.statSync(file).isDirectory()) {
    res.writeHead(404);
    res.end('not found');
    return;
  }
  res.writeHead(200, { 'content-type': MIME[path.extname(file)] || 'application/octet-stream' });
  res.end(fs.readFileSync(file));
});
await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
const httpPort = server.address().port;

class Cdp {
  constructor(ws) {
    this.ws = ws;
    this.id = 0;
    this.pending = new Map();
    this.events = [];
    ws.addEventListener('message', (event) => {
      const msg = JSON.parse(event.data);
      if (msg.id && this.pending.has(msg.id)) {
        const { resolve, reject } = this.pending.get(msg.id);
        this.pending.delete(msg.id);
        if (msg.error) reject(new Error(JSON.stringify(msg.error)));
        else resolve(msg.result);
      } else if (msg.method) {
        this.events.push(msg);
      }
    });
  }
  send(method, params = {}, sessionId) {
    const id = ++this.id;
    const payload = { id, method, params };
    if (sessionId) payload.sessionId = sessionId;
    return new Promise((resolve, reject) => {
      this.pending.set(id, { resolve, reject });
      this.ws.send(JSON.stringify(payload));
    });
  }
}

async function waitForDebugPort(port, timeoutMs = 15000) {
  const started = Date.now();
  while (Date.now() - started < timeoutMs) {
    try {
      const res = await fetch(`http://127.0.0.1:${port}/json/version`);
      if (res.ok) return await res.json();
    } catch {
      // retry
    }
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
  throw new Error('Chrome debugging port did not start');
}

async function connect(wsUrl) {
  const ws = new WebSocket(wsUrl);
  await new Promise((resolve, reject) => {
    ws.addEventListener('open', resolve, { once: true });
    ws.addEventListener('error', reject, { once: true });
  });
  return new Cdp(ws);
}

async function evaluate(cdp, sessionId, expression) {
  const result = await cdp.send('Runtime.evaluate', {
    expression,
    awaitPromise: true,
    returnByValue: true,
  }, sessionId);
  if (result.exceptionDetails) {
    throw new Error(result.exceptionDetails.exception?.description || result.exceptionDetails.text || 'page evaluation failed');
  }
  return result.result?.value;
}

const log = [];
let chromeProc;
let userDir;
let passed = false;
try {
  if (!chrome) throw new Error('Chrome binary not found; set CHROME_PATH');
  userDir = fs.mkdtempSync(path.join(os.tmpdir(), 'lo-wasm-chrome-'));
  const debugPort = await freePort();
  chromeProc = spawn(chrome, [
    '--headless=new',
    '--disable-gpu',
    '--no-sandbox',
    `--user-data-dir=${userDir}`,
    `--remote-debugging-port=${debugPort}`,
    'about:blank',
  ], { stdio: ['ignore', 'ignore', 'pipe'] });
  let chromeErr = '';
  chromeProc.stderr.on('data', (d) => { chromeErr += d.toString(); });
  const versionInfo = await waitForDebugPort(debugPort);
  const cdp = await connect(versionInfo.webSocketDebuggerUrl);
  const { targetId } = await cdp.send('Target.createTarget', { url: `http://127.0.0.1:${httpPort}/` });
  const { sessionId } = await cdp.send('Target.attachToTarget', { targetId, flatten: true });
  await cdp.send('Runtime.enable', {}, sessionId);
  await new Promise((resolve) => setTimeout(resolve, 300));
  const writeResult = await evaluate(cdp, sessionId, `window.runScenario('write')`);
  log.push(`write: ${writeResult}`);
  if (!String(writeResult).startsWith('WRITE_PASS')) throw new Error(`write phase failed: ${writeResult}`);
  await cdp.send('Page.navigate', { url: `http://127.0.0.1:${httpPort}/?phase=read` }, sessionId);
  await new Promise((resolve) => setTimeout(resolve, 500));
  const readResult = await evaluate(cdp, sessionId, `window.runScenario('read')`);
  log.push(`read: ${readResult}`);
  if (readResult !== 'READ_PASS') throw new Error(`reload phase failed: ${readResult}`);
  const workerResult = await evaluate(cdp, sessionId, `(async () => {
    const blob = new Blob([\`import { LocalRepo } from '\${location.origin}/src/index.js'; self.onmessage = async () => { try { const r = await LocalRepo.open('browser-demo'); const text = await r.readText('a.txt'); const log = r.log(); self.postMessage({ ok: true, text, message: log[0].message }); } catch (e) { self.postMessage({ ok: false, error: String(e && e.stack || e) }); } };\`], { type: 'text/javascript' });
    const w = new Worker(URL.createObjectURL(blob), { type: 'module' });
    const result = await new Promise((resolve, reject) => {
      const timer = setTimeout(() => reject(new Error('worker timeout')), 10000);
      w.onmessage = (e) => { clearTimeout(timer); resolve(e.data); };
      w.onerror = (e) => { clearTimeout(timer); reject(new Error(e.message || 'worker error')); };
      w.postMessage('run');
    });
    w.terminate();
    return result;
  })()`);
  log.push(`worker: ${JSON.stringify(workerResult)}`);
  if (!workerResult?.ok || workerResult.text !== 'hello\n') throw new Error(`worker verification failed: ${JSON.stringify(workerResult)}`);
  passed = true;
  log.push('BROWSER_LOCAL_VCS PASS');
  console.log(log.join('\n'));
} catch (err) {
  log.push(`BROWSER_LOCAL_VCS FAIL: ${err?.stack || err}`);
  console.error(log.join('\n'));
  process.exitCode = 1;
} finally {
  server.close();
  if (chromeProc) chromeProc.kill('SIGKILL');
  if (userDir) {
    try { fs.rmSync(userDir, { recursive: true, force: true, maxRetries: 10, retryDelay: 100 }); } catch { /* best-effort temp cleanup */ }
  }
}
