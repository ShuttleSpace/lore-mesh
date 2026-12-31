import {
  BackgroundUploadQueue,
  LocalRepo,
  LoServerClient,
  OpfsStore,
  getMetadata,
  listMetadataNames,
} from '../src/index.js';

const output = document.getElementById('out');
const raceDb = 'loremesh-race-queue';
const raceClient = () => new LoServerClient({
  baseUrl: location.origin,
  token: 'synthetic-bounded-test-token',
  fetchImpl: async () => {
    throw new Error('this probe must not perform network uploads');
  },
});

function deleteDatabase(name) {
  return new Promise((resolve) => {
    const request = indexedDB.deleteDatabase(name);
    request.onsuccess = () => resolve();
    request.onerror = () => resolve();
    request.onblocked = () => resolve();
  });
}

async function quotaProbe(maxBytes = 8 * 1024 * 1024) {
  const estimateBefore = await navigator.storage.estimate();
  const store = await OpfsStore.openUploads();
  const chunk = new Uint8Array(256 * 1024).fill(0x5a);
  let attemptedBytes = 0;
  async function* source() {
    while (attemptedBytes < maxBytes) {
      attemptedBytes += chunk.byteLength;
      yield chunk;
    }
  }
  let failure = null;
  try {
    await store.writeFileStream('quota/probe.bin', source());
  } catch (error) {
    failure = error;
  }
  let fileExists = false;
  let fileSize = null;
  try {
    fileSize = await store.fileSize('quota/probe.bin');
    fileExists = true;
  } catch (error) {
    if (error?.name !== 'NotFoundError') throw error;
  }
  if (fileExists) await store.deleteFile('quota/probe.bin');
  const estimateAfter = await navigator.storage.estimate();
  const result = {
    failure_code: failure?.code || null,
    failure_name: failure?.name || null,
    attempted_bytes: attemptedBytes,
    max_probe_bytes: maxBytes,
    file_exists: fileExists,
    file_size: fileSize,
    estimate_before: {
      usage_bytes: estimateBefore.usage ?? null,
      quota_bytes: estimateBefore.quota ?? null,
    },
    estimate_after: {
      usage_bytes: estimateAfter.usage ?? null,
      quota_bytes: estimateAfter.quota ?? null,
    },
  };
  output.textContent = JSON.stringify(result);
  return result;
}

async function isolationPrepare() {
  await LocalRepo.remove('isolation-normal');
  const repo = await LocalRepo.create('isolation-normal', {
    author: 'isolation-test',
    repoId: 'repo-isolation-normal',
  });
  await repo.writeFile('normal.txt', 'normal\n');
  return { metadata_names: await listMetadataNames() };
}

async function isolationPrivateProbe() {
  const normalVisible = Boolean(await getMetadata('isolation-normal'));
  await LocalRepo.remove('isolation-private');
  const repo = await LocalRepo.create('isolation-private', {
    author: 'private-test',
    repoId: 'repo-isolation-private',
  });
  await repo.writeFile('private.txt', 'private\n');
  const names = await listMetadataNames();
  const persisted = typeof navigator.storage?.persisted === 'function'
    ? await navigator.storage.persisted()
    : null;
  const result = {
    normal_visible: normalVisible,
    private_names: names,
    private_visible: Boolean(await getMetadata('isolation-private')),
    persisted,
  };
  output.textContent = JSON.stringify(result);
  return result;
}

async function isolationNormalCheck() {
  const normal = await LocalRepo.open('isolation-normal');
  const privateVisible = Boolean(await getMetadata('isolation-private'));
  const result = {
    private_visible: privateVisible,
    normal_text: await normal.readText('normal.txt'),
    normal_visible: Boolean(await getMetadata('isolation-normal')),
  };
  output.textContent = JSON.stringify(result);
  return result;
}

