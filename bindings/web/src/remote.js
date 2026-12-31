// Browser client for the Lo Server object-bundle gateway, presigned object-store
// transport and a durable (page-open) upload queue.

import { normalizeStorageError } from './storage.js';

const SEGMENT_PATTERN = /^[A-Za-z0-9._-]+$/;
const QUEUE_DB_NAME = 'loremesh-upload-queue';
const QUEUE_STORE = 'jobs';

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

async function sha256Hex(bytes) {
  const subtle = globalThis.crypto?.subtle;
  if (!subtle?.digest) {
    throw clientError('CRYPTO_UNAVAILABLE', 'SHA-256 is unavailable in this browser context');
  }
  const digest = await subtle.digest('SHA-256', bytes);
  return Array.from(new Uint8Array(digest), (byte) => byte.toString(16).padStart(2, '0')).join('');
}

function openQueueDb(indexedDBImpl, name) {
  return new Promise((resolve, reject) => {
    const request = indexedDBImpl.open(name, 1);
    request.onupgradeneeded = () => {
      const db = request.result;
      if (!db.objectStoreNames.contains(QUEUE_STORE)) {
        db.createObjectStore(QUEUE_STORE, { keyPath: 'id' });
      }
    };
    request.onsuccess = () => resolve(request.result);
    request.onerror = () => reject(normalizeStorageError(
      request.error || new Error('upload queue database open failed'),
      'upload queue database open',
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
  constructor({ baseUrl, token, fetchImpl } = {}) {
    this.baseUrl = normalizeBaseUrl(baseUrl);
    if (typeof token !== 'string' || !token.trim()) {
      throw clientError('INVALID_ARGUMENT', 'Lo Server bearer token is required');
    }
    this._token = token.trim();
    const fetchFunction = fetchImpl || globalThis.fetch;
    if (typeof fetchFunction !== 'function') {
      throw clientError('CAPABILITY_UNAVAILABLE', 'fetch is unavailable in this context');
    }
    this._fetch = (...args) => fetchFunction(...args);
  }

  _url(path) {
    return `${this.baseUrl}${path}`;
  }

  _headers(extra = {}) {
    return {
      Authorization: `Bearer ${this._token}`,
      ...extra,
    };
  }

  _serverError(status, text, operationId) {
    const parsed = parseJson(text);
    const error = parsed?.error || {};
    const message = sanitizeText(
      error.message || `Lo Server request failed with HTTP ${status}`,
      [this._token],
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
    } = options;
    const requestHeaders = this._headers({ Accept: 'application/json', ...headers });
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
      const detail = error?.message ? ` (${sanitizeText(error.message, [this._token])})` : '';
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
          { method: 'GET', headers, signal, cache: 'no-store' },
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
    this._now = options.now || (() => Date.now());
    this._listeners = new Set();
    this._db = null;
    this._started = false;
    this._running = Promise.resolve();
    this._timer = null;
    this._scheduleGeneration = 0;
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
    };
  }

  async enqueue({ repoId, replicaId, name, bytes, sha256, transport = 'presigned' }) {
    validateSegment(replicaId, 'replica_id');
    validateSegment(name, 'bundle name');
    if (transport !== 'presigned' && transport !== 'gateway') {
      throw clientError('INVALID_ARGUMENT', 'transport must be presigned or gateway');
    }
    const data = copyBytes(bytes);
    const contentSha = await sha256Hex(data);
    if (sha256 && String(sha256).toLowerCase() !== contentSha) {
      throw clientError('INTEGRITY_MISMATCH', 'bundle SHA-256 does not match bytes');
    }
    const id = `bundle:${[repoId, replicaId, name, contentSha].map(encodeURIComponent).join('/')}`;
    const job = {
      id,
      repo_id: repoId,
      replica_id: replicaId,
      name,
      content_sha256: contentSha,
      size: data.length,
      bytes: data.buffer,
      transport,
      state: 'pending',
      attempts: 0,
      created_at: this._now(),
      next_attempt_at: 0,
      last_error: null,
    };
    await idbPut(this._db, job);
    const summary = this._summary(job);
    this._emit({ type: 'enqueued', job: summary });
    if (this._started) this._schedule();
    return summary;
  }

  async enqueueRepository(repo, { replicaId, name, transport = 'presigned' } = {}) {
    if (!repo || typeof repo.exportBundle !== 'function' || !repo.repoId) {
      throw clientError('INVALID_ARGUMENT', 'enqueueRepository requires a LocalRepo');
    }
    const bytes = await repo.exportBundle();
    return this.enqueue({
      repoId: repo.repoId,
      replicaId,
      name: name || `${repo.name}-${Date.now()}.lmb`,
      bytes,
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
    if (this._started) this._schedule();
    return this._summary(job);
  }

  async remove(id) {
    await idbDelete(this._db, id);
    this._emit({ type: 'removed', id });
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
    for (const job of jobs) {
      if (job.state !== 'pending' || (job.next_attempt_at || 0) > this._now()) {
        result.skipped += 1;
        continue;
      }
      try {
        await this._upload(job);
        await idbDelete(this._db, job.id);
        result.uploaded += 1;
        this._emit({ type: 'uploaded', job: this._summary(job) });
        continue;
      } catch (error) {
        if (error?.outcomeUnknown) {
          const reconciled = await this._reconcile(job);
          if (reconciled) {
            await idbDelete(this._db, job.id);
            result.uploaded += 1;
            this._emit({ type: 'reconciled', job: this._summary(job) });
            continue;
          }
          job.state = 'blocked';
          job.last_error = serializeError(error);
          await idbPut(this._db, job);
          result.blocked += 1;
          this._emit({ type: 'blocked', job: this._summary(job), error: job.last_error });
          continue;
        }
        job.attempts += 1;
        job.last_error = serializeError(error);
        if (error?.retryable && job.attempts < this._maxAttempts) {
          const delay = Math.min(
            this._maxDelayMs,
            this._baseDelayMs * 2 ** Math.max(0, job.attempts - 1),
          );
          job.state = 'pending';
          job.next_attempt_at = this._now() + delay;
          await idbPut(this._db, job);
          result.retry_scheduled += 1;
          this._emit({ type: 'retry_scheduled', job: this._summary(job) });
        } else {
          job.state = 'failed';
          await idbPut(this._db, job);
          result.failed += 1;
          this._emit({ type: 'failed', job: this._summary(job), error: job.last_error });
        }
      }
    }
    return result;
  }

  async _upload(job) {
    const bytes = toUint8Array(job.bytes);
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
      return await this._client.uploadBundleViaPresign(
        job.repo_id,
        job.replica_id,
        job.name,
        bytes,
        { signal: controller.signal },
      );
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
