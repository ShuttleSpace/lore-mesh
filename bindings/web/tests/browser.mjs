import { execFileSync, spawn } from 'node:child_process';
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

const htmlTemplate = `<!doctype html><html><head><meta charset="utf-8"><title>Lo WASM local VCS</title></head><body><pre id="out">PENDING</pre><script type="module">
window.runScenario = async function(phase) {
  const out = document.getElementById('out');
  try {
    const mod = await import('./src/index.js');
    const { LocalRepo } = mod;
    const enc = new TextEncoder();
    const dec = new TextDecoder();
    if (phase === 'write') {
      const caps = await LocalRepo.capabilities();
      if (!caps.localVcs || !caps.bundleSync || !caps.presignedUrlSync || caps.remoteSync !== 'lo-server-object-bundle-gateway' || !caps.objectStoreGateway || !caps.bucketLatestDiscovery || !caps.presignedUrlRefresh || caps.backgroundUpload !== 'service-worker-background-sync-or-indexeddb-queue' || caps.backgroundUploadRequiresOpenPage !== false || !caps.multipartUpload || !caps.streamingExport || !caps.resumableUpload || !caps.crossReplicaLatest || !caps.mutableRepositoryIndex || !caps.repositoryIndexLease || caps.storageUsage !== 'opfs-indexeddb-logical-bytes' || !caps.persistence.includes('opfs') || !caps.persistence.includes('indexeddb')) throw new Error('capability contract mismatch');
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
      const { host_open_opfs, host_read, host_write, host_size, host_fsync, host_close } = await import('./src/index.js');
      const typedHandle = await host_open_opfs('mem/typed.txt');
      const written = await host_write(typedHandle, 0, new Uint8Array([7, 8, 9]));
      if (written !== 3) throw new Error('typed wasm host bridge write failed');
      await host_fsync(typedHandle);
      if (await host_size(typedHandle) !== 3) throw new Error('typed wasm host bridge size failed');
      const typedBytes = await host_read(typedHandle, 0, 3);
      if (Array.from(typedBytes).join(',') !== '7,8,9') throw new Error('typed wasm host bridge read failed');
      await host_close(typedHandle);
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
      const usage = await repo.storageUsage();
      if (usage.objects.files !== verify.objects || usage.objects.bytes <= 0 || usage.worktree.files !== 2 || usage.local_total_bytes <= usage.objects.bytes || usage.measurement !== 'logical-opfs-file-bytes') {
        throw new Error('storage usage metadata failed ' + JSON.stringify(usage));
      }
      const { getMetadata } = await import('./src/index.js');
      const persistedMetadata = await getMetadata('browser-demo');
      if (!persistedMetadata?.storage_usage || persistedMetadata.storage_usage.local_total_bytes !== usage.local_total_bytes) {
        throw new Error('storage usage was not attached to repository metadata');
      }
      let badPath = false;
      try { await repo.writeFile('../escape', 'x'); } catch { badPath = true; }
      if (!badPath) throw new Error('path traversal accepted');
      const bundle = await repo.exportBundle();
      if (bundle.length < 32) throw new Error('bundle too small');
      const streamed = [];
      let streamedTotal = 0;
      for await (const chunk of repo.exportBundleStream({ chunkSize: 7 })) {
        streamed.push(chunk);
        streamedTotal += chunk.byteLength;
      }
      if (streamedTotal !== bundle.length) throw new Error('streaming export length mismatch');
      const streamedBundle = new Uint8Array(streamedTotal);
      let streamedOffset = 0;
      for (const chunk of streamed) {
        streamedBundle.set(chunk, streamedOffset);
        streamedOffset += chunk.byteLength;
      }
      for (let index = 0; index < bundle.length; index += 1) {
        if (streamedBundle[index] !== bundle[index]) throw new Error('streaming export bytes mismatch at ' + index);
      }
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
    if (phase === 'merge') {
      const { writeWritableAtomically } = await import('./src/index.js');
      let writtenView = null;
      await writeWritableAtomically({
        async truncate() {},
        async write(data) { writtenView = data; },
        async close() {},
      }, new Uint8Array([9, 1, 2, 3]).subarray(1, 3));
      if (!writtenView || writtenView.byteOffset !== 0 || writtenView.byteLength !== 2 || writtenView.buffer.byteLength !== 2) {
        throw new Error('OPFS write did not detach subarray from its backing buffer');
      }
      let aborted = false;
      let closed = false;
      const quota = new Error('simulated quota');
      quota.name = 'QuotaExceededError';
      const writable = {
        async truncate() {},
        async write() { throw quota; },
        async abort() { aborted = true; },
        async close() { closed = true; },
      };
      let quotaFailure = null;
      try {
        await writeWritableAtomically(writable, new Uint8Array([1, 2, 3]));
      } catch (err) {
        quotaFailure = err;
      }
      if (!quotaFailure || quotaFailure.code !== 'STORAGE_QUOTA_EXCEEDED' || !aborted || closed) {
        throw new Error('quota normalization/abort failed: ' + JSON.stringify({ code: quotaFailure?.code, aborted, closed }));
      }

      const names = ['browser-merge-auto', 'browser-merge-overlap', 'browser-merge-binary', 'browser-merge-explicit', 'browser-merge-sync', 'browser-merge-sync-peer'];
      for (const name of names) await LocalRepo.remove(name);

      async function seed(name, repoId) {
        const repo = await LocalRepo.create(name, { author: 'merge-e2e', repoId });
        await repo.writeFile('a.txt', 'line1\\nline2\\nline3\\nline4\\n');
        await repo.writeFile('blob.bin', new Uint8Array([0, 1, 2, 3]));
        await repo.stageAll();
        await repo.commit('base', { timestamp: 1700010000 });
        return repo;
      }

      const auto = await seed('browser-merge-auto', 'repo-merge-auto');
      await auto.createBranch('feature');
      await auto.checkout('feature');
      await auto.writeFile('a.txt', 'OURS1\\nSHARED\\nline3\\nline4\\n');
      await auto.stage('a.txt');
      await auto.commit('feature lines', { timestamp: 1700010010 });
      await auto.checkout('main');
      await auto.writeFile('a.txt', 'line1\\nSHARED\\nTHEIRS3\\nline4\\n');
      await auto.stage('a.txt');
      await auto.commit('main lines', { timestamp: 1700010020 });
      const autoMerge = await auto.merge('feature', 'auto line merge', { timestamp: 1700010030 });
      if (autoMerge.status !== 'merged') throw new Error('expected auto line merge');
      if (await auto.readText('a.txt') !== 'OURS1\\nSHARED\\nTHEIRS3\\nline4\\n') {
        throw new Error('auto merge content failed: ' + JSON.stringify(await auto.readText('a.txt')));
      }
      if ((await auto.verify()).ok !== true) throw new Error('auto merge verify failed');

      const overlap = await seed('browser-merge-overlap', 'repo-merge-overlap');
      await overlap.createBranch('feature');
      await overlap.checkout('feature');
      await overlap.writeFile('a.txt', 'FEATURE1\\nline2\\nline3\\nline4\\n');
      await overlap.stage('a.txt');
      await overlap.commit('overlap feature', { timestamp: 1700010040 });
      await overlap.checkout('main');
      await overlap.writeFile('a.txt', 'MAIN1\\nline2\\nline3\\nline4\\n');
      await overlap.stage('a.txt');
      await overlap.commit('overlap main', { timestamp: 1700010050 });
      let overlapError = null;
      try { await overlap.merge('feature', 'overlap'); } catch (err) { overlapError = err; }
      if (!overlapError || overlapError.code !== 'MERGE_CONFLICT' || !overlapError.conflicts.includes('a.txt')) {
        throw new Error('overlap conflict not reported: ' + overlapError);
      }

      const binary = await seed('browser-merge-binary', 'repo-merge-binary');
      await binary.createBranch('feature');
      await binary.checkout('feature');
      await binary.writeFile('blob.bin', new Uint8Array([0, 1, 9, 3]));
      await binary.stage('blob.bin');
      await binary.commit('binary feature', { timestamp: 1700010060 });
      await binary.checkout('main');
      await binary.writeFile('blob.bin', new Uint8Array([0, 1, 8, 3]));
      await binary.stage('blob.bin');
      await binary.commit('binary main', { timestamp: 1700010070 });
      let binaryError = null;
      try { await binary.merge('feature', 'binary'); } catch (err) { binaryError = err; }
      if (!binaryError || binaryError.code !== 'MERGE_CONFLICT') throw new Error('binary conflict not reported');

      const explicit = await seed('browser-merge-explicit', 'repo-merge-explicit');
      await explicit.createBranch('feature');
      await explicit.checkout('feature');
      await explicit.writeFile('a.txt', 'EXP-FEATURE\\nline2\\nline3\\nline4\\n');
      await explicit.stage('a.txt');
      await explicit.commit('explicit feature', { timestamp: 1700010080 });
      await explicit.checkout('main');
      await explicit.writeFile('a.txt', 'EXP-MAIN\\nline2\\nline3\\nline4\\n');
      await explicit.stage('a.txt');
      await explicit.commit('explicit main', { timestamp: 1700010090 });
      const explicitMerge = await explicit.merge('feature', 'explicit override', {
        timestamp: 1700010100,
        resolutions: { 'a.txt': 'EXPLICIT\\n' },
      });
      if (explicitMerge.status !== 'merged' || await explicit.readText('a.txt') !== 'EXPLICIT\\n') {
        throw new Error('explicit resolution did not override auto merge');
      }

      const origin = await seed('browser-merge-sync', 'repo-merge-sync');
      const peer = await LocalRepo.importBundle(await origin.exportBundle(), { name: 'browser-merge-sync-peer', author: 'peer-e2e' });
      await origin.writeFile('a.txt', 'SYNC-ORIGIN\\nline2\\nline3\\nline4\\n');
      await origin.stage('a.txt');
      await origin.commit('sync origin', { timestamp: 1700010110 });
      await peer.writeFile('a.txt', 'line1\\nline2\\nline3\\nSYNC-PEER\\n');
      await peer.stage('a.txt');
      await peer.commit('sync peer', { timestamp: 1700010120 });
      const synced = await peer.syncBundle(await origin.exportBundle(), { timestamp: 1700010130 });
      if (synced.status !== 'merged' || await peer.readText('a.txt') !== 'SYNC-ORIGIN\\nline2\\nline3\\nSYNC-PEER\\n') {
        throw new Error('sync auto line merge failed: ' + JSON.stringify(synced));
      }

      const estimate = navigator.storage?.estimate ? await navigator.storage.estimate() : null;
      out.textContent = 'MERGE_PASS ' + JSON.stringify({ auto: autoMerge.status, explicit: explicitMerge.status, estimate });
      return out.textContent;
    }
    if (phase === 'sync') {
      for (const name of ['browser-sync', 'browser-peer', 'browser-other', 'browser-url-peer']) await LocalRepo.remove(name);
      const repo = await LocalRepo.create('browser-sync', { author: 'sync-e2e', repoId: 'repo-browser-sync' });
      await repo.writeFile('a.txt', 'a1\\n');
      await repo.writeFile('b.txt', 'b1\\n');
      await repo.stageAll();
      await repo.commit('base', { timestamp: 1700001000 });

      await repo.createBranch('feature');
      await repo.checkout('feature');
      await repo.writeFile('c.txt', 'c1\\n');
      await repo.stage('c.txt');
      await repo.commit('feature', { timestamp: 1700001010 });
      await repo.checkout('main');
      const ff = await repo.merge('feature', 'merge feature');
      if (ff.status !== 'fast_forward') throw new Error('expected fast_forward got ' + JSON.stringify(ff));
      if (await repo.readText('c.txt') !== 'c1\\n') throw new Error('fast-forward content missing');

      await repo.createBranch('side');
      await repo.checkout('side');
      await repo.writeFile('a.txt', 'side-a\\n');
      await repo.stage('a.txt');
      await repo.commit('side a', { timestamp: 1700001020 });
      await repo.checkout('main');
      await repo.writeFile('d.txt', 'd1\\n');
      await repo.stage('d.txt');
      await repo.commit('main d', { timestamp: 1700001030 });
      const merged = await repo.merge('side', 'merge side');
      if (merged.status !== 'merged' || !merged.commit || !merged.commit.second_parent) throw new Error('expected merge commit got ' + JSON.stringify(merged));
      if (await repo.readText('a.txt') !== 'side-a\\n') throw new Error('three-way merge content failed');
      if (await repo.readText('d.txt') !== 'd1\\n') throw new Error('merge lost main file');
      if (repo.log().length !== 5) throw new Error('merge log should include both sides: ' + repo.log().length);

      await repo.writeFile('a.txt', 'dirty\\n');
      let dirtyCheckoutRejected = false;
      try { await repo.checkout('side'); } catch (e) { dirtyCheckoutRejected = /uncommitted/.test(String(e)); }
      if (!dirtyCheckoutRejected) throw new Error('dirty checkout accepted');
      await repo.writeFile('a.txt', 'side-a\\n');
      if (!repo.status().clean) throw new Error('clean restore failed: ' + JSON.stringify(repo.status()));

      const bundleA = await repo.exportBundle();
      const peer = await LocalRepo.importBundle(bundleA, { name: 'browser-peer', author: 'peer-e2e' });
      if (peer.repoId !== repo.repoId) throw new Error('bundle import did not preserve repo id');
      if (peer.storeId === repo.storeId) throw new Error('local storage ids must be independent');
      if ((await peer.verify()).ok !== true) throw new Error('peer initial verify failed');

      const fakeS3Root = 'http://127.0.0.1:' + __S3_PORT__ + '/test-bucket/offline/lore-mesh/v1/wasm-repos/' + repo.repoId + '/replicas/';
      const presignedUrl = (method, replica, name) => {
        if (__REAL_OBJECTSTORE__) {
          const url = __PRESIGNED_URLS__[method + '/' + replica + '/' + name];
          if (!url) throw new Error('missing presigned URL for ' + method + ' ' + replica + '/' + name);
          return url;
        }
        return fakeS3Root + replica + '/bundles/' + name + '?X-Amz-Algorithm=AWS4-HMAC-SHA256&X-Amz-Credential=test-access-key-id%2F20261230%2Fus-east-1%2Fs3%2Faws4_request&X-Amz-Date=20261230T000000Z&X-Amz-Expires=900&X-Amz-SignedHeaders=host&X-Amz-Signature=deadbeef';
      };
      let unsupportedSchemeRejected = false;
      try { await repo.publishBundle('file:///tmp/escape.lmb'); } catch (e) { unsupportedSchemeRejected = /http or https/.test(String(e)); }
      if (!unsupportedSchemeRejected) throw new Error('non-http bundle URL accepted');
      const uploadedBase = await repo.publishBundle(presignedUrl('put', 'replica-a', 'base.lmb'));
      if (!uploadedBase.uploaded || uploadedBase.sha256.length !== 64) throw new Error('presigned base upload failed');
      const urlPeer = await LocalRepo.importBundleFromUrl(presignedUrl('get', 'replica-a', 'base.lmb'), { name: 'browser-url-peer', author: 'url-peer' });
      if (urlPeer.repoId !== repo.repoId) throw new Error('url import did not preserve repo id');
      if (await urlPeer.readText('a.txt') !== 'side-a\\n') throw new Error('url import content failed');
      if ((await urlPeer.verify()).ok !== true) throw new Error('url import verify failed');
      await LocalRepo.remove('browser-url-peer');

      await peer.writeFile('peer.txt', 'peer\\n');
      await peer.stage('peer.txt');
      await peer.commit('peer change', { timestamp: 1700001040 });
      await repo.writeFile('origin.txt', 'origin\\n');
      await repo.stage('origin.txt');
      await repo.commit('origin change', { timestamp: 1700001050 });
      const repoBundle = await repo.exportBundle();

      await peer.writeFile('peer.txt', 'peer-dirty\\n');
      let dirtySyncRejected = false;
      try { await peer.syncBundle(repoBundle); } catch (e) { dirtySyncRejected = /uncommitted/.test(String(e)); }
      if (!dirtySyncRejected) throw new Error('dirty sync accepted');
      await peer.writeFile('peer.txt', 'peer\\n');
      if (!peer.status().clean) throw new Error('peer clean restore failed');

      const uploadedChange = await repo.publishBundle(presignedUrl('put', 'replica-a', 'origin-change.lmb'));
      if (!uploadedChange.uploaded) throw new Error('presigned change upload failed');
      const sync1 = await peer.syncBundleFromUrl(presignedUrl('get', 'replica-a', 'origin-change.lmb'), { timestamp: 1700001060 });
      if (sync1.status !== 'merged') throw new Error('peer sync merge expected: ' + JSON.stringify(sync1));
      if (!sync1.bytes || sync1.sha256.length !== 64) throw new Error('sync url metadata missing: ' + JSON.stringify(sync1));
      if (await peer.readText('origin.txt') !== 'origin\\n' || await peer.readText('peer.txt') !== 'peer\\n') throw new Error('peer sync tree merge failed');
      if ((await peer.verify()).ok !== true) throw new Error('peer verify after sync failed');

      await repo.writeFile('a.txt', 'origin-conflict\\n');
      await repo.stage('a.txt');
      await repo.commit('origin conflict', { timestamp: 1700001070 });
      await peer.writeFile('a.txt', 'peer-conflict\\n');
      await peer.stage('a.txt');
      await peer.commit('peer conflict', { timestamp: 1700001080 });
      const conflictBundle = await repo.exportBundle();
      let conflictError = null;
      try { await peer.syncBundle(conflictBundle, { timestamp: 1700001090 }); } catch (e) { conflictError = e; }
      if (!conflictError || conflictError.code !== 'MERGE_CONFLICT' || !conflictError.conflicts || !conflictError.conflicts.includes('a.txt')) throw new Error('conflict not reported: ' + conflictError);
      const resolvedSync = await peer.syncBundle(conflictBundle, { timestamp: 1700001090, resolutions: { 'a.txt': 'resolved\\n' } });
      if (resolvedSync.status !== 'merged') throw new Error('resolved sync expected merge');
      if (await peer.readText('a.txt') !== 'resolved\\n') throw new Error('resolved content missing');

      const peerBundle = await peer.exportBundle();
      const syncBack = await repo.syncBundle(peerBundle, { timestamp: 1700001100 });
      if (syncBack.status !== 'fast_forward') throw new Error('sync back expected fast_forward got ' + JSON.stringify(syncBack));
      if (await repo.readText('a.txt') !== 'resolved\\n' || await repo.readText('peer.txt') !== 'peer\\n') throw new Error('origin sync back content failed');

      await repo.createBranch('topic');
      await repo.checkout('topic');
      await repo.writeFile('topic.txt', 'topic\\n');
      await repo.stage('topic.txt');
      await repo.commit('topic', { timestamp: 1700001110 });
      await repo.checkout('main');
      const topicBundle = await repo.exportBundle();
      const syncTopic = await peer.syncBundle(topicBundle, { timestamp: 1700001120 });
      if (!syncTopic.added_branches.includes('topic')) throw new Error('branch add not reported: ' + JSON.stringify(syncTopic));
      if (!peer.branches().branches.some((b) => b.name === 'topic')) throw new Error('synced branch missing');

      await repo.createBranch('parallel');
      await repo.checkout('parallel');
      await repo.writeFile('parallel.txt', 'p1\\n');
      await repo.stage('parallel.txt');
      await repo.commit('parallel p1', { timestamp: 1700001130 });
      await repo.checkout('main');
      await peer.createBranch('parallel');
      await peer.checkout('parallel');
      await peer.writeFile('parallel.txt', 'p2\\n');
      await peer.stage('parallel.txt');
      await peer.commit('parallel p2', { timestamp: 1700001140 });
      await peer.checkout('main');
      const parallelBundle = await repo.exportBundle();
      const syncParallel = await peer.syncBundle(parallelBundle, { timestamp: 1700001150 });
      const diverged = syncParallel.diverged_branches.find((b) => b.name === 'parallel');
      if (!diverged || !diverged.remote_tip || !diverged.local_tip) throw new Error('diverged branch report missing: ' + JSON.stringify(syncParallel));
      await peer.checkout('parallel');
      const parallelMerge = await peer.merge(diverged.remote_tip, 'merge parallel', { timestamp: 1700001160, resolutions: { 'parallel.txt': 'parallel-resolved\\n' } });
      if (parallelMerge.status !== 'merged') throw new Error('diverged branch merge failed: ' + JSON.stringify(parallelMerge));
      if (await peer.readText('parallel.txt') !== 'parallel-resolved\\n') throw new Error('diverged branch resolution missing');
      await peer.checkout('main');

      let deleteCurrentRejected = false;
      try { await peer.deleteBranch('main'); } catch (e) { deleteCurrentRejected = /current branch/.test(String(e)); }
      if (!deleteCurrentRejected) throw new Error('deleting current branch accepted');
      await peer.deleteBranch('topic');
      await peer.deleteBranch('parallel');
      if (peer.branches().branches.some((b) => b.name === 'topic')) throw new Error('branch not deleted');

      const other = await LocalRepo.create('browser-other', { author: 'other', repoId: 'repo-browser-other' });
      let mismatchRejected = false;
      try { await other.syncBundle(repoBundle); } catch (e) { mismatchRejected = /repository id mismatch/.test(String(e)); }
      if (!mismatchRejected) throw new Error('repo id mismatch accepted');
      await LocalRepo.remove('browser-other');

      const reopened = await LocalRepo.open('browser-peer');
      if ((await reopened.verify()).ok !== true) throw new Error('reopened peer verify failed');
      if (await reopened.readText('a.txt') !== 'resolved\\n') throw new Error('reopened peer content failed');

      out.textContent = 'SYNC_PASS ' + JSON.stringify({ sync: sync1.status, resolved: resolvedSync.status, back: syncBack.status, topic: syncTopic.status });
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

const s3Objects = new Map();
const s3Server = http.createServer((req, res) => {
  const origin = req.headers.origin || '*';
  const cors = {
    'Access-Control-Allow-Origin': origin,
    'Access-Control-Allow-Methods': 'GET, PUT, OPTIONS',
    'Access-Control-Allow-Headers': 'content-type',
    'Access-Control-Max-Age': '600',
    Vary: 'Origin',
  };
  if (req.method === 'OPTIONS') {
    res.writeHead(204, cors);
    res.end();
    return;
  }
  const pathname = decodeURIComponent(new URL(req.url, 'http://127.0.0.1').pathname);
  if (!String(req.url).includes('X-Amz-Signature=')) {
    res.writeHead(403, cors);
    res.end('missing presign');
    return;
  }
  if (req.method === 'PUT') {
    const chunks = [];
    req.on('data', (chunk) => chunks.push(chunk));
    req.on('end', () => {
      s3Objects.set(pathname, Buffer.concat(chunks));
      res.writeHead(200, { ...cors, ETag: '"fake-etag"' });
      res.end();
    });
    return;
  }
  if (req.method === 'GET') {
    const body = s3Objects.get(pathname);
    if (!body) {
      res.writeHead(404, { ...cors, 'Content-Type': 'application/xml' });
      res.end('<Error><Code>NoSuchKey</Code><Message>missing</Message></Error>');
      return;
    }
    res.writeHead(200, { ...cors, 'Content-Type': 'application/octet-stream', 'Content-Length': body.length });
    res.end(body);
    return;
  }
  res.writeHead(405, cors);
  res.end('method not allowed');
});
await new Promise((resolve) => s3Server.listen(0, '127.0.0.1', resolve));
const s3Port = s3Server.address().port;

const loBin = process.env.LORE_MESH_E2E_LO || path.resolve(webRoot, '../../target/debug/lo');
const e2eTarget = process.env.LORE_MESH_E2E_TARGET;
const e2eEndpoint = process.env.LORE_MESH_E2E_ENDPOINT;
if (Boolean(e2eTarget) !== Boolean(e2eEndpoint)) {
  throw new Error('LORE_MESH_E2E_TARGET and LORE_MESH_E2E_ENDPOINT must be set together');
}
const realObjectStore = Boolean(e2eTarget && e2eEndpoint);
const presignedUrls = {};
if (realObjectStore) {
  const presign = (method, replica, name) => {
    const args = [
      'objectstore', 'presign',
      '--target', e2eTarget,
      '--provider', process.env.LORE_MESH_E2E_PROVIDER || 'compatible',
      '--region', process.env.LORE_MESH_AWS_REGION || 'us-east-1',
      '--endpoint', e2eEndpoint,
      '--path-style',
      '--repo-id', 'repo-browser-sync',
      '--replica', replica,
      '--name', name,
      '--method', method,
      '--expires', '900',
      '--kind', 'wasm',
    ];
    const output = execFileSync(loBin, args, { encoding: 'utf8' });
    return JSON.parse(output).url;
  };
  for (const name of ['base.lmb', 'origin-change.lmb']) {
    presignedUrls['put/replica-a/' + name] = presign('put', 'replica-a', name);
    presignedUrls['get/replica-a/' + name] = presign('get', 'replica-a', name);
  }
}
const html = htmlTemplate
  .replaceAll('__S3_PORT__', String(s3Port))
  .replaceAll('__REAL_OBJECTSTORE__', realObjectStore ? 'true' : 'false')
  .replaceAll('__PRESIGNED_URLS__', JSON.stringify(presignedUrls));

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
  const mergeResult = await evaluate(cdp, sessionId, `window.runScenario('merge')`);
  log.push(`merge: ${mergeResult}`);
  if (!String(mergeResult).startsWith('MERGE_PASS')) throw new Error(`merge phase failed: ${mergeResult}`);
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
  const syncResult = await evaluate(cdp, sessionId, `window.runScenario('sync')`);
  log.push(`sync: ${syncResult}`);
  if (!String(syncResult).startsWith('SYNC_PASS')) throw new Error(`sync phase failed: ${syncResult}`);
  passed = true;
  log.push('BROWSER_LOCAL_VCS PASS');
  console.log(log.join('\n'));
} catch (err) {
  log.push(`BROWSER_LOCAL_VCS FAIL: ${err?.stack || err}`);
  console.error(log.join('\n'));
  process.exitCode = 1;
} finally {
  server.close();
  s3Server.close();
  if (chromeProc) chromeProc.kill('SIGKILL');
  if (userDir) {
    try { fs.rmSync(userDir, { recursive: true, force: true, maxRetries: 10, retryDelay: 100 }); } catch { /* best-effort temp cleanup */ }
  }
}
