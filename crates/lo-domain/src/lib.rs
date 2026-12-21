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
    InvalidTransition { from: TaskState, to: TaskState },
    InvalidBranchTransition { from: BranchState, to: BranchState },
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repository {
    pub id: RepoId,
    pub name: String,
}

impl Repository {
    pub fn new(id: RepoId, name: impl Into<String>) -> Result<Self, DomainError> {
        let name = name.into();
        if name.trim().is_empty() || name.len() > 200 {
            return Err(DomainError::InvalidName);
        }
        Ok(Self { id, name })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Branch {
    pub id: BranchId,
    pub repository_id: RepoId,
    pub name: String,
    pub state: BranchState,
}

impl Branch {
    pub fn new(
        id: BranchId,
        repository_id: RepoId,
        name: impl Into<String>,
    ) -> Result<Self, DomainError> {
        let name = name.into();
        if name.trim().is_empty() {
            return Err(DomainError::InvalidName);
        }
        Ok(Self {
            id,
            repository_id,
            name,
            state: BranchState::Active,
        })
    }

    pub fn apply(&mut self, to: BranchState) -> Result<(), DomainError> {
        self.state = self.state.transition(to)?;
        Ok(())
    }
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
    },
    TransitionBranch {
        branch_id: BranchId,
        to: BranchState,
    },
    CancelTask {
        task_id: TaskId,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Query {
    GetRepository { repo_id: RepoId },
    GetBranch { branch_id: BranchId },
    GetTask { task_id: TaskId },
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
}
