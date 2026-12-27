// Generated from contracts/openapi/lo-control-plane-v1.yaml. Do not edit.
export const contractVersion = "1.0.0";
export const openapiVersion = "3.0.3";
export const schemaNames = ["Operation","Health","Version","Error","IdentityCreate","Identity","DeviceCreate","Device","OrgCreate","Org","TeamCreate","Team","RepositoryCreate","Repository","BranchCreate","Branch","BranchList","Policy","ApprovalCreate","Approval","PublishRequest","CapabilityCreate","Capability","TransferSessionCreate","TransferSession","TransferFrame","Event","EventList","AuditVerify","Task","ConflictSessionCreate","ConflictResolveRequest","ConflictApproveRequest","VersionRequest","ConflictSession","SyncSessionCreate","SyncStartRequest","SyncTransitionRequest","SyncSession"] as const;

export interface Operation {
  "operation_id": string;
  "status": "RUNNING" | "COMPLETED" | "FAILED" | "OUTCOME_UNKNOWN";
  "result": Record<string, unknown>;
}

export interface Health {
  "status": "ok" | "degraded";
  "contract_version": string;
}

export interface Version {
  "name": string;
  "version": string;
  "contract_version": string;
}

export interface Error {
  "code": string;
  "category"?: string;
  "message": string;
  "retryability"?: string;
  "operation_id"?: string;
  "correlation_id"?: string;
}

export interface IdentityCreate {
  "issuer": string;
  "subject": string;
  "display_name": string;
  "email"?: string;
  "roles"?: Array<string>;
}

export interface Identity {
  "id": string;
  "issuer": string;
  "subject": string;
  "display_name"?: string;
  "status": "ACTIVE" | "REVOKED";
  "roles"?: Array<string>;
}

export interface DeviceCreate {
  "identity_id": string;
  "name": string;
  "platform"?: string;
}

export interface Device {
  "id": string;
  "identity_id": string;
  "name"?: string;
  "status": "ACTIVE" | "REVOKED";
}

export interface OrgCreate {
  "name": string;
}

export interface Org {
  "id": string;
  "name": string;
}

export interface TeamCreate {
  "name": string;
  "org_id"?: string;
  "members"?: Array<string>;
}

export interface Team {
  "id": string;
  "name": string;
  "org_id"?: string;
  "members"?: Array<string>;
}

export interface RepositoryCreate {
  "name": string;
  "description"?: string;
}

export interface Repository {
  "repo_id": string;
  "name": string;
  "description"?: string;
  "status"?: string;
}

export interface BranchCreate {
  "name": string;
  "head"?: string;
}

export interface Branch {
  "branch_id": string;
  "name": string;
  "state": "ACTIVE" | "ARCHIVED" | "TOMBSTONED" | "PURGED";
}

export interface BranchList {
  "items": Array<Branch>;
}

export interface Policy {
  "required_approvals"?: number;
  "allow_force_push"?: boolean;
  "version"?: number;
}

export interface ApprovalCreate {
  "branch": string;
  "expected_head": string;
  "candidate_hash": string;
  "policy_version"?: number;
  "expires_at"?: number;
}

export interface Approval {
  "id": string;
  "status": "ACTIVE" | "REVOKED" | "EXPIRED" | "USED";
  "approver_id"?: string;
  "branch"?: string;
  "expected_head"?: string;
  "candidate_hash"?: string;
}

export interface PublishRequest {
  "branch": string;
  "new_head": string;
  "expected_head": string;
  "approvals"?: Array<string>;
}

export interface CapabilityCreate {
  "subject": string;
  "direction": "upload" | "download";
  "operation_id": string;
  "object_ids": Array<string>;
  "max_bytes"?: number;
  "expires_at": number;
}

export interface Capability {
  "token": string;
  "direction": string;
  "expires_at": number;
  "max_bytes"?: number;
}

