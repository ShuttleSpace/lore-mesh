use crate::cli::operation_commands::open_store;
use crate::cli::support::{
    default_repo, json_field, json_str, local_branch_id, record_repository_aggregate, Parsed,
};
use lo_api::recovery::map_store_error;
use lo_api::{ApiError, ErrorCategory};
use lo_domain::{
    ApprovalId, BranchId, ConflictDecision, ConflictResolutionSession, ConflictSessionState,
    RepoId, RevisionId, SessionId, ValidatorStamp,
};

fn usage(msg: &str) -> ApiError {
    ApiError::new("USAGE_ERROR", ErrorCategory::Validation, msg.to_string())
}

fn arg<'a>(p: &'a Parsed, idx: usize, name: &str) -> Result<&'a str, ApiError> {
    p.args
        .get(idx)
        .map(String::as_str)
        .ok_or_else(|| usage(&format!("conflict command requires {name}")))
}

fn parse_state(v: &str) -> Option<ConflictSessionState> {
    match v {
        "OPEN" => Some(ConflictSessionState::Open),
        "RESOLVED" => Some(ConflictSessionState::Resolved),
        "PUBLISHED" => Some(ConflictSessionState::Published),
        "CANCELLED" => Some(ConflictSessionState::Cancelled),
        _ => None,
    }
}

fn parse_decision(raw: &str) -> Result<Option<ConflictDecision>, ApiError> {
    let rest = match raw.split_once("\"decision\":") {
        Some((_, r)) => r.trim_start(),
        None => return Ok(None),
    };
    if rest.starts_with("null") {
        return Ok(None);
    }
    if !rest.starts_with('{') {
        return Err(internal("stored conflict decision is invalid"));
    }
    let end = rest
        .find('}')
        .ok_or_else(|| internal("stored conflict decision is truncated"))?;
    let obj = &rest[..=end];
    let kind = json_field(obj, "kind").unwrap_or("");
    let revision = RevisionId::parse(json_field(obj, "revision").unwrap_or(""))
        .map_err(|e| internal(&format!("stored decision revision is invalid: {e:?}")))?;
    let decision = match kind {
        "KEEP_LOCAL" => ConflictDecision::KeepLocal { revision },
        "KEEP_REMOTE" => ConflictDecision::KeepRemote { revision },
        "MERGED" => ConflictDecision::Merged { revision },
        _ => return Err(internal("stored conflict decision kind is invalid")),
    };
    Ok(Some(decision))
}

fn parse_validator(raw: &str) -> Result<Option<ValidatorStamp>, ApiError> {
    let rest = match raw.split_once("\"validator\":") {
        Some((_, r)) => r.trim_start(),
        None => return Ok(None),
    };
    if rest.starts_with("null") {
        return Ok(None);
    }
    if !rest.starts_with('{') {
        return Err(internal("stored conflict validator is invalid"));
    }
    let end = rest
        .find('}')
        .ok_or_else(|| internal("stored conflict validator is truncated"))?;
    let obj = &rest[..=end];
    let validator = ValidatorStamp::new(
        json_field(obj, "name").unwrap_or(""),
        json_field(obj, "version").unwrap_or(""),
        json_field(obj, "config_hash").unwrap_or(""),
    )
    .map_err(domain_error)?;
    Ok(Some(validator))
}

fn internal(msg: &str) -> ApiError {
    ApiError::new("CONFLICT_STATE", ErrorCategory::Internal, msg.to_string())
}

fn domain_error(e: lo_domain::DomainError) -> ApiError {
    ApiError::new("CONFLICT_STATE", ErrorCategory::Conflict, format!("{e:?}"))
}

fn opt_string(raw: &str, key: &str) -> Option<String> {
    match json_field(raw, key) {
        Some("null") | None => None,
        Some(v) => Some(v.to_string()),
    }
}

