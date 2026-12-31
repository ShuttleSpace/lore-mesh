// Bounded-memory bundle staging for multipart and resumable uploads.
// Bundles live in an OPFS upload root (outside repository stores) or, when
// OPFS is unavailable, in a memory source for IndexedDB-backed test contexts.

import { IncrementalSha256 } from './sha256.js';
import { OpfsStore } from './storage.js';

const STAGING_PREFIX = 'staging/';

function stagingKey() {
  return `${STAGING_PREFIX}${crypto.randomUUID()}.lmb`;
}

async function uploadsStore() {
  try {
    return await OpfsStore.openUploads();
  } catch {
    return null;
  }
}

function toBytes(value) {
  if (value instanceof Uint8Array) return value;
  if (value instanceof ArrayBuffer) return new Uint8Array(value);
  if (ArrayBuffer.isView(value)) {
    return new Uint8Array(value.buffer, value.byteOffset, value.byteLength);
  }
  throw new Error('staged bytes must be an ArrayBuffer or Uint8Array');
}

export async function stageChunks(chunks) {
  const hasher = new IncrementalSha256();
  const store = await uploadsStore();
  if (store) {
    const key = stagingKey();
    try {
      const size = await store.writeFileStream(key, chunks, {
        onChunk(chunk) {
          hasher.update(chunk);
        },
      });
      return { kind: 'opfs', key, size, sha256: hasher.digestHex() };
    } catch (error) {
      try {
        await store.deleteFile(key);
      } catch {
        // Keep the original write/quota failure.
      }
      throw error;
    }
  }

  const parts = [];
  let size = 0;
  for await (const value of chunks) {
    const bytes = toBytes(value);
    if (bytes.byteLength === 0) continue;
    const copy = bytes.slice();
    parts.push(copy);
    size += copy.byteLength;
    hasher.update(copy);
  }
  const bytes = new Uint8Array(size);
  let offset = 0;
  for (const part of parts) {
    bytes.set(part, offset);
    offset += part.byteLength;
  }
  return { kind: 'memory', bytes: bytes.buffer, size, sha256: hasher.digestHex() };
}

export async function stageBytes(value) {
  return stageChunks([toBytes(value)]);
}

export async function stageRepository(repo, options = {}) {
  if (!repo || typeof repo.exportBundleStream !== 'function') {
    throw new Error('stageRepository requires a LocalRepo with exportBundleStream');
  }
  return stageChunks(repo.exportBundleStream(options));
}

export async function readSourceSlice(source, start, length) {
  if (!source || !Number.isSafeInteger(start) || start < 0) {
    throw new Error('invalid staged source range');
  }
  const requested = Math.max(0, Math.min(Number(length) || 0, source.size - start));
  if (requested === 0) return new Uint8Array(0);
  if (source.kind === 'opfs') {
    const store = await OpfsStore.openUploads();
    return store.readRange(source.key, start, requested);
  }
  if (source.kind === 'memory') {
    return toBytes(source.bytes).slice(start, start + requested);
  }
  throw new Error(`unsupported staged source kind: ${source.kind}`);
}

export async function readSourceBytes(source) {
  return readSourceSlice(source, 0, source.size);
}

export async function deleteSource(source) {
  if (!source || source.kind !== 'opfs') return;
  const store = await uploadsStore();
  if (!store) return;
  try {
    await store.deleteFile(source.key);
  } catch (error) {
    if (error?.name !== 'NotFoundError') throw error;
  }
}
