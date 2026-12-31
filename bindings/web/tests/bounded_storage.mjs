import { spawn } from 'node:child_process';
import fs from 'node:fs';
import http from 'node:http';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const webRoot = path.resolve(here, '..');
const maxProbeBytes = 8 * 1024 * 1024;
const profileLimitBytes = 64 * 1024 * 1024;
const quotaOverrideBytes = 2 * 1024 * 1024;

const MIME = {
  '.html': 'text/html',
  '.js': 'text/javascript',
  '.mjs': 'text/javascript',
  '.wasm': 'application/wasm',
  '.json': 'application/json',
};

function findChrome() {
  return [
    process.env.CHROME_PATH,
    '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',
    '/usr/bin/google-chrome',
    '/usr/bin/chromium',
  ].filter(Boolean).find((candidate) => fs.existsSync(candidate));
}

function freePort() {
  return new Promise((resolve, reject) => {
    const server = net.createServer();
    server.on('error', reject);
    server.listen(0, '127.0.0.1', () => {
      const { port } = server.address();
      server.close(() => resolve(port));
    });
  });
}

function sleep(ms) {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

function directoryBytes(directory) {
  let total = 0;
  const stack = [directory];
  while (stack.length > 0) {
    const current = stack.pop();
    for (const entry of fs.readdirSync(current, { withFileTypes: true })) {
      const child = path.join(current, entry.name);
      if (entry.isDirectory()) stack.push(child);
      else if (entry.isFile()) total += fs.statSync(child).size;
    }
  }
  return total;
}

class Cdp {
  constructor(ws) {
    this.ws = ws;
    this.nextId = 0;
    this.pending = new Map();
    ws.addEventListener('message', (event) => {
      const message = JSON.parse(event.data);
      if (!message.id || !this.pending.has(message.id)) return;
      const { resolve, reject } = this.pending.get(message.id);
      this.pending.delete(message.id);
      if (message.error) reject(new Error(JSON.stringify(message.error)));
      else resolve(message.result);
    });
  }

  send(method, params = {}, sessionId = undefined) {
    const id = ++this.nextId;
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
      const response = await fetch(`http://127.0.0.1:${port}/json/version`);
      if (response.ok) return await response.json();
    } catch {
      // retry
    }
    await sleep(100);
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

async function evaluate(cdp, sessionId, expression, awaitPromise = true) {
  const result = await cdp.send('Runtime.evaluate', {
    expression,
    awaitPromise,
    returnByValue: true,
  }, sessionId);
  if (result.exceptionDetails) {
    throw new Error(result.exceptionDetails.exception?.description
      || result.exceptionDetails.text
      || 'page evaluation failed');
  }
  return result.result?.value;
}

async function waitForPage(cdp, sessionId) {
  const started = Date.now();
  while (Date.now() - started < 15000) {
    try {
      const ready = await evaluate(cdp, sessionId, 'typeof window.__bounded === "object"');
      if (ready) return;
    } catch {
      // navigation is still in progress
    }
    await sleep(50);
  }
  throw new Error('bounded storage page did not become ready');
}

async function openPage(cdp, url, browserContextId = undefined) {
  const created = await cdp.send('Target.createTarget', {
    url: 'about:blank',
    ...(browserContextId ? { browserContextId } : {}),
  });
  const attached = await cdp.send('Target.attachToTarget', {
    targetId: created.targetId,
    flatten: true,
  });
  const sessionId = attached.sessionId;
  await cdp.send('Runtime.enable', {}, sessionId);
  await cdp.send('Page.enable', {}, sessionId);
  await cdp.send('Page.navigate', { url }, sessionId);
  await waitForPage(cdp, sessionId);
  return { targetId: created.targetId, sessionId };
}

async function main() {
  const chrome = findChrome();
  if (!chrome) throw new Error('Chrome binary not found; set CHROME_PATH');
  const raceTabs = new Map();
  let raceUploads = 0;
  const server = http.createServer((req, res) => {
    const url = new URL(req.url, 'http://127.0.0.1');
    if (req.method === 'PUT' && url.pathname.includes('/object-bundles/replica-race/objects/race.lmb')) {
      const tab = String(req.headers['x-bounded-tab'] || 'unknown');
      raceUploads += 1;
      raceTabs.set(tab, (raceTabs.get(tab) || 0) + 1);
      setTimeout(() => {
        res.writeHead(201, { 'content-type': 'application/json' });
        res.end(JSON.stringify({
          published: true,
          repo_id: 'repo-race',
          replica: 'replica-race',
          name: 'race.lmb',
          size: 4096,
          content_sha256: '0'.repeat(64),
        }));
      }, 700);
      return;
    }
    const file = path.resolve(webRoot, `.${url.pathname}`);
    if (!file.startsWith(webRoot) || !fs.existsSync(file) || fs.statSync(file).isDirectory()) {
      res.writeHead(404);
      res.end('not found');
      return;
    }
    res.writeHead(200, { 'content-type': MIME[path.extname(file)] || 'application/octet-stream' });
    res.end(fs.readFileSync(file));
  });
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
  const port = server.address().port;
  const origin = `http://127.0.0.1:${port}`;
  const pageUrl = `${origin}/tests/bounded_storage.html`;
  const debugPort = await freePort();
  const userDir = fs.mkdtempSync(path.join(os.tmpdir(), 'loremesh-bounded-chrome-'));
  const chromeProc = spawn(chrome, [
    '--headless=new',
    '--disable-gpu',
    '--no-sandbox',
    '--no-proxy-server',
    `--user-data-dir=${userDir}`,
    `--remote-debugging-port=${debugPort}`,
    'about:blank',
  ], { stdio: ['ignore', 'ignore', 'ignore'] });

  let cdp = null;
  let passed = false;
  let profileBytes = null;
  let profileRemoved = false;
  const report = {
    schema_version: '1.0',
    kind: 'REAL',
    generated_at: new Date().toISOString(),
    origin,
    bounds: {
      quota_override_bytes: quotaOverrideBytes,
      max_quota_probe_bytes: maxProbeBytes,
      profile_limit_bytes: profileLimitBytes,
    },
  };
  try {
    const info = await waitForDebugPort(debugPort);
    cdp = await connect(info.webSocketDebuggerUrl);
    const normal = await openPage(cdp, pageUrl);

    report.isolation = {
      normal: await evaluate(cdp, normal.sessionId, 'window.__bounded.isolationPrepare()'),
    };
    const { browserContextId } = await cdp.send('Target.createBrowserContext');
    try {
      const privatePage = await openPage(cdp, pageUrl, browserContextId);
      report.isolation.private_probe = await evaluate(
        cdp,
        privatePage.sessionId,
        'window.__bounded.isolationPrivateProbe()',
      );
      await cdp.send('Target.closeTarget', { targetId: privatePage.targetId });
    } finally {
      await cdp.send('Target.disposeBrowserContext', { browserContextId });
    }
    report.isolation.after_dispose = await evaluate(
      cdp,
      normal.sessionId,
      'window.__bounded.isolationNormalCheck()',
    );
    if (report.isolation.private_probe.normal_visible
      || !report.isolation.private_probe.private_visible
      || report.isolation.after_dispose.private_visible
      || report.isolation.after_dispose.normal_text !== 'normal\n') {
      throw new Error(`private-context isolation failed: ${JSON.stringify(report.isolation)}`);
    }

    await cdp.send('Storage.overrideQuotaForOrigin', {
      origin,
      quotaSize: quotaOverrideBytes,
    }, normal.sessionId);
    report.quota = {
      cdp_usage_and_quota: await cdp.send('Storage.getUsageAndQuota', { origin }, normal.sessionId),
    };
    const quotaProbe = await evaluate(
      cdp,
      normal.sessionId,
      `window.__bounded.quotaProbe(${maxProbeBytes})`,
    );
    report.quota.result = quotaProbe;
    if (quotaProbe.failure_code !== 'STORAGE_QUOTA_EXCEEDED'
      || (quotaProbe.file_exists && quotaProbe.file_size !== 0)
      || quotaProbe.attempted_bytes > maxProbeBytes) {
      throw new Error(`bounded quota probe failed: ${JSON.stringify(quotaProbe)}`);
    }

    report.eviction = {
      prepared: await evaluate(cdp, normal.sessionId, 'window.__bounded.evictionPrepare()'),
    };
    await cdp.send('Storage.clearDataForOrigin', {
      origin,
      storageTypes: 'all',
    }, normal.sessionId);
    await cdp.send('Page.navigate', { url: pageUrl }, normal.sessionId);
    await waitForPage(cdp, normal.sessionId);
    report.eviction.after_clear = await evaluate(
      cdp,
      normal.sessionId,
      'window.__bounded.evictionCheck()',
    );
    if (!report.eviction.after_clear.metadata_absent
      || !report.eviction.after_clear.open_failed
      || report.eviction.after_clear.opfs_files !== 0
      || report.eviction.after_clear.upload_files !== 0
      || report.eviction.after_clear.queue_jobs !== 0) {
      throw new Error(`storage eviction was incomplete: ${JSON.stringify(report.eviction)}`);
    }

    report.multi_tab = {
      prepared: await evaluate(cdp, normal.sessionId, 'window.__bounded.racePrepare()'),
    };
    const secondPage = await openPage(cdp, pageUrl);
    await evaluate(
      cdp,
      normal.sessionId,
      "window.__raceA = window.__bounded.raceRun('A'); 'started'",
      false,
    );
    const uploadDeadline = Date.now() + 10000;
    while (raceUploads < 1 && Date.now() < uploadDeadline) await sleep(20);
    if (raceUploads < 1) throw new Error('first tab did not start the race upload');
    await evaluate(
      cdp,
      secondPage.sessionId,
      "window.__raceB = window.__bounded.raceRun('B'); 'started'",
      false,
    );
    report.multi_tab.tab_a = await evaluate(cdp, normal.sessionId, 'window.__raceA');
    report.multi_tab.tab_b = await evaluate(cdp, secondPage.sessionId, 'window.__raceB');
    report.multi_tab.server_uploads = raceUploads;
    report.multi_tab.uploads_by_tab = Object.fromEntries(raceTabs);
    report.multi_tab.remaining_after_both_tabs = await evaluate(
      cdp,
      normal.sessionId,
      'window.__bounded.raceRemaining()',
    );
    const uploaded = [report.multi_tab.tab_a, report.multi_tab.tab_b]
      .filter((entry) => entry.result.uploaded === 1).length;
    if (raceUploads !== 1 || uploaded !== 1 || report.multi_tab.remaining_after_both_tabs !== 0) {
      throw new Error(`multi-tab queue race failed: ${JSON.stringify(report.multi_tab)}`);
    }
    await cdp.send('Target.closeTarget', { targetId: secondPage.targetId });
    await cdp.send('Storage.clearDataForOrigin', {
      origin,
      storageTypes: 'all',
    }, normal.sessionId);
    passed = true;
    report.ok = true;
  } catch (error) {
    report.ok = false;
    report.error = {
      message: String(error?.message || error),
    };
    process.exitCode = 1;
  } finally {
    if (cdp) {
      try { cdp.ws.close(); } catch { /* ignore */ }
    }
    chromeProc.kill('SIGKILL');
    await sleep(300);
    profileBytes = directoryBytes(userDir);
    report.bounds.profile_bytes = profileBytes;
    if (profileBytes > profileLimitBytes) {
      report.ok = false;
      report.error = {
        message: `temporary Chrome profile exceeded bound: ${profileBytes} > ${profileLimitBytes}`,
      };
      process.exitCode = 1;
    }
    try {
      fs.rmSync(userDir, { recursive: true, force: true, maxRetries: 10, retryDelay: 100 });
      profileRemoved = !fs.existsSync(userDir);
    } catch {
      profileRemoved = false;
    }
    report.bounds.profile_removed = profileRemoved;
    server.close();
    if (!profileRemoved) process.exitCode = 1;
    const output = `${JSON.stringify(report, null, 2)}\n`;
    const evidenceDir = process.env.LOREMESH_BOUNDED_STORAGE_EVIDENCE_DIR;
    if (evidenceDir) {
      fs.mkdirSync(evidenceDir, { recursive: true });
      fs.writeFileSync(path.join(evidenceDir, 'bounded-storage-result.json'), output);
    }
    if (passed) console.log(output.trim());
    else console.error(output.trim());
  }
}

await main();
