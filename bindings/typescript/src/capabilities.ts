import type { Capability } from './generated/openapi.js';
import { LoContractError } from './errors.js';

export interface CapabilityMetadata {
  token?: string;
  direction?: string;
  expires_at?: number;
  cap_id?: string;
  repo_id?: string;
  subject?: string;
  objects?: string[];
  max_bytes?: number;
  operation_id?: string;
  issued_at?: number;
  capability_token?: string;
}

export interface CapabilityQuery {
  direction: 'upload' | 'download';
  objectId: string;
  bytes?: number;
  nowMs?: number;
}

export class CapabilityHandle {
  constructor(readonly metadata: CapabilityMetadata) {
    if (!metadata.capability_token) throw new LoContractError('capability response is missing capability_token');
    if (!metadata.direction || !['upload', 'download'].includes(metadata.direction)) throw new LoContractError('invalid capability direction');
  }

  get token(): string { return this.metadata.capability_token!; }
  get direction(): 'upload' | 'download' { return this.metadata.direction as 'upload' | 'download'; }
  get objects(): readonly string[] { return this.metadata.objects || []; }
  get maxBytes(): number { return this.metadata.max_bytes ?? 0; }
  get expiresAt(): number | undefined { return this.metadata.expires_at; }

  allows(query: CapabilityQuery): boolean {
    if (query.direction !== this.direction) return false;
    if (this.objects.length && !this.objects.includes(query.objectId)) return false;
    if (query.bytes !== undefined && (query.bytes < 0 || query.bytes > this.maxBytes)) return false;
    if (query.nowMs !== undefined && this.expiresAt !== undefined && this.expiresAt > 0 && query.nowMs >= this.expiresAt * 1000) return false;
    return true;
  }

  assert(query: CapabilityQuery): void {
    if (!this.allows(query)) throw new LoContractError(`capability does not allow ${query.direction} of ${query.objectId} (${query.bytes ?? 0} bytes)`);
  }
}

export function queryCapability(metadata: CapabilityMetadata, query: CapabilityQuery): boolean {
  return new CapabilityHandle(metadata).allows(query);
}