fn conflict_from_json(raw: &str) -> Result<ConflictResolutionSession, ApiError> {
    let id = SessionId::parse(json_field(raw, "session_id").unwrap_or(""))
        .map_err(|e| internal(&format!("stored session id is invalid: {e:?}")))?;
    let repository_id = RepoId::parse(json_field(raw, "repository_id").unwrap_or(""))
        .map_err(|e| internal(&format!("stored repository id is invalid: {e:?}")))?;
    let branch_id = BranchId::parse(json_field(raw, "branch_id").unwrap_or(""))
        .map_err(|e| internal(&format!("stored branch id is invalid: {e:?}")))?;
    let local = RevisionId::parse(json_field(raw, "local").unwrap_or(""))
        .map_err(|e| internal(&format!("stored local revision is invalid: {e:?}")))?;
    let remote = RevisionId::parse(json_field(raw, "remote").unwrap_or(""))
        .map_err(|e| internal(&format!("stored remote revision is invalid: {e:?}")))?;
    let base = match opt_string(raw, "base") {
        Some(v) => Some(
            RevisionId::parse(v)
                .map_err(|e| internal(&format!("stored base revision is invalid: {e:?}")))?,
        ),
        None => None,
    };
    let version = json_field(raw, "version")
        .and_then(|v| v.parse::<u64>().ok())
        .ok_or_else(|| internal("stored conflict version is invalid"))?;
    let state = parse_state(json_field(raw, "state").unwrap_or(""))
        .ok_or_else(|| internal("stored conflict state is invalid"))?;
    let rule_hash = opt_string(raw, "rule_hash");
    let approval = match opt_string(raw, "approval") {
        Some(v) => Some(ApprovalId::parse(v).map_err(domain_error)?),
        None => None,
    };
    let published_revision = match opt_string(raw, "published_revision") {
        Some(v) => Some(RevisionId::parse(v).map_err(domain_error)?),
        None => None,
    };
    Ok(ConflictResolutionSession {
        id,
        repository_id,
        branch_id,
        base,
        local,
        remote,
        version,
        state,
        decision: parse_decision(raw)?,
        rule_hash,
        validator: parse_validator(raw)?,
        approval,
        published_revision,
    })
}

fn conflict_json(x: &ConflictResolutionSession) -> String {
    let decision = match &x.decision {
        None => "null".to_string(),
        Some(ConflictDecision::KeepLocal { revision }) => format!(
            "{{\"kind\":\"KEEP_LOCAL\",\"revision\":{}}}",
            json_str(revision.as_str())
        ),
        Some(ConflictDecision::KeepRemote { revision }) => format!(
            "{{\"kind\":\"KEEP_REMOTE\",\"revision\":{}}}",
            json_str(revision.as_str())
        ),
        Some(ConflictDecision::Merged { revision }) => format!(
            "{{\"kind\":\"MERGED\",\"revision\":{}}}",
            json_str(revision.as_str())
        ),
    };
    let validator = match &x.validator {
        None => "null".to_string(),
        Some(v) => format!(
            "{{\"name\":{},\"version\":{},\"config_hash\":{}}}",
            json_str(&v.name),
            json_str(&v.version),
            json_str(&v.config_hash)
        ),
    };
    let base = match &x.base {
        Some(v) => json_str(v.as_str()),
        None => "null".to_string(),
    };
    let rule_hash = match &x.rule_hash {
        Some(v) => json_str(v),
        None => "null".to_string(),
    };
    let approval = match &x.approval {
        Some(v) => json_str(v.as_str()),
        None => "null".to_string(),
    };
    let published = match &x.published_revision {
        Some(v) => json_str(v.as_str()),
        None => "null".to_string(),
    };
    format!(
        "{{\"session_id\":{},\"repository_id\":{},\"branch_id\":{},\"base\":{},\"local\":{},\"remote\":{},\"version\":{},\"state\":{},\"decision\":{},\"rule_hash\":{},\"validator\":{},\"approval\":{},\"published_revision\":{}}}",
        json_str(x.id.as_str()),
        json_str(x.repository_id.as_str()),
        json_str(x.branch_id.as_str()),
        base,
        json_str(x.local.as_str()),
        json_str(x.remote.as_str()),
        x.version,
        json_str(x.state.as_str()),
        decision,
        rule_hash,
        validator,
        approval,
        published
    )
}

fn load_conflict(
    p: &Parsed,
    id: &str,
    repo_id: &RepoId,
) -> Result<(ConflictResolutionSession, u64, String), ApiError> {
    let store = open_store(p)?;
    let rec = store
        .get_aggregate("conflict_session", id)
        .map_err(map_store_error)?
        .ok_or_else(|| {
            ApiError::new(
                "CONFLICT_NOT_FOUND",
                ErrorCategory::NotFound,
                format!("conflict session {id} not found"),
            )
        })?;
    let session = conflict_from_json(&rec.state_json)?;
    if session.id.as_str() != id {
        return Err(internal("stored conflict id does not match aggregate key"));
    }
    if &session.repository_id != repo_id {
        return Err(ApiError::new(
            "CONFLICT_NOT_FOUND",
            ErrorCategory::NotFound,
            format!("conflict session {id} is not in this repository"),
        ));
    }
    Ok((session, rec.version, rec.state_json))
}

fn save_conflict(
    p: &Parsed,
    session: &ConflictResolutionSession,
    expected: u64,
) -> Result<String, ApiError> {
    let mut store = open_store(p)?;
    let json = conflict_json(session);
    store
        .save_aggregate("conflict_session", session.id.as_str(), expected, &json)
        .map_err(map_store_error)?;
    Ok(json)
}

fn repo_id(p: &Parsed) -> Result<RepoId, ApiError> {
    record_repository_aggregate(p, &default_repo(p))
}

