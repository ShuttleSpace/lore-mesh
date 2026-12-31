import init, * as core from '../pkg/lo_wasm.js';
import {
  OpfsStore,
  deleteMetadata,
  getMetadata,
  putMetadata,
} from './storage.js';
import { IncrementalSha256 } from './sha256.js';
import {
  deleteSource,
  readSourceSlice,
  stageRepository,
} from './staging.js';

const BUNDLE_MAGIC = new Uint8Array([0x4c, 0x4d, 0x57, 0x42, 0x31, 0, 0, 0]); // LMWB1\0\0\0
const BUNDLE_VERSION = 1;
const BUNDLE_FORMAT = 'loremesh-wasm-bundle-v1';

let wasmReady;
async function ensureWasm() {
  if (!wasmReady) wasmReady = init();
  await wasmReady;
}

function utf8Encode(value) {
  if (typeof value === 'string') return new TextEncoder().encode(value);
  if (value instanceof Uint8Array) return value;
  if (value instanceof ArrayBuffer) return new Uint8Array(value);
  if (ArrayBuffer.isView(value)) return new Uint8Array(value.buffer, value.byteOffset, value.byteLength);
  throw new Error('content must be string or Uint8Array');
}

function utf8Decode(bytes) {
  return new TextDecoder().decode(bytes);
}

function readU32(view, offset) {
  return view.getUint32(offset, true);
}

function writeU32(view, offset, value) {
  view.setUint32(offset, value, true);
}

function bytesEqual(a, b) {
  if (a.length !== b.length) return false;
  for (let i = 0; i < a.length; i += 1) if (a[i] !== b[i]) return false;
  return true;
}

function hasOwn(object, key) {
  return Object.prototype.hasOwnProperty.call(object, key);
}

function normalizeCoreError(err) {
  const message = err instanceof Error ? err.message : String(err);
  const prefix = 'merge conflict: ';
  if (message.startsWith(prefix)) {
    const error = new Error(message);
    error.code = 'MERGE_CONFLICT';
    error.conflicts = message
      .slice(prefix.length)
      .split(',')
      .map((item) => item.trim())
      .filter(Boolean);
    return error;
  }
  return err instanceof Error ? err : new Error(message);
}

function normalizeRemoteUrl(url) {
  if (typeof url !== 'string' || !url.trim()) throw new Error('bundle URL is required');
  let parsed;
  try {
    parsed = new URL(url);
  } catch {
    throw new Error('invalid bundle URL');
  }
  if (parsed.protocol !== 'https:' && parsed.protocol !== 'http:') {
    throw new Error('bundle URL must use http or https');
  }
  return parsed.toString();
}

async function fetchRemote(url, init, action) {
  if (typeof globalThis.fetch !== 'function') throw new Error('fetch is unavailable in this context');
  let response;
  try {
    response = await globalThis.fetch(url, init);
  } catch (err) {
    throw new Error(`${action} failed: ${err && err.message ? err.message : err}`);
  }
  if (!response.ok) {
    let detail = '';
    try {
      detail = (await response.text()).slice(0, 200);
    } catch {
      // Ignore unreadable error bodies.
    }
    throw new Error(`${action} failed: HTTP ${response.status}${detail ? ` ${detail}` : ''}`);
  }
  return response;
}

export class LocalRepo {
  constructor({ name, repoId, storeId, stateJson, author, base, objectStore, worktreeStore }) {
    this.name = name;
    this.repoId = repoId;
    this.storeId = storeId;
    this.stateJson = stateJson;
    this.data = JSON.parse(stateJson);
    this.author = author || 'browser@local';
    this.base = base;
    this.objectStore = objectStore;
    this.worktreeStore = worktreeStore;
  }

  static async capabilities() {
    await ensureWasm();
    const picker = typeof globalThis.showSaveFilePicker === 'function'
      && typeof globalThis.showOpenFilePicker === 'function';
    const backgroundSyncAvailable = (
      'SyncManager' in globalThis
      || (typeof ServiceWorkerRegistration !== 'undefined'
        && 'sync' in ServiceWorkerRegistration.prototype)
    ) && Boolean(globalThis.navigator?.serviceWorker?.register);
    let persisted = false;
    let estimate = null;
    try {
      if (globalThis.navigator?.storage?.persisted) persisted = await navigator.storage.persisted();
      if (globalThis.navigator?.storage?.estimate) estimate = await navigator.storage.estimate();
    } catch {
      // Storage Manager is not available in every worker/browser context.
    }
    return {
      localVcs: true,
      wasm: true,
      wasmVersion: core.version(),
      persistence: ['opfs', 'indexeddb'],
      bundleFormat: BUNDLE_FORMAT,
      filePicker: picker ? 'file-system-access' : 'download-input-fallback',
      remoteSync: 'lo-server-object-bundle-gateway',
      objectStoreGateway: true,
      bucketLatestDiscovery: true,
      presignedUrlRefresh: true,
      backgroundUpload: backgroundSyncAvailable
        ? 'service-worker-background-sync-or-indexeddb-queue'
        : 'indexeddb-queue-page-open',
      backgroundUploadRequiresOpenPage: !backgroundSyncAvailable,
      multipartUpload: true,
      streamingExport: true,
      resumableUpload: true,
      crossReplicaLatest: true,
      mutableRepositoryIndex: true,
      repositoryIndexLease: true,
      storageUsage: 'opfs-indexeddb-logical-bytes',
      bundleSync: true,
      presignedUrlSync: true,
      nativeServer: false,
      arbitraryPathAccess: false,
      backgroundExecution: backgroundSyncAvailable
        ? 'service-worker-background-sync'
        : 'page-open-queue',
      persisted,
      estimate,
      adapter: 'experimental-lore-free-local-vcs',
    };
  }