async function evictionPrepare() {
  await LocalRepo.remove('eviction-probe');
  await deleteDatabase('loremesh-eviction-queue');
  const repo = await LocalRepo.create('eviction-probe', {
    author: 'eviction-test',
    repoId: 'repo-eviction-probe',
  });
  await repo.writeFile('eviction.bin', new Uint8Array(128 * 1024).fill(3));
  await repo.stageAll();
  await repo.commit('eviction baseline', { timestamp: 1700200000 });
  const usage = await repo.storageUsage();
  const queue = await BackgroundUploadQueue.open(raceClient(), {
    dbName: 'loremesh-eviction-queue',
    autoStart: false,
  });
  await queue.enqueue({
    repoId: repo.repoId,
    replicaId: 'replica-eviction',
    name: 'eviction.lmb',
    bytes: new Uint8Array(32 * 1024).fill(4),
    transport: 'gateway',
  });
  const queueJobs = await queue.list();
  queue.close();
  const opfs = await OpfsStore.open();
  const repoFiles = await opfs.listFiles();
  const uploads = await OpfsStore.openUploads();
  const uploadFiles = await uploads.listFiles();
  const metadata = await getMetadata('eviction-probe');
  const result = {
    repo_id: repo.repoId,
    store_id: repo.storeId,
    metadata_present: Boolean(metadata),
    metadata_has_usage: Boolean(metadata?.storage_usage),
    usage_bytes: usage.local_total_bytes,
    queue_jobs: queueJobs.length,
    opfs_files: repoFiles.length,
    upload_files: uploadFiles.length,
  };
  output.textContent = JSON.stringify(result);
  return result;
}

async function evictionCheck() {
  const metadata = await getMetadata('eviction-probe');
  let openFailed = false;
  try {
    await LocalRepo.open('eviction-probe');
  } catch {
    openFailed = true;
  }
  const opfs = await OpfsStore.open();
  const uploads = await OpfsStore.openUploads();
  const queue = await BackgroundUploadQueue.open(raceClient(), {
    dbName: 'loremesh-eviction-queue',
    autoStart: false,
  });
  const queueJobs = await queue.list();
  queue.close();
  const result = {
    metadata_absent: metadata === null,
    open_failed: openFailed,
    opfs_files: (await opfs.listFiles()).length,
    upload_files: (await uploads.listFiles()).length,
    queue_jobs: queueJobs.length,
    metadata_names: await listMetadataNames(),
  };
  output.textContent = JSON.stringify(result);
  return result;
}

async function racePrepare() {
  await deleteDatabase(raceDb);
  const queue = await BackgroundUploadQueue.open(raceClient(), {
    dbName: raceDb,
    autoStart: false,
  });
  const job = await queue.enqueue({
    repoId: 'repo-race',
    replicaId: 'replica-race',
    name: 'race.lmb',
    bytes: new Uint8Array(4096).fill(9),
    transport: 'gateway',
  });
  const listed = await queue.list();
  queue.close();
  const result = { job_id: job.id, queue_jobs: listed.length };
  output.textContent = JSON.stringify(result);
  return result;
}

async function raceRun(tabId) {
  const client = new LoServerClient({
    baseUrl: location.origin,
    token: 'synthetic-bounded-test-token',
    fetchImpl: async (url, init = {}) => fetch(url, {
      ...init,
      headers: {
        ...(init.headers || {}),
        'x-bounded-tab': tabId,
      },
    }),
  });
  const queue = await BackgroundUploadQueue.open(client, {
    dbName: raceDb,
    autoStart: false,
    instanceId: `bounded-tab-${tabId}`,
    requestTimeoutMs: 10000,
  });
  try {
    const result = await queue.runOnce();
    const remaining = await queue.list();
    return { tab_id: tabId, result, remaining: remaining.length };
  } finally {
    queue.close();
  }
}

async function raceRemaining() {
  const queue = await BackgroundUploadQueue.open(raceClient(), {
    dbName: raceDb,
    autoStart: false,
  });
  try {
    return (await queue.list()).length;
  } finally {
    queue.close();
  }
}

window.__bounded = {
  quotaProbe,
  isolationPrepare,
  isolationPrivateProbe,
  isolationNormalCheck,
  evictionPrepare,
  evictionCheck,
  racePrepare,
  raceRun,
  raceRemaining,
};
output.textContent = 'READY';
