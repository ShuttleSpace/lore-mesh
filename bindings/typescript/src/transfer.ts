import type { TransferSession } from './generated/openapi.js';
import { validateTransferFrame, type TransferFrame } from './generated/frames.js';
import { LoApiError, LoContractError } from './errors.js';
import { sleep, type HttpTransport } from './http.js';
import type { CapabilityHandle } from './capabilities.js';

export const MAX_FRAME_PAYLOAD = 65536;
export const TRANSFER_PROTOCOL_VERSION = 1;

export interface UploadOptions {
  objectId: string;
  data: Uint8Array;
  signal?: AbortSignal;
  protocolVersion?: number;
  onProgress?: (uploadedBytes: number, totalBytes: number, session: TransferSession) => void;
}

export interface FrameResponse {
  accepted: boolean;
  duplicate?: boolean;
  sequence_no?: number;
  frame_id?: string;
  received_bytes?: number;
  state?: string;
}

function toBase64(bytes: Uint8Array): string {
  let binary = '';
  const step = 0x8000;
  for (let i = 0; i < bytes.length; i += step) {
    binary += String.fromCharCode(...bytes.subarray(i, i + step));
  }
  return btoa(binary);
}

export async function sha256Hex(bytes: Uint8Array): Promise<string> {
  const digest = await globalThis.crypto.subtle.digest('SHA-256', bytes as unknown as BufferSource);
  return Array.from(new Uint8Array(digest)).map((b) => b.toString(16).padStart(2, '0')).join('');
}

export class TransferClient {
  constructor(private readonly transport: HttpTransport) {}

  async upload(capability: CapabilityHandle, options: UploadOptions): Promise<TransferSession> {
    const version = options.protocolVersion ?? TRANSFER_PROTOCOL_VERSION;
    if (version !== TRANSFER_PROTOCOL_VERSION) throw new LoContractError(`unsupported transfer protocol major version: ${version}`);
    if (capability.direction !== 'upload') throw new LoContractError('upload requires an upload capability');
    if (!options.objectId) throw new LoContractError('objectId is required');
    const data = options.data;
    if (data.byteLength === 0) throw new LoContractError('v1 frame contract cannot register an empty object');
    if (data.byteLength > capability.maxBytes) throw new LoContractError('object exceeds capability max_bytes');
    capability.assert({ direction: 'upload', objectId: options.objectId, bytes: data.byteLength, nowMs: Date.now() });

    const session = await this.transport.request<TransferSession>('createTransferSession', {
      body: { capability_token: capability.token, repo_id: capability.metadata.repo_id, direction: 'upload' },
      signal: options.signal,
    });
    const sessionId = String((session as never as Record<string, unknown>).session_id ?? (session as never as Record<string, unknown>).id ?? '');
    if (!sessionId) throw new LoContractError('transfer session response missing session_id');

    const total = data.byteLength;
    let offset = 0;
    let sequence = 1;
    while (offset < total) {
      if (options.signal?.aborted) throw options.signal.reason ?? new DOMException('Upload aborted', 'AbortError');
      const end = Math.min(offset + MAX_FRAME_PAYLOAD, total);
      const chunk = data.subarray(offset, end);
      const hash = await sha256Hex(chunk);
      const frameId = `${sessionId}-${sequence}`;
      const frame: TransferFrame = {
        protocol_version: 1,
        operation_id: String(capability.metadata.operation_id ?? ''),
        session_id: sessionId,
        frame_id: sequence,
        sequence_no: sequence,
        frame_type: 'DATA',
        payload_length: chunk.byteLength,
        content_hash: hash,
        compression: 'none',
        declared_uncompressed_len: chunk.byteLength,
        object_id: options.objectId,
        offset,
        total_size: total,
        payload: toBase64(chunk),
      };
      if (!validateTransferFrame(frame)) throw new LoContractError('constructed transfer frame failed contract validation');
      const response = await this.postFrameWithRetry(sessionId, frameId, frame, chunk, options.signal);
      if (response.state) session.state = response.state as TransferSession['state'];
      offset = end;
      sequence++;
      const received = typeof response.received_bytes === 'number' ? response.received_bytes : offset;
      if (received > 0) (session as never as Record<string, unknown>).received_bytes = received;
      options.onProgress?.(Math.min(received, total), total, session);
    }
    const completed = await this.transport.request<TransferSession>('completeTransferSession', {
      path: { id: sessionId },
      signal: options.signal,
    });
    return completed;
  }

  private async postFrameWithRetry(sessionId: string, frameId: string, frame: TransferFrame, chunk: Uint8Array, signal?: AbortSignal): Promise<FrameResponse> {
    const attempts = 4;
    for (let attempt = 0; attempt < attempts; attempt++) {
      const token = await this.transport.auth.token();
      const headers: Record<string, string> = {
        'content-type': 'application/octet-stream',
        'x-object-id': frame.object_id,
        'x-sha256': frame.content_hash,
        'x-frame-id': frameId,
        'x-sequence-no': String(frame.sequence_no),
      };
      if (token) headers.authorization = `Bearer ${token}`;
      let response: Response;
      try {
        response = await this.transport.fetchImpl(new URL(this.transport.baseUrl + `/v1/transfer/sessions/${encodeURIComponent(sessionId)}/frames`), {
          method: 'POST', headers, body: chunk as unknown as BodyInit, signal,
        });
      } catch (err) {
        if (signal?.aborted) throw signal.reason ?? err;
        if (attempt + 1 < attempts) { await sleep(100 * Math.pow(2, attempt), signal); continue; }
        throw err;
      }
      const text = await response.text();
      let parsed: unknown;
      try { parsed = text ? JSON.parse(text) : {}; } catch { parsed = text; }
      if (!response.ok) {
        const error = new LoApiError(response.status, typeof parsed === 'object' && parsed ? parsed as never : undefined, parsed);
        if (error.retryable && attempt + 1 < attempts) { await sleep(100 * Math.pow(2, attempt), signal); continue; }
        throw error;
      }
      return parsed as FrameResponse;
    }
    throw new Error('frame upload exhausted retries');
  }
}