  async requestPersistentStorage() {
    if (!globalThis.navigator?.storage?.persist) return false;
    return navigator.storage.persist();
  }

  async storageUsage(options = {}) {
    const objects = await this.objectStore.usage();
    const worktree = await this.worktreeStore.usage();
    const metadataBytes = new TextEncoder().encode(this.stateJson).byteLength;
    let estimate = null;
    try {
      if (globalThis.navigator?.storage?.estimate) {
        const raw = await navigator.storage.estimate();
        estimate = {
          usage_bytes: Number.isFinite(raw?.usage) ? raw.usage : null,
          quota_bytes: Number.isFinite(raw?.quota) ? raw.quota : null,
          usage_details: raw?.usageDetails || null,
        };
      }
    } catch {
      // The estimate is advisory and may be unavailable in private/worker contexts.
    }
    let persisted = null;
    try {
      if (globalThis.navigator?.storage?.persisted) {
        persisted = await navigator.storage.persisted();
      }
    } catch {
      // Keep null when Storage Manager is unavailable.
    }
    const usage = {
      measurement: 'logical-opfs-file-bytes',
      repo_id: this.repoId,
      store_id: this.storeId,
      name: this.name,
      objects: { files: objects.files, bytes: objects.bytes },
      worktree: { files: worktree.files, bytes: worktree.bytes },
      metadata: {
        bytes: metadataBytes,
        storage: 'indexeddb',
        note: 'UTF-8 state size; IndexedDB overhead is not included',
      },
      local_total_bytes: objects.bytes + worktree.bytes + metadataBytes,
      browser_estimate: estimate,
      persisted,
      captured_at_ms: Date.now(),
    };
    if (options.updateMetadata !== false) {
      const meta = await getMetadata(this.name);
      if (meta) {
        meta.storage_usage = usage;
        meta.updated_at = Date.now();
        await putMetadata(meta);
      }
    }
    return usage;
  }

  static async create(name, options = {}) {
    await ensureWasm();
    if (typeof name !== 'string' || !name.trim()) throw new Error('repository name is required');
    if (await getMetadata(name)) throw new Error(`repository ${name} already exists`);
    const repoId = options.repoId || `repo-${crypto.randomUUID().replace(/-/g, '')}`;
    const storeId = `store-${crypto.randomUUID().replace(/-/g, '')}`;
    const stateJson = core.init(name, repoId);
    const base = await OpfsStore.open();
    const objectStore = await base.repoStore(storeId, 'objects');
    const worktreeStore = await base.repoStore(storeId, 'worktree');
    await putMetadata({ name, repo_id: repoId, store_id: storeId, state_json: stateJson, updated_at: Date.now() });
    return new LocalRepo({ name, repoId, storeId, stateJson, author: options.author, base, objectStore, worktreeStore });
  }

  static async open(name, options = {}) {
    await ensureWasm();
    const meta = await getMetadata(name);
    if (!meta) throw new Error(`repository ${name} not found`);
    core.validate_state(meta.state_json);
    const base = await OpfsStore.open();
    const storeId = meta.store_id || meta.repo_id;
    const objectStore = await base.repoStore(storeId, 'objects');
    const worktreeStore = await base.repoStore(storeId, 'worktree');
    const repo = new LocalRepo({
      name,
      repoId: meta.repo_id,
      storeId,
      stateJson: meta.state_json,
      author: options.author || meta.author,
      base,
      objectStore,
      worktreeStore,
    });
    await repo._withRepoLock(() => repo._reconcileWorktree());
    return repo;
  }

  static async exists(name) {
    return Boolean(await getMetadata(name));
  }

