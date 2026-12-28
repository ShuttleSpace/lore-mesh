use crate::cli::operation_commands::open_store;
use crate::cli::support::{
    default_repo, json_field, json_str, local_branch_id, record_repository_aggregate, Parsed,
};
use lo_api::recovery::map_store_error;
use lo_api::{ApiError, ErrorCategory};
use lo_domain::{
    BranchId, RemoteId, ReplicaId, RepoId, RevisionId, SessionId, SyncPlan, SyncSession, SyncState,
};

fn usage(msg: &str) -> ApiError {
    ApiError::new("USAGE_ERROR", ErrorCategory::Validation, msg.to_string())
}

fn arg<'a>(p: &'a Parsed, idx: usize, name: &str) -> Result<&'a str, ApiError> {
    p.args
        .get(idx)
        .map(String::as_str)
        .ok_or_else(|| usage(&format!("sync-session command requires {name}")))
}

fn parse_state(v: &str) -> Option<SyncState> {
    match v.to_ascii_uppercase().replace('-', "_").as_str() {
        "PLANNED" => Some(SyncState::Planned),
        "TRANSFERRING" => Some(SyncState::Transferring),
        "VERIFYING" => Some(SyncState::Verifying),
        "APPLYING" => Some(SyncState::Applying),
        "COMPLETED" => Some(SyncState::Completed),
        "PARTIAL_SUCCESS" => Some(SyncState::PartialSuccess),
        "FAILED" => Some(SyncState::Failed),
        "CANCELLED" => Some(SyncState::Cancelled),
        "OUTCOME_UNKNOWN" => Some(SyncState::OutcomeUnknown),
        _ => None,
    }
}

fn internal(msg: &str) -> ApiError {
    ApiError::new("SYNC_STATE", ErrorCategory::Internal, msg.to_string())
}

fn domain_error(e: lo_domain::DomainError) -> ApiError {
    ApiError::new("SYNC_STATE", ErrorCategory::Conflict, format!("{e:?}"))
}

fn opt_string(raw: &str, key: &str) -> Option<String> {
    match json_field(raw, key) {
        Some("null") | None => None,
        Some(v) => Some(v.to_string()),
    }
}

fn sync_from_json(raw: &str) -> Result<SyncSession, ApiError> {
    let id = SessionId::parse(json_field(raw, "session_id").unwrap_or(""))
        .map_err(|e| internal(&format!("stored session id is invalid: {e:?}")))?;
    let repository_id = RepoId::parse(json_field(raw, "repository_id").unwrap_or(""))
        .map_err(|e| internal(&format!("stored repository id is invalid: {e:?}")))?;
    let branch_id = BranchId::parse(json_field(raw, "branch_id").unwrap_or(""))
        .map_err(|e| internal(&format!("stored branch id is invalid: {e:?}")))?;
    let remote_id = RemoteId::parse(json_field(raw, "remote_id").unwrap_or(""))
        .map_err(|e| internal(&format!("stored remote id is invalid: {e:?}")))?;
    let replica_id = ReplicaId::parse(json_field(raw, "replica_id").unwrap_or(""))
        .map_err(|e| internal(&format!("stored replica id is invalid: {e:?}")))?;
    let opt_rev = |key: &str| -> Result<Option<RevisionId>, ApiError> {
        match opt_string(raw, key) {
            Some(v) => RevisionId::parse(v).map(Some).map_err(domain_error),
            None => Ok(None),
        }
    };
    let plan = SyncPlan::new(
        id,
        repository_id,
        branch_id,
        remote_id,
        replica_id,
        opt_rev("local_head")?,
        opt_rev("remote_head")?,
        json_field(raw, "capabilities_hash").unwrap_or(""),
        json_field(raw, "policy_hash").unwrap_or(""),
        json_field(raw, "dependency_snapshot").unwrap_or(""),
    )
    .map_err(domain_error)?;
    let version = json_field(raw, "version")
        .and_then(|v| v.parse::<u64>().ok())
        .ok_or_else(|| internal("stored sync version is invalid"))?;
    let state = parse_state(json_field(raw, "state").unwrap_or(""))
        .ok_or_else(|| internal("stored sync state is invalid"))?;
    Ok(SyncSession {
        plan,
        state,
        version,
    })
}

fn sync_json(x: &SyncSession) -> String {
    let opt = |v: &Option<RevisionId>| match v {
        Some(v) => json_str(v.as_str()),
        None => "null".to_string(),
    };
    format!(
        "{{\"session_id\":{},\"repository_id\":{},\"branch_id\":{},\"remote_id\":{},\"replica_id\":{},\"local_head\":{},\"remote_head\":{},\"capabilities_hash\":{},\"policy_hash\":{},\"dependency_snapshot\":{},\"state\":{},\"version\":{}}}",
        json_str(x.plan.id.as_str()),
        json_str(x.plan.repository_id.as_str()),
        json_str(x.plan.branch_id.as_str()),
        json_str(x.plan.remote_id.as_str()),
        json_str(x.plan.replica_id.as_str()),
        opt(&x.plan.local_head),
        opt(&x.plan.remote_head),
        json_str(&x.plan.capabilities_hash),
        json_str(&x.plan.policy_hash),
        json_str(&x.plan.dependency_snapshot),
        json_str(x.state.as_str()),
        x.version
    )
}

