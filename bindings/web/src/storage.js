// Browser persistence adapters: OPFS for blobs/worktree, IndexedDB for metadata.

const DB_NAME = 'loremesh-wasm';
const DB_VERSION = 1;
const STORE = 'repos';
const REPO_ROOT = 'loremesh-wasm';
const UPLOAD_ROOT = 'loremesh-uploads';

export function normalizeStorageError(error, action = 'storage operation') {
  const name = error?.name || '';
  const code = error?.code;
  const quota = name === 'QuotaExceededError'
    || name === 'NS_ERROR_DOM_QUOTA_REACHED'
    || code === 22
    || code === 1014;
  if (quota) {
    const normalized = new Error(
      `${action} failed: browser storage quota exceeded; free space or export a bundle`,
    );
    normalized.code = 'STORAGE_QUOTA_EXCEEDED';
    normalized.name = 'QuotaExceededError';
    normalized.cause = error;
    return normalized;
  }
  return error instanceof Error ? error : new Error(`${action} failed: ${String(error)}`);
}

export async function writeWritableAtomically(writable, bytes) {
  const data = bytes instanceof Uint8Array ? bytes.slice() : new Uint8Array(bytes);
  let closed = false;
  try {
    await writable.truncate(0);
    await writable.write(data);
    await writable.close();
    closed = true;
  } catch (error) {
    if (!closed && typeof writable.abort === 'function') {
      try {
        await writable.abort();
      } catch {
        // The original write failure is more actionable than an abort failure.
      }
    }
    throw normalizeStorageError(error, 'OPFS write');
  }
}

async function writeChunks(writable, chunks, onChunk) {
  let total = 0;
  await writable.truncate(0);
  for await (const value of chunks) {
    const data = value instanceof Uint8Array ? value : new Uint8Array(value);
    if (data.byteLength === 0) continue;
    await writable.write(data);
    total += data.byteLength;
    if (onChunk) onChunk(data, total);
  }
  await writable.close();
  return total;
}

export function validateLogicalPath(path) {
  if (typeof path !== 'string' || path.length === 0 || path.length > 1024) throw new Error('invalid path');
  if (path.startsWith('/') || path.includes('\\') || path.includes('\0')) throw new Error('invalid path');
  if (path.endsWith('/') || path.includes('//')) throw new Error('invalid path');
  for (const part of path.split('/')) {
    if (!part || part === '.' || part === '..') throw new Error('invalid path component');
  }
  return path;
}

function openDb() {
  return new Promise((resolve, reject) => {
    const req = indexedDB.open(DB_NAME, DB_VERSION);
    req.onupgradeneeded = () => {
      const db = req.result;
      if (!db.objectStoreNames.contains(STORE)) db.createObjectStore(STORE, { keyPath: 'name' });
    };
    req.onsuccess = () => resolve(req.result);
    req.onerror = () => reject(normalizeStorageError(
      req.error || new Error('IndexedDB open failed'),
      'IndexedDB open',
    ));
  });
}

async function withStore(mode, fn) {
  const db = await openDb();
  try {
    return await new Promise((resolve, reject) => {
      const tx = db.transaction(STORE, mode);
      const store = tx.objectStore(STORE);
      let result;
      try {
        result = fn(store);
      } catch (err) {
        reject(err);
        return;
      }
      tx.oncomplete = () => resolve(result && result.__value !== undefined ? result.__value : result);
      tx.onerror = () => reject(normalizeStorageError(tx.error || new Error('IndexedDB transaction failed'), 'IndexedDB transaction'));
      tx.onabort = () => reject(normalizeStorageError(tx.error || new Error('IndexedDB transaction aborted'), 'IndexedDB transaction'));
    });
  } finally {
    db.close();
  }
}

export async function getMetadata(name) {
  const db = await openDb();
  try {
    return await new Promise((resolve, reject) => {
      const req = db.transaction(STORE, 'readonly').objectStore(STORE).get(name);
      req.onsuccess = () => resolve(req.result || null);
      req.onerror = () => reject(normalizeStorageError(req.error || new Error('IndexedDB read failed'), 'IndexedDB read'));
    });
  } finally {
    db.close();
  }
}

export async function putMetadata(record) {
  const db = await openDb();
  try {
    await new Promise((resolve, reject) => {
      const tx = db.transaction(STORE, 'readwrite');
      tx.objectStore(STORE).put(record);
      tx.oncomplete = () => resolve();
      tx.onerror = () => reject(normalizeStorageError(tx.error || new Error('IndexedDB write failed'), 'IndexedDB write'));
      tx.onabort = () => reject(normalizeStorageError(tx.error || new Error('IndexedDB write aborted'), 'IndexedDB write'));
    });
  } finally {
    db.close();
  }
}