pub(crate) fn conflict_cmd(p: &Parsed) -> Result<String, ApiError> {
    let sub = p.args.first().map(String::as_str).unwrap_or("");
    match sub {
        "create" => {
            if p.args.len() < 4 || p.args.len() > 5 {
                return Err(usage(
                    "conflict create requires <session-id> <local-rev> <remote-rev> [base]",
                ));
            }
            let id = SessionId::parse(arg(p, 1, "session-id")?).map_err(domain_error)?;
            let local = RevisionId::parse(arg(p, 2, "local revision")?).map_err(domain_error)?;
            let remote = RevisionId::parse(arg(p, 3, "remote revision")?).map_err(domain_error)?;
            let base = match p.args.get(4) {
                Some(v) => Some(RevisionId::parse(v).map_err(domain_error)?),
                None => None,
            };
            let rid = repo_id(p)?;
            let branch_name = p.branch.clone().unwrap_or_else(|| "main".to_string());
            let branch_id = local_branch_id(&rid, &branch_name)?;
            let session = ConflictResolutionSession::new(id, rid, branch_id, base, local, remote)
                .map_err(domain_error)?;
            let store = open_store(p)?;
            if store
                .get_aggregate("conflict_session", session.id.as_str())
                .map_err(map_store_error)?
                .is_some()
            {
                return Err(ApiError::new(
                    "CONFLICT_EXISTS",
                    ErrorCategory::Conflict,
                    format!("conflict session {} already exists", session.id.as_str()),
                ));
            }
            save_conflict(p, &session, 0)
        }
        "show" => {
            let id = arg(p, 1, "session-id")?;
            let rid = repo_id(p)?;
            let (_, _, raw) = load_conflict(p, id, &rid)?;
            Ok(raw)
        }
        "list" => {
            let rid = repo_id(p)?;
            let store = open_store(p)?;
            let records = store
                .list_aggregates("conflict_session")
                .map_err(map_store_error)?;
            let items: Vec<String> = records
                .into_iter()
                .filter(|r| json_field(&r.state_json, "repository_id") == Some(rid.as_str()))
                .map(|r| r.state_json)
                .collect();
            Ok(format!("{{\"sessions\":[{}]}}", items.join(",")))
        }
        "resolve" => {
            if p.args.len() != 8 {
                return Err(usage(
                    "conflict resolve requires <session-id> <keep-local|keep-remote|merged> <revision> <rule-hash> <validator-name> <validator-version> <validator-config-hash>",
                ));
            }
            let id = arg(p, 1, "session-id")?;
            let rid = repo_id(p)?;
            let (mut session, expected, _) = load_conflict(p, id, &rid)?;
            let kind = arg(p, 2, "decision")?;
            let revision = RevisionId::parse(arg(p, 3, "revision")?).map_err(domain_error)?;
            let decision = match kind {
                "keep-local" | "KEEP_LOCAL" => ConflictDecision::KeepLocal { revision },
                "keep-remote" | "KEEP_REMOTE" => ConflictDecision::KeepRemote { revision },
                "merged" | "MERGED" => ConflictDecision::Merged { revision },
                _ => {
                    return Err(usage(
                        "conflict decision must be keep-local, keep-remote, or merged",
                    ))
                }
            };
            let rule_hash = arg(p, 4, "rule-hash")?;
            let validator = ValidatorStamp::new(
                arg(p, 5, "validator name")?,
                arg(p, 6, "validator version")?,
                arg(p, 7, "validator config hash")?,
            )
            .map_err(domain_error)?;
            session
                .resolve(expected, decision, rule_hash, validator)
                .map_err(domain_error)?;
            save_conflict(p, &session, expected)
        }
        "approve" => {
            if p.args.len() != 3 {
                return Err(usage(
                    "conflict approve requires <session-id> <approval-id>",
                ));
            }
            let id = arg(p, 1, "session-id")?;
            let rid = repo_id(p)?;
            let (mut session, expected, _) = load_conflict(p, id, &rid)?;
            let approval = ApprovalId::parse(arg(p, 2, "approval-id")?).map_err(domain_error)?;
            session.approve(expected, approval).map_err(domain_error)?;
            save_conflict(p, &session, expected)
        }
        "publish" => {
            if p.args.len() != 2 {
                return Err(usage("conflict publish requires <session-id>"));
            }
            let id = arg(p, 1, "session-id")?;
            let rid = repo_id(p)?;
            let (mut session, expected, _) = load_conflict(p, id, &rid)?;
            session.publish(expected).map_err(domain_error)?;
            save_conflict(p, &session, expected)
        }
        "cancel" => {
            if p.args.len() != 2 {
                return Err(usage("conflict cancel requires <session-id>"));
            }
            let id = arg(p, 1, "session-id")?;
            let rid = repo_id(p)?;
            let (mut session, expected, _) = load_conflict(p, id, &rid)?;
            session.cancel(expected).map_err(domain_error)?;
            save_conflict(p, &session, expected)
        }
        _ => Err(usage(
            "conflict requires a subcommand: create, show, list, resolve, approve, publish, cancel",
        )),
    }
}
