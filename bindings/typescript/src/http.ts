import { AuthContext, type TokenProvider } from './auth.js';
import { LoApiError, LoTransportError } from './errors.js';
import { operations, type OperationId, type OperationSpec } from './generated/openapi.js';

export interface RetryPolicy { maxRetries: number; baseDelayMs: number; maxDelayMs: number; }
export interface ClientOptions {
  baseUrl: string;
  token?: string | TokenProvider;
  fetch?: typeof globalThis.fetch;
  timeoutMs?: number;
  retry?: Partial<RetryPolicy>;
}

export interface CallArgs {
  path?: Record<string, string | number>;
  query?: Record<string, string | number | boolean | undefined | null>;
  body?: unknown;
  headers?: Record<string, string>;
  signal?: AbortSignal;
  operationId?: string;
}

const defaultRetry: RetryPolicy = { maxRetries: 2, baseDelayMs: 100, maxDelayMs: 2000 };

export function sleep(ms: number, signal?: AbortSignal): Promise<void> {
  return new Promise((resolve, reject) => {
    if (signal?.aborted) { reject(signal.reason ?? new DOMException('Aborted', 'AbortError')); return; }
    const timer = setTimeout(() => { signal?.removeEventListener('abort', onAbort); resolve(); }, ms);
    const onAbort = () => { clearTimeout(timer); reject(signal?.reason ?? new DOMException('Aborted', 'AbortError')); };
    signal?.addEventListener('abort', onAbort, { once: true });
  });
}

export function combineSignals(signals: Array<AbortSignal | undefined>, timeoutMs?: number): { signal?: AbortSignal; cleanup: () => void } {
  const controller = new AbortController();
  const onAbort = (e: Event) => controller.abort((e.target as AbortSignal).reason);
  const active = signals.filter((s): s is AbortSignal => Boolean(s));
  for (const s of active) {
    if (s.aborted) { controller.abort(s.reason); break; }
    s.addEventListener('abort', onAbort, { once: true });
  }
  let timer: ReturnType<typeof setTimeout> | undefined;
  if (timeoutMs !== undefined && timeoutMs > 0) {
    timer = setTimeout(() => controller.abort(new DOMException('Request timed out', 'TimeoutError')), timeoutMs);
  }
  return {
    signal: controller.signal,
    cleanup: () => {
      if (timer) clearTimeout(timer);
      for (const s of active) s.removeEventListener('abort', onAbort);
    },
  };
}

export class HttpTransport {
  readonly baseUrl: string;
  readonly auth: AuthContext;
  readonly fetchImpl: typeof globalThis.fetch;
  private readonly timeoutMs?: number;
  private readonly retry: RetryPolicy;

  constructor(options: ClientOptions) {
    if (!options.baseUrl || !/^https?:\/\//.test(options.baseUrl)) throw new Error('baseUrl must be an absolute http(s) URL');
    this.baseUrl = options.baseUrl.replace(/\/+$/, '');
    this.auth = new AuthContext(options.token);
    this.fetchImpl = options.fetch ?? globalThis.fetch.bind(globalThis);
    this.timeoutMs = options.timeoutMs;
    this.retry = { ...defaultRetry, ...(options.retry || {}) };
  }

  buildUrl(spec: OperationSpec, args: CallArgs): URL {
    const pathValues = args.path || {};
    let pathname = spec.path;
    for (const name of spec.pathParams) {
      const value = pathValues[name];
      if (value === undefined || value === null || value === '') throw new Error(`missing path parameter: ${name}`);
      pathname = pathname.replace(`{${name}}`, encodeURIComponent(String(value)));
    }
    if (/\{[^}]+\}/.test(pathname)) throw new Error(`unresolved path template: ${pathname}`);
    const url = new URL(this.baseUrl + pathname);
    for (const [key, value] of Object.entries(args.query || {})) {
      if (value !== undefined && value !== null) url.searchParams.set(key, String(value));
    }
    return url;
  }

  async request<T>(operationId: OperationId, args: CallArgs = {}): Promise<T> {
    const spec = operations[operationId];
    if (!spec) throw new Error(`unknown operation: ${operationId}`);
    return this.requestSpec<T>(spec, args, operationId);
  }

  async requestSpec<T>(spec: OperationSpec, args: CallArgs, label = spec.path): Promise<T> {
    const url = this.buildUrl(spec, args);
    const idempotent = spec.method === 'GET' || spec.method === 'HEAD';
    const attempts = idempotent ? this.retry.maxRetries + 1 : 1;
    let lastError: unknown;
    for (let attempt = 0; attempt < attempts; attempt++) {
      const token = await this.auth.token();
      const headers: Record<string, string> = { accept: 'application/json', ...(args.headers || {}) };
      if (token) headers.authorization = `Bearer ${token}`;
      let body: BodyInit | undefined;
      if (args.body !== undefined) {
        headers['content-type'] = 'application/json';
        body = JSON.stringify(args.body);
      }
      const { signal, cleanup } = combineSignals([args.signal], this.timeoutMs);
      let response: Response;
      try {
        response = await this.fetchImpl(url, { method: spec.method, headers, body, signal });
      } catch (err) {
        cleanup();
        if (args.signal?.aborted) throw args.signal.reason ?? err;
        lastError = new LoTransportError(`request failed: ${label}`, err);
        if (attempt + 1 < attempts) { await sleep(this.backoffMs(attempt, null), args.signal); continue; }
        throw lastError;
      }
      cleanup();
      const text = await response.text();
      let parsed: unknown = undefined;
      if (text) {
        try { parsed = JSON.parse(text); } catch { parsed = text; }
      }
      if (!response.ok) {
        const err = new LoApiError(response.status, typeof parsed === 'object' && parsed !== null ? parsed as never : undefined, parsed);
        if (idempotent && err.retryable && attempt + 1 < attempts) {
          await sleep(this.backoffMs(attempt, response.headers.get('retry-after')), args.signal);
          lastError = err;
          continue;
        }
        throw err;
      }
      return parsed as T;
    }
    throw lastError;
  }

  private backoffMs(attempt: number, retryAfter: string | null): number {
    if (retryAfter) {
      const seconds = Number(retryAfter);
      if (Number.isFinite(seconds)) return Math.min(this.retry.maxDelayMs, Math.max(0, seconds * 1000));
    }
    return Math.min(this.retry.maxDelayMs, this.retry.baseDelayMs * Math.pow(2, attempt));
  }
}
