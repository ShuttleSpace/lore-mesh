import type { Error as ApiErrorBody } from './generated/openapi.js';

export class LoApiError extends Error {
  readonly status: number;
  readonly code: string;
  readonly category?: string;
  readonly retryability?: string;
  readonly operationId?: string;
  readonly correlationId?: string;
  readonly body?: unknown;

  constructor(status: number, body: Partial<ApiErrorBody> | undefined, rawBody?: unknown) {
    super(body?.message || `Lo API request failed with status ${status}`);
    this.name = 'LoApiError';
    this.status = status;
    this.code = body?.code || `HTTP_${status}`;
    this.category = body?.category;
    this.retryability = body?.retryability;
    this.operationId = body?.operation_id;
    this.correlationId = body?.correlation_id;
    this.body = rawBody;
  }

  get retryable(): boolean {
    return this.retryability === 'retryable' || this.status === 429 || this.status >= 500;
  }
}

export class LoTransportError extends Error {
  constructor(message: string, readonly cause?: unknown) {
    super(message);
    this.name = 'LoTransportError';
  }
}

export class LoContractError extends Error {
  constructor(message: string) {
    super(message);
    this.name = 'LoContractError';
  }
}
