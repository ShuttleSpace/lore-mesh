import { execFileSync, spawn } from 'node:child_process';
import fs from 'node:fs';
import http from 'node:http';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const repoRoot = path.resolve(here, '..', '..', '..');
const webRoot = path.join(repoRoot, 'bindings', 'web');
const evidenceDir = process.env.LOREMESH_ORBSTACK_EVIDENCE_DIR
  || path.join(repoRoot, 'docs', 'phase-5', 'evidence', 'P5-10-WEB-REAL-BROWSER-GATEWAY');
fs.mkdirSync(evidenceDir, { recursive: true });

const logLines = [];
function log(message) {
  const line = `[orbstack-web] ${message}`;
  logLines.push(line);
  console.log(line);
}

function run(command, args, options = {}) {
  return execFileSync(command, args, {
    encoding: 'utf8',
    stdio: ['ignore', 'pipe', 'pipe'],
    ...options,
  }).trim();
}

function tryRun(command, args, options = {}) {
  try {
    return { ok: true, stdout: run(command, args, options) };
  } catch (error) {
    return {
      ok: false,
      stdout: String(error.stdout || ''),
      stderr: String(error.stderr || ''),
      message: String(error.message || error),
    };
  }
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

async function waitForHttp(url, timeoutMs = 30000) {
  const started = Date.now();
  let lastError = '';
  while (Date.now() - started < timeoutMs) {
    const result = tryRun('curl', ['--noproxy', '*', '-fsS', url]);
    if (result.ok) return result.stdout;
    lastError = result.stderr || result.message;
    await sleep(200);
  }
  throw new Error(`HTTP health check failed for ${url}: ${lastError}`);
}

async function waitForJson(url, timeoutMs = 15000) {
  const started = Date.now();
  while (Date.now() - started < timeoutMs) {
    try {
      const response = await fetch(url);
      if (response.ok) return await response.json();
    } catch {
      // retry
    }
    await sleep(100);
  }
  throw new Error(`JSON endpoint did not become ready: ${url}`);
}

function findChrome() {
  return [
    process.env.CHROME_PATH,
    '/Applications/Google Chrome.app/Contents/MacOS/Google Chrome',
    '/usr/bin/google-chrome',
    '/usr/bin/chromium',
  ].filter(Boolean).find((candidate) => fs.existsSync(candidate));
}

function sanitize(text, secrets = []) {
  let value = String(text || '');
  for (const secret of secrets) {
    if (secret) value = value.split(secret).join('[redacted]');
  }
  return value.replace(/https?:\/\/[^\s"'<>]+\?[^\s"'<>]*/g, '[redacted-url]');
}

function startResultCollector(port) {
  const results = new Map();
  const progress = new Map();
  const server = http.createServer((req, res) => {
    if (req.method !== 'POST' || req.url !== '/result') {
      res.writeHead(404);
      res.end('not found');
      return;
    }
    const chunks = [];
    req.on('data', (chunk) => chunks.push(chunk));
    req.on('end', () => {
      try {
        const body = JSON.parse(Buffer.concat(chunks).toString('utf8'));
        const key = body.replica_id || 'unknown';
        if (body.progress) {
          progress.set(key, body);
          log(`${key}: ${body.stage}`);
        } else {
          results.set(key, body);
        }
        res.writeHead(204);
        res.end();
      } catch {
        res.writeHead(400);
        res.end('invalid json');
      }
    });
  });
  return new Promise((resolve, reject) => {
    server.on('error', reject);
    server.listen(port, '127.0.0.1', () => resolve({ server, results, progress }));
  });
}

async function waitForResult(results, replicaId, timeoutMs) {
  const started = Date.now();
  while (Date.now() - started < timeoutMs) {
    if (results.has(replicaId)) return results.get(replicaId);
    await sleep(200);
  }
  throw new Error(`browser result timeout for ${replicaId}`);
}

async function sendCdp(ws, id, method, params = {}) {
  return new Promise((resolve, reject) => {
    const onMessage = (event) => {
      const message = JSON.parse(event.data);
      if (message.id !== id) return;
      ws.removeEventListener('message', onMessage);
      if (message.error) reject(new Error(JSON.stringify(message.error)));
      else resolve(message.result);
    };
    ws.addEventListener('message', onMessage);
    ws.send(JSON.stringify({ id, method, params }));
  });
}

async function runChrome(pageUrl, replicaId, results, timeoutMs) {
  const chrome = findChrome();
  if (!chrome) throw new Error('Chrome binary not found');
  const debugPort = await freePort();
  const userDir = fs.mkdtempSync(path.join(os.tmpdir(), 'loremesh-orbstack-chrome-'));
  const stderrPath = path.join(evidenceDir, 'chrome-process.log');
  const stderr = fs.openSync(stderrPath, 'w');
  const proc = spawn(chrome, [
    '--headless=new',
    '--disable-gpu',
    '--no-sandbox',
    '--disable-background-networking',
    '--proxy-bypass-list=*.orb.local,localhost,127.0.0.1',
    `--user-data-dir=${userDir}`,
    `--remote-debugging-port=${debugPort}`,
    'about:blank',
  ], { stdio: ['ignore', 'ignore', stderr] });
  let ws;
  try {
    const info = await waitForJson(`http://127.0.0.1:${debugPort}/json/version`);
    ws = new WebSocket(info.webSocketDebuggerUrl);
    await new Promise((resolve, reject) => {
      ws.addEventListener('open', resolve, { once: true });
      ws.addEventListener('error', reject, { once: true });
    });
    await sendCdp(ws, 1, 'Target.createTarget', { url: pageUrl });
    return await waitForResult(results, replicaId, timeoutMs);
  } finally {
    if (ws) {
      try { ws.close(); } catch { /* ignore */ }
    }
    proc.kill('SIGKILL');
    fs.closeSync(stderr);
    try {
      fs.rmSync(userDir, { recursive: true, force: true, maxRetries: 10, retryDelay: 100 });
    } catch {
      // Best-effort temp cleanup.
    }
  }
}

async function webdriver(port, method, route, body) {
  const response = await fetch(`http://127.0.0.1:${port}${route}`, {
    method,
    headers: body ? { 'content-type': 'application/json' } : undefined,
    body: body ? JSON.stringify(body) : undefined,
  });
  const text = await response.text();
  let json = null;
  try { json = JSON.parse(text); } catch { /* keep raw */ }
  return {
    status: response.status,
    ok: response.ok && json?.value?.error !== undefined ? false : response.ok,
    json,
    text,
  };
}

async function runFirefox(pageUrl, replicaId, results, timeoutMs) {
  const geckodriver = process.env.GECKODRIVER || '/opt/homebrew/bin/geckodriver';
  if (!fs.existsSync(geckodriver)) throw new Error('geckodriver not found');
  const port = await freePort();
  const proc = spawn(geckodriver, ['--host', '127.0.0.1', '--port', String(port)], {
    stdio: ['ignore', 'ignore', 'ignore'],
  });
  let sessionId = null;
  try {
    await waitForJson(`http://127.0.0.1:${port}/status`);
    const created = await webdriver(port, 'POST', '/session', {
      capabilities: {
        alwaysMatch: {
          browserName: 'firefox',
          acceptInsecureCerts: false,
          'moz:firefoxOptions': {
            args: ['-headless'],
            prefs: {
              'security.enterprise_roots.enabled': true,
              'network.proxy.type': 0,
            },
          },
        },
      },
    });
    if (!created.ok) throw new Error(`Firefox session failed: ${created.text.slice(0, 500)}`);
    sessionId = created.json.value.sessionId;
    const navigated = await webdriver(port, 'POST', `/session/${sessionId}/url`, { url: pageUrl });
    if (!navigated.ok) throw new Error(`Firefox navigation failed: ${navigated.text.slice(0, 500)}`);
    return await waitForResult(results, replicaId, timeoutMs);
  } finally {
    if (sessionId) await webdriver(port, 'DELETE', `/session/${sessionId}`).catch(() => {});
    proc.kill('SIGKILL');
  }
}

async function runSafari(pageUrl, replicaId, results, timeoutMs, secrets) {
  const port = await freePort();
  const driver = spawn('/usr/bin/safaridriver', ['-p', String(port)], {
    stdio: ['ignore', 'ignore', 'ignore'],
  });
  let sessionId = null;
  let driverError = null;
  let driverNavigated = false;
  try {
    await waitForJson(`http://127.0.0.1:${port}/status`, 5000);
    const created = await webdriver(port, 'POST', '/session', {
      capabilities: {
        alwaysMatch: {
          browserName: 'safari',
          acceptInsecureCerts: false,
        },
      },
    });
    if (!created.ok) {
      driverError = sanitize(created.text, secrets).slice(0, 800);
      throw new Error('SafariDriver session unavailable');
    }
    sessionId = created.json.value.sessionId;
    const navigated = await webdriver(port, 'POST', `/session/${sessionId}/url`, { url: pageUrl });
    if (!navigated.ok) {
      driverError = sanitize(navigated.text, secrets).slice(0, 800);
      throw new Error('SafariDriver navigation failed');
    }
    driverNavigated = true;
    const result = await waitForResult(results, replicaId, timeoutMs);
    return { ...result, safari_driver: true };
  } catch (error) {
    if (sessionId) await webdriver(port, 'DELETE', `/session/${sessionId}`).catch(() => {});
    if (driverNavigated) throw error;
    if (driverError) log(`SafariDriver unavailable (${driverError}); opening real Safari directly`);
    const opened = tryRun('open', ['-a', 'Safari', pageUrl]);
    if (!opened.ok) throw new Error(`Safari could not be opened: ${sanitize(opened.stderr, secrets)}`);
    const result = await waitForResult(results, replicaId, timeoutMs);
    return { ...result, safari_driver: false, safari_driver_error: driverError };
  } finally {
    if (sessionId) await webdriver(port, 'DELETE', `/session/${sessionId}`).catch(() => {});
    driver.kill('SIGKILL');
  }
}

function readRustfsCredentials() {
  const envText = run('docker', [
    'inspect',
    '-f',
    '{{range .Config.Env}}{{println .}}{{end}}',
    'loremesh-rustfs',
  ]);
  const env = new Map();
  for (const line of envText.split('\n')) {
    const index = line.indexOf('=');
    if (index > 0) env.set(line.slice(0, index), line.slice(index + 1));
  }
  const access = env.get('RUSTFS_ACCESS_KEY') || 'test-access-key-id';
  const secret = env.get('RUSTFS_SECRET_KEY') || 'test-secret-access-key';
  return { access, secret };
}

async function main() {
  const startedAt = new Date().toISOString();
  const stamp = Date.now();
  const tempDir = fs.mkdtempSync(path.join(os.tmpdir(), 'loremesh-orbstack-web-'));
  const stateDir = path.join(tempDir, 'server-state');
  const webNginxDir = path.join(tempDir, 'web-nginx-conf');
  const serverNginxDir = path.join(tempDir, 'server-nginx-conf');
  fs.mkdirSync(stateDir, { recursive: true });
  fs.mkdirSync(webNginxDir, { recursive: true });
  fs.mkdirSync(serverNginxDir, { recursive: true });

  const containersStarted = new Set();
  let serverProc = null;
  let collector = null;
  let chromeUserDir = null;
  const allResults = {};
  const loServerPort = await freePort();
  const resultPort = await freePort();
  const adminTokenSecrets = [];

  try {
    const rustfsStatus = run('docker', [
      'inspect',
      '-f',
      '{{.State.Status}}',
      'loremesh-rustfs',
    ]);
    if (rustfsStatus !== 'running') throw new Error('loremesh-rustfs container must be running');
    const existing = run('docker', ['ps', '-a', '--format', '{{.Names}}'])
      .split('\n')
      .filter((name) => name === 'loremesh-web' || name === 'loremesh-server');
    if (existing.length > 0) {
      throw new Error(`OrbStack container names already in use: ${existing.join(', ')}`);
    }
    const credentials = readRustfsCredentials();
    const loServerBin = process.env.LORE_MESH_LO_SERVER
      || path.join(repoRoot, 'target', 'debug', 'lo-server');
    if (!fs.existsSync(loServerBin)) throw new Error(`lo-server binary not found: ${loServerBin}`);

    collector = await startResultCollector(resultPort);
    const loServerLog = path.join(evidenceDir, 'lo-server.log');
    const loLogFd = fs.openSync(loServerLog, 'w');
    serverProc = spawn(loServerBin, [
      'serve',
      '--state-dir', stateDir,
      '--bind', `127.0.0.1:${loServerPort}`,
      '--cors-origin', 'https://loremesh-web.orb.local',
      '--objectstore-target', `s3://lore-mesh-test/p5-10-orbstack-${stamp}`,
      '--objectstore-provider', 'compatible',
      '--objectstore-region', 'us-east-1',
      '--objectstore-endpoint', 'http://127.0.0.1:19000',
      '--objectstore-presign-endpoint', 'https://loremesh-rustfs.orb.local',
      '--objectstore-path-style',
    ], {
      env: {
        ...process.env,
        LORE_MESH_AWS_ACCESS_KEY_ID: credentials.access,
        LORE_MESH_AWS_SECRET_ACCESS_KEY: credentials.secret,
      },
      stdio: ['ignore', loLogFd, loLogFd],
    });
    fs.closeSync(loLogFd);
    await waitForHttp(`http://127.0.0.1:${loServerPort}/health`);

    const adminToken = fs.readFileSync(path.join(stateDir, 'admin.token'), 'utf8').trim();
    adminTokenSecrets.push(adminToken);
    const createdRepo = await fetch(`http://127.0.0.1:${loServerPort}/v1/repositories`, {
      method: 'POST',
      headers: {
        Authorization: `Bearer ${adminToken}`,
        'content-type': 'application/json',
      },
      body: JSON.stringify({ name: `orbstack-web-${stamp}` }),
    });
    const repoJson = await createdRepo.json();
    if (!createdRepo.ok) {
      throw new Error(`repository creation failed: ${sanitize(JSON.stringify(repoJson), [adminToken])}`);
    }
    const repoId = repoJson.repo_id;

    const webTemplate = fs.readFileSync(
      path.join(here, 'orbstack', 'web.nginx.conf.template'),
      'utf8',
    );
    fs.writeFileSync(
      path.join(webNginxDir, 'web.conf'),
      webTemplate.replaceAll('__RESULT_PORT__', String(resultPort)),
    );
    const serverTemplate = fs.readFileSync(
      path.join(here, 'orbstack', 'server.nginx.conf.template'),
      'utf8',
    );
    fs.writeFileSync(
      path.join(serverNginxDir, 'server.conf'),
      serverTemplate.replaceAll('__LO_SERVER_PORT__', String(loServerPort)),
    );

    run('docker', [
      'run', '-d',
      '--name', 'loremesh-web',
      '--label', 'loremesh.web.e2e=true',
      '--add-host', 'host.docker.internal:host-gateway',
      '-v', `${webRoot}:/usr/share/nginx/html:ro`,
      '-v', `${webNginxDir}:/etc/nginx/conf.d:ro`,
      'nginx:alpine',
    ]);
    containersStarted.add('loremesh-web');
    run('docker', [
      'run', '-d',
      '--name', 'loremesh-server',
      '--label', 'loremesh.web.e2e=true',
      '--add-host', 'host.docker.internal:host-gateway',
      '-v', `${serverNginxDir}:/etc/nginx/conf.d:ro`,
      'nginx:alpine',
    ]);
    containersStarted.add('loremesh-server');

    await waitForHttp('https://loremesh-web.orb.local/tests/orbstack.html');
    await waitForHttp('https://loremesh-server.orb.local/health');
    const topology = [
      'OrbStack web E2E topology',
      `web: https://loremesh-web.orb.local`,
      `server proxy: https://loremesh-server.orb.local`,
      `object store: https://loremesh-rustfs.orb.local`,
      `lo-server loopback port: ${loServerPort}`,
      `result collector port: ${resultPort}`,
      `repository id: ${repoId}`,
      '',
      run('docker', ['ps', '--filter', 'label=loremesh.web.e2e=true', '--format', '{{.Names}}\\t{{.Image}}\\t{{.Status}}']),
    ].join('\n');
    fs.writeFileSync(path.join(evidenceDir, 'orbstack-topology.log'), `${topology}\n`);
    log('containers healthy; running real browsers');

    const pageUrl = (replicaId) => {
      const fragment = new URLSearchParams({
        server: 'https://loremesh-server.orb.local',
        repo: repoId,
        replica: replicaId,
        rustfs: 'https://loremesh-rustfs.orb.local',
        token: adminToken,
      }).toString();
      return `https://loremesh-web.orb.local/tests/orbstack.html#${fragment}`;
    };

    const timeoutMs = Number(process.env.LOREMESH_ORBSTACK_BROWSER_TIMEOUT_MS || 180000);

    const runners = [
      ['chrome', runChrome],
      ['firefox', runFirefox],
      ['safari', runSafari],
    ];
    const selected = process.env.LOREMESH_ORBSTACK_BROWSERS
      ? new Set(process.env.LOREMESH_ORBSTACK_BROWSERS.split(',').map((name) => name.trim()))
      : null;
    for (const [name, runner] of runners.filter(([name]) => !selected || selected.has(name))) {
      const replicaId = `${name}-${stamp}`;
      try {
        log(`starting ${name}`);
        const result = name === 'safari'
          ? await runner(pageUrl(replicaId), replicaId, collector.results, timeoutMs, adminTokenSecrets)
          : await runner(pageUrl(replicaId), replicaId, collector.results, timeoutMs);
        allResults[name] = result;
        fs.writeFileSync(
          path.join(evidenceDir, `${name}-result.json`),
          `${JSON.stringify(result, null, 2)}\n`,
        );
        log(`${name}: ${result.ok ? 'PASS' : `FAIL ${result.error?.code || ''}`}`);
      } catch (error) {
        const failure = {
          ok: false,
          replica_id: replicaId,
          harness_error: sanitize(error?.message || error, adminTokenSecrets),
        };
        allResults[name] = failure;
        fs.writeFileSync(
          path.join(evidenceDir, `${name}-result.json`),
          `${JSON.stringify(failure, null, 2)}\n`,
        );
        log(`${name}: FAIL ${failure.harness_error}`);
      }
    }

    const summary = {
      generated_at: new Date().toISOString(),
      started_at: startedAt,
      repo_id: repoId,
      browsers: Object.fromEntries(Object.entries(allResults).map(([name, result]) => [
        name,
        {
          ok: Boolean(result.ok),
          user_agent: result.user_agent || null,
          result_file: `${name}-result.json`,
        },
      ])),
    };
    fs.writeFileSync(
      path.join(evidenceDir, 'browser-results.json'),
      `${JSON.stringify(summary, null, 2)}\n`,
    );
    const failed = Object.entries(allResults).filter(([, result]) => !result.ok).map(([name]) => name);
    if (failed.length > 0) throw new Error(`browser scenarios failed: ${failed.join(', ')}`);
    log('all browser scenarios passed');
  } finally {
    if (serverProc) {
      serverProc.kill('SIGTERM');
      await sleep(500);
      if (serverProc.exitCode === null) serverProc.kill('SIGKILL');
    }
    for (const name of containersStarted) {
      tryRun('docker', ['rm', '-f', name]);
    }
    if (collector) {
      await new Promise((resolve) => collector.server.close(resolve));
    }
    try {
      fs.rmSync(tempDir, { recursive: true, force: true });
    } catch {
      // Best-effort temp cleanup.
    }
    fs.writeFileSync(
      path.join(evidenceDir, 'run.log'),
      `${logLines.join('\n')}\n`,
    );
  }
}

main().catch((error) => {
  const message = `[orbstack-web] FAIL ${sanitize(error?.message || error)}`;
  logLines.push(message);
  console.error(message);
  fs.writeFileSync(
    path.join(evidenceDir, 'run.log'),
    `${logLines.join('\n')}\n`,
  );
  process.exitCode = 1;
});
