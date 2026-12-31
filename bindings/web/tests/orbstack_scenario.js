import {
  BackgroundUploadQueue,
  LocalRepo,
  LoServerClient,
  OpfsStore,
  writeWritableAtomically,
} from '../src/index.js';

const output = document.getElementById('out');
const params = new URLSearchParams(location.hash.slice(1));
const serverBaseUrl = params.get('server');
const token = params.get('token');
const repoId = params.get('repo');
const replicaId = params.get('replica');
const rustfsOrigin = params.get('rustfs');

function clientError(code, message) {
  const error = new Error(message);
  error.code = code;
  return error;
}

function assert(condition, message) {
  if (!condition) throw clientError('ASSERTION_FAILED', message);
}

function withTimeout(promise, ms, fallback) {
  return Promise.race([
    promise,
    new Promise((resolve) => setTimeout(() => resolve(fallback), ms)),
  ]);
}

async function waitFor(predicate, timeoutMs, description, intervalMs = 100) {
  const started = performance.now();
  while (performance.now() - started < timeoutMs) {
    if (await predicate()) return true;
    await new Promise((resolve) => setTimeout(resolve, intervalMs));
  }
  throw clientError('TIMEOUT', `timed out waiting for ${description}`);
}

async function sha256Hex(bytes) {
  const digest = await crypto.subtle.digest('SHA-256', bytes);
  return Array.from(new Uint8Array(digest), (byte) => byte.toString(16).padStart(2, '0')).join('');
}