  static async remove(name) {
    const meta = await getMetadata(name);
    if (!meta) return false;
    const remove = async () => {
      const current = await getMetadata(name);
      if (!current) return false;
      const base = await OpfsStore.open();
      await base.removeRepo(current.store_id || current.repo_id);
      await deleteMetadata(name);
      return true;
    };
    const locks = globalThis.navigator?.locks;
    if (locks?.request) {
      return locks.request(`loremesh-repo:${meta.store_id || meta.repo_id}`, remove);
    }
    return remove();
  }

  async _withRepoLock(action) {
    const execute = async () => {
      const meta = await getMetadata(this.name);
      if (!meta) throw new Error(`repository ${this.name} not found`);
      if (meta.store_id && meta.store_id !== this.storeId) {
        throw new Error(`repository ${this.name} storage id changed`);
      }
      core.validate_state(meta.state_json);
      this.stateJson = meta.state_json;
      this.data = JSON.parse(meta.state_json);
      return action();
    };
    const locks = globalThis.navigator?.locks;
    if (locks?.request) {
      return locks.request(`loremesh-repo:${this.storeId}`, execute);
    }
    return execute();
  }

  async _persist(nextStateJson) {
    const parsed = JSON.parse(nextStateJson);
    const existing = await getMetadata(this.name);
    await putMetadata({
      ...(existing || {}),
      name: this.name,
      repo_id: parsed.repo_id,
      store_id: this.storeId,
      state_json: nextStateJson,
      author: this.author,
      updated_at: Date.now(),
    });
    this.stateJson = nextStateJson;
    this.data = parsed;
  }