export interface TransferSessionCreate {
  "capability": string;
  "object_id": string;
  "total_bytes": number;
}

export interface TransferSession {
  "id": string;
  "object_id"?: string;
  "state": "QUEUED" | "SENT" | "RECEIVED" | "HASH_VERIFIED" | "REGISTERED" | "REMOTE_CONFIRMED" | "FAILED" | "CANCELLED";
  "received_bytes"?: number;
  "next_sequence"?: number;
  "window_bytes"?: number;
}

export interface TransferFrame {
  "frame_id": string;
  "sequence_no": number;
  "offset": number;
  "total_bytes": number;
  "payload_b64": string;
  "sha256": string;
}

export interface Event {
  "seq": number;
  "event_type": string;
  "resource": string;
  "payload"?: Record<string, unknown>;
}

export interface EventList {
  "items": Array<Event>;
  "latest_seq": number;
}

export interface AuditVerify {
  "valid": boolean;
  "events": number;
  "head_hash"?: string;
}

export interface Task {
  "task_id": string;
  "state": "CREATED" | "VALIDATING" | "PLANNED" | "RUNNING" | "PAUSE_REQUESTED" | "PAUSED" | "CANCEL_REQUESTED" | "CANCELLED" | "FAILED_RETRYABLE" | "FAILED_PERMANENT" | "PARTIAL_SUCCESS" | "OUTCOME_UNKNOWN" | "COMPLETED" | "REJECTED" | "EXPIRED";
  "correlation_id"?: string;
}

export interface ConflictSessionCreate {
  "repository_id": string;
  "branch_id": string;
  "base"?: string;
  "local": string;
  "remote": string;
}

export interface ConflictResolveRequest {
  "expected_version": number;
  "decision": { "kind": "KEEP_LOCAL" | "KEEP_REMOTE" | "MERGED"; "revision"?: string; };
  "rule_hash"?: string;
  "validator"?: { "name": string; "version": string; "config_hash": string; };
}

export interface ConflictApproveRequest {
  "expected_version": number;
  "approval": string;
}

export interface VersionRequest {
  "expected_version": number;
}

export interface ConflictSession {
  "session_id": string;
  "repository_id": string;
  "branch_id": string;
  "base"?: string;
  "local": string;
  "remote": string;
  "state": "OPEN" | "RESOLVED" | "PUBLISHED" | "CANCELLED";
  "version": number;
  "decision"?: Record<string, unknown>;
  "rule_hash"?: string;
  "validator"?: Record<string, unknown>;
  "approval"?: string;
  "published_revision"?: string;
}

export interface SyncSessionCreate {
  "repository_id": string;
  "branch_id": string;
  "remote_id": string;
  "replica_id": string;
  "local_head"?: string;
  "remote_head"?: string;
  "capabilities_hash": string;
  "policy_hash": string;
  "dependency_snapshot": string;
}

export interface SyncStartRequest {
  "expected_version": number;
  "local_head"?: string;
  "remote_head"?: string;
  "capabilities_hash": string;
  "policy_hash": string;
  "dependency_snapshot": string;
}

export interface SyncTransitionRequest {
  "expected_version": number;
  "state": "PLANNED" | "TRANSFERRING" | "VERIFYING" | "APPLYING" | "COMPLETED" | "PARTIAL_SUCCESS" | "FAILED" | "CANCELLED" | "OUTCOME_UNKNOWN";
}

export interface SyncSession {
  "session_id": string;
  "repository_id": string;
  "branch_id": string;
  "remote_id": string;
  "replica_id": string;
  "local_head"?: string;
  "remote_head"?: string;
  "capabilities_hash": string;
  "policy_hash": string;
  "dependency_snapshot": string;
  "state": string;
  "version": number;
}

