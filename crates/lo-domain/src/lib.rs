//! Pure domain model: strong IDs, lifecycles and invariants.
//! No Lore, platform, Tokio, SQLite or UI dependencies are permitted.

use std::fmt;

macro_rules! id_type {
    ($($name:ident),+ $(,)?) => {
        $(
            #[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
            pub struct $name(String);

            impl $name {
                pub fn parse(value: impl Into<String>) -> Result<Self, DomainError> {
                    let value = value.into();
                    if value.is_empty() || value.len() > 128 {
                        return Err(DomainError::InvalidId(stringify!($name).to_string()));
                    }
                    let ok = value.chars().all(|c| {
                        c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':' | '@')
                    });
                    if !ok {
                        return Err(DomainError::InvalidId(stringify!($name).to_string()));
                    }
                    Ok(Self(value))
                }

                pub fn as_str(&self) -> &str {
                    &self.0
                }
            }

            impl fmt::Display for $name {
                fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                    f.write_str(&self.0)
                }
            }
        )+
    };
}

id_type!(
    OrgId,
    TeamId,
    UserId,
    ServiceAccountId,
    DeviceId,
    RepoId,
    ReplicaId,
    InstanceId,
    BranchId,
    RevisionId,
    LinkId,
    RemoteId,
    PeerId,
    SessionId,
    OperationId,
    BundleId,
    PluginId,
    TaskId,
    WorkPackageId,
    EventId,
    ApprovalId,
);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DomainError {
    InvalidId(String),
    InvalidName,
    InvalidHash,
    InvalidTransition {
        from: TaskState,
        to: TaskState,
    },
    InvalidBranchTransition {
        from: BranchState,
        to: BranchState,
    },
    InvalidRepositoryTransition {
        from: RepositoryState,
        to: RepositoryState,
    },
    InvalidReplicaTransition {
        from: ReplicaState,
        to: ReplicaState,
    },
    InvalidConflictInput,
    InvalidConflictState {
        state: ConflictSessionState,
    },
    InvalidConflictTransition {
        from: ConflictSessionState,
        to: ConflictSessionState,
    },
    InvalidSyncTransition {
        from: SyncState,
        to: SyncState,
    },
    InvalidBundleTransition {
        from: BundleState,
        to: BundleState,
    },
    StaleVersion {
        expected: u64,
        actual: u64,
    },
    StaleGeneration {
        expected: u64,
        actual: u64,
    },
    StaleSyncPlan,
    ApprovalRequired,
    InvalidEndpoint,
}

impl fmt::Display for DomainError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DomainError::InvalidId(kind) => write!(f, "invalid {kind}"),
            DomainError::InvalidName => write!(f, "invalid name"),
            DomainError::InvalidHash => write!(f, "invalid request hash"),
            DomainError::InvalidTransition { from, to } => {
                write!(
                    f,
                    "invalid task transition {} -> {}",
                    from.as_str(),
                    to.as_str()
                )
            }
            DomainError::InvalidBranchTransition { from, to } => {
                write!(
                    f,
                    "invalid branch transition {} -> {}",
                    from.as_str(),
                    to.as_str()
                )
            }
            DomainError::InvalidRepositoryTransition { from, to } => {
                write!(
                    f,
                    "invalid repository transition {} -> {}",
                    from.as_str(),
                    to.as_str()
                )
            }
            DomainError::InvalidReplicaTransition { from, to } => {
                write!(
                    f,
                    "invalid replica transition {} -> {}",
                    from.as_str(),
                    to.as_str()
                )
            }
            DomainError::InvalidConflictInput => write!(f, "invalid conflict resolution input"),
            DomainError::InvalidConflictState { state } => {
                write!(
                    f,
                    "invalid operation in conflict session state {}",
                    state.as_str()
                )
            }
            DomainError::InvalidConflictTransition { from, to } => {
                write!(
                    f,
                    "invalid conflict transition {} -> {}",
                    from.as_str(),
                    to.as_str()
                )
            }
            DomainError::InvalidSyncTransition { from, to } => {
                write!(
                    f,
                    "invalid sync transition {} -> {}",
                    from.as_str(),
                    to.as_str()
                )
            }
            DomainError::InvalidBundleTransition { from, to } => {
                write!(
                    f,
                    "invalid bundle transition {} -> {}",
                    from.as_str(),
                    to.as_str()
                )
            }
            DomainError::StaleVersion { expected, actual } => {
                write!(f, "stale version: expected {expected}, actual {actual}")
            }
            DomainError::StaleGeneration { expected, actual } => {
                write!(f, "stale generation: expected {expected}, actual {actual}")
            }
            DomainError::StaleSyncPlan => write!(f, "sync plan no longer matches observed state"),
            DomainError::ApprovalRequired => {
                write!(f, "approval is required before publishing a merge")
            }
            DomainError::InvalidEndpoint => write!(f, "invalid remote endpoint"),
        }
    }
}

impl std::error::Error for DomainError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BranchState {
    Active,
    Archived,
    Tombstoned,
    Purged,
}