  async _writeObject(hash, bytes) {
    const data = bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes);
    const actual = core.hash_bytes(data);
    if (actual !== hash) throw new Error(`object hash mismatch: expected ${hash}, got ${actual}`);
    await this.objectStore.writeFile(hash, data);
  }

  async _readObject(hash) {
    const bytes = await this.objectStore.readFile(hash);
    const actual = core.hash_bytes(bytes);
    if (actual !== hash) throw new Error(`object ${hash} failed integrity check`);
    return bytes;
  }

  async _reconcileWorktree() {
    const files = await this.worktreeStore.listFiles();
    let next = this.stateJson;
    const present = new Set(files);
    for (const path of files) {
      const bytes = await this.worktreeStore.readFile(path);
      const hash = core.hash_bytes(bytes);
      let objectExists = true;
      try {
        await this._readObject(hash);
      } catch {
        objectExists = false;
      }
      if (!objectExists) await this._writeObject(hash, bytes);
      if (next !== this.stateJson || this.data.worktree[path] !== hash) {
        next = core.record_worktree(next, path, hash);
      } else if (this.data.worktree[path] !== hash) {
        next = core.record_worktree(next, path, hash);
      }
    }
    for (const path of Object.keys(this.data.worktree)) {
      if (!present.has(path)) next = core.remove_worktree(next, path);
    }
    if (next !== this.stateJson) await this._persist(next);
  }

  async _materializeTree(tree) {
    const blobs = new Map();
    for (const hash of new Set(Object.values(tree))) blobs.set(hash, await this._readObject(hash));
    for (const [path, hash] of Object.entries(tree)) {
      await this.worktreeStore.writeFile(path, blobs.get(hash));
    }
    const stale = await this.worktreeStore.listFiles();
    for (const path of stale) {
      if (!Object.prototype.hasOwnProperty.call(tree, path)) await this.worktreeStore.deleteFile(path);
    }
  }

  async _prepareExplicitResolutions(resolutions) {
    if (!resolutions) return {};
    const prepared = {};
    for (const [path, content] of Object.entries(resolutions)) {
      if (content === null) {
        prepared[path] = null;
        continue;
      }
      if (content === undefined) throw new Error(`resolution for ${path} must be content or null`);
      const bytes = utf8Encode(content);
      const hash = core.hash_bytes(bytes);
      await this._writeObject(hash, bytes);
      prepared[path] = hash;
    }
    return prepared;
  }

  async _autoMergeResolutions(plan, explicitResolutions) {
    if (!plan || plan.status !== 'merge') return {};
    const baseTree = plan.base_tree || {};
    const oursTree = plan.ours_tree || {};
    const theirsTree = plan.theirs_tree || {};
    const paths = new Set([
      ...Object.keys(baseTree),
      ...Object.keys(oursTree),
      ...Object.keys(theirsTree),
    ]);
    const prepared = {};
    for (const path of paths) {
      if (explicitResolutions && hasOwn(explicitResolutions, path)) continue;
      const baseHash = baseTree[path];
      const oursHash = oursTree[path];
      const theirsHash = theirsTree[path];
      if (!baseHash || !oursHash || !theirsHash) continue;
      if (oursHash === theirsHash || oursHash === baseHash || theirsHash === baseHash) continue;
      const [baseBytes, oursBytes, theirsBytes] = await Promise.all([
        this._readObject(baseHash),
        this._readObject(oursHash),
        this._readObject(theirsHash),
      ]);
      let result;
      try {
        result = JSON.parse(core.merge_text(baseBytes, oursBytes, theirsBytes));
      } catch (err) {
        throw normalizeCoreError(err);
      }
      if (result.status !== 'clean' || typeof result.merged !== 'string') continue;
      const mergedBytes = utf8Encode(result.merged);
      const hash = core.hash_bytes(mergedBytes);
      await this._writeObject(hash, mergedBytes);
      prepared[path] = hash;
    }
    return prepared;
  }

  async _prepareMergeResolutions(plan, explicitResolutions) {
    const explicit = await this._prepareExplicitResolutions(explicitResolutions);
    const automatic = await this._autoMergeResolutions(plan, explicit);
    return JSON.stringify({ ...automatic, ...explicit });
  }

  status() {
    return JSON.parse(core.status(this.stateJson));
  }

  diff() {
    return JSON.parse(core.diff(this.stateJson));
  }

  branches() {
    return {
      current: this.data.head,
      branches: Object.entries(this.data.branches).map(([name, tip]) => ({ name, tip })),
    };
  }

  log(limit = 20) {
    return JSON.parse(core.log(this.stateJson, limit));
  }

  async readFile(path) {
    return this.worktreeStore.readFile(path);
  }

  async readText(path) {
    return utf8Decode(await this.worktreeStore.readFile(path));
  }

  async writeFile(path, content) {
    return this._withRepoLock(async () => {
      const bytes = utf8Encode(content);
      const hash = core.hash_bytes(bytes);
      const next = core.record_worktree(this.stateJson, path, hash);
      await this._writeObject(hash, bytes);
      await this.worktreeStore.writeFile(path, bytes);
      await this._persist(next);
      return { path, hash, size: bytes.length };
    });
  }

  async deleteFile(path) {
    return this._withRepoLock(async () => {
      const next = core.remove_worktree(this.stateJson, path);
      await this.worktreeStore.deleteFile(path);
      await this._persist(next);
      return { path, deleted: true };
    });
  }

  async stage(path) {
    return this._withRepoLock(async () => {
      let bytes;
      try {
        bytes = await this.worktreeStore.readFile(path);
      } catch (err) {
        if (err?.name === 'NotFoundError') {
          const next = core.stage_delete(this.stateJson, path);
          await this._persist(next);
          return { path, status: 'deleted' };
        }
        throw err;
      }
      const hash = core.hash_bytes(bytes);
      const next = core.stage(this.stateJson, path, hash);
      await this._writeObject(hash, bytes);
      await this._persist(next);
      return { path, hash, status: 'staged' };
    });
  }

  async stageAll() {
    return this._withRepoLock(async () => {
      const files = await this.worktreeStore.listFiles();
      const present = new Set(files);
      let next = this.stateJson;
      for (const path of files) {
        const bytes = await this.worktreeStore.readFile(path);
        const hash = core.hash_bytes(bytes);
        await this._writeObject(hash, bytes);
        next = core.stage(next, path, hash);
      }
      const indexPaths = Object.keys(JSON.parse(next).index);
      for (const path of indexPaths) {
        if (!present.has(path)) next = core.stage_delete(next, path);
      }
      await this._persist(next);
      return this.status();
    });
  }

  async unstage(path) {
    return this._withRepoLock(async () => {
      const next = core.unstage(this.stateJson, path);
      await this._persist(next);
      return this.status();
    });
  }

  async commit(message, options = {}) {
    return this._withRepoLock(async () => {
      const author = options.author || this.author;
      const timestamp = BigInt(options.timestamp ?? Math.floor(Date.now() / 1000));
      const next = core.commit(this.stateJson, message, author, timestamp);
      await this._persist(next);
      return this.log(1)[0];
    });
  }

  async createBranch(name) {
    return this._withRepoLock(async () => {
      const next = core.create_branch(this.stateJson, name);
      await this._persist(next);
      return this.branches();
    });
  }

  async checkout(branch) {
    return this._withRepoLock(async () => {
      const next = core.checkout(this.stateJson, branch);
      if (next === this.stateJson || branch === this.data.head) {
        return { branch, files: Object.keys(this.data.worktree).length, changed: false };
      }
      const nextData = JSON.parse(next);
      const tip = nextData.branches[branch];
      const tree = tip ? nextData.commits[tip].tree : {};
      await this._materializeTree(tree);
      await this._persist(next);
      return { branch, files: Object.keys(tree).length, changed: true };
    });
  }

  async merge(rev, message, options = {}) {
    return this._withRepoLock(async () => {
      if (!this.status().clean) {
        throw new Error('working tree has uncommitted changes; commit before merging');
      }
      const author = options.author || this.author;
      const timestamp = BigInt(options.timestamp ?? Math.floor(Date.now() / 1000));
      const plan = JSON.parse(core.merge_plan(this.stateJson, rev));
      const resolutionsJson = await this._prepareMergeResolutions(plan, options.resolutions);
      let next;
      try {
        next = core.merge(this.stateJson, rev, message, author, timestamp, resolutionsJson);
      } catch (err) {
        throw normalizeCoreError(err);
      }
      const previousHead = this.data.branches[this.data.head] ?? null;
      const nextData = JSON.parse(next);
      const nextHead = nextData.branches[nextData.head] ?? null;
      if (nextHead === previousHead) {
        return { status: 'up_to_date', branch: nextData.head, previousHead, head: nextHead, commit: null };
      }
      const createdCommit = nextHead !== null
        && !Object.prototype.hasOwnProperty.call(this.data.commits, nextHead);
      const tree = nextHead ? nextData.commits[nextHead].tree : {};
      await this._materializeTree(tree);
      await this._persist(next);
      return {
        status: createdCommit ? 'merged' : 'fast_forward',
        branch: nextData.head,
        previousHead,
        head: nextHead,
        commit: createdCommit ? nextData.commits[nextHead] : null,
      };
    });
  }

  async deleteBranch(name) {
    return this._withRepoLock(async () => {
      const next = core.delete_branch(this.stateJson, name);
      await this._persist(next);
      return this.branches();
    });
  }

  async syncBundle(input, options = {}) {
    return this._withRepoLock(async () => {
      const { manifest, stateJson, objects } = await LocalRepo.parseBundle(input);
      if (manifest.state.repo_id !== this.data.repo_id) {
        throw new Error(`repository id mismatch: bundle ${manifest.state.repo_id} != local ${this.data.repo_id}`);
      }
      if (!this.status().clean) {
        throw new Error('working tree has uncommitted changes; commit or discard before sync');
      }
      for (const [hash, bytes] of objects) {
        await this._writeObject(hash, bytes);
      }
      const author = options.author || this.author;
      const timestamp = BigInt(options.timestamp ?? Math.floor(Date.now() / 1000));
      const message = options.message || 'sync merge';
      const plan = JSON.parse(core.sync_merge_plan(this.stateJson, stateJson));
      const resolutionsJson = await this._prepareMergeResolutions(plan, options.resolutions);
      let result;
      try {
        result = JSON.parse(core.import_bundle_state(
          this.stateJson,
          stateJson,
          message,
          author,
          timestamp,
          resolutionsJson,
        ));
      } catch (err) {
        throw normalizeCoreError(err);
      }
      const previousHead = this.data.branches[this.data.head] ?? null;
      const nextHead = result.state.branches[result.state.head] ?? null;
      if (nextHead !== previousHead) {
        const tree = nextHead ? result.state.commits[nextHead].tree : {};
        await this._materializeTree(tree);
      }
      await this._persist(JSON.stringify(result.state));
      return result.report;
    });
  }

  async syncFromFile(file, options = {}) {
    if (!file || typeof file.arrayBuffer !== 'function') throw new Error('a File/Blob is required');
    return this.syncBundle(new Uint8Array(await file.arrayBuffer()), options);
  }

  async publishBundle(url) {
    const target = normalizeRemoteUrl(url);
    const bytes = await this.exportBundle();
    await fetchRemote(target, { method: 'PUT', body: bytes }, 'bundle upload');
    return { bytes: bytes.length, sha256: core.hash_bytes(bytes), uploaded: true };
  }

  async syncBundleFromUrl(url, options = {}) {
    const target = normalizeRemoteUrl(url);
    const response = await fetchRemote(target, { method: 'GET', cache: 'no-store' }, 'bundle download');
    const bytes = new Uint8Array(await response.arrayBuffer());
    const report = await this.syncBundle(bytes, options);
    return { ...report, bytes: bytes.length, sha256: core.hash_bytes(bytes) };
  }

  async publishToServer(client, options = {}) {
    if (!client || typeof client.uploadBundle !== 'function') {
      throw new Error('a LoServerClient is required');
    }
    const replicaId = options.replicaId;
    const name = options.name || `${this.name}-${Date.now()}.lmb`;
    const transport = options.transport || 'gateway';
    if (!['gateway', 'presigned', 'multipart'].includes(transport)) {
      throw new Error('transport must be gateway, presigned or multipart');
    }
    if (transport === 'multipart') {
      if (typeof client.uploadMultipartSource !== 'function') {
        throw new Error('LoServerClient does not support multipart uploads');
      }
      const source = await stageRepository(this, { chunkSize: options.chunkSize });
      try {
        const uploaded = await client.uploadMultipartSource({
          repoId: this.repoId,
          replicaId,
          name,
          contentSha256: source.sha256,
          size: source.size,
          readRange: (start, length) => readSourceSlice(source, start, length),
          partSize: options.partSize,
          expiresSeconds: options.expiresSeconds,
          signal: options.signal,
          operationId: options.operationId,
        });
        return {
          uploaded: true,
          transport,
          repo_id: this.repoId,
          replica_id: replicaId,
          name,
          bytes: source.size,
          sha256: source.sha256,
          server: uploaded,
        };
      } finally {
        await deleteSource(source).catch(() => undefined);
      }
    }
    const bytes = await this.exportBundle();
    const sha256 = core.hash_bytes(bytes);
    let uploaded;
    if (transport === 'gateway') {
      uploaded = await client.uploadBundle(this.repoId, replicaId, name, bytes, {
        signal: options.signal,
        operationId: options.operationId,
      });
      if (uploaded?.content_sha256 && uploaded.content_sha256 !== sha256) {
        throw new Error('Lo Server gateway upload hash mismatch');
      }
    } else {
      uploaded = await client.uploadBundleViaPresign(this.repoId, replicaId, name, bytes, {
        expiresSeconds: options.expiresSeconds,
        signal: options.signal,
        operationId: options.operationId,
      });
      if (typeof client.indexBundle === 'function') {
        const indexed = await client.indexBundle(this.repoId, replicaId, name, {
          signal: options.signal,
          operationId: options.operationId,
        });
        uploaded = { ...uploaded, ...indexed, indexed: indexed?.indexed !== false };
      }
    }
    return {
      uploaded: true,
      transport,
      repo_id: this.repoId,
      replica_id: replicaId,
      name,
      bytes: bytes.length,
      sha256,
      server: uploaded,
    };
  }

  async syncFromServer(client, options = {}) {
    if (!client || typeof client.latestBundle !== 'function') {
      throw new Error('a LoServerClient is required');
    }
    let name = options.bundleName;
    let latest = null;
    let initialPresigned = null;
    let replicaId = options.replicaId;
    if (!name) {
      if (replicaId) {
        latest = await client.latestBundle(this.repoId, replicaId);
      } else if (typeof client.repositoryLatest === 'function') {
        latest = await client.repositoryLatest(this.repoId, { signal: options.signal });
        replicaId = latest?.replica || null;
      } else {
        throw new Error('replicaId is required when cross-replica latest is unavailable');
      }
      if (!latest?.object) {
        const head = this.data.branches[this.data.head] ?? null;
        return {
          status: 'up_to_date',
          previous_head: head,
          head,
          commits_imported: 0,
          added_branches: [],
          fast_forwarded_branches: [],
          diverged_branches: [],
          discovered: false,
          object: null,
        };
      }
      name = latest.object.name;
      initialPresigned = latest;
    }
    if (!replicaId) {
      throw new Error('a publisher replicaId is required to download the bundle');
    }
    const fetched = await client.downloadBundleViaPresign(
      this.repoId,
      replicaId,
      name,
      {
        initialPresigned,
        expiresSeconds: options.expiresSeconds,
        signal: options.signal,
      },
    );
    const sha256 = core.hash_bytes(fetched.bytes);
    if (fetched.contentSha256 && fetched.contentSha256 !== sha256) {
      throw new Error('downloaded bundle hash header mismatch');
    }
    const report = await this.syncBundle(fetched.bytes, options);
    return {
      ...report,
      discovered: Boolean(latest),
      object: latest?.object || { name },
      bytes: fetched.bytes.length,
      sha256,
    };
  }

  static async importFromServer(client, options = {}) {
    if (!client || typeof client.latestBundle !== 'function') {
      throw new Error('a LoServerClient is required');
    }
    if (!options.repoId) throw new Error('repoId is required');
    let name = options.bundleName;
    let latest = null;
    let initialPresigned = null;
    let replicaId = options.replicaId;
    if (!name) {
      if (replicaId) {
        latest = await client.latestBundle(options.repoId, replicaId);
      } else if (typeof client.repositoryLatest === 'function') {
        latest = await client.repositoryLatest(options.repoId, { signal: options.signal });
        replicaId = latest?.replica || null;
      } else {
        throw new Error('replicaId is required when cross-replica latest is unavailable');
      }
      if (!latest?.object) return null;
      name = latest.object.name;
      initialPresigned = latest;
    }
    if (!replicaId) {
      throw new Error('a publisher replicaId is required to download the bundle');
    }
    const fetched = await client.downloadBundleViaPresign(
      options.repoId,
      replicaId,
      name,
      {
        initialPresigned,
        expiresSeconds: options.expiresSeconds,
        signal: options.signal,
      },
    );
    return LocalRepo.importBundle(fetched.bytes, options);
  }

  static async importBundleFromUrl(url, options = {}) {
    const target = normalizeRemoteUrl(url);
    const response = await fetchRemote(target, { method: 'GET', cache: 'no-store' }, 'bundle download');
    const bytes = new Uint8Array(await response.arrayBuffer());
    return LocalRepo.importBundle(bytes, options);
  }

  async show(rev, path) {
    const hash = core.show_path(this.stateJson, rev, path);
    return this._readObject(hash);
  }

  async showText(rev, path) {
    return utf8Decode(await this.show(rev, path));
  }

  async verify() {
    core.validate_state(this.stateJson);
    const hashes = JSON.parse(core.referenced_hashes(this.stateJson));
    for (const hash of hashes) await this._readObject(hash);
    const files = await this.worktreeStore.listFiles();
    for (const path of files) {
      const bytes = await this.worktreeStore.readFile(path);
      const hash = core.hash_bytes(bytes);
      if (this.data.worktree[path] !== hash) throw new Error(`worktree metadata mismatch for ${path}`);
    }
    const tracked = Object.keys(this.data.worktree);
    if (tracked.length !== files.length) throw new Error('worktree metadata lists missing files');
    return { ok: true, objects: hashes.length, worktreeFiles: files.length, head: this.data.branches[this.data.head] };
  }

  async *exportBundleStream(options = {}) {
    const hashes = JSON.parse(core.referenced_hashes(this.stateJson));
    const chunkSize = Number.isSafeInteger(options.chunkSize) && options.chunkSize > 0
      ? Math.min(options.chunkSize, 16 * 1024 * 1024)
      : 256 * 1024;
    const objectsMeta = [];
    let total = 0;
    for (const hash of hashes) {
      const size = await this.objectStore.fileSize(hash);
      objectsMeta.push({ hash, size });
      total += size;
    }
    const manifestJson = core.bundle_manifest(this.stateJson, JSON.stringify(objectsMeta));
    const manifestBytes = new TextEncoder().encode(manifestJson);
    const header = new Uint8Array(16);
    header.set(BUNDLE_MAGIC, 0);
    const view = new DataView(header.buffer);
    writeU32(view, 8, BUNDLE_VERSION);
    writeU32(view, 12, manifestBytes.length);
    yield header;
    if (manifestBytes.length > 0) yield manifestBytes;

    for (const entry of objectsMeta) {
      const hasher = new IncrementalSha256();
      let offset = 0;
      while (offset < entry.size) {
        const length = Math.min(chunkSize, entry.size - offset);
        const chunk = await this.objectStore.readRange(entry.hash, offset, length);
        if (chunk.byteLength !== length) {
          throw new Error(`object ${entry.hash} was truncated while exporting`);
        }
        hasher.update(chunk);
        yield chunk;
        offset += length;
      }
      if (hasher.digestHex() !== entry.hash) {
        throw new Error(`object ${entry.hash} failed integrity check during export`);
      }
    }
    if (total < 0) throw new Error('negative bundle size');
  }

  async exportBundle(options = {}) {
    const chunks = [];
    let size = 0;
    for await (const chunk of this.exportBundleStream(options)) {
      chunks.push(chunk);
      size += chunk.byteLength;
    }
    const out = new Uint8Array(size);
    let offset = 0;
    for (const chunk of chunks) {
      out.set(chunk, offset);
      offset += chunk.byteLength;
    }
    return out;
  }

  static async parseBundle(input) {
    await ensureWasm();
    const bytes = input instanceof Uint8Array ? input : new Uint8Array(input);
    if (bytes.length < 16) throw new Error('bundle too short');
    if (!bytesEqual(bytes.subarray(0, 8), BUNDLE_MAGIC)) throw new Error('bad bundle magic');
    const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
    if (readU32(view, 8) !== BUNDLE_VERSION) throw new Error('unsupported bundle version');
    const manifestLen = readU32(view, 12);
    if (16 + manifestLen > bytes.length) throw new Error('truncated bundle manifest');
    const manifestJson = utf8Decode(bytes.subarray(16, 16 + manifestLen));
    const manifest = JSON.parse(manifestJson);
    if (manifest.format !== BUNDLE_FORMAT || manifest.manifest_version !== 1) {
      throw new Error('unsupported bundle format');
    }
    const stateJson = JSON.stringify(manifest.state);
    core.validate_state(stateJson);
    const seen = new Set();
    let offset = 16 + manifestLen;
    const objects = new Map();
    for (const entry of manifest.objects) {
      if (!entry || typeof entry.hash !== 'string' || typeof entry.size !== 'number' || entry.size < 0) {
        throw new Error('invalid bundle object entry');
      }
      if (seen.has(entry.hash)) throw new Error('duplicate bundle object');
      seen.add(entry.hash);
      if (offset + entry.size > bytes.length) throw new Error('truncated bundle object');
      const data = bytes.subarray(offset, offset + entry.size);
      const actual = core.hash_bytes(data);
      if (actual !== entry.hash) throw new Error(`bundle object ${entry.hash} hash mismatch`);
      objects.set(entry.hash, data);
      offset += entry.size;
    }
    if (offset !== bytes.length) throw new Error('trailing bytes in bundle');
    const referenced = JSON.parse(core.referenced_hashes(stateJson));
    for (const hash of referenced) if (!objects.has(hash)) throw new Error(`bundle missing object ${hash}`);
    return { manifest, stateJson, objects };
  }

  static async importBundle(input, options = {}) {
    const { manifest, stateJson, objects } = await LocalRepo.parseBundle(input);
    const name = options.name || manifest.state.name;
    if (await getMetadata(name)) throw new Error(`repository ${name} already exists`);
    const repoId = options.repoId
      || (options.preserveRepoId === false
        ? `repo-${crypto.randomUUID().replace(/-/g, '')}`
        : manifest.state.repo_id);
    const storeId = `store-${crypto.randomUUID().replace(/-/g, '')}`;
    const nextState = core.rename_state(stateJson, repoId, name);
    core.validate_state(nextState);
    const data = JSON.parse(nextState);
    const base = await OpfsStore.open();
    const objectStore = await base.repoStore(storeId, 'objects');
    const worktreeStore = await base.repoStore(storeId, 'worktree');
    for (const [hash, bytes] of objects) {
      await objectStore.writeFile(hash, bytes);
    }
    for (const [path, hash] of Object.entries(data.worktree)) {
      const bytes = objects.get(hash);
      if (!bytes) throw new Error(`bundle worktree object ${hash} missing`);
      await worktreeStore.writeFile(path, bytes);
    }
    await putMetadata({
      name,
      repo_id: repoId,
      store_id: storeId,
      state_json: nextState,
      author: options.author,
      updated_at: Date.now(),
    });
    return new LocalRepo({
      name,
      repoId,
      storeId,
      stateJson: nextState,
      author: options.author,
      base,
      objectStore,
      worktreeStore,
    });
  }

  async exportBundleFile(filename = `${this.name}.lmb`) {
    const bytes = await this.exportBundle();
    if (typeof globalThis.showSaveFilePicker === 'function') {
      try {
        const handle = await globalThis.showSaveFilePicker({
          suggestedName: filename,
          types: [{ description: 'Lo WASM local repository bundle', accept: { 'application/octet-stream': ['.lmb'] } }],
        });
        const writable = await handle.createWritable();
        await writable.write(bytes);
        await writable.close();
        return { method: 'file-system-access', filename, bytes: bytes.length };
      } catch (err) {
        if (err?.name === 'AbortError') return null;
        if (err?.name !== 'SecurityError' && err?.name !== 'NotAllowedError') throw err;
      }
    }
    if (typeof document === 'undefined') throw new Error('file export requires a document or File System Access API');
    const blob = new Blob([bytes], { type: 'application/octet-stream' });
    const url = URL.createObjectURL(blob);
    const anchor = document.createElement('a');
    anchor.href = url;
    anchor.download = filename;
    anchor.style.display = 'none';
    document.body.appendChild(anchor);
    anchor.click();
    anchor.remove();
    setTimeout(() => URL.revokeObjectURL(url), 1000);
    return { method: 'download', filename, bytes: bytes.length };
  }

  static async pickBundleFile() {
    if (typeof globalThis.showOpenFilePicker === 'function') {
      try {
        const [handle] = await globalThis.showOpenFilePicker({
          multiple: false,
          types: [{ description: 'Lo WASM local repository bundle', accept: { 'application/octet-stream': ['.lmb'] } }],
        });
        return handle.getFile();
      } catch (err) {
        if (err?.name === 'AbortError') return null;
        if (err?.name !== 'SecurityError' && err?.name !== 'NotAllowedError') throw err;
      }
    }
    if (typeof document === 'undefined') throw new Error('file import requires a document or File System Access API');
    return new Promise((resolve, reject) => {
      const input = document.createElement('input');
      input.type = 'file';
      input.accept = '.lmb,application/octet-stream';
      input.style.display = 'none';
      input.onchange = () => {
        const file = input.files && input.files[0];
        input.remove();
        if (file) resolve(file);
        else reject(new Error('no file selected'));
      };
      input.oncancel = () => {
        input.remove();
        reject(new Error('file selection cancelled'));
      };
      document.body.appendChild(input);
      input.click();
    });
  }

  static async importFromFile(file, options = {}) {
    if (!file || typeof file.arrayBuffer !== 'function') throw new Error('a File/Blob is required');
    return LocalRepo.importBundle(new Uint8Array(await file.arrayBuffer()), options);
  }

  async importFromPicker(options = {}) {
    const file = await LocalRepo.pickBundleFile();
    if (!file) return null;
    return LocalRepo.importFromFile(file, options);
  }
}
