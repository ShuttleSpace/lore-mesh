import type {
  Approval, ApprovalCreate, AuditVerify, Branch, BranchCreate, BranchList, Capability, CapabilityCreate,
  ConflictApproveRequest, ConflictResolveRequest, ConflictSession, ConflictSessionCreate, Device, DeviceCreate,
  Health, Identity, IdentityCreate, Operation, Org, OrgCreate, Policy, PublishRequest, Repository, RepositoryCreate,
  SyncSession, SyncSessionCreate, SyncStartRequest, SyncTransitionRequest, Task, Team, TeamCreate, TransferFrame,
  TransferSession, TransferSessionCreate, Version,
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
  createBranch(repoId: string, input: BranchCreate, signal?: AbortSignal): Promise<Branch> {
    return this.call('createBranch', { path: { repo_id: repoId }, body: input, signal });
  }

  createConflictSession(input: ConflictSessionCreate, signal?: AbortSignal): Promise<ConflictSession> {
    return this.call('createConflictSession', { body: input, signal });
  }
  getConflictSession(sessionId: string, signal?: AbortSignal): Promise<ConflictSession> {
    return this.call('getConflictSession', { path: { session_id: sessionId }, signal });
  }
  resolveConflictSession(sessionId: string, input: ConflictResolveRequest, signal?: AbortSignal): Promise<ConflictSession> {
    return this.call('resolveConflictSession', { path: { session_id: sessionId }, body: input, signal });
  }
  approveConflictSession(sessionId: string, input: ConflictApproveRequest, signal?: AbortSignal): Promise<ConflictSession> {
    return this.call('approveConflictSession', { path: { session_id: sessionId }, body: input, signal });
  }
  publishConflictSession(sessionId: string, expectedVersion: number, signal?: AbortSignal): Promise<ConflictSession> {
    return this.call('publishConflictSession', { path: { session_id: sessionId }, body: { expected_version: expectedVersion }, signal });
  }
  cancelConflictSession(sessionId: string, expectedVersion: number, signal?: AbortSignal): Promise<ConflictSession> {
    return this.call('cancelConflictSession', { path: { session_id: sessionId }, body: { expected_version: expectedVersion }, signal });
  }

  createSyncSession(input: SyncSessionCreate, signal?: AbortSignal): Promise<SyncSession> {
    return this.call('createSyncSession', { body: input, signal });
  }
  getSyncSession(sessionId: string, signal?: AbortSignal): Promise<SyncSession> {
    return this.call('getSyncSession', { path: { session_id: sessionId }, signal });
  }
  startSyncSession(sessionId: string, input: SyncStartRequest, signal?: AbortSignal): Promise<SyncSession> {
    return this.call('startSyncSession', { path: { session_id: sessionId }, body: input, signal });
  }
  transitionSyncSession(sessionId: string, input: SyncTransitionRequest, signal?: AbortSignal): Promise<SyncSession> {
    return this.call('transitionSyncSession', { path: { session_id: sessionId }, body: input, signal });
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

  getOpenApi(signal?: AbortSignal): Promise<Record<string, unknown>> { return this.call('getOpenApi', { signal }); }
  getOpenApiV1(signal?: AbortSignal): Promise<Record<string, unknown>> { return this.call('getOpenApiV1', { signal }); }
  getOperation(operationId: string, signal?: AbortSignal): Promise<Operation> {
    return this.call('getOperation', { path: { operation_id: operationId }, signal });
  }

  createIdentity(input: IdentityCreate, signal?: AbortSignal): Promise<Identity> {
    return this.call('createIdentity', { body: input, signal });
  }
  listIdentities(signal?: AbortSignal): Promise<Record<string, unknown>> { return this.call('listIdentities', { signal }); }
  revokeIdentity(id: string, signal?: AbortSignal): Promise<Identity> {
    return this.call('revokeIdentity', { path: { id }, signal });
  }
  createDevice(input: DeviceCreate, signal?: AbortSignal): Promise<Device> {
    return this.call('createDevice', { body: input, signal });
  }
  listDevices(signal?: AbortSignal): Promise<Record<string, unknown>> { return this.call('listDevices', { signal }); }
  revokeDevice(id: string, signal?: AbortSignal): Promise<Device> {
    return this.call('revokeDevice', { path: { id }, signal });
  }

  createOrg(input: OrgCreate, signal?: AbortSignal): Promise<Org> {
    return this.call('createOrg', { body: input, signal });
  }
  listOrgs(signal?: AbortSignal): Promise<Record<string, unknown>> { return this.call('listOrgs', { signal }); }
  recoverOrganizationKey(orgId: string, input: { recovery_key?: string; subject?: string } = {}, signal?: AbortSignal): Promise<Record<string, unknown>> {
    return this.call('recoverOrganizationKey', { path: { org_id: orgId }, body: input, signal });
  }
  rotateOrganizationRecoveryKey(orgId: string, signal?: AbortSignal): Promise<Record<string, unknown>> {
    return this.call('rotateOrganizationRecoveryKey', { path: { org_id: orgId }, signal });
  }
  createTeam(input: TeamCreate, signal?: AbortSignal): Promise<Team> {
    return this.call('createTeam', { body: input, signal });
  }
  listTeams(signal?: AbortSignal): Promise<Record<string, unknown>> { return this.call('listTeams', { signal }); }

  listRepositories(signal?: AbortSignal): Promise<Record<string, unknown>> { return this.call('listRepositories', { signal }); }
  createApproval(repoId: string, input: ApprovalCreate, signal?: AbortSignal): Promise<Approval> {
    return this.call('createApproval', { path: { repo_id: repoId }, body: input, signal });
  }
  revokeApproval(id: string, signal?: AbortSignal): Promise<Approval> {
    return this.call('revokeApproval', { path: { id }, signal });
  }
  publishBranch(repoId: string, input: PublishRequest, signal?: AbortSignal): Promise<Record<string, unknown>> {
    return this.call('publishBranch', { path: { repo_id: repoId }, body: input, signal });
  }
  getPolicy(repoId: string, branch: string, signal?: AbortSignal): Promise<Policy> {
    return this.call('getPolicy', { path: { repo_id: repoId, branch }, signal });
  }
  putPolicy(repoId: string, branch: string, input: Policy, signal?: AbortSignal): Promise<Policy> {
    return this.call('putPolicy', { path: { repo_id: repoId, branch }, body: input, signal });
  }

  createTransferSession(input: TransferSessionCreate, signal?: AbortSignal): Promise<TransferSession> {
    return this.call('createTransferSession', { body: input, signal });
  }
  getTransferSession(id: string, signal?: AbortSignal): Promise<TransferSession> {
    return this.call('getTransferSession', { path: { id }, signal });
  }
  postTransferFrame(id: string, input: TransferFrame, signal?: AbortSignal): Promise<TransferSession> {
    return this.call('postTransferFrame', { path: { id }, body: input, signal });
  }
  completeTransferSession(id: string, signal?: AbortSignal): Promise<TransferSession> {
    return this.call('completeTransferSession', { path: { id }, signal });
  }

  executeBatch(input: {
    operation_id: string; request_hash: string; allow_partial?: boolean;
    items: Array<{ key: string; payload: string }>;
  }, signal?: AbortSignal): Promise<{
    operation_id?: string; partial?: boolean; results?: Array<{ kind?: string; value?: unknown }>;
  }> {
    return this.call('executeBatch', { body: input, signal });
  }

  listAuditEvents(signal?: AbortSignal): Promise<Record<string, unknown>> { return this.call('listAuditEvents', { signal }); }
  rotateAuditKey(signal?: AbortSignal): Promise<Record<string, unknown>> { return this.call('rotateAuditKey', { signal }); }

  approveDeviceAuthorization(input: { user_code?: string } = {}, signal?: AbortSignal): Promise<Record<string, unknown>> {
    return this.call('approveDeviceAuthorization', { body: input, signal });
  }
  startDeviceAuthorization(input: { client_id?: string; scope?: string } = {}, signal?: AbortSignal): Promise<Record<string, unknown>> {
    return this.call('startDeviceAuthorization', { body: input, signal });
  }
  authorizeOAuthCode(input: {
    client_id?: string; redirect_uri?: string; state?: string; scope?: string;
    code_challenge?: string; code_challenge_method?: string;
  } = {}, signal?: AbortSignal): Promise<Record<string, unknown>> {
    return this.call('authorizeOAuthCode', { body: input, signal });
  }
  exchangeOAuthToken(input: Record<string, unknown>, signal?: AbortSignal): Promise<Record<string, unknown>> {
    return this.call('exchangeOAuthToken', { body: input, signal });
  }
}
