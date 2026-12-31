// Browser client for the Lo Server object-bundle gateway, presigned object-store
// transport and a durable (page-open) upload queue.

import { normalizeStorageError } from './storage.js';
import { sha256Hex } from './sha256.js';
import {
  deleteSource,
  readSourceBytes,
  readSourceSlice,
  stageBytes,
  stageRepository,
} from './staging.js';

const SEGMENT_PATTERN = /^[A-Za-z0-9._-]+$/;
const QUEUE_DB_NAME = 'loremesh-upload-queue';
const QUEUE_DB_VERSION = 2;
const QUEUE_STORE = 'jobs';
const QUEUE_META_STORE = 'meta';
const BACKGROUND_META_KEY = 'background';
const DEFAULT_BACKGROUND_SYNC_TAG = 'loremesh-upload';
const DEFAULT_MULTIPART_PART_SIZE = 5 * 1024 * 1024;

function clientError(code, message, extra = {}) {
  const error = new Error(message);
  error.code = code;
  Object.assign(error, extra);
  return error;
}

function abortError() {
  const error = new Error('operation aborted');
  error.name = 'AbortError';
  return error;
}

function isAbort(error) {
  return error?.name === 'AbortError';
}

function matches(value, candidates) {
  return candidates.includes(value);
}

function queryString(params) {
  const query = new URLSearchParams();
  for (const [name, value] of Object.entries(params)) {
    if (value !== undefined && value !== null) query.set(name, String(value));
  }
  const encoded = query.toString();
  return encoded ? `?${encoded}` : '';
}

function validateSegment(value, label) {
  if (typeof value !== 'string' || value.length === 0 || value.length > 200) {
    throw clientError('INVALID_ARGUMENT', `${label} must be 1..200 characters`);
  }
  if (value === '.' || value === '..' || !SEGMENT_PATTERN.test(value)) {
    throw clientError(
      'INVALID_ARGUMENT',
      `${label} may only contain ASCII letters, digits, '-', '_' and '.'`,
    );
  }
  return value;
}

function toUint8Array(value) {
  if (value instanceof Uint8Array) return value;
  if (value instanceof ArrayBuffer) return new Uint8Array(value);
  if (ArrayBuffer.isView(value)) {
    return new Uint8Array(value.buffer, value.byteOffset, value.byteLength);
  }
  throw clientError('INVALID_ARGUMENT', 'bytes must be an ArrayBuffer or Uint8Array');
}

function copyBytes(value) {
  const bytes = toUint8Array(value);
  return bytes.slice();
}

function normalizeBaseUrl(baseUrl) {
  if (typeof baseUrl !== 'string' || !baseUrl.trim()) {
    throw clientError('INVALID_ARGUMENT', 'Lo Server baseUrl is required');
  }
  let parsed;
  try {
    parsed = new URL(baseUrl.trim());
  } catch {
    throw clientError('INVALID_ARGUMENT', 'Lo Server baseUrl is invalid');
  }
  if (parsed.protocol !== 'http:' && parsed.protocol !== 'https:') {
    throw clientError('INVALID_ARGUMENT', 'Lo Server baseUrl must use http or https');
  }
  parsed.username = '';
  parsed.password = '';
  parsed.search = '';
  parsed.hash = '';
  return parsed.toString().replace(/\/+$/, '');
}

function normalizePresignedUrl(url) {
  if (typeof url !== 'string' || !url) {
    throw clientError('INVALID_PRESIGNED_URL', 'presigned URL is missing');
  }
  let parsed;
  try {
    parsed = new URL(url);
  } catch {
    throw clientError('INVALID_PRESIGNED_URL', 'presigned URL is invalid');
  }
  if (parsed.protocol !== 'https:' && parsed.protocol !== 'http:') {
    throw clientError('INVALID_PRESIGNED_URL', 'presigned URL must use http or https');
  }
  return parsed.toString();
}