export type OperationId = "approveConflictSession" | "approveDeviceAuthorization" | "authorizeOAuthCode" | "cancelConflictSession" | "completeTransferSession" | "createApproval" | "createBranch" | "createConflictSession" | "createDevice" | "createIdentity" | "createOrg" | "createRepository" | "createSyncSession" | "createTask" | "createTeam" | "createTransferCapability" | "createTransferSession" | "exchangeOAuthToken" | "executeBatch" | "getConflictSession" | "getHealth" | "getOpenApi" | "getOpenApiV1" | "getOperation" | "getPolicy" | "getRepository" | "getSyncSession" | "getTask" | "getTransferSession" | "getVersion" | "listAuditEvents" | "listBranches" | "listDevices" | "listEvents" | "listIdentities" | "listOrgs" | "listRepositories" | "listTeams" | "postTransferFrame" | "publishBranch" | "publishConflictSession" | "putPolicy" | "recoverOrganizationKey" | "resolveConflictSession" | "revokeApproval" | "revokeDevice" | "revokeIdentity" | "rotateAuditKey" | "rotateOrganizationRecoveryKey" | "runTask" | "startDeviceAuthorization" | "startSyncSession" | "streamEvents" | "transitionSyncSession" | "verifyAuditChain" | "whoAmI";
export interface OperationSpec { method: string; path: string; pathParams: readonly string[]; queryParams: readonly { name: string; type: string }[]; body: string | null; response: string }
export const operations: Record<OperationId, OperationSpec> = {
  "approveConflictSession": { method: "POST", path: "/v1/conflict-sessions/{session_id}/approve", pathParams: ["session_id"], queryParams: [], body: "ConflictApproveRequest", response: "ConflictSession" },
  "approveDeviceAuthorization": { method: "POST", path: "/v1/oauth/device/approve", pathParams: [], queryParams: [], body: "{ \"user_code\"?: string; }", response: "Record<string, unknown>" },
  "authorizeOAuthCode": { method: "POST", path: "/v1/oauth/authorize", pathParams: [], queryParams: [], body: "{ \"client_id\"?: string; \"redirect_uri\"?: string; \"state\"?: string; \"scope\"?: string; \"code_challenge\"?: string; \"code_challenge_method\"?: string; }", response: "Record<string, unknown>" },
  "cancelConflictSession": { method: "POST", path: "/v1/conflict-sessions/{session_id}/cancel", pathParams: ["session_id"], queryParams: [], body: "VersionRequest", response: "ConflictSession" },
  "completeTransferSession": { method: "POST", path: "/v1/transfer/sessions/{id}/complete", pathParams: ["id"], queryParams: [], body: null, response: "TransferSession" },
  "createApproval": { method: "POST", path: "/v1/repositories/{repo_id}/approvals", pathParams: ["repo_id"], queryParams: [], body: "ApprovalCreate", response: "Approval" },
  "createBranch": { method: "POST", path: "/v1/repositories/{repo_id}/branches", pathParams: ["repo_id"], queryParams: [], body: "BranchCreate", response: "Branch" },
  "createConflictSession": { method: "POST", path: "/v1/conflict-sessions", pathParams: [], queryParams: [], body: "ConflictSessionCreate", response: "ConflictSession" },
  "createDevice": { method: "POST", path: "/v1/devices", pathParams: [], queryParams: [], body: "DeviceCreate", response: "Device" },
  "createIdentity": { method: "POST", path: "/v1/identities", pathParams: [], queryParams: [], body: "IdentityCreate", response: "Identity" },
  "createOrg": { method: "POST", path: "/v1/orgs", pathParams: [], queryParams: [], body: "OrgCreate", response: "Org" },
  "createRepository": { method: "POST", path: "/v1/repositories", pathParams: [], queryParams: [], body: "RepositoryCreate", response: "Repository" },
  "createSyncSession": { method: "POST", path: "/v1/sync-sessions", pathParams: [], queryParams: [], body: "SyncSessionCreate", response: "SyncSession" },
  "createTask": { method: "POST", path: "/v1/tasks", pathParams: [], queryParams: [], body: "{ \"correlation_id\"?: string; }", response: "Task" },
  "createTeam": { method: "POST", path: "/v1/teams", pathParams: [], queryParams: [], body: "TeamCreate", response: "Team" },
  "createTransferCapability": { method: "POST", path: "/v1/repositories/{repo_id}/capabilities", pathParams: ["repo_id"], queryParams: [], body: "CapabilityCreate", response: "Capability" },
  "createTransferSession": { method: "POST", path: "/v1/transfer/sessions", pathParams: [], queryParams: [], body: "TransferSessionCreate", response: "TransferSession" },
  "exchangeOAuthToken": { method: "POST", path: "/v1/oauth/token", pathParams: [], queryParams: [], body: "Record<string, unknown>", response: "Record<string, unknown>" },
  "executeBatch": { method: "POST", path: "/v1/batch", pathParams: [], queryParams: [], body: "{ \"operation_id\": string; \"request_hash\": string; \"allow_partial\"?: boolean; \"items\": Array<{ \"key\": string; \"payload\": string; }>; }", response: "{ \"operation_id\"?: string; \"partial\"?: boolean; \"results\"?: Array<{ \"kind\"?: string; \"value\"?: unknown; }>; }" },
  "getConflictSession": { method: "GET", path: "/v1/conflict-sessions/{session_id}", pathParams: ["session_id"], queryParams: [], body: null, response: "ConflictSession" },
  "getHealth": { method: "GET", path: "/health", pathParams: [], queryParams: [], body: null, response: "Health" },
  "getOpenApi": { method: "GET", path: "/openapi.json", pathParams: [], queryParams: [], body: null, response: "Record<string, unknown>" },
  "getOpenApiV1": { method: "GET", path: "/v1/openapi.json", pathParams: [], queryParams: [], body: null, response: "Record<string, unknown>" },
  "getOperation": { method: "GET", path: "/v1/operations/{operation_id}", pathParams: ["operation_id"], queryParams: [], body: null, response: "Operation" },
  "getPolicy": { method: "GET", path: "/v1/repositories/{repo_id}/policies/{branch}", pathParams: ["repo_id","branch"], queryParams: [], body: null, response: "Policy" },
  "getRepository": { method: "GET", path: "/v1/repositories/{repo_id}", pathParams: ["repo_id"], queryParams: [], body: null, response: "Repository" },
  "getSyncSession": { method: "GET", path: "/v1/sync-sessions/{session_id}", pathParams: ["session_id"], queryParams: [], body: null, response: "SyncSession" },
  "getTask": { method: "GET", path: "/v1/tasks/{task_id}", pathParams: ["task_id"], queryParams: [], body: null, response: "Task" },
  "getTransferSession": { method: "GET", path: "/v1/transfer/sessions/{id}", pathParams: ["id"], queryParams: [], body: null, response: "TransferSession" },
  "getVersion": { method: "GET", path: "/version", pathParams: [], queryParams: [], body: null, response: "Version" },
  "listAuditEvents": { method: "GET", path: "/v1/audit/events", pathParams: [], queryParams: [], body: null, response: "Record<string, unknown>" },
  "listBranches": { method: "GET", path: "/v1/repositories/{repo_id}/branches", pathParams: ["repo_id"], queryParams: [], body: null, response: "BranchList" },
  "listDevices": { method: "GET", path: "/v1/devices", pathParams: [], queryParams: [], body: null, response: "Record<string, unknown>" },
  "listEvents": { method: "GET", path: "/v1/events", pathParams: [], queryParams: [{ name: "since", type: "number" }], body: null, response: "EventList" },
  "listIdentities": { method: "GET", path: "/v1/identities", pathParams: [], queryParams: [], body: null, response: "Record<string, unknown>" },
  "listOrgs": { method: "GET", path: "/v1/orgs", pathParams: [], queryParams: [], body: null, response: "Record<string, unknown>" },
  "listRepositories": { method: "GET", path: "/v1/repositories", pathParams: [], queryParams: [], body: null, response: "Record<string, unknown>" },
  "listTeams": { method: "GET", path: "/v1/teams", pathParams: [], queryParams: [], body: null, response: "Record<string, unknown>" },
  "postTransferFrame": { method: "POST", path: "/v1/transfer/sessions/{id}/frames", pathParams: ["id"], queryParams: [], body: "TransferFrame", response: "TransferSession" },
  "publishBranch": { method: "POST", path: "/v1/repositories/{repo_id}/publish", pathParams: ["repo_id"], queryParams: [], body: "PublishRequest", response: "Record<string, unknown>" },
  "publishConflictSession": { method: "POST", path: "/v1/conflict-sessions/{session_id}/publish", pathParams: ["session_id"], queryParams: [], body: "VersionRequest", response: "ConflictSession" },
  "putPolicy": { method: "PUT", path: "/v1/repositories/{repo_id}/policies/{branch}", pathParams: ["repo_id","branch"], queryParams: [], body: "Policy", response: "Policy" },
  "recoverOrganizationKey": { method: "POST", path: "/v1/orgs/{org_id}/recovery", pathParams: ["org_id"], queryParams: [], body: "{ \"recovery_key\"?: string; \"subject\"?: string; }", response: "Record<string, unknown>" },
  "resolveConflictSession": { method: "POST", path: "/v1/conflict-sessions/{session_id}/resolve", pathParams: ["session_id"], queryParams: [], body: "ConflictResolveRequest", response: "ConflictSession" },
  "revokeApproval": { method: "POST", path: "/v1/approvals/{id}/revoke", pathParams: ["id"], queryParams: [], body: null, response: "Approval" },
  "revokeDevice": { method: "POST", path: "/v1/devices/{id}/revoke", pathParams: ["id"], queryParams: [], body: null, response: "Device" },
  "revokeIdentity": { method: "POST", path: "/v1/identities/{id}/revoke", pathParams: ["id"], queryParams: [], body: null, response: "Identity" },
  "rotateAuditKey": { method: "POST", path: "/v1/audit/rotate-key", pathParams: [], queryParams: [], body: null, response: "Record<string, unknown>" },
  "rotateOrganizationRecoveryKey": { method: "POST", path: "/v1/orgs/{org_id}/recovery/rotate", pathParams: ["org_id"], queryParams: [], body: null, response: "Record<string, unknown>" },
  "runTask": { method: "POST", path: "/v1/tasks/{task_id}/run", pathParams: ["task_id"], queryParams: [], body: "{ \"job\"?: \"echo\" | \"fail\" | \"unknown\"; \"background\"?: boolean; }", response: "Task" },
  "startDeviceAuthorization": { method: "POST", path: "/v1/oauth/device_authorization", pathParams: [], queryParams: [], body: "{ \"client_id\"?: string; \"scope\"?: string; }", response: "Record<string, unknown>" },
  "startSyncSession": { method: "POST", path: "/v1/sync-sessions/{session_id}/start", pathParams: ["session_id"], queryParams: [], body: "SyncStartRequest", response: "SyncSession" },
  "streamEvents": { method: "GET", path: "/v1/events/stream", pathParams: [], queryParams: [{ name: "ticket", type: "string" }, { name: "since", type: "number" }], body: null, response: "string" },
  "transitionSyncSession": { method: "POST", path: "/v1/sync-sessions/{session_id}/transition", pathParams: ["session_id"], queryParams: [], body: "SyncTransitionRequest", response: "SyncSession" },
  "verifyAuditChain": { method: "GET", path: "/v1/audit/verify", pathParams: [], queryParams: [], body: null, response: "AuditVerify" },
  "whoAmI": { method: "GET", path: "/v1/whoami", pathParams: [], queryParams: [], body: null, response: "Identity" },
};
