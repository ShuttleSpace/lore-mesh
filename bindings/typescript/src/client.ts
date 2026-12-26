import type {
  AuditVerify, BranchList, Capability, CapabilityCreate, Health, Identity, Repository, RepositoryCreate,
  Task, TransferSession, Version,
} from './generated/openapi.js';
import type { EventEnvelope } from './generated/events.js';
import type { TokenProvider } from './auth.js';
import { HttpTransport, type CallArgs, type ClientOptions } from './http.js';
import type { OperationId } from './generated/openapi.js';
import { streamEvents, type StreamOptions } from './events.js';
import { CapabilityHandle, queryCapability, type CapabilityMetadata, type CapabilityQuery } from './capabilities.js';
import { TaskHandle } from './tasks.js';
import { TransferClient } from './transfer.js';

export interface LoClientOptions extends ClientOptions {}

export class LoClient {
  readonly transport: HttpTransport;
  readonly transfer: TransferClient;

  constructor(options: LoClientOptions) {
    this.transport = new HttpTransport(options);
    this.transfer = new TransferClient(this.transport);
  }

  setToken(token: string | TokenProvider | undefined): void { this.transport.auth.set(token); }
  clearToken(): void { this.transport.auth.clear(); }

  call<T>(operationId: OperationId, args?: CallArgs): Promise<T> { return this.transport.request<T>(operationId, args); }

  health(signal?: AbortSignal): Promise<Health> { return this.call('getHealth', { signal }); }
  version(signal?: AbortSignal): Promise<Version> { return this.call('getVersion', { signal }); }
  whoAmI(signal?: AbortSignal): Promise<Identity> { return this.call('whoAmI', { signal }); }

  createRepository(input: RepositoryCreate, signal?: AbortSignal): Promise<Repository> {
    return this.call('createRepository', { body: input, signal });
  }
  getRepository(repoId: string, signal?: AbortSignal): Promise<Repository> {
    return this.call('getRepository', { path: { repo_id: repoId }, signal });
  }
  listBranches(repoId: string, signal?: AbortSignal): Promise<BranchList> {
    return this.call('listBranches', { path: { repo_id: repoId }, signal });
  }

  createTransferCapability(repoId: string, input: CapabilityCreate, signal?: AbortSignal): Promise<CapabilityHandle> {
    return this.call<Capability>('createTransferCapability', { path: { repo_id: repoId }, body: input, signal })
      .then((cap) => new CapabilityHandle(cap as CapabilityMetadata));
  }
  queryCapability(capability: CapabilityHandle | CapabilityMetadata, query: CapabilityQuery): boolean {
    const metadata = capability instanceof CapabilityHandle ? capability.metadata : capability;
    return queryCapability(metadata, query);
  }
  resumeCapability(metadata: CapabilityMetadata): CapabilityHandle { return new CapabilityHandle(metadata); }

  createTask(input: { correlation_id?: string } = {}, signal?: AbortSignal): Promise<Task> {
    return this.call('createTask', { body: input, signal });
  }
  runTask(taskId: string, input: { job?: 'echo' | 'fail' | 'unknown' } = {}, signal?: AbortSignal): Promise<Task> {
    return this.call('runTask', { path: { task_id: taskId }, body: input, signal });
  }
  getTask(taskId: string, signal?: AbortSignal): Promise<Task> {
    return this.call('getTask', { path: { task_id: taskId }, signal });
  }
  taskHandle(taskId: string): TaskHandle { return new TaskHandle(this, taskId); }

  listEvents(since = 0, signal?: AbortSignal): Promise<{ items: EventEnvelope[]; latest_seq?: number }> {
    return this.call('listEvents', { query: { since }, signal });
  }
  streamEvents(options: StreamOptions = {}): AsyncGenerator<EventEnvelope, void, unknown> {
    return streamEvents(this.transport, options);
  }
  verifyAudit(signal?: AbortSignal): Promise<AuditVerify> { return this.call('verifyAuditChain', { signal }); }
}
