// Web/OPFS Host bridge scaffold. Rust/WASM Host calls can be forwarded through
// `call(method, args)` once the wasm-bindgen async adapter is installed.
import { validateLogicalPath } from './storage.js';

function bridgeError(code, message) {
  const err = new Error(message);
  err.code = code;
  return err;
}

function decodeBytes(value) {
  if (value instanceof Uint8Array) return value;
  if (value instanceof ArrayBuffer) return new Uint8Array(value);
  if (ArrayBuffer.isView(value)) return new Uint8Array(value.buffer, value.byteOffset, value.byteLength);
  if (typeof value === 'string') return new TextEncoder().encode(value);
  throw bridgeError('INVALID_ARGUMENT', `data must be Uint8Array or string (got ${typeof value} ${value?.constructor?.name || ''})`);
}

function pathFromUri(uri) {
  if (typeof uri !== 'string' || !uri) throw bridgeError('INVALID_URI', 'empty URI');
  const path = uri.replace(/^opfs:\/\//, '').replace(/^file:\/\//, '');
  return validateLogicalPath(path);
}

export function createWebHostBridge({ root }) {
  if (!root) throw bridgeError('CAPABILITY_UNAVAILABLE', 'OPFS root is required');
  const handles = new Map();
  const locks = new Map();
  let nextId = 1;

  async function load(path) {
    try {
      return await root.readFile(path);
    } catch (err) {
      if (err?.name === 'NotFoundError' || err?.code === 'ENOENT') return new Uint8Array();
      throw err;
    }
  }

  async function flush(entry) {
    if (!entry.dirty) return;
    if (typeof root.atomicWrite === 'function') await root.atomicWrite(entry.path, entry.data);
    else await root.writeFile(entry.path, entry.data);
    entry.dirty = false;
  }

  function entry(handleId) {
    const h = handles.get(handleId);
    if (!h) throw bridgeError('INVALID_HANDLE', 'file handle is closed or unknown');
    return h;
  }

  const api = {
    async open(uri, read, write) {
      const path = pathFromUri(uri);
      if (!read && !write) throw bridgeError('INVALID_ARGUMENT', 'open requires read or write');
      const data = await load(path);
      const id = `web-file-${nextId++}`;
      handles.set(id, { path, data, pos: 0, read: !!read, write: !!write, dirty: false });
      return { kind: 'file', opaque_id: id };
    },
    async read(handleId, offset, len) {
      const h = entry(handleId);
      if (!h.read) throw bridgeError('CAPABILITY_UNAVAILABLE', 'file is not readable');
      const start = Number(offset);
      const n = Math.max(0, Number(len));
      return h.data.slice(start, start + n);
    },
    async write(handleId, offset, data) {
      const h = entry(handleId);
      if (!h.write) throw bridgeError('CAPABILITY_UNAVAILABLE', 'file is not writable');
      const bytes = decodeBytes(data);
      const start = Number(offset);
      const end = start + bytes.length;
      if (end > h.data.length) {
        const next = new Uint8Array(end);
        next.set(h.data);
        h.data = next;
      }
      h.data.set(bytes, start);
      h.pos = end;
      h.dirty = true;
      return bytes.length;
    },
    async seek(handleId, offset, whence) {
      const h = entry(handleId);
      const base = whence === 'start' ? 0 : whence === 'current' ? h.pos : h.data.length;
      const pos = base + Number(offset);
      if (pos < 0) throw bridgeError('INVALID_ARGUMENT', 'negative seek position');
      h.pos = pos;
      return pos;
    },
    async size(handleId) {
      return entry(handleId).data.length;
    },
    async fsync(handleId) {
      await flush(entry(handleId));
    },
    async lock(handleId, exclusive) {
      const h = entry(handleId);
      const held = locks.get(h.path);
      if (held && held !== handleId) throw bridgeError('LOCKED', 'file is locked');
      locks.set(h.path, handleId);
      h.exclusive = !!exclusive;
    },
    async unlock(handleId) {
      const h = entry(handleId);
      if (locks.get(h.path) === handleId) locks.delete(h.path);
    },
    async atomicReplace(uri, data) {
      const path = pathFromUri(uri);
      const bytes = decodeBytes(data);
      if (typeof root.atomicWrite === 'function') await root.atomicWrite(path, bytes);
      else await root.writeFile(path, bytes);
      for (const h of handles.values()) {
        if (h.path === path) { h.data = bytes.slice(); h.dirty = false; }
      }
    },
    async close(handleId) {
      const h = entry(handleId);
      await flush(h);
      if (locks.get(h.path) === handleId) locks.delete(h.path);
      handles.delete(handleId);
    },
    async call(method, args = []) {
      if (!api[method]) throw bridgeError('UNSUPPORTED', `unknown host method: ${method}`);
      return api[method](...args);
    },
  };
  return api;
}

export async function createOpfsWebHostBridge() {
  const base = await navigator.storage.getDirectory();
  const rootHandle = await base.getDirectoryHandle('loremesh-webhost', { create: true });
  const root = {
    async _dir(path, create) {
      const parts = path.split('/');
      const name = parts.pop();
      let dir = rootHandle;
      for (const part of parts) dir = await dir.getDirectoryHandle(part, { create });
      return { dir, name };
    },
    async readFile(path) {
      const { dir, name } = await this._dir(path, false);
      const handle = await dir.getFileHandle(name);
      return new Uint8Array(await (await handle.getFile()).arrayBuffer());
    },
    async writeFile(path, bytes) {
      const { dir, name } = await this._dir(path, true);
      const handle = await dir.getFileHandle(name, { create: true });
      const writable = await handle.createWritable();
      try {
        await writable.truncate(0);
        await writable.write(bytes);
      } finally {
        await writable.close();
      }
    },
  };
  return createWebHostBridge({ root });
}

export async function installWebHostBridge() {
  const bridge = await createOpfsWebHostBridge();
  globalThis.__loremeshHostBridge = bridge;
  globalThis.loHostCall = (method, args) => bridge.call(method, args);
  return bridge;
}
