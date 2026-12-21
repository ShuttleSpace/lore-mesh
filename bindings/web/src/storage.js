// Browser persistence adapters: OPFS for blobs/worktree, IndexedDB for metadata.

const DB_NAME = 'loremesh-wasm';
const DB_VERSION = 1;
const STORE = 'repos';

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
    req.onerror = () => reject(req.error || new Error('IndexedDB open failed'));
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
      tx.onerror = () => reject(tx.error || new Error('IndexedDB transaction failed'));
      tx.onabort = () => reject(tx.error || new Error('IndexedDB transaction aborted'));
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
      req.onerror = () => reject(req.error || new Error('IndexedDB read failed'));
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
      tx.onerror = () => reject(tx.error || new Error('IndexedDB write failed'));
      tx.onabort = () => reject(tx.error || new Error('IndexedDB write aborted'));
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
      tx.onerror = () => reject(tx.error || new Error('IndexedDB delete failed'));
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
      req.onerror = () => reject(req.error || new Error('IndexedDB list failed'));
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
    const root = await base.getDirectoryHandle('loremesh-wasm', { create: true });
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
    try {
      await writable.truncate(0);
      await writable.write(data);
    } finally {
      await writable.close();
    }
  }

  async readFile(path) {
    validateLogicalPath(path);
    const { dir, name } = await this._dir(path, false);
    const handle = await dir.getFileHandle(name);
    const file = await handle.getFile();
    return new Uint8Array(await file.arrayBuffer());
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
}
