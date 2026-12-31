// Background Sync worker for Chromium. It intentionally has no access to the
// page bearer token: authentication comes from the server's HttpOnly cookie.

import {
  BackgroundUploadQueue,
  LoServerClient,
  readBackgroundQueueConfig,
} from './src/remote.js';

self.addEventListener('install', (event) => {
  event.waitUntil(self.skipWaiting());
});

self.addEventListener('activate', (event) => {
  event.waitUntil(self.clients.claim());
});

async function drainBackgroundQueue() {
  const config = await readBackgroundQueueConfig();
  if (!config?.server_base_url || !config?.db_name) return { skipped: true };
  const client = new LoServerClient({
    baseUrl: config.server_base_url,
    session: true,
    fetchImpl: (...args) => fetch(...args),
  });
  const queue = await BackgroundUploadQueue.open(client, {
    dbName: config.db_name,
    autoStart: false,
  });
  try {
    const result = await queue.runOnce();
    if (result.retry_scheduled > 0) {
      throw new Error('background upload retry remains scheduled');
    }
    return result;
  } finally {
    queue.close();
  }
}

self.addEventListener('sync', (event) => {
  event.waitUntil((async () => {
    const config = await readBackgroundQueueConfig();
    if (!config || (config.tag && config.tag !== event.tag)) return;
    await drainBackgroundQueue();
  })());
});

self.addEventListener('message', (event) => {
  if (event.data?.type === 'loremesh-drain') {
    event.waitUntil(drainBackgroundQueue());
  }
});
