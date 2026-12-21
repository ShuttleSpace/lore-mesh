import type { EventEnvelope } from './generated/events.js';
import { validateEventEnvelope } from './generated/events.js';
import { LoContractError } from './errors.js';
import { sleep, type HttpTransport } from './http.js';

export type EventWireFormat = 'canonical' | 'legacy' | 'auto';

export interface StreamOptions {
  since?: number;
  lastEventId?: string | number;
  signal?: AbortSignal;
  reconnect?: boolean;
  maxReconnects?: number;
  reconnectDelayMs?: number;
  wireFormat?: EventWireFormat;
  onOpen?: () => void;
  onRawEvent?: (raw: unknown, id?: string, eventType?: string) => void;
}

export function normalizeLegacyEvent(raw: unknown): EventEnvelope {
  if (validateEventEnvelope(raw)) return raw;
  if (!raw || typeof raw !== 'object') throw new LoContractError('event is not an object');
  const r = raw as Record<string, unknown>;
  if (typeof r.event_type !== 'string' || typeof r.seq !== 'number') {
    throw new LoContractError('event does not match canonical EventEnvelope or legacy server event');
  }
  const payload = r.payload && typeof r.payload === 'object' && !Array.isArray(r.payload) ? r.payload as Record<string, unknown> : {};
  const eventType = r.event_type;
  const klass = /task/i.test(eventType) ? 'task' : /audit/i.test(eventType) ? 'audit' : /progress|heartbeat/i.test(eventType) ? 'progress' : 'domain';
  const ts = typeof r.timestamp === 'number' ? (r.timestamp < 1e12 ? r.timestamp * 1000 : r.timestamp) : Date.now();
  const operationId = typeof r.operation_id === 'string' ? r.operation_id : null;
  const candidate: EventEnvelope = {
    schema_version: '1.0',
    event_id: typeof r.event_id === 'string' && r.event_id ? r.event_id : `evt-${r.seq}`,
    sequence: r.seq,
    kind: eventType,
    class: klass as EventEnvelope['class'],
    occurred_at: new Date(ts).toISOString(),
    operation_id: operationId,
    correlation_id: operationId,
    payload,
  };
  if (!validateEventEnvelope(candidate)) throw new LoContractError('normalized legacy event failed EventEnvelope validation');
  return candidate;
}

function parseFrame(block: string): { id?: string; event?: string; data?: string } | null {
  if (!block.trim()) return null;
  const out: { id?: string; event?: string; data?: string } = {};
  const dataLines: string[] = [];
  for (const line of block.split(/\r?\n/)) {
    if (!line || line.startsWith(':')) continue;
    const idx = line.indexOf(':');
    const key = idx === -1 ? line : line.slice(0, idx);
    let value = idx === -1 ? '' : line.slice(idx + 1);
    if (value.startsWith(' ')) value = value.slice(1);
    if (key === 'id') out.id = value;
    else if (key === 'event') out.event = value;
    else if (key === 'data') dataLines.push(value);
  }
  if (dataLines.length) out.data = dataLines.join('\n');
  return out;
}

export async function* streamEvents(transport: HttpTransport, options: StreamOptions = {}): AsyncGenerator<EventEnvelope, void, unknown> {
  const wireFormat = options.wireFormat ?? 'canonical';
  let lastId = options.lastEventId !== undefined ? String(options.lastEventId) : (options.since !== undefined ? String(options.since) : undefined);
  let attempt = 0;
  const maxReconnects = options.reconnect ? (options.maxReconnects ?? 3) : 0;
  for (;;) {
    if (options.signal?.aborted) return;
    const token = await transport.auth.token();
    const headers: Record<string, string> = { accept: 'text/event-stream', 'cache-control': 'no-cache' };
    if (token) headers.authorization = `Bearer ${token}`;
    if (lastId !== undefined) headers['last-event-id'] = lastId;
    const url = new URL(transport.baseUrl + '/v1/events/stream');
    if (options.since !== undefined) url.searchParams.set('since', String(options.since));
    const controller = new AbortController();
    const onAbort = () => controller.abort(options.signal?.reason ?? new DOMException('Aborted', 'AbortError'));
    if (options.signal?.aborted) controller.abort(options.signal.reason);
    else options.signal?.addEventListener('abort', onAbort, { once: true });
    const headerTimer = setTimeout(() => controller.abort(new DOMException('SSE headers timed out', 'TimeoutError')), 15000);
    let response: Response;
    try {
      response = await transport.fetchImpl(url, { method: 'GET', headers, signal: controller.signal });
    } catch (err) {
      clearTimeout(headerTimer);
      options.signal?.removeEventListener('abort', onAbort);
      if (options.signal?.aborted) return;
      if (attempt < maxReconnects) { attempt++; await sleep(options.reconnectDelayMs ?? 150, options.signal); continue; }
      throw err;
    }
    clearTimeout(headerTimer);
    if (!response.ok) {
      const text = await response.text();
      let parsed: unknown;
      try { parsed = JSON.parse(text); } catch { parsed = undefined; }
      if ((response.status === 429 || response.status >= 500) && attempt < maxReconnects) {
        attempt++;
        await sleep(options.reconnectDelayMs ?? 150, options.signal);
        continue;
      }
      const { LoApiError } = await import('./errors.js');
      throw new LoApiError(response.status, parsed as never, parsed);
    }
    if (!response.body) throw new LoContractError('SSE response has no body');
    options.onOpen?.();
    attempt = 0;
    const reader = response.body.getReader();
    const decoder = new TextDecoder();
    let buffer = '';
    try {
      while (true) {
        const { value, done } = await reader.read();
        if (done) break;
        buffer += decoder.decode(value, { stream: true });
        let sep: number;
        while ((sep = buffer.search(/\r?\n\r?\n/)) !== -1) {
          const block = buffer.slice(0, sep);
          const match = buffer.slice(sep).match(/^\r?\n\r?\n/);
          buffer = buffer.slice(sep + (match ? match[0].length : 2));
          const frame = parseFrame(block);
          if (!frame || frame.data === undefined) continue;
          let raw: unknown;
          try { raw = JSON.parse(frame.data); } catch { throw new LoContractError('SSE data is not valid JSON'); }
          options.onRawEvent?.(raw, frame.id, frame.event);
          if (frame.id !== undefined) lastId = frame.id;
          let envelope: EventEnvelope;
          if (wireFormat === 'legacy') envelope = normalizeLegacyEvent(raw);
          else if (wireFormat === 'auto') envelope = validateEventEnvelope(raw) ? raw : normalizeLegacyEvent(raw);
          else {
            if (!validateEventEnvelope(raw)) throw new LoContractError('SSE event failed canonical EventEnvelope validation');
            envelope = raw;
          }
          if (lastId === undefined) lastId = String(envelope.sequence);
          yield envelope;
        }
      }
    } finally {
      options.signal?.removeEventListener('abort', onAbort);
      try { await reader.cancel(); } catch { /* stream already closed */ }
    }
    if (options.signal?.aborted || attempt >= maxReconnects) return;
    if (!options.reconnect) return;
    attempt++;
    await sleep(options.reconnectDelayMs ?? 150, options.signal);
  }
}