export async function deleteMetadata(name) {
  const db = await openDb();
  try {
    await new Promise((resolve, reject) => {
      const tx = db.transaction(STORE, 'readwrite');
      tx.objectStore(STORE).delete(name);
      tx.oncomplete = () => resolve();
      tx.onerror = () => reject(normalizeStorageError(tx.error || new Error('IndexedDB delete failed'), 'IndexedDB delete'));
    });
  } finally {
    db.close();
  }
}

export async function listMetadataNames() {
  const db = await openDb();
  try {
    return await new Promise((resolve, reject) => {
      const req = db.transaction(STORE, 'readonly').objectStore(STORE).getAllKeys();
      req.onsuccess = () => resolve(req.result || []);
      req.onerror = () => reject(normalizeStorageError(req.error || new Error('IndexedDB list failed'), 'IndexedDB list'));
    });
  } finally {
    db.close();
  }
}

export class OpfsStore {
  constructor(root) {
    this.root = root;
  }

  static async open() {
    if (!globalThis.navigator?.storage?.getDirectory) throw new Error('OPFS unavailable');
    const base = await navigator.storage.getDirectory();
    const root = await base.getDirectoryHandle(REPO_ROOT, { create: true });
    return new OpfsStore(root);
  }

  static async openUploads() {
    if (!globalThis.navigator?.storage?.getDirectory) throw new Error('OPFS unavailable');
    const base = await navigator.storage.getDirectory();
    const root = await base.getDirectoryHandle(UPLOAD_ROOT, { create: true });
    return new OpfsStore(root);
  }

  async repoStore(repoId, area) {
    const repo = await this.root.getDirectoryHandle(repoId, { create: true });
    const dir = await repo.getDirectoryHandle(area, { create: true });
    return new OpfsStore(dir);
  }

  async removeRepo(repoId) {
    try {
      await this.root.removeEntry(repoId, { recursive: true });
    } catch (err) {
      if (err?.name !== 'NotFoundError') throw err;
    }
  }

  async _dir(path, create) {
    const parts = path.split('/');
    const name = parts.pop();
    let dir = this.root;
    for (const part of parts) dir = await dir.getDirectoryHandle(part, { create });
    return { dir, name };
  }

  async writeFile(path, bytes) {
    validateLogicalPath(path);
    const data = bytes instanceof Uint8Array ? bytes : new Uint8Array(bytes);
    const { dir, name } = await this._dir(path, true);
    const handle = await dir.getFileHandle(name, { create: true });
    const writable = await handle.createWritable();
    await writeWritableAtomically(writable, data);
  }

  async writeFileStream(path, chunks, options = {}) {
    validateLogicalPath(path);
    const { dir, name } = await this._dir(path, true);
    const handle = await dir.getFileHandle(name, { create: true });
    const writable = await handle.createWritable();
    let closed = false;
    try {
      const bytes = await writeChunks(writable, chunks, options.onChunk);
      closed = true;
      return bytes;
    } catch (error) {
      if (!closed && typeof writable.abort === 'function') {
        try {
          await writable.abort();
        } catch {
          // Preserve the original write failure.
        }
      }
      throw normalizeStorageError(error, 'OPFS stream write');
    }
  }

  async readFile(path) {
    validateLogicalPath(path);
    const { dir, name } = await this._dir(path, false);
    const handle = await dir.getFileHandle(name);
    const file = await handle.getFile();
    return new Uint8Array(await file.arrayBuffer());
  }

  async readRange(path, start, length) {
    validateLogicalPath(path);
    if (!Number.isSafeInteger(start) || start < 0 || !Number.isSafeInteger(length) || length < 0) {
      throw new Error('invalid OPFS range');
    }
    const { dir, name } = await this._dir(path, false);
    const handle = await dir.getFileHandle(name);
    const file = await handle.getFile();
    const end = Math.min(file.size, start + length);
    if (end < start) return new Uint8Array(0);
    return new Uint8Array(await file.slice(start, end).arrayBuffer());
  }

  async fileSize(path) {
    validateLogicalPath(path);
    const { dir, name } = await this._dir(path, false);
    const handle = await dir.getFileHandle(name);
    const file = await handle.getFile();
    return file.size;
  }

  async deleteFile(path) {
    validateLogicalPath(path);
    const { dir, name } = await this._dir(path, false);
    try {
      await dir.removeEntry(name);
    } catch (err) {
      if (err?.name !== 'NotFoundError') throw err;
    }
  }

  async listFiles() {
    const out = [];
    const walk = async (dir, prefix) => {
      for await (const [name, handle] of dir.entries()) {
        const path = prefix ? `${prefix}/${name}` : name;
        if (handle.kind === 'file') out.push(path);
        else await walk(handle, path);
      }
    };
    await walk(this.root, '');
    out.sort();
    return out;
  }

  async usage() {
    const files = await this.listFiles();
    let bytes = 0;
    for (const path of files) bytes += await this.fileSize(path);
    return { files: files.length, bytes };
  }
}