fn load_sync(
    p: &Parsed,
    id: &str,
    repo_id: &RepoId,
) -> Result<(SyncSession, u64, String), ApiError> {
    let store = open_store(p)?;
    let rec = store
        .get_aggregate("sync_session", id)
        .map_err(map_store_error)?
        .ok_or_else(|| {
            ApiError::new(
                "SYNC_NOT_FOUND",
                ErrorCategory::NotFound,
                format!("sync session {id} not found"),
            )
        })?;
    let session = sync_from_json(&rec.state_json)?;
    if session.plan.id.as_str() != id {
        return Err(internal("stored sync id does not match aggregate key"));
    }
    if &session.plan.repository_id != repo_id {
        return Err(ApiError::new(
            "SYNC_NOT_FOUND",
            ErrorCategory::NotFound,
            format!("sync session {id} is not in this repository"),
        ));
    }
    Ok((session, rec.version, rec.state_json))
}

fn save_sync(p: &Parsed, session: &SyncSession, expected: u64) -> Result<String, ApiError> {
    let mut store = open_store(p)?;
    let json = sync_json(session);
    store
        .save_aggregate("sync_session", session.plan.id.as_str(), expected, &json)
        .map_err(map_store_error)?;
    Ok(json)
}

fn repo_id(p: &Parsed) -> Result<RepoId, ApiError> {
    record_repository_aggregate(p, &default_repo(p))
}

pub(crate) fn sync_cmd(p: &Parsed) -> Result<String, ApiError> {
    let sub = p.args.first().map(String::as_str).unwrap_or("");
    match sub {
        "create" => {
            if p.args.len() < 7 || p.args.len() > 9 {
                return Err(usage(
                    "sync-session create requires <session-id> <remote-id> <replica-id> <capabilities-hash> <policy-hash> <dependency-snapshot> [local-head] [remote-head]",
                ));
            }
            let id = SessionId::parse(arg(p, 1, "session-id")?).map_err(domain_error)?;
            let rid = repo_id(p)?;
            let branch_name = p.branch.clone().unwrap_or_else(|| "main".to_string());
            let branch_id = local_branch_id(&rid, &branch_name)?;
            let remote_id = RemoteId::parse(arg(p, 2, "remote-id")?).map_err(domain_error)?;
            let replica_id = ReplicaId::parse(arg(p, 3, "replica-id")?).map_err(domain_error)?;
            let head = |idx: usize, name: &str| -> Result<Option<RevisionId>, ApiError> {
                match p.args.get(idx) {
                    Some(v) => RevisionId::parse(v).map(Some).map_err(domain_error),
                    None => {
                        if p.args.len() > idx {
                            return Err(usage(&format!("sync-session create requires {name}")));
                        }
                        Ok(None)
                    }
                }
            };
            let local_head = head(7, "local-head")?;
            let remote_head = head(8, "remote-head")?;
            let plan = SyncPlan::new(
                id,
                rid,
                branch_id,
                remote_id,
                replica_id,
                local_head,
                remote_head,
                arg(p, 4, "capabilities-hash")?,
                arg(p, 5, "policy-hash")?,
                arg(p, 6, "dependency-snapshot")?,
            )
            .map_err(domain_error)?;
            let session = SyncSession::new(plan);
            let store = open_store(p)?;
            if store
                .get_aggregate("sync_session", session.plan.id.as_str())
                .map_err(map_store_error)?
                .is_some()
            {
                return Err(ApiError::new(
                    "SYNC_EXISTS",
                    ErrorCategory::Conflict,
                    format!("sync session {} already exists", session.plan.id.as_str()),
                ));
            }
            save_sync(p, &session, 0)
        }
        "show" => {
            let id = arg(p, 1, "session-id")?;
            let rid = repo_id(p)?;
            let (_, _, raw) = load_sync(p, id, &rid)?;
            Ok(raw)
        }
        "start" => {
            if p.args.len() != 2 {
                return Err(usage("sync-session start requires <session-id>"));
            }
            let id = arg(p, 1, "session-id")?;
            let rid = repo_id(p)?;
            let (mut session, expected, _) = load_sync(p, id, &rid)?;
            let version = session.version;
            let plan = session.plan.clone();
            session
                .start(
                    version,
                    plan.local_head.as_ref(),
                    plan.remote_head.as_ref(),
                    &plan.capabilities_hash,
                    &plan.policy_hash,
                    &plan.dependency_snapshot,
                )
                .map_err(domain_error)?;
            save_sync(p, &session, expected)
        }
        "transition" => {
            if p.args.len() != 3 {
                return Err(usage(
                    "sync-session transition requires <session-id> <state>",
                ));
            }
            let id = arg(p, 1, "session-id")?;
            let rid = repo_id(p)?;
            let (mut session, expected, _) = load_sync(p, id, &rid)?;
            let version = session.version;
            let to = parse_state(arg(p, 2, "state")?)
                .ok_or_else(|| usage("unknown sync session state"))?;
            session.transition(version, to).map_err(domain_error)?;
            save_sync(p, &session, expected)
        }
        _ => Err(usage(
            "sync-session requires a subcommand: create, show, start, transition",
        )),
    }
}