impl BranchState {
    pub fn as_str(self) -> &'static str {
        match self {
            BranchState::Active => "ACTIVE",
            BranchState::Archived => "ARCHIVED",
            BranchState::Tombstoned => "TOMBSTONED",
            BranchState::Purged => "PURGED",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "ACTIVE" => Some(BranchState::Active),
            "ARCHIVED" => Some(BranchState::Archived),
            "TOMBSTONED" => Some(BranchState::Tombstoned),
            "PURGED" => Some(BranchState::Purged),
            _ => None,
        }
    }

    pub fn transition(self, to: BranchState) -> Result<BranchState, DomainError> {
        let allowed = matches!(
            (self, to),
            (BranchState::Active, BranchState::Archived)
                | (BranchState::Active, BranchState::Tombstoned)
                | (BranchState::Archived, BranchState::Active)
                | (BranchState::Archived, BranchState::Tombstoned)
                | (BranchState::Tombstoned, BranchState::Purged)
        );
        if allowed {
            Ok(to)
        } else {
            Err(DomainError::InvalidBranchTransition { from: self, to })
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskState {
    Created,
    Validating,
    Planned,
    Running,
    PauseRequested,
    Paused,
    CancelRequested,
    Cancelled,
    FailedRetryable,
    FailedPermanent,
    PartialSuccess,
    OutcomeUnknown,
    Completed,
    Rejected,
    Expired,
}

impl TaskState {
    pub fn as_str(self) -> &'static str {
        match self {
            TaskState::Created => "CREATED",
            TaskState::Validating => "VALIDATING",
            TaskState::Planned => "PLANNED",
            TaskState::Running => "RUNNING",
            TaskState::PauseRequested => "PAUSE_REQUESTED",
            TaskState::Paused => "PAUSED",
            TaskState::CancelRequested => "CANCEL_REQUESTED",
            TaskState::Cancelled => "CANCELLED",
            TaskState::FailedRetryable => "FAILED_RETRYABLE",
            TaskState::FailedPermanent => "FAILED_PERMANENT",
            TaskState::PartialSuccess => "PARTIAL_SUCCESS",
            TaskState::OutcomeUnknown => "OUTCOME_UNKNOWN",
            TaskState::Completed => "COMPLETED",
            TaskState::Rejected => "REJECTED",
            TaskState::Expired => "EXPIRED",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "CREATED" => Some(TaskState::Created),
            "VALIDATING" => Some(TaskState::Validating),
            "PLANNED" => Some(TaskState::Planned),
            "RUNNING" => Some(TaskState::Running),
            "PAUSE_REQUESTED" => Some(TaskState::PauseRequested),
            "PAUSED" => Some(TaskState::Paused),
            "CANCEL_REQUESTED" => Some(TaskState::CancelRequested),
            "CANCELLED" => Some(TaskState::Cancelled),
            "FAILED_RETRYABLE" => Some(TaskState::FailedRetryable),
            "FAILED_PERMANENT" => Some(TaskState::FailedPermanent),
            "PARTIAL_SUCCESS" => Some(TaskState::PartialSuccess),
            "OUTCOME_UNKNOWN" => Some(TaskState::OutcomeUnknown),
            "COMPLETED" => Some(TaskState::Completed),
            "REJECTED" => Some(TaskState::Rejected),
            "EXPIRED" => Some(TaskState::Expired),
            _ => None,
        }
    }

    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            TaskState::Cancelled
                | TaskState::FailedPermanent
                | TaskState::Completed
                | TaskState::Rejected
                | TaskState::Expired
        )
    }

    /// A lost process or kill switch may leave the write outcome unknown;
    /// retries are forbidden until the outcome is queried.
    pub fn must_query_before_retry(self) -> bool {
        self == TaskState::OutcomeUnknown
    }

    pub fn transition(self, to: TaskState) -> Result<TaskState, DomainError> {
        use TaskState::*;
        let allowed = matches!(
            (self, to),
            (Created, Validating)
                | (Created, Cancelled)
                | (Created, FailedPermanent)
                | (Created, Expired)
                | (Validating, Planned)
                | (Validating, FailedRetryable)
                | (Validating, FailedPermanent)
                | (Validating, Rejected)
                | (Validating, Cancelled)
                | (Planned, Running)
                | (Planned, Cancelled)
                | (Planned, FailedPermanent)
                | (Planned, Expired)
                | (Running, PauseRequested)
                | (Running, CancelRequested)
                | (Running, Completed)
                | (Running, PartialSuccess)
                | (Running, FailedRetryable)
                | (Running, FailedPermanent)
                | (Running, OutcomeUnknown)
                | (PauseRequested, Paused)
                | (PauseRequested, Running)
                | (PauseRequested, CancelRequested)
                | (PauseRequested, OutcomeUnknown)
                | (Paused, Running)
                | (Paused, CancelRequested)
                | (Paused, FailedPermanent)
                | (Paused, Expired)
                | (CancelRequested, Cancelled)
                | (CancelRequested, Completed)
                | (CancelRequested, OutcomeUnknown)
                | (CancelRequested, FailedPermanent)
                | (FailedRetryable, Running)
                | (FailedRetryable, FailedPermanent)
                | (FailedRetryable, Cancelled)
                | (OutcomeUnknown, Completed)
                | (OutcomeUnknown, FailedRetryable)
                | (OutcomeUnknown, FailedPermanent)
                | (OutcomeUnknown, PartialSuccess)
                | (OutcomeUnknown, Cancelled)
                | (PartialSuccess, Running)
                | (PartialSuccess, Completed)
                | (PartialSuccess, Cancelled)
        );
        if allowed {
            Ok(to)
        } else {
            Err(DomainError::InvalidTransition { from: self, to })
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RepositoryState {
    Active,
    Archived,
    Tombstoned,
    Purged,
}

impl RepositoryState {
    pub fn as_str(self) -> &'static str {
        match self {
            RepositoryState::Active => "ACTIVE",
            RepositoryState::Archived => "ARCHIVED",
            RepositoryState::Tombstoned => "TOMBSTONED",
            RepositoryState::Purged => "PURGED",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "ACTIVE" => Some(RepositoryState::Active),
            "ARCHIVED" => Some(RepositoryState::Archived),
            "TOMBSTONED" => Some(RepositoryState::Tombstoned),
            "PURGED" => Some(RepositoryState::Purged),
            _ => None,
        }
    }

    pub fn transition(self, to: RepositoryState) -> Result<RepositoryState, DomainError> {
        let allowed = matches!(
            (self, to),
            (RepositoryState::Active, RepositoryState::Archived)
                | (RepositoryState::Active, RepositoryState::Tombstoned)
                | (RepositoryState::Archived, RepositoryState::Active)
                | (RepositoryState::Archived, RepositoryState::Tombstoned)
                | (RepositoryState::Tombstoned, RepositoryState::Purged)
        );
        if allowed {
            Ok(to)
        } else {
            Err(DomainError::InvalidRepositoryTransition { from: self, to })
        }
    }
}

/// Repository identity is independent from the path or name. This records
/// which explicit lifecycle operation created it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RepositoryOrigin {
    Native,
    Imported { bundle_id: BundleId },
    Cloned { remote_id: RemoteId },
    Restored { backup_ref: String },
    Forked { parent_repo_id: RepoId },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repository {
    pub id: RepoId,
    pub name: String,
    pub state: RepositoryState,
    pub generation: u64,
    pub default_branch: Option<BranchId>,
    pub origin: RepositoryOrigin,
}

impl Repository {
    pub fn new(id: RepoId, name: impl Into<String>) -> Result<Self, DomainError> {
        Self::with_origin(id, name, RepositoryOrigin::Native)
    }

    pub fn with_origin(
        id: RepoId,
        name: impl Into<String>,
        origin: RepositoryOrigin,
    ) -> Result<Self, DomainError> {
        let name = name.into();
        if name.trim().is_empty() || name.len() > 200 {
            return Err(DomainError::InvalidName);
        }
        if let RepositoryOrigin::Restored { backup_ref } = &origin {
            if backup_ref.trim().is_empty() || backup_ref.len() > 2048 {
                return Err(DomainError::InvalidName);
            }
        }
        Ok(Self {
            id,
            name,
            state: RepositoryState::Active,
            generation: 1,
            default_branch: None,
            origin,
        })
    }

    fn guard_generation(&self, expected: u64) -> Result<(), DomainError> {
        if self.generation != expected {
            return Err(DomainError::StaleGeneration {
                expected,
                actual: self.generation,
            });
        }
        Ok(())
    }

    pub fn set_default_branch(
        &mut self,
        expected_generation: u64,
        branch_id: BranchId,
    ) -> Result<DomainEvent, DomainError> {
        self.guard_generation(expected_generation)?;
        if self.state != RepositoryState::Active {
            return Err(DomainError::InvalidRepositoryTransition {
                from: self.state,
                to: self.state,
            });
        }
        self.default_branch = Some(branch_id);
        self.generation += 1;
        Ok(DomainEvent::RepositoryUpdated {
            repository_id: self.id.clone(),
        })
    }

    pub fn apply(
        &mut self,
        expected_generation: u64,
        to: RepositoryState,
    ) -> Result<DomainEvent, DomainError> {
        self.guard_generation(expected_generation)?;
        self.state = self.state.transition(to)?;
        self.generation += 1;
        Ok(DomainEvent::RepositoryStateChanged {
            repository_id: self.id.clone(),
            to,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Branch {
    pub id: BranchId,
    pub repository_id: RepoId,
    pub name: String,
    pub state: BranchState,
    pub generation: u64,
    pub head: Option<RevisionId>,
}

impl Branch {
    pub fn new(
        id: BranchId,
        repository_id: RepoId,
        name: impl Into<String>,
    ) -> Result<Self, DomainError> {
        let name = name.into();
        if name.trim().is_empty() || name.len() > 200 {
            return Err(DomainError::InvalidName);
        }
        Ok(Self {
            id,
            repository_id,
            name,
            state: BranchState::Active,
            generation: 1,
            head: None,
        })
    }

    fn guard_generation(&self, expected: u64) -> Result<(), DomainError> {
        if self.generation != expected {
            return Err(DomainError::StaleGeneration {
                expected,
                actual: self.generation,
            });
        }
        Ok(())
    }

    pub fn rename(
        &mut self,
        expected_generation: u64,
        new_name: impl Into<String>,
    ) -> Result<DomainEvent, DomainError> {
        self.guard_generation(expected_generation)?;
        if matches!(self.state, BranchState::Tombstoned | BranchState::Purged) {
            return Err(DomainError::InvalidBranchTransition {
                from: self.state,
                to: self.state,
            });
        }
        let new_name = new_name.into();
        if new_name.trim().is_empty() || new_name.len() > 200 {
            return Err(DomainError::InvalidName);
        }
        self.name = new_name.clone();
        self.generation += 1;
        Ok(DomainEvent::BranchRenamed {
            branch_id: self.id.clone(),
            name: new_name,
        })
    }

    pub fn advance_head(
        &mut self,
        expected_generation: u64,
        new_head: RevisionId,
    ) -> Result<DomainEvent, DomainError> {
        self.guard_generation(expected_generation)?;
        if self.state != BranchState::Active {
            return Err(DomainError::InvalidBranchTransition {
                from: self.state,
                to: self.state,
            });
        }
        let from = self.head.replace(new_head.clone());
        self.generation += 1;
        Ok(DomainEvent::BranchHeadMoved {
            branch_id: self.id.clone(),
            from,
            to: new_head,
        })
    }

    pub fn apply(&mut self, to: BranchState) -> Result<(), DomainError> {
        self.state = self.state.transition(to)?;
        self.generation += 1;
        Ok(())
    }

    pub fn apply_if(
        &mut self,
        expected_generation: u64,
        to: BranchState,
    ) -> Result<DomainEvent, DomainError> {
        self.guard_generation(expected_generation)?;
        self.state = self.state.transition(to)?;
        self.generation += 1;
        Ok(DomainEvent::BranchStateChanged {
            branch_id: self.id.clone(),
            to,
        })
    }

    /// Recreating a deleted branch name creates a new identity with the next
    /// generation; the old tombstone is never revived.
    pub fn recreate(
        new_id: BranchId,
        previous: &Branch,
        name: impl Into<String>,
    ) -> Result<Self, DomainError> {
        let name = name.into();
        if previous.state != BranchState::Tombstoned {
            return Err(DomainError::InvalidBranchTransition {
                from: previous.state,
                to: BranchState::Active,
            });
        }
        if previous.name != name {
            return Err(DomainError::InvalidName);
        }
        let mut branch = Branch::new(new_id, previous.repository_id.clone(), name)?;
        branch.generation = previous.generation.saturating_add(1);
        Ok(branch)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConflictSessionState {
    Open,
    Resolved,
    Published,
    Cancelled,
}

impl ConflictSessionState {
    pub fn as_str(self) -> &'static str {
        match self {
            ConflictSessionState::Open => "OPEN",
            ConflictSessionState::Resolved => "RESOLVED",
            ConflictSessionState::Published => "PUBLISHED",
            ConflictSessionState::Cancelled => "CANCELLED",
        }
    }

    pub fn transition(self, to: ConflictSessionState) -> Result<Self, DomainError> {
        let allowed = matches!(
            (self, to),
            (ConflictSessionState::Open, ConflictSessionState::Resolved)
                | (ConflictSessionState::Open, ConflictSessionState::Cancelled)
                | (
                    ConflictSessionState::Resolved,
                    ConflictSessionState::Published
                )
        );
        if allowed {
            Ok(to)
        } else {
            Err(DomainError::InvalidConflictTransition { from: self, to })
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConflictDecision {
    KeepLocal { revision: RevisionId },
    KeepRemote { revision: RevisionId },
    Merged { revision: RevisionId },
}

impl ConflictDecision {
    pub fn revision(&self) -> &RevisionId {
        match self {
            ConflictDecision::KeepLocal { revision }
            | ConflictDecision::KeepRemote { revision }
            | ConflictDecision::Merged { revision } => revision,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatorStamp {
    pub name: String,
    pub version: String,
    pub config_hash: String,
}

impl ValidatorStamp {
    pub fn new(
        name: impl Into<String>,
        version: impl Into<String>,
        config_hash: impl Into<String>,
    ) -> Result<Self, DomainError> {
        let name = name.into();
        let version = version.into();
        let config_hash = config_hash.into();
        if name.trim().is_empty()
            || version.trim().is_empty()
            || config_hash.trim().is_empty()
            || name.len() > 200
            || version.len() > 200
            || config_hash.len() > 4096
        {
            return Err(DomainError::InvalidHash);
        }
        Ok(Self {
            name,
            version,
            config_hash,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConflictResolutionSession {
    pub id: SessionId,
    pub repository_id: RepoId,
    pub branch_id: BranchId,
    pub base: Option<RevisionId>,
    pub local: RevisionId,
    pub remote: RevisionId,
    pub version: u64,
    pub state: ConflictSessionState,
    pub decision: Option<ConflictDecision>,
    pub rule_hash: Option<String>,
    pub validator: Option<ValidatorStamp>,
    pub approval: Option<ApprovalId>,
    pub published_revision: Option<RevisionId>,
}

impl ConflictResolutionSession {
    pub fn new(
        id: SessionId,
        repository_id: RepoId,
        branch_id: BranchId,
        base: Option<RevisionId>,
        local: RevisionId,
        remote: RevisionId,
    ) -> Result<Self, DomainError> {
        if local == remote {
            return Err(DomainError::InvalidConflictInput);
        }
        Ok(Self {
            id,
            repository_id,
            branch_id,
            base,
            local,
            remote,
            version: 1,
            state: ConflictSessionState::Open,
            decision: None,
            rule_hash: None,
            validator: None,
            approval: None,
            published_revision: None,
        })
    }

    fn guard_version(&self, expected: u64) -> Result<(), DomainError> {
        if self.version != expected {
            return Err(DomainError::StaleVersion {
                expected,
                actual: self.version,
            });
        }
        Ok(())
    }

    pub fn resolve(
        &mut self,
        expected_version: u64,
        decision: ConflictDecision,
        rule_hash: impl Into<String>,
        validator: ValidatorStamp,
    ) -> Result<DomainEvent, DomainError> {
        self.guard_version(expected_version)?;
        if self.state != ConflictSessionState::Open {
            return Err(DomainError::InvalidConflictState { state: self.state });
        }
        let rule_hash = rule_hash.into();
        if rule_hash.trim().is_empty() || rule_hash.len() > 4096 {
            return Err(DomainError::InvalidHash);
        }
        match &decision {
            ConflictDecision::KeepLocal { revision } if revision != &self.local => {
                return Err(DomainError::InvalidConflictInput)
            }
            ConflictDecision::KeepRemote { revision } if revision != &self.remote => {
                return Err(DomainError::InvalidConflictInput)
            }
            _ => {}
        }
        self.decision = Some(decision);
        self.rule_hash = Some(rule_hash);
        self.validator = Some(validator);
        self.state = ConflictSessionState::Resolved;
        self.version += 1;
        Ok(DomainEvent::ConflictResolved {
            session_id: self.id.clone(),
        })
    }

    pub fn approve(
        &mut self,
        expected_version: u64,
        approval: ApprovalId,
    ) -> Result<DomainEvent, DomainError> {
        self.guard_version(expected_version)?;
        if self.state != ConflictSessionState::Resolved {
            return Err(DomainError::InvalidConflictState { state: self.state });
        }
        self.approval = Some(approval);
        self.version += 1;
        Ok(DomainEvent::ConflictApproved {
            session_id: self.id.clone(),
        })
    }

    pub fn publish(&mut self, expected_version: u64) -> Result<DomainEvent, DomainError> {
        self.guard_version(expected_version)?;
        if self.state != ConflictSessionState::Resolved {
            return Err(DomainError::InvalidConflictState { state: self.state });
        }
        let decision = self
            .decision
            .as_ref()
            .ok_or(DomainError::InvalidConflictInput)?;
        if matches!(decision, ConflictDecision::Merged { .. }) && self.approval.is_none() {
            return Err(DomainError::ApprovalRequired);
        }
        let revision = decision.revision().clone();
        self.state = self.state.transition(ConflictSessionState::Published)?;
        self.published_revision = Some(revision.clone());
        self.version += 1;
        Ok(DomainEvent::ConflictPublished {
            session_id: self.id.clone(),
            revision,
        })
    }

    pub fn cancel(&mut self, expected_version: u64) -> Result<DomainEvent, DomainError> {
        self.guard_version(expected_version)?;
        if self.state != ConflictSessionState::Open {
            return Err(DomainError::InvalidConflictState { state: self.state });
        }
        self.state = self.state.transition(ConflictSessionState::Cancelled)?;
        self.version += 1;
        Ok(DomainEvent::ConflictCancelled {
            session_id: self.id.clone(),
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncState {
    Planned,
    Transferring,
    Verifying,
    Applying,
    Completed,
    PartialSuccess,
    Failed,
    Cancelled,
    OutcomeUnknown,
}

impl SyncState {
    pub fn as_str(self) -> &'static str {
        match self {
            SyncState::Planned => "PLANNED",
            SyncState::Transferring => "TRANSFERRING",
            SyncState::Verifying => "VERIFYING",
            SyncState::Applying => "APPLYING",
            SyncState::Completed => "COMPLETED",
            SyncState::PartialSuccess => "PARTIAL_SUCCESS",
            SyncState::Failed => "FAILED",
            SyncState::Cancelled => "CANCELLED",
            SyncState::OutcomeUnknown => "OUTCOME_UNKNOWN",
        }
    }

    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            SyncState::Completed
                | SyncState::PartialSuccess
                | SyncState::Failed
                | SyncState::Cancelled
        )
    }

    pub fn transition(self, to: SyncState) -> Result<Self, DomainError> {
        use SyncState::*;
        let allowed = matches!(
            (self, to),
            (Planned, Transferring)
                | (Planned, Failed)
                | (Planned, Cancelled)
                | (Transferring, Verifying)
                | (Transferring, Failed)
                | (Transferring, Cancelled)
                | (Transferring, OutcomeUnknown)
                | (Verifying, Applying)
                | (Verifying, Failed)
                | (Verifying, Cancelled)
                | (Verifying, OutcomeUnknown)
                | (Applying, Completed)
                | (Applying, PartialSuccess)
                | (Applying, Failed)
                | (Applying, OutcomeUnknown)
                | (OutcomeUnknown, Completed)
                | (OutcomeUnknown, PartialSuccess)
                | (OutcomeUnknown, Failed)
                | (OutcomeUnknown, Cancelled)
        );
        if allowed {
            Ok(to)
        } else {
            Err(DomainError::InvalidSyncTransition { from: self, to })
        }
    }
}

/// The immutable plan binds both ref versions, capability/policy hashes and
/// dependency snapshot so execution can revalidate before applying changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncPlan {
    pub id: SessionId,
    pub repository_id: RepoId,
    pub branch_id: BranchId,
    pub remote_id: RemoteId,
    pub replica_id: ReplicaId,
    pub local_head: Option<RevisionId>,
    pub remote_head: Option<RevisionId>,
    pub capabilities_hash: String,
    pub policy_hash: String,
    pub dependency_snapshot: String,
    pub version: u64,
}

impl SyncPlan {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: SessionId,
        repository_id: RepoId,
        branch_id: BranchId,
        remote_id: RemoteId,
        replica_id: ReplicaId,
        local_head: Option<RevisionId>,
        remote_head: Option<RevisionId>,
        capabilities_hash: impl Into<String>,
        policy_hash: impl Into<String>,
        dependency_snapshot: impl Into<String>,
    ) -> Result<Self, DomainError> {
        let capabilities_hash = capabilities_hash.into();
        let policy_hash = policy_hash.into();
        let dependency_snapshot = dependency_snapshot.into();
        for value in [&capabilities_hash, &policy_hash, &dependency_snapshot] {
            if value.trim().is_empty() || value.len() > 4096 {
                return Err(DomainError::InvalidHash);
            }
        }
        Ok(Self {
            id,
            repository_id,
            branch_id,
            remote_id,
            replica_id,
            local_head,
            remote_head,
            capabilities_hash,
            policy_hash,
            dependency_snapshot,
            version: 1,
        })
    }

    pub fn validate_against(
        &self,
        local_head: Option<&RevisionId>,
        remote_head: Option<&RevisionId>,
        capabilities_hash: &str,
        policy_hash: &str,
        dependency_snapshot: &str,
    ) -> Result<(), DomainError> {
        if self.local_head.as_ref() != local_head
            || self.remote_head.as_ref() != remote_head
            || self.capabilities_hash != capabilities_hash
            || self.policy_hash != policy_hash
            || self.dependency_snapshot != dependency_snapshot
        {
            return Err(DomainError::StaleSyncPlan);
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncSession {
    pub plan: SyncPlan,
    pub state: SyncState,
    pub version: u64,
}

impl SyncSession {
    pub fn new(plan: SyncPlan) -> Self {
        Self {
            plan,
            state: SyncState::Planned,
            version: 1,
        }
    }

    fn guard_version(&self, expected: u64) -> Result<(), DomainError> {
        if self.version != expected {
            return Err(DomainError::StaleVersion {
                expected,
                actual: self.version,
            });
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn start(
        &mut self,
        expected_version: u64,
        local_head: Option<&RevisionId>,
        remote_head: Option<&RevisionId>,
        capabilities_hash: &str,
        policy_hash: &str,
        dependency_snapshot: &str,
    ) -> Result<DomainEvent, DomainError> {
        self.guard_version(expected_version)?;
        if self.state != SyncState::Planned {
            return Err(DomainError::InvalidSyncTransition {
                from: self.state,
                to: SyncState::Transferring,
            });
        }
        self.plan.validate_against(
            local_head,
            remote_head,
            capabilities_hash,
            policy_hash,
            dependency_snapshot,
        )?;
        self.state = self.state.transition(SyncState::Transferring)?;
        self.version += 1;
        Ok(DomainEvent::SyncStateChanged {
            session_id: self.plan.id.clone(),
            to: self.state,
        })
    }

    pub fn transition(
        &mut self,
        expected_version: u64,
        to: SyncState,
    ) -> Result<DomainEvent, DomainError> {
        self.guard_version(expected_version)?;
        self.state = self.state.transition(to)?;
        self.version += 1;
        Ok(DomainEvent::SyncStateChanged {
            session_id: self.plan.id.clone(),
            to,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BundleDirection {
    Export,
    Import,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BundleState {
    Created,
    Exporting,
    Inspecting,
    Verifying,
    Planned,
    Importing,
    Completed,
    Failed,
    Cancelled,
}

impl BundleState {
    pub fn as_str(self) -> &'static str {
        match self {
            BundleState::Created => "CREATED",
            BundleState::Exporting => "EXPORTING",
            BundleState::Inspecting => "INSPECTING",
            BundleState::Verifying => "VERIFYING",
            BundleState::Planned => "PLANNED",
            BundleState::Importing => "IMPORTING",
            BundleState::Completed => "COMPLETED",
            BundleState::Failed => "FAILED",
            BundleState::Cancelled => "CANCELLED",
        }
    }

    pub fn transition(self, to: BundleState) -> Result<Self, DomainError> {
        use BundleState::*;
        let allowed = matches!(
            (self, to),
            (Created, Exporting)
                | (Created, Inspecting)
                | (Created, Failed)
                | (Created, Cancelled)
                | (Exporting, Completed)
                | (Exporting, Failed)
                | (Exporting, Cancelled)
                | (Inspecting, Verifying)
                | (Inspecting, Failed)
                | (Inspecting, Cancelled)
                | (Verifying, Planned)
                | (Verifying, Failed)
                | (Verifying, Cancelled)
                | (Planned, Importing)
                | (Planned, Failed)
                | (Planned, Cancelled)
                | (Importing, Completed)
                | (Importing, Failed)
                | (Importing, Cancelled)
        );
        if allowed {
            Ok(to)
        } else {
            Err(DomainError::InvalidBundleTransition { from: self, to })
        }
    }
}

/// Export jobs bind a fixed repository/branch/revision/link closure; import
/// jobs must complete inspect -> verify -> plan before importing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleJob {
    pub id: BundleId,
    pub repository_id: RepoId,
    pub direction: BundleDirection,
    pub branch_id: Option<BranchId>,
    pub revision: Option<RevisionId>,
    pub link_closure: Vec<LinkId>,
    pub state: BundleState,
    pub version: u64,
}

impl BundleJob {
    pub fn new_export(
        id: BundleId,
        repository_id: RepoId,
        branch_id: BranchId,
        revision: RevisionId,
    ) -> Self {
        Self {
            id,
            repository_id,
            direction: BundleDirection::Export,
            branch_id: Some(branch_id),
            revision: Some(revision),
            link_closure: Vec::new(),
            state: BundleState::Created,
            version: 1,
        }
    }

    pub fn new_import(id: BundleId, repository_id: RepoId) -> Self {
        Self {
            id,
            repository_id,
            direction: BundleDirection::Import,
            branch_id: None,
            revision: None,
            link_closure: Vec::new(),
            state: BundleState::Created,
            version: 1,
        }
    }

    fn guard_version(&self, expected: u64) -> Result<(), DomainError> {
        if self.version != expected {
            return Err(DomainError::StaleVersion {
                expected,
                actual: self.version,
            });
        }
        Ok(())
    }

    pub fn bind_export_links(
        &mut self,
        expected_version: u64,
        links: Vec<LinkId>,
    ) -> Result<DomainEvent, DomainError> {
        self.guard_version(expected_version)?;
        if self.direction != BundleDirection::Export || self.state != BundleState::Created {
            return Err(DomainError::InvalidBundleTransition {
                from: self.state,
                to: BundleState::Exporting,
            });
        }
        self.link_closure = links;
        self.version += 1;
        Ok(DomainEvent::BundleClosureBound {
            bundle_id: self.id.clone(),
        })
    }

    pub fn transition(
        &mut self,
        expected_version: u64,
        to: BundleState,
    ) -> Result<DomainEvent, DomainError> {
        self.guard_version(expected_version)?;
        if self.direction == BundleDirection::Export
            && matches!(
                to,
                BundleState::Inspecting
                    | BundleState::Verifying
                    | BundleState::Planned
                    | BundleState::Importing
            )
        {
            return Err(DomainError::InvalidBundleTransition {
                from: self.state,
                to,
            });
        }
        if self.direction == BundleDirection::Import && to == BundleState::Exporting {
            return Err(DomainError::InvalidBundleTransition {
                from: self.state,
                to,
            });
        }
        self.state = self.state.transition(to)?;
        self.version += 1;
        Ok(DomainEvent::BundleStateChanged {
            bundle_id: self.id.clone(),
            to,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Remote {
    pub id: RemoteId,
    pub name: String,
    pub endpoint: String,
}

impl Remote {
    pub fn new(
        id: RemoteId,
        name: impl Into<String>,
        endpoint: impl Into<String>,
    ) -> Result<Self, DomainError> {
        let name = name.into();
        let endpoint = endpoint.into();
        if name.trim().is_empty() || name.len() > 200 {
            return Err(DomainError::InvalidName);
        }
        if endpoint.trim().is_empty()
            || endpoint.len() > 2048
            || endpoint
                .chars()
                .any(|c| c.is_whitespace() || c.is_control())
        {
            return Err(DomainError::InvalidEndpoint);
        }
        Ok(Self { id, name, endpoint })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReplicaState {
    Active,
    Detached,
    Revoked,
}

impl ReplicaState {
    pub fn as_str(self) -> &'static str {
        match self {
            ReplicaState::Active => "ACTIVE",
            ReplicaState::Detached => "DETACHED",
            ReplicaState::Revoked => "REVOKED",
        }
    }

    pub fn transition(self, to: ReplicaState) -> Result<Self, DomainError> {
        let allowed = matches!(
            (self, to),
            (ReplicaState::Active, ReplicaState::Detached)
                | (ReplicaState::Active, ReplicaState::Revoked)
                | (ReplicaState::Detached, ReplicaState::Active)
                | (ReplicaState::Detached, ReplicaState::Revoked)
        );
        if allowed {
            Ok(to)
        } else {
            Err(DomainError::InvalidReplicaTransition { from: self, to })
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Instance {
    pub id: InstanceId,
    pub org_id: OrgId,
    pub name: String,
    pub revoked: bool,
}

impl Instance {
    pub fn new(
        id: InstanceId,
        org_id: OrgId,
        name: impl Into<String>,
    ) -> Result<Self, DomainError> {
        let name = name.into();
        if name.trim().is_empty() || name.len() > 200 {
            return Err(DomainError::InvalidName);
        }
        Ok(Self {
            id,
            org_id,
            name,
            revoked: false,
        })
    }

    pub fn revoke(&mut self) -> Result<(), DomainError> {
        if self.revoked {
            return Err(DomainError::InvalidName);
        }
        self.revoked = true;
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    pub id: DeviceId,
    pub org_id: OrgId,
    pub user_id: Option<UserId>,
    pub revoked: bool,
}

impl Device {
    pub fn new(id: DeviceId, org_id: OrgId, user_id: Option<UserId>) -> Self {
        Self {
            id,
            org_id,
            user_id,
            revoked: false,
        }
    }

    pub fn revoke(&mut self) -> Result<(), DomainError> {
        if self.revoked {
            return Err(DomainError::InvalidName);
        }
        self.revoked = true;
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Replica {
    pub id: ReplicaId,
    pub repository_id: RepoId,
    pub instance_id: InstanceId,
    pub device_id: Option<DeviceId>,
    pub state: ReplicaState,
}

impl Replica {
    pub fn new(
        id: ReplicaId,
        repository_id: RepoId,
        instance_id: InstanceId,
        device_id: Option<DeviceId>,
    ) -> Self {
        Self {
            id,
            repository_id,
            instance_id,
            device_id,
            state: ReplicaState::Active,
        }
    }

    pub fn transition(&mut self, to: ReplicaState) -> Result<DomainEvent, DomainError> {
        self.state = self.state.transition(to)?;
        Ok(DomainEvent::ReplicaStateChanged {
            replica_id: self.id.clone(),
            to,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrustLevel {
    BuiltIn,
    Verified,
    UserTrusted,
    Untrusted,
}

impl TrustLevel {
    pub fn as_str(self) -> &'static str {
        match self {
            TrustLevel::BuiltIn => "BUILT_IN",
            TrustLevel::Verified => "VERIFIED",
            TrustLevel::UserTrusted => "USER_TRUSTED",
            TrustLevel::Untrusted => "UNTRUSTED",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value {
            "BUILT_IN" => Some(TrustLevel::BuiltIn),
            "VERIFIED" => Some(TrustLevel::Verified),
            "USER_TRUSTED" => Some(TrustLevel::UserTrusted),
            "UNTRUSTED" => Some(TrustLevel::Untrusted),
            _ => None,
        }
    }

    pub fn can_authorize_merge(self) -> bool {
        self != TrustLevel::Untrusted
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DomainEvent {
    RepositoryCreated {
        repository_id: RepoId,
    },
    RepositoryUpdated {
        repository_id: RepoId,
    },
    RepositoryStateChanged {
        repository_id: RepoId,
        to: RepositoryState,
    },
    BranchCreated {
        branch_id: BranchId,
    },
    BranchRenamed {
        branch_id: BranchId,
        name: String,
    },
    BranchHeadMoved {
        branch_id: BranchId,
        from: Option<RevisionId>,
        to: RevisionId,
    },
    BranchStateChanged {
        branch_id: BranchId,
        to: BranchState,
    },
    ConflictResolved {
        session_id: SessionId,
    },
    ConflictApproved {
        session_id: SessionId,
    },
    ConflictPublished {
        session_id: SessionId,
        revision: RevisionId,
    },
    ConflictCancelled {
        session_id: SessionId,
    },
    SyncStateChanged {
        session_id: SessionId,
        to: SyncState,
    },
    BundleClosureBound {
        bundle_id: BundleId,
    },
    BundleStateChanged {
        bundle_id: BundleId,
        to: BundleState,
    },
    ReplicaStateChanged {
        replica_id: ReplicaId,
        to: ReplicaState,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Task {
    pub id: TaskId,
    pub state: TaskState,
}

impl Task {
    pub fn new(id: TaskId) -> Self {
        Self {
            id,
            state: TaskState::Created,
        }
    }

    pub fn apply(&mut self, to: TaskState) -> Result<(), DomainError> {
        if self.state.must_query_before_retry() && to == TaskState::Running {
            return Err(DomainError::InvalidTransition {
                from: self.state,
                to,
            });
        }
        self.state = self.state.transition(to)?;
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Operation {
    pub id: OperationId,
    pub request_hash: String,
}

impl Operation {
    pub fn new(id: OperationId, request_hash: impl Into<String>) -> Result<Self, DomainError> {
        let request_hash = request_hash.into();
        if request_hash.trim().is_empty() {
            return Err(DomainError::InvalidHash);
        }
        Ok(Self { id, request_hash })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    CreateRepository {
        repo_id: RepoId,
        name: String,
        origin: RepositoryOrigin,
    },
    TransitionRepository {
        repository_id: RepoId,
        expected_generation: u64,
        to: RepositoryState,
    },
    SetDefaultBranch {
        repository_id: RepoId,
        expected_generation: u64,
        branch_id: BranchId,
    },
    CreateBranch {
        branch_id: BranchId,
        repository_id: RepoId,
        name: String,
    },
    RenameBranch {
        branch_id: BranchId,
        expected_generation: u64,
        new_name: String,
    },
    AdvanceBranchHead {
        branch_id: BranchId,
        expected_generation: u64,
        revision_id: RevisionId,
    },
    TransitionBranch {
        branch_id: BranchId,
        to: BranchState,
    },
    CancelTask {
        task_id: TaskId,
    },
    ResolveConflict {
        session_id: SessionId,
        expected_version: u64,
        decision: ConflictDecision,
        rule_hash: String,
        validator: ValidatorStamp,
    },
    ApproveConflict {
        session_id: SessionId,
        expected_version: u64,
        approval_id: ApprovalId,
    },
    PublishConflict {
        session_id: SessionId,
        expected_version: u64,
    },
    PlanSync {
        session_id: SessionId,
        repository_id: RepoId,
        branch_id: BranchId,
        remote_id: RemoteId,
        replica_id: ReplicaId,
        local_head: Option<RevisionId>,
        remote_head: Option<RevisionId>,
        capabilities_hash: String,
        policy_hash: String,
        dependency_snapshot: String,
    },
    TransitionSync {
        session_id: SessionId,
        expected_version: u64,
        to: SyncState,
    },
    TransitionBundle {
        bundle_id: BundleId,
        expected_version: u64,
        to: BundleState,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Query {
    GetRepository { repo_id: RepoId },
    GetBranch { branch_id: BranchId },
    GetTask { task_id: TaskId },
    GetConflictSession { session_id: SessionId },
    GetSyncSession { session_id: SessionId },
    GetBundleJob { bundle_id: BundleId },
    GetRemote { remote_id: RemoteId },
    GetReplica { replica_id: ReplicaId },
    GetInstance { instance_id: InstanceId },
    GetDevice { device_id: DeviceId },
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL_TASK_STATES: [TaskState; 15] = [
        TaskState::Created,
        TaskState::Validating,
        TaskState::Planned,
        TaskState::Running,
        TaskState::PauseRequested,
        TaskState::Paused,
        TaskState::CancelRequested,
        TaskState::Cancelled,
        TaskState::FailedRetryable,
        TaskState::FailedPermanent,
        TaskState::PartialSuccess,
        TaskState::OutcomeUnknown,
        TaskState::Completed,
        TaskState::Rejected,
        TaskState::Expired,
    ];

    #[test]
    fn ids_validate_and_round_trip() {
        let id = RepoId::parse("repo-01").unwrap();
        assert_eq!(id.as_str(), "repo-01");
        assert!(RepoId::parse("").is_err());
        assert!(RepoId::parse("bad id").is_err());
        assert!(RepoId::parse("a".repeat(129)).is_err());
        assert_eq!(
            TaskState::parse("OUTCOME_UNKNOWN"),
            Some(TaskState::OutcomeUnknown)
        );
        assert_eq!(BranchState::parse("PURGED"), Some(BranchState::Purged));
    }

    #[test]
    fn task_state_machine_has_expected_edges_and_terminals() {
        for from in ALL_TASK_STATES {
            let mut outgoing = 0;
            for to in ALL_TASK_STATES {
                if from.transition(to).is_ok() {
                    outgoing += 1;
                }
            }
            if from.is_terminal() {
                assert_eq!(outgoing, 0, "terminal {} has outgoing", from.as_str());
            } else {
                assert!(outgoing > 0, "non-terminal {} is dead", from.as_str());
            }
        }
        assert!(TaskState::Created.transition(TaskState::Running).is_err());
        assert!(TaskState::Running
            .transition(TaskState::OutcomeUnknown)
            .is_ok());
        assert!(TaskState::OutcomeUnknown
            .transition(TaskState::Completed)
            .is_ok());
    }

    #[test]
    fn outcome_unknown_requires_query_before_retry() {
        let mut task = Task::new(TaskId::parse("task-1").unwrap());
        for state in [
            TaskState::Validating,
            TaskState::Planned,
            TaskState::Running,
            TaskState::OutcomeUnknown,
        ] {
            task.apply(state).unwrap();
        }
        assert!(task.state.must_query_before_retry());
        assert!(task.apply(TaskState::Running).is_err());
        // Resolving the observed outcome may move to FAILED_RETRYABLE; only
        // starting a retry (RUNNING) requires that query first.
        task.apply(TaskState::FailedRetryable).unwrap();
        assert!(!task.state.must_query_before_retry());
        task.apply(TaskState::Running).unwrap();
        task.apply(TaskState::Completed).unwrap();
        assert!(task.state.is_terminal());
    }

    #[test]
    fn branch_lifecycle_is_enforced() {
        let repo = RepoId::parse("repo-1").unwrap();
        let mut branch = Branch::new(BranchId::parse("branch-1").unwrap(), repo, "main").unwrap();
        branch.apply(BranchState::Archived).unwrap();
        branch.apply(BranchState::Active).unwrap();
        branch.apply(BranchState::Tombstoned).unwrap();
        assert!(branch.apply(BranchState::Active).is_err());
        branch.apply(BranchState::Purged).unwrap();
        assert!(branch.apply(BranchState::Tombstoned).is_err());
    }

    #[test]
    fn entities_validate_inputs() {
        let repo_id = RepoId::parse("repo-1").unwrap();
        assert!(Repository::new(repo_id.clone(), " ").is_err());
        assert!(Repository::new(repo_id, "demo").is_ok());
        let branch = Branch::new(
            BranchId::parse("b1").unwrap(),
            RepoId::parse("r1").unwrap(),
            "",
        );
        assert!(branch.is_err());
        assert!(Operation::new(OperationId::parse("op1").unwrap(), "").is_err());
    }
    #[test]
    fn repository_lifecycle_generation_and_origin_are_enforced() {
        let repo_id = RepoId::parse("repo-dom").unwrap();
        let branch_id = BranchId::parse("branch-dom").unwrap();
        let mut repo = Repository::with_origin(
            repo_id.clone(),
            "demo",
            RepositoryOrigin::Imported {
                bundle_id: BundleId::parse("bundle-1").unwrap(),
            },
        )
        .unwrap();
        assert_eq!(repo.generation, 1);
        let event = repo.set_default_branch(1, branch_id.clone()).unwrap();
        assert!(matches!(event, DomainEvent::RepositoryUpdated { .. }));
        assert_eq!(repo.default_branch, Some(branch_id));
        assert!(matches!(
            repo.apply(1, RepositoryState::Archived),
            Err(DomainError::StaleGeneration { .. })
        ));
        repo.apply(2, RepositoryState::Archived).unwrap();
        assert!(matches!(
            repo.apply(3, RepositoryState::Active).is_ok(),
            true
        ));
        assert!(repo.apply(4, RepositoryState::Purged).is_err());
        repo.apply(4, RepositoryState::Tombstoned).unwrap();
        repo.apply(5, RepositoryState::Purged).unwrap();
        assert_eq!(repo.state, RepositoryState::Purged);
        let restored = Repository::with_origin(
            RepoId::parse("repo-restored").unwrap(),
            "restored",
            RepositoryOrigin::Restored {
                backup_ref: "backup-7".into(),
            },
        )
        .unwrap();
        assert!(matches!(restored.origin, RepositoryOrigin::Restored { .. }));
    }

    #[test]
    fn branch_identity_rename_head_cas_and_tombstone_recreate() {
        let repo = RepoId::parse("repo-branch").unwrap();
        let branch_id = BranchId::parse("branch-main").unwrap();
        let mut branch = Branch::new(branch_id.clone(), repo.clone(), "main").unwrap();
        assert_eq!(branch.generation, 1);
        branch.rename(1, "trunk").unwrap();
        assert_eq!(branch.id, branch_id);
        assert_eq!(branch.name, "trunk");
        branch
            .advance_head(2, RevisionId::parse("rev-1").unwrap())
            .unwrap();
        assert_eq!(branch.head.as_ref().unwrap().as_str(), "rev-1");
        assert!(matches!(
            branch.rename(2, "stale"),
            Err(DomainError::StaleGeneration { .. })
        ));
        branch.apply_if(3, BranchState::Tombstoned).unwrap();
        let recreated = Branch::recreate(
            BranchId::parse("branch-main-gen2").unwrap(),
            &branch,
            "trunk",
        )
        .unwrap();
        assert_ne!(recreated.id, branch.id);
        assert_eq!(recreated.generation, branch.generation + 1);
        assert_eq!(recreated.state, BranchState::Active);
    }

    #[test]
    fn conflict_session_persists_decision_validation_approval_and_publish() {
        let mut session = ConflictResolutionSession::new(
            SessionId::parse("session-c1").unwrap(),
            RepoId::parse("repo-c1").unwrap(),
            BranchId::parse("branch-c1").unwrap(),
            Some(RevisionId::parse("rev-base").unwrap()),
            RevisionId::parse("rev-local").unwrap(),
            RevisionId::parse("rev-remote").unwrap(),
        )
        .unwrap();
        let validator = ValidatorStamp::new("merge-validator", "1", "cfg-hash").unwrap();
        assert!(matches!(
            session.resolve(
                1,
                ConflictDecision::KeepLocal {
                    revision: RevisionId::parse("rev-remote").unwrap()
                },
                "rule-hash",
                validator.clone()
            ),
            Err(DomainError::InvalidConflictInput)
        ));
        session
            .resolve(
                1,
                ConflictDecision::Merged {
                    revision: RevisionId::parse("rev-merged").unwrap(),
                },
                "rule-hash",
                validator,
            )
            .unwrap();
        assert_eq!(session.state, ConflictSessionState::Resolved);
        assert_eq!(session.version, 2);
        assert!(matches!(
            session.publish(2),
            Err(DomainError::ApprovalRequired)
        ));
        session
            .approve(2, ApprovalId::parse("approval-1").unwrap())
            .unwrap();
        session.publish(3).unwrap();
        assert_eq!(session.state, ConflictSessionState::Published);
        assert_eq!(
            session.published_revision.as_ref().unwrap().as_str(),
            "rev-merged"
        );
        assert!(matches!(
            session.publish(4),
            Err(DomainError::InvalidConflictState { .. })
        ));
        assert!(ConflictResolutionSession::new(
            SessionId::parse("session-c2").unwrap(),
            RepoId::parse("repo-c1").unwrap(),
            BranchId::parse("branch-c1").unwrap(),
            None,
            RevisionId::parse("rev-same").unwrap(),
            RevisionId::parse("rev-same").unwrap(),
        )
        .is_err());
    }

    #[test]
    fn sync_plan_revalidates_before_start_and_preserves_partial_success() {
        let plan = SyncPlan::new(
            SessionId::parse("session-s1").unwrap(),
            RepoId::parse("repo-s1").unwrap(),
            BranchId::parse("branch-s1").unwrap(),
            RemoteId::parse("remote-s1").unwrap(),
            ReplicaId::parse("replica-s1").unwrap(),
            Some(RevisionId::parse("rev-local").unwrap()),
            Some(RevisionId::parse("rev-remote").unwrap()),
            "caps-hash",
            "policy-hash",
            "deps-hash",
        )
        .unwrap();
        let mut session = SyncSession::new(plan);
        assert_eq!(session.state, SyncState::Planned);
        let local = RevisionId::parse("rev-local").unwrap();
        let remote = RevisionId::parse("rev-remote").unwrap();
        assert!(matches!(
            session.start(
                1,
                Some(&local),
                Some(&remote),
                "caps-hash",
                "policy-hash",
                "changed"
            ),
            Err(DomainError::StaleSyncPlan)
        ));
        session
            .start(
                1,
                Some(&local),
                Some(&remote),
                "caps-hash",
                "policy-hash",
                "deps-hash",
            )
            .unwrap();
        assert_eq!(session.version, 2);
        session.transition(2, SyncState::Verifying).unwrap();
        session.transition(3, SyncState::Applying).unwrap();
        session.transition(4, SyncState::PartialSuccess).unwrap();
        assert!(session.state.is_terminal());
        assert!(matches!(
            session.transition(5, SyncState::Completed),
            Err(DomainError::InvalidSyncTransition { .. })
        ));
    }

    #[test]
    fn bundle_import_requires_inspect_verify_plan_and_export_binds_closure() {
        let mut export = BundleJob::new_export(
            BundleId::parse("bundle-e1").unwrap(),
            RepoId::parse("repo-b1").unwrap(),
            BranchId::parse("branch-b1").unwrap(),
            RevisionId::parse("rev-b1").unwrap(),
        );
        export
            .bind_export_links(1, vec![LinkId::parse("link-1").unwrap()])
            .unwrap();
        assert_eq!(export.link_closure.len(), 1);
        export.transition(2, BundleState::Exporting).unwrap();
        assert!(matches!(
            export.transition(3, BundleState::Inspecting),
            Err(DomainError::InvalidBundleTransition { .. })
        ));
        export.transition(3, BundleState::Completed).unwrap();
        assert_eq!(export.state, BundleState::Completed);

        let mut import = BundleJob::new_import(
            BundleId::parse("bundle-i1").unwrap(),
            RepoId::parse("repo-b1").unwrap(),
        );
        assert!(matches!(
            import.transition(1, BundleState::Importing),
            Err(DomainError::InvalidBundleTransition { .. })
        ));
        import.transition(1, BundleState::Inspecting).unwrap();
        import.transition(2, BundleState::Verifying).unwrap();
        import.transition(3, BundleState::Planned).unwrap();
        import.transition(4, BundleState::Importing).unwrap();
        import.transition(5, BundleState::Completed).unwrap();
        assert_eq!(import.state, BundleState::Completed);
    }

    #[test]
    fn remote_replica_instance_device_and_trust_identities() {
        assert!(Remote::new(
            RemoteId::parse("remote-1").unwrap(),
            "origin",
            "lore://host:41337"
        )
        .is_ok());
        assert!(Remote::new(
            RemoteId::parse("remote-2").unwrap(),
            "bad",
            "has whitespace"
        )
        .is_err());
        let repo = RepoId::parse("repo-r1").unwrap();
        let mut replica = Replica::new(
            ReplicaId::parse("replica-1").unwrap(),
            repo,
            InstanceId::parse("instance-1").unwrap(),
            Some(DeviceId::parse("device-1").unwrap()),
        );
        replica.transition(ReplicaState::Detached).unwrap();
        replica.transition(ReplicaState::Active).unwrap();
        replica.transition(ReplicaState::Revoked).unwrap();
        assert!(matches!(
            replica.transition(ReplicaState::Active),
            Err(DomainError::InvalidReplicaTransition { .. })
        ));
        let mut instance = Instance::new(
            InstanceId::parse("instance-1").unwrap(),
            OrgId::parse("org-1").unwrap(),
            "host-1",
        )
        .unwrap();
        instance.revoke().unwrap();
        assert!(instance.revoke().is_err());
        let mut device = Device::new(
            DeviceId::parse("device-1").unwrap(),
            OrgId::parse("org-1").unwrap(),
            Some(UserId::parse("user-1").unwrap()),
        );
        assert!(!device.revoked);
        device.revoke().unwrap();
        assert!(device.revoked);
        assert!(!TrustLevel::Untrusted.can_authorize_merge());
        assert!(TrustLevel::Verified.can_authorize_merge());
        assert_eq!(
            TrustLevel::parse("USER_TRUSTED"),
            Some(TrustLevel::UserTrusted)
        );
    }
}