function sanitize(text) {
  let value = String(text || '').slice(0, 1200);
  if (token) value = value.split(token).join('[redacted]');
  return value.replace(/https?:\/\/[^\s"'<>]+\?[^\s"'<>]*/g, '[redacted-url]');
}

async function progress(stage, details = {}) {
  try {
    await fetch('/__result', {
      method: 'POST',
      headers: { 'content-type': 'application/json' },
      body: JSON.stringify({
        progress: true,
        replica_id: replicaId,
        stage,
        ...details,
      }),
    });
  } catch {
    // Progress reporting is best-effort and must not fail the scenario.
  }
}

function rawQueueRows(dbName) {
  return new Promise((resolve, reject) => {
    const request = indexedDB.open(dbName, 2);
    request.onupgradeneeded = () => {
      if (!request.result.objectStoreNames.contains('jobs')) {
        request.result.createObjectStore('jobs', { keyPath: 'id' });
      }
      if (!request.result.objectStoreNames.contains('meta')) {
        request.result.createObjectStore('meta', { keyPath: 'key' });
      }
    };
    request.onsuccess = () => {
      const db = request.result;
      const tx = db.transaction('jobs', 'readonly');
      const getAll = tx.objectStore('jobs').getAll();
      getAll.onsuccess = () => {
        db.close();
        resolve(getAll.result || []);
      };
      getAll.onerror = () => {
        db.close();
        reject(getAll.error || new Error('raw queue read failed'));
      };
    };
    request.onerror = () => reject(request.error || new Error('raw queue open failed'));
  });
}

function setQueueJobNotBefore(dbName, id, nextAttemptAt) {
  return new Promise((resolve, reject) => {
    const request = indexedDB.open(dbName, 2);
    request.onsuccess = () => {
      const db = request.result;
      const tx = db.transaction('jobs', 'readwrite');
      const store = tx.objectStore('jobs');
      const get = store.get(id);
      get.onsuccess = () => {
        if (!get.result) return;
        const job = { ...get.result, next_attempt_at: nextAttemptAt };
        store.put(job);
      };
      tx.oncomplete = () => {
        db.close();
        resolve();
      };
      tx.onerror = () => {
        db.close();
        reject(tx.error || new Error('queue job update failed'));
      };
    };
    request.onerror = () => reject(request.error || new Error('queue open failed'));
  });
}

function deleteDatabase(name) {
  return new Promise((resolve) => {
    const request = indexedDB.deleteDatabase(name);
    request.onsuccess = () => resolve();
    request.onerror = () => resolve();
    request.onblocked = () => resolve();
  });
}

function waitForSseEvent(client, predicate, action, { since = 0, lastEventId = null } = {}) {
  const controller = new AbortController();
  const seen = [];
  const done = (async () => {
    for await (const event of client.events({
      since,
      lastEventId,
      signal: controller.signal,
      reconnect: true,
      retryDelayMs: 50,
    })) {
      seen.push({
        id: event.id,
        event: event.event,
        seq: event.json?.seq ?? null,
        event_type: event.json?.event_type ?? null,
        payload_name: event.json?.payload?.name ?? null,
      });
      if (predicate(event)) {
        controller.abort();
        return event;
      }
    }
    return null;
  })();
  return {
    seen,
    async trigger() {
      await action();
      try {
        return await done;
      } catch (error) {
        if (error?.name === 'AbortError') return null;
        throw error;
      }
    },
  };
}

async function run() {
  assert(serverBaseUrl && token && repoId && replicaId && rustfsOrigin, 'missing test configuration');
  await progress('started');
  const started = performance.now();
  const client = new LoServerClient({ baseUrl: serverBaseUrl, token });
  const localCaps = await LocalRepo.capabilities();
  assert(localCaps.objectStoreGateway, 'gateway capability missing');
  assert(localCaps.bucketLatestDiscovery, 'latest discovery capability missing');
  assert(localCaps.presignedUrlRefresh, 'presigned refresh capability missing');
  const backgroundSyncAvailable = (
    'SyncManager' in globalThis
    || (typeof ServiceWorkerRegistration !== 'undefined'
      && 'sync' in ServiceWorkerRegistration.prototype)
  ) && Boolean(navigator.serviceWorker?.register);
  assert(
    localCaps.backgroundUpload === (backgroundSyncAvailable
      ? 'service-worker-background-sync-or-indexeddb-queue'
      : 'indexeddb-queue-page-open'),
    'background queue capability missing',
  );
  assert(
    localCaps.backgroundUploadRequiresOpenPage === !backgroundSyncAvailable,
    'background sync capability is stale',
  );
  assert(localCaps.multipartUpload && localCaps.streamingExport && localCaps.resumableUpload, 'multipart capability missing');
  assert(localCaps.crossReplicaLatest && localCaps.mutableRepositoryIndex && localCaps.repositoryIndexLease, 'index capability missing');
  assert(localCaps.storageUsage === 'opfs-indexeddb-logical-bytes', 'storage usage capability missing');
  await progress('local-capabilities-ok');

  const persistSupported = typeof navigator.storage?.persist === 'function';
  const persistRaw = persistSupported
    ? await withTimeout(navigator.storage.persist(), 2000, 'timeout')
    : 'unsupported';
  const persisted = {
    supported: persistSupported,
    outcome: persistRaw === true
      ? 'granted'
      : persistRaw === false
        ? 'denied'
        : persistRaw === 'timeout'
          ? 'timeout'
          : 'unsupported',
  };
  await progress('persist-checked', { persisted: persisted.outcome });
  const estimateBefore = typeof navigator.storage?.estimate === 'function'
    ? await withTimeout(navigator.storage.estimate(), 5000, null)
    : null;

  let quotaAborted = false;
  let quotaClosed = false;
  const quotaCause = new Error('simulated quota');
  quotaCause.name = 'QuotaExceededError';
  let quotaError = null;
  try {
    await writeWritableAtomically({
      async truncate() {},
      async write() { throw quotaCause; },
      async abort() { quotaAborted = true; },
      async close() { quotaClosed = true; },
    }, new Uint8Array([1, 2, 3]));
  } catch (error) {
    quotaError = error;
  }
  assert(quotaError?.code === 'STORAGE_QUOTA_EXCEEDED', 'quota error was not normalized');
  assert(quotaAborted && !quotaClosed, 'failed OPFS write was not aborted');

  const queueQuotaCause = new Error('simulated IndexedDB quota');
  queueQuotaCause.name = 'QuotaExceededError';
  const quotaIndexedDB = {
    open() {
      const request = {};
      setTimeout(() => {
        const tx = {
          error: null,
          objectStore() {
            return {
              get() {
                const read = {};
                setTimeout(() => read.onsuccess?.(), 0);
                return read;
              },
              put() {
                setTimeout(() => {
                  tx.error = queueQuotaCause;
                  tx.onerror?.();
                }, 0);
              },
            };
          },
        };
        request.result = {
          objectStoreNames: { contains: () => true },
          transaction: () => tx,
          close() {},
        };
        request.onsuccess?.();
      }, 0);
      return request;
    },
  };
  const quotaClient = new LoServerClient({
    baseUrl: serverBaseUrl,
    token,
    fetchImpl: async () => {
      throw new Error('quota simulation must not make a network request');
    },
  });
  const uploadRoot = await OpfsStore.openUploads();
  const stagedBeforeQuota = (await uploadRoot.listFiles()).length;
  const quotaQueue = await BackgroundUploadQueue.open(quotaClient, {
    indexedDB: quotaIndexedDB,
    autoStart: false,
    dbName: 'ignored-by-fake-indexeddb',
  });
  let indexedDbQuotaCode = null;
  try {
    await quotaQueue.enqueue({
      repoId,
      replicaId,
      name: 'quota.lmb',
      bytes: new Uint8Array([1]),
      transport: 'gateway',
    });
  } catch (error) {
    indexedDbQuotaCode = error?.code || null;
  }
  const stagedAfterQuota = (await uploadRoot.listFiles()).length;
  quotaQueue.close();
  assert(
    indexedDbQuotaCode === 'STORAGE_QUOTA_EXCEEDED',
    `IndexedDB quota error was not normalized: ${indexedDbQuotaCode}`,
  );
  assert(
    stagedAfterQuota === stagedBeforeQuota,
    'IndexedDB quota failure leaked a staged upload file',
  );
  await progress('capabilities-and-quota-ok');

  const repoName = `orbstack-${replicaId}`;
  const peerName = `orbstack-peer-${replicaId}`;
  await LocalRepo.remove(repoName);
  await LocalRepo.remove(peerName);
  const repo = await LocalRepo.create(repoName, {
    repoId,
    author: `browser-${replicaId}`,
  });
  await repo.writeFile('hello.txt', 'hello from orbstack\n');
  await repo.writeFile('nested/data.txt', 'nested\n');
  await repo.stageAll();
  await repo.commit('orbstack base', { timestamp: 1700100000 });
  assert((await repo.verify()).ok, 'initial repository verify failed');
  await progress('repo-seeded');

  const gatewayCaps = await client.capabilities(repoId);
  assert(gatewayCaps.configured === true, 'Lo Server gateway is not configured');
  assert(gatewayCaps.multi_repository === true, 'gateway is not multi-repository');
  let cookieSession = {
    supported: false,
    credential: null,
    gateway_authorized: false,
    error_code: null,
  };
  try {
    const session = await client.createBrowserSession();
    if (session?.credential === 'cookie') {
      const sessionClient = client.asSessionClient();
      const currentSession = await sessionClient.currentBrowserSession();
      const sessionCaps = await sessionClient.capabilities(repoId);
      cookieSession = {
        supported: currentSession?.credential === 'cookie' && sessionCaps?.configured === true,
        credential: currentSession?.credential || null,
        gateway_authorized: sessionCaps?.configured === true,
        error_code: null,
      };
    }
  } catch (error) {
    cookieSession = {
      ...cookieSession,
      error_code: error?.code || error?.name || 'ERROR',
    };
  }
  await progress('cookie-session-checked', {
    supported: cookieSession.supported,
    credential: cookieSession.credential,
  });

  const gatewayUpload = await repo.publishToServer(client, {
    replicaId,
    name: 'gateway.lmb',
    transport: 'gateway',
  });
  const presignedUpload = await repo.publishToServer(client, {
    replicaId,
    name: 'presigned.lmb',
    transport: 'presigned',
  });
  assert(gatewayUpload.uploaded && presignedUpload.uploaded, 'bundle upload failed');
  await progress('gateway-and-presigned-uploaded');

  const multipartPayload = new Uint8Array(180 * 1024);
  for (let index = 0; index < multipartPayload.length; index += 1) {
    multipartPayload[index] = (index * 31 + 7) & 0xff;
  }
  await repo.writeFile('multipart.bin', multipartPayload);
  await repo.stage('multipart.bin');
  await repo.commit('multipart payload', { timestamp: 1700100005 });
  const multipartUpload = await repo.publishToServer(client, {
    replicaId,
    name: 'multipart.lmb',
    transport: 'multipart',
    partSize: 64 * 1024,
    chunkSize: 32 * 1024,
  });
  assert(multipartUpload.server?.completed === true, 'multipart upload did not complete');
  assert(multipartUpload.server.parts.length >= 3, 'multipart upload did not exercise multiple parts');
  const repeatedComplete = await client.completeMultipartUpload(
    repoId,
    replicaId,
    multipartUpload.server.upload_id,
    {
      name: 'multipart.lmb',
      contentSha256: multipartUpload.sha256,
      parts: multipartUpload.server.parts,
    },
  );
  assert(
    repeatedComplete.completed === true,
    `repeated multipart completion was neither accepted nor reconciled: ${JSON.stringify(repeatedComplete)}`,
  );
  const multipartIndex = await client.repositoryIndex(repoId);
  assert(
    multipartIndex.index?.replicas?.[replicaId]?.name === 'multipart.lmb',
    'multipart completion did not update the repository index',
  );
  await progress('multipart-and-index-ok');

  const listed = await client.listBundles(repoId, replicaId);
  const listedNames = (listed.items || []).map((item) => item.name);
  assert(listedNames.includes('gateway.lmb'), 'gateway.lmb missing from bucket listing');
  assert(listedNames.includes('presigned.lmb'), 'presigned.lmb missing from bucket listing');

  await repo.writeFile('latest.txt', 'latest marker\n');
  await repo.stage('latest.txt');
  await repo.commit('latest marker', { timestamp: 1700100010 });
  const latestUpload = await repo.publishToServer(client, {
    replicaId,
    name: 'latest.lmb',
    transport: 'gateway',
  });
  const latest = await client.latestBundle(repoId, replicaId);
  assert(latest?.object?.name === 'latest.lmb', `latest discovery returned ${latest?.object?.name}`);
  assert(latest.url.startsWith(`${rustfsOrigin}/`), 'latest presigned URL did not use public endpoint');
  const downloaded = await client.downloadBundleViaPresign(repoId, replicaId, 'latest.lmb', {
    initialPresigned: latest,
  });
  const expectedBytes = await repo.exportBundle();
  assert(await sha256Hex(downloaded.bytes) === await sha256Hex(expectedBytes), 'presigned download hash mismatch');

  let refreshPresignCalls = 0;
  let expiredAuthFailures = 0;
  const refreshFetch = async (url, init) => {
    const response = await fetch(url, init);
    const parsed = new URL(url);
    if (init.method === 'POST' && parsed.origin === serverBaseUrl && parsed.pathname.endsWith('/presign')) {
      refreshPresignCalls += 1;
    }
    if (init.method === 'GET' && parsed.origin === rustfsOrigin
      && (response.status === 401 || response.status === 403)) {
      expiredAuthFailures += 1;
    }
    return response;
  };
  const refreshClient = new LoServerClient({
    baseUrl: serverBaseUrl,
    token,
    fetchImpl: refreshFetch,
  });
  const shortLived = await refreshClient.presign({
    repoId,
    replicaId,
    method: 'GET',
    name: 'latest.lmb',
    expiresSeconds: 1,
  });
  assert(shortLived.expires_in === 1, `short-lived presign was ${shortLived.expires_in}s`);
  await new Promise((resolve) => setTimeout(resolve, 1600));
  const refreshedDownload = await refreshClient.downloadBundleViaPresign(
    repoId,
    replicaId,
    'latest.lmb',
    { initialPresigned: shortLived, expiresSeconds: 60 },
  );
  assert(expiredAuthFailures >= 1, 'expired presigned GET did not fail authorization first');
  assert(refreshPresignCalls >= 2, 'presigned URL was not refreshed after authorization failure');
  assert(
    await sha256Hex(refreshedDownload.bytes) === await sha256Hex(expectedBytes),
    'refreshed presigned download hash mismatch',
  );
  const secondReplicaId = `${replicaId}-second`;
  await new Promise((resolve) => setTimeout(resolve, 20));
  await repo.publishToServer(client, {
    replicaId: secondReplicaId,
    name: 'latest-second.lmb',
    transport: 'gateway',
  });
  const crossReplicaLatest = await client.repositoryLatest(repoId);
  assert(
    crossReplicaLatest?.replica === secondReplicaId && crossReplicaLatest?.object?.name === 'latest-second.lmb',
    `cross-replica latest returned ${crossReplicaLatest?.replica}/${crossReplicaLatest?.object?.name}`,
  );
  const leaseOwner = `lease-${replicaId}`;
  const acquiredLease = await client.acquireIndexLease(repoId, leaseOwner, 30000);
  assert(acquiredLease.lease?.owner === leaseOwner, 'index lease was not acquired');
  const renewedLease = await client.renewIndexLease(repoId, acquiredLease, 30000);
  assert(renewedLease.lease?.fencing_token === acquiredLease.lease.fencing_token, 'lease renewal changed fencing token');
  let leaseContention = null;
  try {
    await client.acquireIndexLease(repoId, `${leaseOwner}-contender`, 30000);
  } catch (error) {
    leaseContention = error.code || error.name;
  }
  assert(leaseContention === 'OBJECTSTORE_LEASE_UNAVAILABLE', `lease contention was not rejected: ${leaseContention}`);
  const releasedLease = await client.releaseIndexLease(repoId, renewedLease);
  assert(releasedLease.lease?.released === true, 'index lease was not released');
  await progress('latest-and-download-ok');

  const peer = await LocalRepo.importFromServer(client, {
    repoId,
    replicaId,
    name: peerName,
    author: 'server-peer',
  });
  assert(peer, 'importFromServer returned no peer');
  const peerLatest = await peer.readText('latest.txt');
  assert(
    peerLatest === 'latest marker\n',
    `imported peer content mismatch: ${JSON.stringify(peerLatest)}`,
  );
  assert((await peer.verify()).ok, 'imported peer verify failed');
  await progress('peer-imported');

  await repo.writeFile('origin.txt', 'origin change\n');
  await repo.stage('origin.txt');
  await repo.commit('origin change', { timestamp: 1700100020 });
  await repo.publishToServer(client, {
    replicaId,
    name: 'origin.lmb',
    transport: 'presigned',
  });
  await peer.writeFile('peer.txt', 'peer change\n');
  await peer.stage('peer.txt');
  await peer.commit('peer change', { timestamp: 1700100030 });
  const synced = await peer.syncFromServer(client, {
    replicaId,
    timestamp: 1700100040,
  });
  assert(synced.status === 'merged', `server sync status was ${synced.status}`);
  assert(await peer.readText('origin.txt') === 'origin change\n', 'server sync lost origin file');
  assert(await peer.readText('peer.txt') === 'peer change\n', 'server sync lost peer file');
  await progress('sync-ok');

  const sse = waitForSseEvent(
    client,
    (event) => event.event === 'objectstore.bundle.uploaded'
      && event.json?.payload?.name === 'sse.lmb',
    async () => {
      await repo.publishToServer(client, {
        replicaId,
        name: 'sse.lmb',
        transport: 'gateway',
      });
    },
  );
  const liveEvent = await sse.trigger();
  assert(liveEvent, 'SSE did not deliver the live upload event');
  assert(sse.seen.some((event) => event.event === 'objectstore.bundle.uploaded'), 'no object-store SSE events');
  const lastSeq = liveEvent.json.seq;
  const lastId = liveEvent.id;

  const resumed = waitForSseEvent(
    client,
    (event) => event.event === 'objectstore.bundle.uploaded'
      && event.json?.payload?.name === 'sse-resume.lmb',
    async () => {
      await repo.publishToServer(client, {
        replicaId,
        name: 'sse-resume.lmb',
        transport: 'gateway',
      });
    },
    { since: 0, lastEventId: lastId },
  );
  const resumedEvent = await resumed.trigger();
  assert(resumedEvent, 'SSE resume did not receive the marker event');
  assert(resumedEvent.json.seq > lastSeq, 'SSE Last-Event-ID resume replayed old events');
  assert(resumed.seen.every((event) => event.seq > lastSeq), 'SSE resume included events before cursor');
  await progress('sse-live-and-resume-ok');

  const queueDb = `loremesh-queue-${replicaId}`;
  await deleteDatabase(queueDb);
  const queue = await BackgroundUploadQueue.open(client, {
    dbName: queueDb,
    autoStart: false,
    requestTimeoutMs: 10000,
    baseDelayMs: 30,
    maxAttempts: 5,
  });
  await queue.enqueueRepository(repo, { replicaId, name: 'queued.lmb', transport: 'presigned' });
  const rawRows = await rawQueueRows(queueDb);
  const rawText = JSON.stringify(rawRows);
  assert(!rawText.includes(token), 'upload queue persisted the bearer token');
  assert(!rawText.includes('X-Amz-Signature'), 'upload queue persisted a presigned URL');
  const beforeQueueStart = await client.listBundles(repoId, replicaId);
  assert(
    !beforeQueueStart.items.some((item) => item.name === 'queued.lmb'),
    'queued bundle uploaded before the queue started',
  );
  queue.start();
  await waitFor(async () => {
    const listedNow = await client.listBundles(repoId, replicaId);
    return listedNow.items.some((item) => item.name === 'queued.lmb');
  }, 15000, 'queued bundle automatic upload');
  const remainingQueueJobs = await queue.list();
  assert(remainingQueueJobs.length === 0, 'uploaded queue job was not removed');
  queue.close();
  await progress('queue-basic-ok');

  let presignFailures = 2;
  const flakyFetch = async (url, init) => {
    const parsed = new URL(url);
    if (init.method === 'POST' && parsed.pathname.endsWith('/presign') && presignFailures > 0) {
      presignFailures -= 1;
      return new Response(JSON.stringify({
        error: { code: 'TEMPORARY_UNAVAILABLE', message: 'simulated retryable gateway outage' },
      }), { status: 503, headers: { 'content-type': 'application/json' } });
    }
    return fetch(url, init);
  };
  const flakyClient = new LoServerClient({ baseUrl: serverBaseUrl, token, fetchImpl: flakyFetch });
  const retryDb = `loremesh-queue-retry-${replicaId}`;
  await deleteDatabase(retryDb);
  const retryQueue = await BackgroundUploadQueue.open(flakyClient, {
    dbName: retryDb,
    autoStart: false,
    baseDelayMs: 30,
    maxAttempts: 5,
  });
  await retryQueue.enqueueRepository(repo, { replicaId, name: 'retry.lmb', transport: 'presigned' });
  retryQueue.start();
  await waitFor(async () => {
    const listedNow = await client.listBundles(repoId, replicaId);
    return listedNow.items.some((item) => item.name === 'retry.lmb');
  }, 15000, 'retry queue automatic upload');
  assert(presignFailures === 0, 'simulated presign failures were not consumed');
  retryQueue.close();
  await progress('queue-retry-ok');

  let failedAmbiguousPut = false;
  const ambiguousFetch = async (url, init) => {
    if (!failedAmbiguousPut && init.method === 'PUT' && new URL(url).origin === rustfsOrigin) {
      failedAmbiguousPut = true;
      throw new TypeError('simulated lost PUT response');
    }
    return fetch(url, init);
  };
  const ambiguousClient = new LoServerClient({
    baseUrl: serverBaseUrl,
    token,
    fetchImpl: ambiguousFetch,
  });
  const ambiguousDb = `loremesh-queue-unknown-${replicaId}`;
  await deleteDatabase(ambiguousDb);
  const ambiguousQueue = await BackgroundUploadQueue.open(ambiguousClient, {
    dbName: ambiguousDb,
    autoStart: false,
  });
  await ambiguousQueue.enqueueRepository(repo, {
    replicaId,
    name: 'unknown.lmb',
    transport: 'presigned',
  });
  const ambiguousResult = await ambiguousQueue.runOnce();
  assert(ambiguousResult.blocked === 1, `ambiguous PUT was not blocked: ${JSON.stringify(ambiguousResult)}`);
  const ambiguousJobs = await ambiguousQueue.list();
  assert(ambiguousJobs[0]?.state === 'blocked', 'ambiguous job state was not blocked');
  const recheck = await ambiguousQueue.runOnce();
  assert(recheck.skipped === 1, 'blocked ambiguous upload was retried automatically');
  ambiguousQueue.close();
  await progress('queue-ambiguous-blocked-ok');

  let reconciledPut = false;
  const reconcileFetch = async (url, init) => {
    if (!reconciledPut && init.method === 'PUT' && new URL(url).origin === rustfsOrigin) {
      reconciledPut = true;
      await fetch(url, init);
      throw new TypeError('simulated lost successful response');
    }
    return fetch(url, init);
  };
  const reconcileClient = new LoServerClient({
    baseUrl: serverBaseUrl,
    token,
    fetchImpl: reconcileFetch,
  });
  const reconcileDb = `loremesh-queue-reconcile-${replicaId}`;
  await deleteDatabase(reconcileDb);
  const reconcileQueue = await BackgroundUploadQueue.open(reconcileClient, {
    dbName: reconcileDb,
    autoStart: false,
  });
  await reconcileQueue.enqueueRepository(repo, {
    replicaId,
    name: 'reconciled.lmb',
    transport: 'presigned',
  });
  const reconcileResult = await reconcileQueue.runOnce();
  assert(reconcileResult.uploaded === 1, `ambiguous upload was not reconciled: ${JSON.stringify(reconcileResult)}`);
  reconcileQueue.close();
  await progress('queue-reconcile-ok');

  const stressName = `orbstack-stress-${replicaId}`;
  const stressImport = `orbstack-stress-import-${replicaId}`;
  await LocalRepo.remove(stressName);
  await LocalRepo.remove(stressImport);
  const stressStarted = performance.now();
  const stress = await LocalRepo.create(stressName, {
    repoId: `repo-stress-${replicaId}`,
    author: 'stress',
  });
  const fileSize = 64 * 1024;
  const fileCount = 160;
  const payload = 'x'.repeat(fileSize - 16);
  for (let index = 0; index < fileCount; index += 1) {
    await stress.writeFile(`bulk/file-${String(index).padStart(3, '0')}.txt`, `${index.toString().padStart(8, '0')}${payload}`);
  }
  const writeDone = performance.now();
  await progress('stress-written', { files: fileCount });
  await stress.stageAll();
  await stress.commit('large repository stress', { timestamp: 1700100050 });
  const commitDone = performance.now();
  await progress('stress-committed');
  const bundle = await stress.exportBundle();
  const bundleDone = performance.now();
  await progress('stress-exported', { bytes: bundle.length });
  assert(bundle.length > 10_000_000, `stress bundle unexpectedly small: ${bundle.length}`);
  const importedStress = await LocalRepo.importBundle(bundle, {
    name: stressImport,
    author: 'stress-import',
  });
  const importDone = performance.now();
  await progress('stress-imported');
  const stressVerify = await importedStress.verify();
  assert(stressVerify.ok && stressVerify.worktreeFiles === fileCount, 'stress verify failed');
  const verifyDone = performance.now();
  await progress('stress-verified');
  assert(await importedStress.readText('bulk/file-159.txt') === `00000159${payload}`, 'stress content mismatch');
  await LocalRepo.remove(stressName);
  await LocalRepo.remove(stressImport);

  const backgroundDb = `loremesh-background-${replicaId}`;
  await deleteDatabase(backgroundDb);
  const backgroundTag = `loremesh-upload-${replicaId}`;
  const backgroundQueue = await BackgroundUploadQueue.open(client, {
    dbName: backgroundDb,
    autoStart: false,
    partSize: 64 * 1024,
    requestTimeoutMs: 10000,
  });
  const backgroundJob = await backgroundQueue.enqueueRepository(repo, {
    replicaId,
    name: 'background-sync.lmb',
    transport: 'multipart',
    chunkSize: 32 * 1024,
  });
  const readyAt = Date.now() + 2500;
  await setQueueJobNotBefore(backgroundDb, backgroundJob.id, readyAt);
  const background = await backgroundQueue.enableBackgroundSync({ tag: backgroundTag });
  backgroundQueue.close();
  await progress('background-sync-registered', {
    mode: background.mode,
    registered: background.registered,
  });

  const estimateAfter = typeof navigator.storage?.estimate === 'function'
    ? await navigator.storage.estimate()
    : null;
  const features = {
    opfs: typeof navigator.storage?.getDirectory === 'function',
    indexeddb: typeof indexedDB !== 'undefined',
    storage_manager: typeof navigator.storage?.estimate === 'function',
    crypto_subtle: Boolean(crypto.subtle),
    service_worker: 'serviceWorker' in navigator,
    background_sync_api: 'serviceWorker' in navigator && 'SyncManager' in globalThis,
  };

  return {
    ok: true,
    user_agent: navigator.userAgent,
    repo_id: repoId,
    replica_id: replicaId,
    features,
    storage: {
      persisted,
      estimate_before: estimateBefore,
      estimate_after: estimateAfter,
      quota_error_code: quotaError.code,
      quota_aborted: quotaAborted,
      indexeddb_quota_error_code: indexedDbQuotaCode,
    },
    gateway: {
      configured: gatewayCaps.configured,
      multi_repository: gatewayCaps.multi_repository,
      upload_sha256: gatewayUpload.sha256,
      presigned_upload_sha256: presignedUpload.sha256,
      multipart_sha256: multipartUpload.sha256,
      multipart_parts: multipartUpload.server.parts.length,
      multipart_repeat_completed: repeatedComplete.completed === true,
      multipart_reconciled: repeatedComplete.reconciled === true,
      index_revision: multipartIndex.index.revision,
      cross_replica_latest: crossReplicaLatest.replica,
      lease_fencing_token: acquiredLease.lease.fencing_token,
      lease_contention: leaseContention,
      lease_released: releasedLease.lease.released,
      latest_name: latest.object.name,
      latest_expires_in: latest.expires_in,
      listed_count: listed.items.length,
    },
    cookie_session: {
      ...cookieSession,
    },
    background: {
      ...background,
      db_name: backgroundDb,
      tag: backgroundTag,
      job_name: 'background-sync.lmb',
      job_id: backgroundJob.id,
      ready_at_ms: readyAt,
    },
    presign_refresh: {
      initial_expires_in: shortLived.expires_in,
      expired_auth_failures: expiredAuthFailures,
      presign_calls: refreshPresignCalls,
      sha256: await sha256Hex(refreshedDownload.bytes),
    },
    sync: {
      status: synced.status,
      discovered: synced.discovered,
      peer_verify_objects: (await peer.verify()).objects,
    },
    sse: {
      live_event_id: lastId,
      live_seq: lastSeq,
      resumed_seq: resumedEvent.json.seq,
      resumed_id: resumedEvent.id,
      events_observed: sse.seen.length,
      resume_events_observed: resumed.seen.length,
    },
    queue: {
      first_upload: remainingQueueJobs.length === 0 ? 1 : 0,
      auto_started: true,
      retry_uploads: presignFailures === 0 ? 1 : 0,
      retry_presign_failures: 2,
      ambiguous_blocked: ambiguousResult.blocked,
      ambiguous_retried: recheck.uploaded,
      reconciled_uploads: reconcileResult.uploaded,
      secrets_persisted: false,
    },
    stress: {
      files: fileCount,
      bytes: bundle.length,
      write_ms: Math.round(writeDone - stressStarted),
      stage_commit_ms: Math.round(commitDone - writeDone),
      export_ms: Math.round(bundleDone - commitDone),
      import_ms: Math.round(importDone - bundleDone),
      verify_ms: Math.round(verifyDone - importDone),
      verified_files: stressVerify.worktreeFiles,
    },
    elapsed_ms: Math.round(performance.now() - started),
    limits: [
      'Closed-page Background Sync is verified only on Chromium via HttpOnly cookie + Service Worker; other browsers report the page-open queue fallback.',
      'Presigned URLs and bearer tokens are not persisted by the queue.',
      'Ambiguous PUT outcomes are reconciled and blocked rather than automatically retried.',
      'Lo Server gateway uploads are bounded by server max_body (8 MiB by default); use presigned uploads for larger bundles.',
      'Large browser bundles use OPFS-backed streaming export, multipart, and resumable uploads.',
    ],
  };
}

let result;
try {
  result = await run();
  output.textContent = JSON.stringify(result, null, 2);
} catch (error) {
  result = {
    ok: false,
    user_agent: navigator.userAgent,
    replica_id: replicaId,
    error: {
      code: error?.code || error?.name || 'ERROR',
      message: sanitize(error?.message || error),
    },
  };
  output.textContent = JSON.stringify(result, null, 2);
}
window.__LOREMESH_E2E_RESULT__ = result;
try {
  await fetch('/__result', {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify(result),
  });
} catch {
  // The harness can still read the page directly when cross-origin collection is unavailable.
}