function sanitizeText(text, secrets = []) {
  let out = String(text || '').slice(0, 800);
  for (const secret of secrets) {
    if (secret) out = out.split(secret).join('[redacted]');
  }
  return out.replace(/https?:\/\/[^\s"'<>]+\?[^\s"'<>]*/g, '[redacted-url]');
}

function sleep(ms, signal) {
  return new Promise((resolve, reject) => {
    if (signal?.aborted) {
      reject(abortError());
      return;
    }
    const timer = setTimeout(() => {
      signal?.removeEventListener('abort', onAbort);
      resolve();
    }, Math.max(0, ms));
    const onAbort = () => {
      clearTimeout(timer);
      reject(abortError());
    };
    signal?.addEventListener('abort', onAbort, { once: true });
  });
}

function parseJson(text) {
  if (!text) return null;
  try {
    return JSON.parse(text);
  } catch {
    return null;
  }
}

function cleanEtag(value) {
  if (!value) return null;
  return String(value).trim().replace(/^"+|"+$/g, '') || null;
}

async function withDeadline(signal, timeoutMs, action) {
  const controller = new AbortController();
  let timedOut = false;
  let timer = null;
  const onAbort = () => controller.abort();
  if (signal?.aborted) controller.abort();
  else signal?.addEventListener('abort', onAbort, { once: true });
  if (Number.isFinite(timeoutMs) && timeoutMs > 0) {
    timer = setTimeout(() => {
      timedOut = true;
      controller.abort();
    }, timeoutMs);
  }
  try {
    return await action(controller.signal);
  } catch (error) {
    if (signal?.aborted) throw abortError();
    if (timedOut) {
      const timeout = new Error('request timed out');
      timeout.name = 'TimeoutError';
      timeout.timedOut = true;
      timeout.cause = error;
      throw timeout;
    }
    throw error;
  } finally {
    if (timer) clearTimeout(timer);
    signal?.removeEventListener('abort', onAbort);
  }
}

async function waitForServiceWorkerActivation(registration, timeoutMs = 15000) {
  if (registration?.active) return registration;
  const started = Date.now();
  while (Date.now() - started < timeoutMs) {
    if (registration.active) return registration;
    await sleep(50);
  }
  throw new Error('service worker activation timed out');
}

export async function readBackgroundQueueConfig(
  dbName = QUEUE_DB_NAME,
  indexedDBImpl = globalThis.indexedDB,
) {
  if (!indexedDBImpl) return null;
  const db = await openQueueDb(indexedDBImpl, dbName);
  try {
    const config = await idbGetMeta(db, BACKGROUND_META_KEY);
    return config ? { ...config } : null;
  } finally {
    db.close();
  }
}

class SseParser {
  constructor() {
    this.buffer = '';
    this.id = undefined;
    this.event = '';
    this.data = [];
  }

  push(chunk) {
    this.buffer += chunk;
    const out = [];
    for (;;) {
      const newline = this.buffer.indexOf('\n');
      if (newline < 0) break;
      let line = this.buffer.slice(0, newline);
      this.buffer = this.buffer.slice(newline + 1);
      if (line.endsWith('\r')) line = line.slice(0, -1);
      const event = this._line(line);
      if (event) out.push(event);
    }
    return out;
  }

  finish() {
    let event = null;
    if (this.buffer) {
      let line = this.buffer;
      this.buffer = '';
      if (line.endsWith('\r')) line = line.slice(0, -1);
      event = this._line(line);
    }
    const finalEvent = this._dispatch();
    return [event, finalEvent].filter(Boolean);
  }

  _line(line) {
    if (line === '') return this._dispatch();
    if (line.startsWith(':')) return null;
    const colon = line.indexOf(':');
    const field = colon < 0 ? line : line.slice(0, colon);
    let value = colon < 0 ? '' : line.slice(colon + 1);
    if (value.startsWith(' ')) value = value.slice(1);
    if (field === 'id') this.id = value;
    else if (field === 'event') this.event = value;
    else if (field === 'data') this.data.push(value);
    return null;
  }

  _dispatch() {
    if (this.data.length === 0) {
      this.event = '';
      return null;
    }
    const event = {
      id: this.id,
      event: this.event || 'message',
      data: this.data.join('\n'),
    };
    this.event = '';
    this.data = [];
    return event;
  }
}

function openQueueDb(indexedDBImpl, name) {
  return new Promise((resolve, reject) => {
    const request = indexedDBImpl.open(name, QUEUE_DB_VERSION);
    request.onupgradeneeded = () => {
      const db = request.result;
      if (!db.objectStoreNames.contains(QUEUE_STORE)) {
        db.createObjectStore(QUEUE_STORE, { keyPath: 'id' });
      }
      if (!db.objectStoreNames.contains(QUEUE_META_STORE)) {
        db.createObjectStore(QUEUE_META_STORE, { keyPath: 'key' });
      }
    };
    request.onsuccess = () => resolve(request.result);
    request.onerror = () => reject(normalizeStorageError(
      request.error || new Error('upload queue database open failed'),
      'upload queue database open',
    ));
  });
}

async function idbGet(db, id) {
  return new Promise((resolve, reject) => {
    const request = db.transaction(QUEUE_STORE, 'readonly').objectStore(QUEUE_STORE).get(id);
    request.onsuccess = () => resolve(request.result || null);
    request.onerror = () => reject(normalizeStorageError(
      request.error || new Error('upload queue read failed'),
      'upload queue read',
    ));
  });
}

async function idbGetMeta(db, key) {
  return new Promise((resolve, reject) => {
    const request = db
      .transaction(QUEUE_META_STORE, 'readonly')
      .objectStore(QUEUE_META_STORE)
      .get(key);
    request.onsuccess = () => resolve(request.result || null);
    request.onerror = () => reject(normalizeStorageError(
      request.error || new Error('upload queue metadata read failed'),
      'upload queue metadata read',
    ));
  });
}

async function idbPutMeta(db, value) {
  return new Promise((resolve, reject) => {
    const tx = db.transaction(QUEUE_META_STORE, 'readwrite');
    tx.objectStore(QUEUE_META_STORE).put(value);
    tx.oncomplete = () => resolve();
    tx.onerror = () => reject(normalizeStorageError(
      tx.error || new Error('upload queue metadata write failed'),
      'upload queue metadata write',
    ));
    tx.onabort = () => reject(normalizeStorageError(
      tx.error || new Error('upload queue metadata write aborted'),
      'upload queue metadata write',
    ));
  });
}

async function idbGetAll(db) {
  return new Promise((resolve, reject) => {
    const request = db.transaction(QUEUE_STORE, 'readonly').objectStore(QUEUE_STORE).getAll();
    request.onsuccess = () => resolve(request.result || []);
    request.onerror = () => reject(normalizeStorageError(
      request.error || new Error('upload queue read failed'),
      'upload queue read',
    ));
  });
}

async function idbPut(db, job) {
  return new Promise((resolve, reject) => {
    const tx = db.transaction(QUEUE_STORE, 'readwrite');
    tx.objectStore(QUEUE_STORE).put(job);
    tx.oncomplete = () => resolve();
    tx.onerror = () => reject(normalizeStorageError(
      tx.error || new Error('upload queue write failed'),
      'upload queue write',
    ));
    tx.onabort = () => reject(normalizeStorageError(
      tx.error || new Error('upload queue write aborted'),
      'upload queue write',
    ));
  });
}

async function idbClaim(db, id, owner, now, ttlMs) {
  return new Promise((resolve, reject) => {
    const tx = db.transaction(QUEUE_STORE, 'readwrite');
    const store = tx.objectStore(QUEUE_STORE);
    const request = store.get(id);
    let claimed = false;
    request.onsuccess = () => {
      const job = request.result;
      if (!job || job.state !== 'pending' || (job.next_attempt_at || 0) > now) {
        return;
      }
      const activeClaim = job.claim_owner
        && job.claim_owner !== owner
        && (job.claim_expires_at || 0) > now;
      if (activeClaim) return;
      job.claim_owner = owner;
      job.claim_expires_at = now + ttlMs;
      store.put(job);
      claimed = true;
    };
    tx.oncomplete = () => resolve(claimed);
    tx.onerror = () => reject(normalizeStorageError(
      tx.error || new Error('upload queue claim failed'),
      'upload queue claim',
    ));
    tx.onabort = () => reject(normalizeStorageError(
      tx.error || new Error('upload queue claim aborted'),
      'upload queue claim',
    ));
  });
}

async function idbPutClaimed(db, job, owner, claimTtlMs, now, releaseClaim = false) {
  return new Promise((resolve, reject) => {
    const tx = db.transaction(QUEUE_STORE, 'readwrite');
    const store = tx.objectStore(QUEUE_STORE);
    const request = store.get(job.id);
    let updated = false;
    request.onsuccess = () => {
      const current = request.result;
      if (!current || current.claim_owner !== owner) return;
      if (releaseClaim) {
        job.claim_owner = null;
        job.claim_expires_at = 0;
      } else {
        job.claim_owner = owner;
        job.claim_expires_at = now + claimTtlMs;
      }
      store.put(job);
      updated = true;
    };
    tx.oncomplete = () => resolve(updated);
    tx.onerror = () => reject(normalizeStorageError(
      tx.error || new Error('upload queue update failed'),
      'upload queue update',
    ));
    tx.onabort = () => reject(normalizeStorageError(
      tx.error || new Error('upload queue update aborted'),
      'upload queue update',
    ));
  });
}

async function idbDeleteClaimed(db, id, owner) {
  return new Promise((resolve, reject) => {
    const tx = db.transaction(QUEUE_STORE, 'readwrite');
    const store = tx.objectStore(QUEUE_STORE);
    const request = store.get(id);
    let deleted = false;
    request.onsuccess = () => {
      const current = request.result;
      if (!current || current.claim_owner !== owner) return;
      store.delete(id);
      deleted = true;
    };
    tx.oncomplete = () => resolve(deleted);
    tx.onerror = () => reject(normalizeStorageError(
      tx.error || new Error('upload queue delete failed'),
      'upload queue delete',
    ));
    tx.onabort = () => reject(normalizeStorageError(
      tx.error || new Error('upload queue delete aborted'),
      'upload queue delete',
    ));
  });
}

async function idbDelete(db, id) {
  return new Promise((resolve, reject) => {
    const tx = db.transaction(QUEUE_STORE, 'readwrite');
    tx.objectStore(QUEUE_STORE).delete(id);
    tx.oncomplete = () => resolve();
    tx.onerror = () => reject(normalizeStorageError(
      tx.error || new Error('upload queue delete failed'),
      'upload queue delete',
    ));
    tx.onabort = () => reject(normalizeStorageError(
      tx.error || new Error('upload queue delete aborted'),
      'upload queue delete',
    ));
  });
}

export class LoServerClient {
  constructor({ baseUrl, token, session = false, credentials, fetchImpl } = {}) {
    this.baseUrl = normalizeBaseUrl(baseUrl);
    this._session = Boolean(session);
    this._token = typeof token === 'string' && token.trim() ? token.trim() : null;
    if (!this._session && !this._token) {
      throw clientError('INVALID_ARGUMENT', 'Lo Server bearer token is required');
    }
    this._credentials = credentials || (this._session ? 'include' : 'same-origin');
    const fetchFunction = fetchImpl || globalThis.fetch;
    if (typeof fetchFunction !== 'function') {
      throw clientError('CAPABILITY_UNAVAILABLE', 'fetch is unavailable in this context');
    }
    this._fetch = (...args) => fetchFunction(...args);
  }

  get isSessionClient() {
    return this._session;
  }

  asSessionClient() {
    return new LoServerClient({
      baseUrl: this.baseUrl,
      session: true,
      fetchImpl: this._fetch,
    });
  }

  _url(path) {
    return `${this.baseUrl}${path}`;
  }

  _headers(extra = {}, method = 'GET') {
    const headers = {};
    if (!this._session && this._token) {
      headers.Authorization = `Bearer ${this._token}`;
    }
    if (this._session && !matches(method, ['GET', 'HEAD', 'OPTIONS'])) {
      headers['x-lore-mesh-session'] = '1';
    }
    return { ...headers, ...extra };
  }

  _serverError(status, text, operationId) {
    const parsed = parseJson(text);
    const error = parsed?.error || {};
    const message = sanitizeText(
      error.message || `Lo Server request failed with HTTP ${status}`,
      this._token ? [this._token] : [],
    );
    return clientError(error.code || `HTTP_${status}`, message, {
      status,
      retryable: status >= 500 || status === 429,
      operationId: operationId || error.operation_id || null,
    });
  }

  async _request(path, options = {}) {
    const {
      method = 'GET',
      body,
      headers = {},
      signal,
      responseType = 'json',
      ambiguousOnTransport = false,
      operationId,
      credentials,
    } = options;
    const requestHeaders = this._headers({ Accept: 'application/json', ...headers }, method);
    let payload;
    if (body instanceof Uint8Array || body instanceof ArrayBuffer || ArrayBuffer.isView(body)) {
      payload = body;
      requestHeaders['Content-Type'] = requestHeaders['Content-Type'] || 'application/octet-stream';
    } else if (body !== undefined) {
      payload = JSON.stringify(body);
      requestHeaders['Content-Type'] = 'application/json';
    }
    if (operationId) requestHeaders['x-operation-id'] = operationId;

    let response;
    try {
      response = await this._fetch(this._url(path), {
        method,
        headers: requestHeaders,
        body: payload,
        signal,
        cache: 'no-store',
        credentials: credentials || this._credentials,
      });
    } catch (error) {
      if (isAbort(error)) throw error;
      if (ambiguousOnTransport) {
        throw clientError(
          'UPLOAD_OUTCOME_UNKNOWN',
          'Lo Server upload request ended without a response; reconcile before retrying',
          { retryable: false, outcomeUnknown: true, cause: error },
        );
      }
      const detail = error?.message
        ? ` (${sanitizeText(error.message, this._token ? [this._token] : [])})`
        : '';
      throw clientError(
        'LO_SERVER_UNAVAILABLE',
        `Lo Server request failed; check connectivity or CORS${detail}`,
        { retryable: true, cause: error },
      );
    }

    const opId = response.headers.get('x-operation-id');
    if (!response.ok) {
      let text = '';
      try {
        text = await response.text();
      } catch {
        // Keep the status-derived error if the body is unreadable.
      }
      throw this._serverError(response.status, text, opId);
    }

    if (responseType === 'bytes') {
      let bytes;
      try {
        bytes = new Uint8Array(await response.arrayBuffer());
      } catch (error) {
        if (isAbort(error)) throw error;
        throw clientError('LO_SERVER_UNAVAILABLE', 'Lo Server response body could not be read', {
          retryable: true,
          cause: error,
        });
      }
      return {
        bytes,
        headers: response.headers,
        contentSha256: response.headers.get('x-lore-mesh-content-sha256'),
      };
    }

    let text = '';
    try {
      text = await response.text();
    } catch (error) {
      if (isAbort(error)) throw error;
      if (method === 'PUT') {
        return { status: response.status, body: null, operationId: opId };
      }
      throw clientError('LO_SERVER_UNAVAILABLE', 'Lo Server response body could not be read', {
        retryable: true,
        cause: error,
      });
    }
    const parsed = parseJson(text);
    if (text && parsed === null && responseType === 'json') {
      throw clientError('INVALID_RESPONSE', 'Lo Server returned non-JSON data');
    }
    return parsed;
  }

  async capabilities(repoId) {
    return this._request(
      `/v1/repositories/${encodeURIComponent(repoId)}/object-bundles/capabilities`,
    );
  }

  async createBrowserSession() {
    if (!this._token) {
      return this._request('/v1/browser-sessions/current');
    }
    return this._request('/v1/browser-sessions', {
      method: 'POST',
      body: {},
      credentials: 'include',
    });
  }

  async currentBrowserSession() {
    return this._request('/v1/browser-sessions/current');
  }

  async revokeBrowserSession() {
    return this._request('/v1/browser-sessions/current', {
      method: 'DELETE',
      credentials: this._session ? 'include' : this._credentials,
    });
  }

  async repositoryIndex(repoId) {
    return this._request(
      `/v1/repositories/${encodeURIComponent(repoId)}/object-bundles/index`,
    );
  }

  async repositoryLatest(repoId, options = {}) {
    return this._request(
      `/v1/repositories/${encodeURIComponent(repoId)}/object-bundles/latest`,
      {
        signal: options.signal,
      },
    );
  }

  async readIndexLease(repoId) {
    return this._request(
      `/v1/repositories/${encodeURIComponent(repoId)}/object-bundles/lease`,
    );
  }

  async acquireIndexLease(repoId, owner, ttlMs) {
    validateSegment(owner, 'lease owner');
    return this._request(
      `/v1/repositories/${encodeURIComponent(repoId)}/object-bundles/lease/acquire`,
      {
        method: 'POST',
        body: { owner, ttl_ms: ttlMs },
      },
    );
  }

  async renewIndexLease(repoId, handle, ttlMs) {
    return this._request(
      `/v1/repositories/${encodeURIComponent(repoId)}/object-bundles/lease/renew`,
      {
        method: 'POST',
        body: { ...handle, ttl_ms: ttlMs },
      },
    );
  }

  async releaseIndexLease(repoId, handle) {
    return this._request(
      `/v1/repositories/${encodeURIComponent(repoId)}/object-bundles/lease/release`,
      {
        method: 'POST',
        body: handle,
      },
    );
  }

  async latestBundle(repoId, replicaId) {
    validateSegment(replicaId, 'replica_id');
    return this._request(
      `/v1/repositories/${encodeURIComponent(repoId)}/object-bundles/${encodeURIComponent(replicaId)}/latest`,
    );
  }

  async listBundles(repoId, replicaId) {
    validateSegment(replicaId, 'replica_id');
    return this._request(
      `/v1/repositories/${encodeURIComponent(repoId)}/object-bundles/${encodeURIComponent(replicaId)}/objects`,
    );
  }

  async presign({ repoId, replicaId, method = 'GET', name, expiresSeconds }) {
    validateSegment(replicaId, 'replica_id');
    validateSegment(name, 'bundle name');
    const normalizedMethod = String(method).toUpperCase();
    if (normalizedMethod !== 'GET' && normalizedMethod !== 'PUT') {
      throw clientError('INVALID_ARGUMENT', 'presign method must be GET or PUT');
    }
    const body = { method: normalizedMethod, name };
    if (expiresSeconds !== undefined) body.expires_seconds = expiresSeconds;
    return this._request(
      `/v1/repositories/${encodeURIComponent(repoId)}/object-bundles/${encodeURIComponent(replicaId)}/presign`,
      { method: 'POST', body },
    );
  }

  async uploadBundle(repoId, replicaId, name, bytes, options = {}) {
    validateSegment(replicaId, 'replica_id');
    validateSegment(name, 'bundle name');
    const data = toUint8Array(bytes);
    return this._request(
      `/v1/repositories/${encodeURIComponent(repoId)}/object-bundles/${encodeURIComponent(replicaId)}/objects/${encodeURIComponent(name)}`,
      {
        method: 'PUT',
        body: data,
        headers: { 'Content-Type': 'application/octet-stream' },
        signal: options.signal,
        operationId: options.operationId,
        ambiguousOnTransport: true,
      },
    );
  }

  async downloadBundle(repoId, replicaId, name, options = {}) {
    validateSegment(replicaId, 'replica_id');
    validateSegment(name, 'bundle name');
    return this._request(
      `/v1/repositories/${encodeURIComponent(repoId)}/object-bundles/${encodeURIComponent(replicaId)}/objects/${encodeURIComponent(name)}`,
      { responseType: 'bytes', signal: options.signal },
    );
  }

  async indexBundle(repoId, replicaId, name, options = {}) {
    validateSegment(replicaId, 'replica_id');
    validateSegment(name, 'bundle name');
    return this._request(
      `/v1/repositories/${encodeURIComponent(repoId)}/object-bundles/${encodeURIComponent(replicaId)}/objects/${encodeURIComponent(name)}/index`,
      {
        method: 'POST',
        body: {},
        signal: options.signal,
        operationId: options.operationId,
      },
    );
  }

  _multipartBase(repoId, replicaId, uploadId = null) {
    validateSegment(replicaId, 'replica_id');
    const base = `/v1/repositories/${encodeURIComponent(repoId)}/object-bundles/${encodeURIComponent(replicaId)}/uploads`;
    return uploadId === null ? base : `${base}/${encodeURIComponent(uploadId)}`;
  }

  async startMultipartUpload(repoId, replicaId, name, contentSha256) {
    validateSegment(replicaId, 'replica_id');
    validateSegment(name, 'bundle name');
    return this._request(this._multipartBase(repoId, replicaId), {
      method: 'POST',
      body: { name, content_sha256: String(contentSha256).toLowerCase() },
    });
  }

  async listMultipartParts(repoId, replicaId, uploadId, options = {}) {
    validateSegment(replicaId, 'replica_id');
    validateSegment(options.name, 'bundle name');
    const query = queryString({
      name: options.name,
      content_sha256: String(options.contentSha256 || '').toLowerCase(),
    });
    return this._request(
      `${this._multipartBase(repoId, replicaId, uploadId)}/parts${query}`,
      { signal: options.signal },
    );
  }

  async presignMultipartPart(repoId, replicaId, uploadId, partNumber, options = {}) {
    validateSegment(replicaId, 'replica_id');
    validateSegment(options.name, 'bundle name');
    if (!Number.isInteger(partNumber) || partNumber < 1 || partNumber > 10000) {
      throw clientError('INVALID_ARGUMENT', 'part_number must be in 1..10000');
    }
    const body = {
      name: options.name,
      content_sha256: String(options.contentSha256 || '').toLowerCase(),
    };
    if (options.expiresSeconds !== undefined) body.expires_seconds = options.expiresSeconds;
    return this._request(
      `${this._multipartBase(repoId, replicaId, uploadId)}/parts/${partNumber}/presign`,
      { method: 'POST', body, signal: options.signal },
    );
  }

  async completeMultipartUpload(repoId, replicaId, uploadId, options = {}) {
    validateSegment(replicaId, 'replica_id');
    validateSegment(options.name, 'bundle name');
    if (!Array.isArray(options.parts) || options.parts.length === 0) {
      throw clientError('INVALID_ARGUMENT', 'multipart completion requires parts');
    }
    return this._request(
      `${this._multipartBase(repoId, replicaId, uploadId)}/complete`,
      {
        method: 'POST',
        body: {
          name: options.name,
          content_sha256: String(options.contentSha256 || '').toLowerCase(),
          parts: options.parts,
        },
        signal: options.signal,
        operationId: options.operationId,
      },
    );
  }

  async abortMultipartUpload(repoId, replicaId, uploadId, options = {}) {
    validateSegment(replicaId, 'replica_id');
    validateSegment(options.name, 'bundle name');
    const query = queryString({
      name: options.name,
      content_sha256: String(options.contentSha256 || '').toLowerCase(),
    });
    return this._request(
      `${this._multipartBase(repoId, replicaId, uploadId)}${query}`,
      { method: 'DELETE', signal: options.signal },
    );
  }

  async _reconcileMultipartPart(args) {
    let listed;
    try {
      listed = await this.listMultipartParts(
        args.repoId,
        args.replicaId,
        args.uploadId,
        {
          name: args.name,
          contentSha256: args.contentSha256,
          signal: args.signal,
        },
      );
    } catch (error) {
      if (isAbort(error) || args.signal?.aborted) throw abortError();
      if (error.code === 'MULTIPART_UPLOAD_NOT_FOUND') {
        throw clientError(
          'MULTIPART_UPLOAD_LOST',
          'multipart upload is no longer present; resume will reconcile completion or start a new upload',
          { retryable: true, status: error.status, cause: error },
        );
      }
      throw clientError(
        'MULTIPART_PART_OUTCOME_UNKNOWN',
        'multipart part outcome is unknown and could not be reconciled',
        {
          retryable: true,
          outcomeUnknown: true,
          resumable: true,
          cause: error,
        },
      );
    }
    const found = (listed.parts || []).find(
      (part) => Number(part.part_number) === args.partNumber,
    );
    if (found && Number(found.size) === args.expectedSize && found.etag) {
      return {
        part_number: args.partNumber,
        etag: cleanEtag(found.etag),
        size: args.expectedSize,
        reconciled: true,
      };
    }
    throw clientError(
      'MULTIPART_PART_NOT_UPLOADED',
      'multipart part was confirmed absent after an ambiguous response; resume can safely retry it',
      { retryable: true, status: args.status ?? null, resumable: true },
    );
  }

  async _uploadPresignedPart({
    repoId,
    replicaId,
    uploadId,
    partNumber,
    name,
    contentSha256,
    bytes,
    expiresSeconds,
    signal,
    requestTimeoutMs,
  }) {
    let presigned = await this.presignMultipartPart(repoId, replicaId, uploadId, partNumber, {
      name,
      contentSha256,
      expiresSeconds,
      signal,
    });
    let refreshed = false;
    for (;;) {
      let response;
      try {
        response = await withDeadline(signal, requestTimeoutMs, (requestSignal) => this._fetch(
          normalizePresignedUrl(presigned.url),
          {
            method: 'PUT',
            headers: { 'Content-Type': 'application/octet-stream' },
            body: bytes,
            signal: requestSignal,
            cache: 'default',
            credentials: 'omit',
          },
        ));
      } catch (error) {
        if (isAbort(error) || signal?.aborted) throw abortError();
        return this._reconcileMultipartPart({
          repoId,
          replicaId,
          uploadId,
          partNumber,
          name,
          contentSha256,
          expectedSize: bytes.byteLength,
          signal,
          cause: error,
        });
      }

      if ((response.status === 401 || response.status === 403) && !refreshed) {
        refreshed = true;
        presigned = await this.presignMultipartPart(repoId, replicaId, uploadId, partNumber, {
          name,
          contentSha256,
          expiresSeconds,
          signal,
        });
        continue;
      }
      if (!response.ok) {
        if (response.status === 408 || response.status >= 500) {
          return this._reconcileMultipartPart({
            repoId,
            replicaId,
            uploadId,
            partNumber,
            name,
            contentSha256,
            expectedSize: bytes.byteLength,
            signal,
            status: response.status,
          });
        }
        throw clientError(
          'PRESIGNED_REQUEST_FAILED',
          `presigned multipart PUT failed with HTTP ${response.status}`,
          {
            status: response.status,
            retryable: response.status === 429,
          },
        );
      }

      const etag = cleanEtag(response.headers.get('etag'));
      if (etag) {
        return {
          part_number: partNumber,
          etag,
          size: bytes.byteLength,
        };
      }
      const listed = await this.listMultipartParts(repoId, replicaId, uploadId, {
        name,
        contentSha256,
        signal,
      });
      const found = (listed.parts || []).find(
        (part) => Number(part.part_number) === partNumber && Number(part.size) === bytes.byteLength,
      );
      if (!found?.etag) {
        throw clientError(
          'MULTIPART_PART_ETAG_MISSING',
          'multipart part completed without an ETag and could not be found in ListParts',
          { retryable: true },
        );
      }
      return {
        part_number: partNumber,
        etag: cleanEtag(found.etag),
        size: bytes.byteLength,
      };
    }
  }

  async uploadMultipartSource(options) {
    const {
      repoId,
      replicaId,
      name,
      contentSha256,
      size,
      readRange,
      state = null,
      expiresSeconds,
      signal,
      operationId,
      onStateChange,
      reconcile,
      requestTimeoutMs,
    } = options;
    validateSegment(replicaId, 'replica_id');
    validateSegment(name, 'bundle name');
    const normalizedSha = String(contentSha256 || '').toLowerCase();
    if (!/^[0-9a-f]{64}$/.test(normalizedSha)) {
      throw clientError('INVALID_ARGUMENT', 'content_sha256 must be a 64-character hex digest');
    }
    if (!Number.isSafeInteger(size) || size <= 0) {
      throw clientError('INVALID_ARGUMENT', 'bundle size must be a positive integer');
    }
    if (typeof readRange !== 'function') {
      throw clientError('INVALID_ARGUMENT', 'multipart upload requires a readRange function');
    }

    let partSize = Number.isSafeInteger(state?.part_size) && state.part_size > 0
      ? state.part_size
      : (Number.isSafeInteger(options.partSize) && options.partSize > 0
        ? options.partSize
        : DEFAULT_MULTIPART_PART_SIZE);
    if (partSize > 5 * 1024 * 1024 * 1024) {
      throw clientError('INVALID_ARGUMENT', 'multipart part size exceeds 5 GiB');
    }
    const partCount = Math.max(1, Math.ceil(size / partSize));
    if (partCount > 10000) {
      throw clientError('INVALID_ARGUMENT', 'multipart upload would exceed 10000 parts');
    }
    const expectedPartSize = (partNumber) => (
      partNumber === partCount
        ? size - (partCount - 1) * partSize
        : partSize
    );
    const persist = async (next) => {
      if (onStateChange) await onStateChange(next);
    };
    const normalizeParts = (parts) => (Array.isArray(parts) ? parts : [])
      .map((part) => ({
        part_number: Number(part.part_number),
        etag: cleanEtag(part.etag),
        size: Number(part.size),
      }))
      .filter((part) => Number.isInteger(part.part_number)
        && part.part_number >= 1
        && part.part_number <= partCount
        && part.size === expectedPartSize(part.part_number)
        && part.etag)
      .sort((left, right) => left.part_number - right.part_number);

    let current = state?.upload_id
      ? {
        upload_id: state.upload_id,
        part_size: partSize,
        parts: normalizeParts(state.parts),
      }
      : null;

    if (current) {
      let listed = null;
      try {
        listed = await this.listMultipartParts(repoId, replicaId, current.upload_id, {
          name,
          contentSha256: normalizedSha,
          signal,
        });
      } catch (error) {
        if (error.code !== 'MULTIPART_UPLOAD_NOT_FOUND') throw error;
      }
      if (!listed) {
        if (reconcile && await reconcile()) {
          return {
            completed: true,
            reconciled: true,
            upload_id: current.upload_id,
            content_sha256: normalizedSha,
            size,
          };
        }
        await persist(null);
        current = null;
      } else {
        current.parts = normalizeParts(listed.parts);
        await persist(current);
      }
    }

    if (!current) {
      const started = await this.startMultipartUpload(repoId, replicaId, name, normalizedSha);
      current = {
        upload_id: started.upload_id,
        part_size: partSize,
        parts: [],
      };
      await persist(current);
    }

    for (let partNumber = 1; partNumber <= partCount; partNumber += 1) {
      if (signal?.aborted) throw abortError();
      if (current.parts.some((part) => part.part_number === partNumber)) continue;
      const offset = (partNumber - 1) * current.part_size;
      const length = partNumber === partCount
        ? size - (partCount - 1) * current.part_size
        : current.part_size;
      const bytes = await readRange(offset, length);
      if (!(bytes instanceof Uint8Array) || bytes.byteLength !== length) {
        throw clientError(
          'INTEGRITY_MISMATCH',
          `multipart slice ${partNumber} length mismatch`,
        );
      }
      const uploaded = await this._uploadPresignedPart({
        repoId,
        replicaId,
        uploadId: current.upload_id,
        partNumber,
        name,
        contentSha256: normalizedSha,
        bytes,
        expiresSeconds,
        signal,
        requestTimeoutMs,
      });
      const nextParts = current.parts.filter((part) => part.part_number !== partNumber);
      nextParts.push({
        part_number: uploaded.part_number,
        etag: uploaded.etag,
        size: uploaded.size,
      });
      nextParts.sort((left, right) => left.part_number - right.part_number);
      current = { ...current, parts: nextParts };
      await persist(current);
    }

    if (current.parts.length !== partCount) {
      throw clientError('MULTIPART_INCOMPLETE', 'multipart upload is missing parts');
    }
    const parts = current.parts.map((part) => ({
      part_number: part.part_number,
      etag: part.etag,
      size: part.size,
    }));
    const complete = () => this.completeMultipartUpload(repoId, replicaId, current.upload_id, {
      name,
      contentSha256: normalizedSha,
      parts,
      signal,
      operationId,
    });
    try {
      const completed = await complete();
      return {
        ...completed,
        upload_id: current.upload_id,
        parts,
        content_sha256: normalizedSha,
        size,
      };
    } catch (error) {
      if (isAbort(error) || (!error.retryable && !error.outcomeUnknown)) throw error;
      if (reconcile && await reconcile().catch(() => false)) {
        return {
          completed: true,
          reconciled: true,
          upload_id: current.upload_id,
          parts,
          content_sha256: normalizedSha,
          size,
        };
      }
      return complete();
    }
  }

  async fetchPresignedObject({
    repoId,
    replicaId,
    method = 'GET',
    name,
    body,
    initialPresigned,
    expiresSeconds,
    signal,
    refresh = true,
    operationId,
  }) {
    validateSegment(replicaId, 'replica_id');
    validateSegment(name, 'bundle name');
    const normalizedMethod = String(method).toUpperCase();
    if (normalizedMethod !== 'GET' && normalizedMethod !== 'PUT') {
      throw clientError('INVALID_ARGUMENT', 'presigned request method must be GET or PUT');
    }
    const requestPresign = () => this.presign({
      repoId,
      replicaId,
      method: normalizedMethod,
      name,
      expiresSeconds,
    });
    let presigned = initialPresigned?.url ? initialPresigned : await requestPresign();
    let refreshedForAuth = !refresh;
    let transportRetried = false;
    const headers = normalizedMethod === 'PUT'
      ? { 'Content-Type': 'application/octet-stream' }
      : {};
    if (operationId) headers['x-operation-id'] = operationId;

    for (;;) {
      let response;
      try {
        response = await this._fetch(normalizePresignedUrl(presigned.url), {
          method: normalizedMethod,
          headers,
          body: normalizedMethod === 'PUT' ? body : undefined,
          signal,
          cache: normalizedMethod === 'GET' ? 'no-store' : 'default',
          credentials: 'omit',
        });
      } catch (error) {
        if (isAbort(error) || signal?.aborted) throw abortError();
        if (normalizedMethod === 'GET' && !transportRetried) {
          transportRetried = true;
          presigned = await requestPresign();
          continue;
        }
        if (normalizedMethod === 'PUT') {
          throw clientError(
            'UPLOAD_OUTCOME_UNKNOWN',
            'presigned PUT ended without a response; reconcile before retrying',
            { retryable: false, outcomeUnknown: true, cause: error },
          );
        }
        throw clientError('DOWNLOAD_NETWORK_ERROR', 'presigned GET failed; check connectivity or CORS', {
          retryable: true,
          cause: error,
        });
      }

      if ((response.status === 401 || response.status === 403) && !refreshedForAuth) {
        refreshedForAuth = true;
        presigned = await requestPresign();
        continue;
      }
      if (!response.ok) {
        const outcomeUnknown = normalizedMethod === 'PUT'
          && (response.status === 408 || response.status >= 500);
        throw clientError(
          outcomeUnknown ? 'UPLOAD_OUTCOME_UNKNOWN' : 'PRESIGNED_REQUEST_FAILED',
          `presigned ${normalizedMethod} failed with HTTP ${response.status}`,
          {
            status: response.status,
            retryable: !outcomeUnknown && response.status === 429,
            outcomeUnknown,
          },
        );
      }
      return response;
    }
  }

  async uploadBundleViaPresign(repoId, replicaId, name, bytes, options = {}) {
    const data = toUint8Array(bytes);
    const response = await this.fetchPresignedObject({
      repoId,
      replicaId,
      method: 'PUT',
      name,
      body: data,
      expiresSeconds: options.expiresSeconds,
      signal: options.signal,
      operationId: options.operationId,
    });
    return {
      uploaded: true,
      name,
      bytes: data.length,
      etag: response.headers.get('etag'),
    };
  }

  async downloadBundleViaPresign(repoId, replicaId, name, options = {}) {
    const response = await this.fetchPresignedObject({
      repoId,
      replicaId,
      method: 'GET',
      name,
      initialPresigned: options.initialPresigned,
      expiresSeconds: options.expiresSeconds,
      signal: options.signal,
    });
    return {
      bytes: new Uint8Array(await response.arrayBuffer()),
      contentSha256: response.headers.get('x-lore-mesh-content-sha256'),
    };
  }

  async *events({
    since = 0,
    lastEventId: initialLastEventId = null,
    signal,
    reconnect = true,
    retryDelayMs = 250,
    maxConsecutiveFailures = 5,
    fetchImpl = this._fetch,
  } = {}) {
    let cursor = Number.isFinite(Number(since)) ? Math.max(0, Number(since)) : 0;
    let lastEventId = initialLastEventId || null;
    let consecutiveFailures = 0;
    while (!signal?.aborted) {
      const headers = this._headers({
        Accept: 'text/event-stream',
        'Cache-Control': 'no-cache',
      });
      if (lastEventId) headers['Last-Event-ID'] = lastEventId;
      let response;
      try {
        response = await fetchImpl(
          this._url(`/v1/events/stream?since=${encodeURIComponent(cursor)}`),
          {
            method: 'GET',
            headers,
            signal,
            cache: 'no-store',
            credentials: this._credentials,
          },
        );
      } catch (error) {
        if (isAbort(error) || signal?.aborted) throw abortError();
        consecutiveFailures += 1;
        if (!reconnect || consecutiveFailures > maxConsecutiveFailures) {
          throw clientError('EVENT_STREAM_UNAVAILABLE', 'Lo Server event stream is unreachable', {
            retryable: true,
            cause: error,
          });
        }
        await sleep(retryDelayMs * consecutiveFailures, signal);
        continue;
      }
      if (!response.ok) {
        let text = '';
        try {
          text = await response.text();
        } catch {
          // Keep the status-derived error.
        }
        const error = this._serverError(response.status, text);
        if (reconnect && response.status >= 500 && consecutiveFailures < maxConsecutiveFailures) {
          consecutiveFailures += 1;
          await sleep(retryDelayMs * consecutiveFailures, signal);
          continue;
        }
        throw error;
      }
      if (!response.body) {
        throw clientError('EVENT_STREAM_UNAVAILABLE', 'event stream response has no body');
      }
      consecutiveFailures = 0;
      const reader = response.body.getReader();
      const decoder = new TextDecoder();
      const parser = new SseParser();
      const emit = (event) => {
        if (!event) return null;
        if (event.id) lastEventId = event.id;
        let json = null;
        try {
          json = JSON.parse(event.data);
        } catch {
          // SSE data can be opaque; expose raw data either way.
        }
        if (Number.isFinite(Number(json?.seq))) {
          cursor = Math.max(cursor, Number(json.seq));
        }
        return { ...event, json };
      };
      try {
        for (;;) {
          const { done, value } = await reader.read();
          if (done) break;
          for (const event of parser.push(decoder.decode(value, { stream: true }))) {
            const parsed = emit(event);
            if (parsed) yield parsed;
          }
        }
        for (const event of parser.finish()) {
          const parsed = emit(event);
          if (parsed) yield parsed;
        }
      } catch (error) {
        if (isAbort(error) || signal?.aborted) throw abortError();
        if (!reconnect) throw error;
      } finally {
        try {
          reader.releaseLock();
        } catch {
          // Ignore a released/locked stream during abort.
        }
      }
      if (!reconnect) return;
      await sleep(retryDelayMs, signal);
    }
  }
}

export class BackgroundUploadQueue {
  constructor(client, options = {}) {
    if (!(client instanceof LoServerClient)) {
      throw clientError('INVALID_ARGUMENT', 'BackgroundUploadQueue requires a LoServerClient');
    }
    this._client = client;
    this._indexedDB = options.indexedDB || globalThis.indexedDB;
    if (!this._indexedDB) {
      throw clientError('CAPABILITY_UNAVAILABLE', 'IndexedDB is unavailable for the upload queue');
    }
    this._dbName = options.dbName || QUEUE_DB_NAME;
    this._maxAttempts = options.maxAttempts || 5;
    this._baseDelayMs = options.baseDelayMs ?? 1000;
    this._maxDelayMs = options.maxDelayMs ?? 30000;
    this._requestTimeoutMs = options.requestTimeoutMs ?? 60000;
    this._partSize = options.partSize ?? DEFAULT_MULTIPART_PART_SIZE;
    this._claimTtlMs = options.claimTtlMs ?? Math.max(120000, this._requestTimeoutMs * 2);
    this._instanceId = options.instanceId
      || `queue-${globalThis.crypto?.randomUUID?.() || Math.random().toString(36).slice(2)}`;
    this._now = options.now || (() => Date.now());
    this._listeners = new Set();
    this._db = null;
    this._started = false;
    this._running = Promise.resolve();
    this._timer = null;
    this._scheduleGeneration = 0;
    this._backgroundRegistration = null;
    this._backgroundTag = options.backgroundSyncTag || DEFAULT_BACKGROUND_SYNC_TAG;
    this._backgroundConfig = null;
    this._onOnline = () => {
      if (!this._started) return;
      this._schedule();
      this.runOnce().catch((error) => this._emit({ type: 'error', error: serializeError(error) }));
    };
    this._onVisibility = () => {
      if (globalThis.document?.visibilityState === 'visible') this._onOnline();
    };
  }

  static async open(client, options = {}) {
    const queue = new BackgroundUploadQueue(client, options);
    queue._db = await openQueueDb(queue._indexedDB, queue._dbName);
    if (options.autoStart !== false) queue.start();
    return queue;
  }

  onChange(listener) {
    if (typeof listener !== 'function') throw new Error('listener must be a function');
    this._listeners.add(listener);
    return () => this._listeners.delete(listener);
  }

  _emit(event) {
    for (const listener of this._listeners) {
      try {
        listener(event);
      } catch {
        // A status observer must not stop queue progress.
      }
    }
  }

  _summary(job) {
    return {
      id: job.id,
      repo_id: job.repo_id,
      replica_id: job.replica_id,
      name: job.name,
      content_sha256: job.content_sha256,
      size: job.size,
      transport: job.transport,
      state: job.state,
      attempts: job.attempts,
      created_at: job.created_at,
      next_attempt_at: job.next_attempt_at,
      last_error: job.last_error,
      object_uploaded: Boolean(job.object_uploaded),
      resumable: Boolean(job.multipart?.upload_id),
      multipart_upload_id: job.multipart?.upload_id || null,
      multipart_parts: Array.isArray(job.multipart?.parts) ? job.multipart.parts.length : 0,
    };
  }

  async enqueue({ repoId, replicaId, name, bytes, sha256, transport = 'multipart' }) {
    validateSegment(replicaId, 'replica_id');
    validateSegment(name, 'bundle name');
    if (!['multipart', 'presigned', 'gateway'].includes(transport)) {
      throw clientError('INVALID_ARGUMENT', 'transport must be multipart, presigned or gateway');
    }
    const source = await stageBytes(bytes);
    if (sha256 && String(sha256).toLowerCase() !== source.sha256) {
      await deleteSource(source).catch(() => undefined);
      throw clientError('INTEGRITY_MISMATCH', 'bundle SHA-256 does not match bytes');
    }
    return this._enqueueStaged({ repoId, replicaId, name, source, transport });
  }

  async _enqueueStaged({ repoId, replicaId, name, source, transport }) {
    validateSegment(replicaId, 'replica_id');
    validateSegment(name, 'bundle name');
    const contentSha = source.sha256;
    const id = `bundle:${[repoId, replicaId, name, contentSha].map(encodeURIComponent).join('/')}`;
    const existing = await idbGet(this._db, id);
    if (existing) {
      await deleteSource(source).catch(() => undefined);
      this._requestBackgroundSync();
      if (this._started) this._schedule();
      return this._summary(existing);
    }
    const job = {
      id,
      repo_id: repoId,
      replica_id: replicaId,
      name,
      content_sha256: contentSha,
      size: source.size,
      source,
      transport,
      state: 'pending',
      attempts: 0,
      multipart: null,
      created_at: this._now(),
      next_attempt_at: 0,
      last_error: null,
      claim_owner: null,
      claim_expires_at: 0,
    };
    try {
      await idbPut(this._db, job);
    } catch (error) {
      await deleteSource(source).catch(() => undefined);
      throw error;
    }
    const summary = this._summary(job);
    this._emit({ type: 'enqueued', job: summary });
    this._requestBackgroundSync();
    if (this._started) this._schedule();
    return summary;
  }

  async enqueueRepository(repo, {
    replicaId,
    name,
    transport = 'multipart',
    chunkSize,
    signal,
  } = {}) {
    if (!repo || typeof repo.exportBundleStream !== 'function' || !repo.repoId) {
      throw clientError('INVALID_ARGUMENT', 'enqueueRepository requires a LocalRepo');
    }
    if (!['multipart', 'presigned', 'gateway'].includes(transport)) {
      throw clientError('INVALID_ARGUMENT', 'transport must be multipart, presigned or gateway');
    }
    const normalizedName = name || `${repo.name}-${Date.now()}.lmb`;
    validateSegment(replicaId, 'replica_id');
    validateSegment(normalizedName, 'bundle name');
    const source = await stageRepository(repo, { chunkSize, signal });
    return this._enqueueStaged({
      repoId: repo.repoId,
      replicaId,
      name: normalizedName,
      source,
      transport,
    });
  }

  async list() {
    const jobs = await idbGetAll(this._db);
    return jobs
      .sort((left, right) => left.created_at - right.created_at)
      .map((job) => this._summary(job));
  }

  async retry(id) {
    const jobs = await idbGetAll(this._db);
    const job = jobs.find((candidate) => candidate.id === id);
    if (!job) throw clientError('NOT_FOUND', 'upload queue job not found');
    job.state = 'pending';
    job.attempts = 0;
    job.next_attempt_at = 0;
    job.last_error = null;
    await idbPut(this._db, job);
    this._emit({ type: 'retried', job: this._summary(job) });
    this._requestBackgroundSync();
    if (this._started) this._schedule();
    return this._summary(job);
  }

  async remove(id, options = {}) {
    const job = await idbGet(this._db, id);
    if (!job) return false;
    if (options.abortRemote && job.multipart?.upload_id) {
      try {
        await this._client.abortMultipartUpload(job.repo_id, job.replica_id, job.multipart.upload_id, {
          name: job.name,
          contentSha256: job.content_sha256,
        });
      } catch (error) {
        if (error?.code !== 'MULTIPART_UPLOAD_NOT_FOUND' && error?.status !== 404) throw error;
      }
    }
    await idbDelete(this._db, id);
    await deleteSource(job.source).catch(() => undefined);
    this._emit({ type: 'removed', id });
    return true;
  }

  async abortStale(options = {}) {
    const olderThanMs = options.olderThanMs ?? 7 * 24 * 60 * 60 * 1000;
    const cutoff = this._now() - olderThanMs;
    const result = { aborted: 0, failed: 0, skipped: 0 };
    const jobs = await idbGetAll(this._db);
    for (const job of jobs) {
      if (!job.multipart?.upload_id || job.created_at > cutoff) {
        result.skipped += 1;
        continue;
      }
      try {
        await this._client.abortMultipartUpload(job.repo_id, job.replica_id, job.multipart.upload_id, {
          name: job.name,
          contentSha256: job.content_sha256,
        });
      } catch (error) {
        if (error?.code !== 'MULTIPART_UPLOAD_NOT_FOUND' && error?.status !== 404) {
          result.failed += 1;
          continue;
        }
      }
      await idbDelete(this._db, job.id);
      await deleteSource(job.source).catch(() => undefined);
      result.aborted += 1;
      this._emit({ type: 'aborted', job: this._summary(job) });
    }
    return result;
  }

  async enableBackgroundSync(options = {}) {
    this._backgroundTag = options.tag || this._backgroundTag;
    if (!this._client.isSessionClient) {
      await this._client.createBrowserSession();
      try {
        const verified = await this._client.asSessionClient().currentBrowserSession();
        if (verified?.credential !== 'cookie') {
          return {
            mode: 'page-open-queue',
            registered: false,
            reason: 'browser-session-cookie-unavailable',
            tag: this._backgroundTag,
          };
        }
      } catch (error) {
        return {
          mode: 'page-open-queue',
          registered: false,
          reason: 'browser-session-cookie-unavailable',
          detail: sanitizeText(error?.message || String(error)),
          tag: this._backgroundTag,
        };
      }
    }
    const config = {
      key: BACKGROUND_META_KEY,
      server_base_url: this._client.baseUrl,
      db_name: this._dbName,
      tag: this._backgroundTag,
      cookie_session: true,
      updated_at: this._now(),
    };
    if (this._dbName === QUEUE_DB_NAME) {
      await idbPutMeta(this._db, config);
    } else {
      const registry = await openQueueDb(this._indexedDB, QUEUE_DB_NAME);
      try {
        await idbPutMeta(registry, config);
      } finally {
        registry.close();
      }
    }
    this._backgroundConfig = config;

    const supportsBackgroundSync = 'SyncManager' in globalThis
      || (typeof ServiceWorkerRegistration !== 'undefined'
        && 'sync' in ServiceWorkerRegistration.prototype);
    if (!supportsBackgroundSync) {
      return {
        mode: 'page-open-queue',
        registered: false,
        reason: 'background-sync-unsupported',
        tag: this._backgroundTag,
      };
    }
    const serviceWorker = globalThis.navigator?.serviceWorker;
    if (!serviceWorker?.register) {
      return {
        mode: 'page-open-queue',
        registered: false,
        reason: 'background-sync-unsupported',
        tag: this._backgroundTag,
      };
    }
    try {
      const workerUrl = new URL('../background_worker.js', import.meta.url);
      const registration = await serviceWorker.register(workerUrl, {
        scope: '/',
        type: 'module',
      });
      await waitForServiceWorkerActivation(registration, options.timeoutMs ?? 15000);
      if (!registration.sync?.register) {
        return {
          mode: 'page-open-queue',
          registered: false,
          reason: 'background-sync-unsupported',
          tag: this._backgroundTag,
        };
      }
      await registration.sync.register(this._backgroundTag);
      this._backgroundRegistration = registration;
      return {
        mode: 'service-worker-background-sync',
        registered: true,
        tag: this._backgroundTag,
        scope: registration.scope,
      };
    } catch (error) {
      return {
        mode: 'page-open-queue',
        registered: false,
        reason: error?.name === 'NotAllowedError' ? 'service-worker-registration-denied' : 'service-worker-unavailable',
        detail: sanitizeText(error?.message || String(error)),
        tag: this._backgroundTag,
      };
    }
  }

  _requestBackgroundSync() {
    if (!this._backgroundRegistration?.sync?.register) return Promise.resolve(false);
    return this._backgroundRegistration.sync.register(this._backgroundTag)
      .then(() => true)
      .catch(() => false);
  }

  start() {
    if (this._started) return;
    this._started = true;
    globalThis.addEventListener?.('online', this._onOnline);
    globalThis.document?.addEventListener?.('visibilitychange', this._onVisibility);
    this._schedule();
  }

  stop() {
    this._started = false;
    this._scheduleGeneration += 1;
    if (this._timer) clearTimeout(this._timer);
    this._timer = null;
    globalThis.removeEventListener?.('online', this._onOnline);
    globalThis.document?.removeEventListener?.('visibilitychange', this._onVisibility);
  }

  close() {
    this.stop();
    this._db?.close();
    this._db = null;
  }

  async runOnce() {
    const run = this._running.then(() => this._processDue());
    this._running = run.catch(() => undefined);
    return run;
  }

  _schedule() {
    if (!this._started || !this._db) return;
    if (this._timer) clearTimeout(this._timer);
    this._timer = null;
    const generation = ++this._scheduleGeneration;
    idbGetAll(this._db)
      .then((jobs) => {
        if (!this._started || generation !== this._scheduleGeneration) return;
        const pending = jobs.filter((job) => job.state === 'pending');
        if (pending.length === 0) return;
        this._requestBackgroundSync();
        const next = Math.min(...pending.map((job) => job.next_attempt_at || 0));
        const delay = Math.min(60000, Math.max(0, next - this._now()));
        this._timer = setTimeout(async () => {
          this._timer = null;
          try {
            await this.runOnce();
          } catch (error) {
            this._emit({ type: 'error', error: serializeError(error) });
          } finally {
            this._schedule();
          }
        }, delay);
      })
      .catch((error) => this._emit({ type: 'error', error: serializeError(error) }));
  }

  async _processDue() {
    const result = { uploaded: 0, retry_scheduled: 0, failed: 0, blocked: 0, skipped: 0 };
    const jobs = (await idbGetAll(this._db)).sort((a, b) => a.created_at - b.created_at);
    for (const candidate of jobs) {
      const now = this._now();
      if (candidate.state !== 'pending' || (candidate.next_attempt_at || 0) > now) {
        result.skipped += 1;
        continue;
      }
      const claimed = await idbClaim(
        this._db,
        candidate.id,
        this._instanceId,
        now,
        this._claimTtlMs,
      );
      if (!claimed) {
        result.skipped += 1;
        continue;
      }
      const job = await idbGet(this._db, candidate.id) || candidate;
      try {
        await this._upload(job);
        const deleted = await idbDeleteClaimed(this._db, job.id, this._instanceId);
        if (!deleted) {
          result.skipped += 1;
          continue;
        }
        await deleteSource(job.source).catch(() => undefined);
        result.uploaded += 1;
        this._emit({ type: 'uploaded', job: this._summary(job) });
        continue;
      } catch (error) {
        const resumableUnknown = job.transport === 'multipart'
          && error?.outcomeUnknown
          && error?.resumable;
        if (error?.outcomeUnknown && !resumableUnknown) {
          const reconciled = await this._reconcile(job);
          if (reconciled) {
            const deleted = await idbDeleteClaimed(this._db, job.id, this._instanceId);
            await deleteSource(job.source).catch(() => undefined);
            if (!deleted) {
              result.skipped += 1;
              continue;
            }
            result.uploaded += 1;
            this._emit({ type: 'reconciled', job: this._summary(job) });
            continue;
          }
          job.state = 'blocked';
          job.last_error = serializeError(error);
          const updated = await idbPutClaimed(
            this._db,
            job,
            this._instanceId,
            this._claimTtlMs,
            this._now(),
            true,
          );
          if (!updated) {
            result.skipped += 1;
            continue;
          }
          result.blocked += 1;
          this._emit({ type: 'blocked', job: this._summary(job), error: job.last_error });
          continue;
        }
        job.attempts += 1;
        job.last_error = serializeError(error);
        const retryable = Boolean(error?.retryable) || resumableUnknown;
        if (retryable && job.attempts < this._maxAttempts) {
          const delay = Math.min(
            this._maxDelayMs,
            this._baseDelayMs * 2 ** Math.max(0, job.attempts - 1),
          );
          job.state = 'pending';
          job.next_attempt_at = this._now() + delay;
          const updated = await idbPutClaimed(
            this._db,
            job,
            this._instanceId,
            this._claimTtlMs,
            this._now(),
            true,
          );
          if (!updated) {
            result.skipped += 1;
            continue;
          }
          result.retry_scheduled += 1;
          this._emit({ type: 'retry_scheduled', job: this._summary(job) });
        } else {
          job.state = 'failed';
          const updated = await idbPutClaimed(
            this._db,
            job,
            this._instanceId,
            this._claimTtlMs,
            this._now(),
            true,
          );
          if (!updated) {
            result.skipped += 1;
            continue;
          }
          result.failed += 1;
          this._emit({ type: 'failed', job: this._summary(job), error: job.last_error });
        }
      }
    }
    return result;
  }

  async _upload(job) {
    if (job.transport === 'multipart') {
      const source = job.source || {
        kind: 'memory',
        bytes: job.bytes,
        size: job.size,
        sha256: job.content_sha256,
      };
      return this._client.uploadMultipartSource({
        repoId: job.repo_id,
        replicaId: job.replica_id,
        name: job.name,
        contentSha256: job.content_sha256,
        size: job.size,
        readRange: (start, length) => readSourceSlice(source, start, length),
        state: job.multipart,
        partSize: this._partSize,
        signal: undefined,
        operationId: job.operation_id,
        requestTimeoutMs: this._requestTimeoutMs,
        reconcile: () => this._reconcile(job),
        onStateChange: async (nextState) => {
          job.multipart = nextState;
          const updated = await idbPutClaimed(
            this._db,
            job,
            this._instanceId,
            this._claimTtlMs,
            this._now(),
          );
          if (!updated) {
            throw clientError(
              'CLAIM_LOST',
              'upload queue job claim was lost while persisting multipart progress',
              { retryable: false },
            );
          }
        },
      });
    }
    const bytes = job.source
      ? await readSourceBytes(job.source)
      : toUint8Array(job.bytes);
    const controller = new AbortController();
    let timer = null;
    if (this._requestTimeoutMs > 0) {
      timer = setTimeout(() => controller.abort(), this._requestTimeoutMs);
    }
    try {
      if (job.transport === 'gateway') {
        return await this._client.uploadBundle(
          job.repo_id,
          job.replica_id,
          job.name,
          bytes,
          { signal: controller.signal },
        );
      }
      if (!job.object_uploaded) {
        await this._client.uploadBundleViaPresign(
          job.repo_id,
          job.replica_id,
          job.name,
          bytes,
          { signal: controller.signal },
        );
        job.object_uploaded = true;
        const persisted = await idbPutClaimed(
          this._db,
          job,
          this._instanceId,
          this._claimTtlMs,
          this._now(),
        );
        if (!persisted) {
          throw clientError(
            'CLAIM_LOST',
            'upload queue job claim was lost after the presigned upload',
            { retryable: false },
          );
        }
      }
      if (typeof this._client.indexBundle !== 'function') {
        return { uploaded: true, indexed: false };
      }
      return await this._client.indexBundle(job.repo_id, job.replica_id, job.name, {
        signal: controller.signal,
        operationId: job.operation_id,
      });
    } catch (error) {
      if (isAbort(error)) {
        throw clientError(
          'UPLOAD_OUTCOME_UNKNOWN',
          'upload timed out without a response; reconcile before retrying',
          { retryable: false, outcomeUnknown: true, cause: error },
        );
      }
      throw error;
    } finally {
      if (timer) clearTimeout(timer);
    }
  }

  async _reconcile(job) {
    try {
      const downloaded = await this._client.downloadBundle(
        job.repo_id,
        job.replica_id,
        job.name,
      );
      if (downloaded.bytes.length !== job.size) return false;
      return await sha256Hex(downloaded.bytes) === job.content_sha256;
    } catch {
      return false;
    }
  }
}

function serializeError(error) {
  return {
    code: error?.code || error?.name || 'ERROR',
    message: sanitizeText(error?.message || String(error)),
    retryable: Boolean(error?.retryable),
    outcome_unknown: Boolean(error?.outcomeUnknown),
    status: error?.status ?? null,
  };
}
