//! Conformance kit: fixtures, unified runner cases, evidence records and
//! deterministic fault-injection harness (network/clock/filesystem/process).

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use lo_api::escape;
use lo_api::TaskHandle;
use lo_domain::{Task, TaskId, TaskState};
use lo_host::{base_capabilities, Capability, CapabilityLevel, HostCapabilities};
use lo_state_store::{BeginOutcome, Store};

pub const RUNNER_VERSION: &str = "1.0.0";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EvidenceKind {
    Mock,
    Real,
}

impl EvidenceKind {
    pub fn as_str(self) -> &'static str {
        match self {
            EvidenceKind::Mock => "MOCK",
            EvidenceKind::Real => "REAL",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EvidenceStatus {
    Pass,
    Fail,
    NotRun,
    Skipped,
}

impl EvidenceStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            EvidenceStatus::Pass => "PASS",
            EvidenceStatus::Fail => "FAIL",
            EvidenceStatus::NotRun => "NOT_RUN",
            EvidenceStatus::Skipped => "SKIPPED",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Artifact {
    pub path: String,
    pub sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildIdentity {
    pub commit: String,
    pub toolchain: String,
    pub lore_sha: String,
    pub runner_version: String,
}

impl BuildIdentity {
    pub fn from_env() -> Self {
        let env_or = |key: &str, default: &str| {
            std::env::var(key)
                .ok()
                .filter(|v| !v.trim().is_empty())
                .unwrap_or_else(|| default.to_string())
        };
        Self {
            commit: env_or("LO_GIT_COMMIT", "uncommitted"),
            toolchain: env_or("LO_TOOLCHAIN", "rustc-1.100.1"),
            lore_sha: env_or("LO_LORE_SHA", "unknown"),
            runner_version: RUNNER_VERSION.to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EvidenceRecord {
    pub schema_version: String,
    pub evidence_id: String,
    pub kind: EvidenceKind,
    pub source: String,
    pub case_id: String,
    pub status: EvidenceStatus,
    pub commit: String,
    pub toolchain: String,
    pub lore_sha: String,
    pub runner_version: String,
    pub started_at: String,
    pub duration_ms: u64,
    pub details: String,
    pub artifacts: Vec<Artifact>,
}

impl EvidenceRecord {
    /// Validate shape and keep Mock/Real claims separated: a Mock record must
    /// never claim a real Lore/device source or PASS real-world evidence.
    pub fn validate(&self) -> Result<(), String> {
        if self.schema_version != "1.0" {
            return Err("schema_version must be 1.0".into());
        }
        if self.evidence_id.trim().is_empty()
            || self.source.trim().is_empty()
            || self.case_id.trim().is_empty()
            || self.commit.trim().is_empty()
            || self.toolchain.trim().is_empty()
            || self.lore_sha.trim().is_empty()
            || self.runner_version.trim().is_empty()
            || self.started_at.trim().is_empty()
        {
            return Err("required evidence fields must be non-empty".into());
        }
        let lower_source = self.source.to_ascii_lowercase();
        if self.kind == EvidenceKind::Mock
            && (lower_source.starts_with("real-")
                || lower_source.starts_with("device-")
                || lower_source.contains("lore-real"))
        {
            return Err(format!(
                "MOCK evidence may not claim a real source: {}",
                self.source
            ));
        }
        for artifact in &self.artifacts {
            if artifact.path.trim().is_empty()
                || artifact.sha256.len() != 64
                || !artifact.sha256.chars().all(|c| c.is_ascii_hexdigit())
            {
                return Err("artifact requires path and 64-hex sha256".into());
            }
        }
        Ok(())
    }

    pub fn to_json(&self) -> String {
        let artifacts: Vec<String> = self
            .artifacts
            .iter()
            .map(|a| {
                format!(
                    "{{\"path\":\"{}\",\"sha256\":\"{}\"}}",
                    escape(&a.path),
                    escape(&a.sha256)
                )
            })
            .collect();
        format!(
            "{{\"schema_version\":\"{}\",\"evidence_id\":\"{}\",\"kind\":\"{}\",\"source\":\"{}\",\"case_id\":\"{}\",\"status\":\"{}\",\"commit\":\"{}\",\"toolchain\":\"{}\",\"lore_sha\":\"{}\",\"runner_version\":\"{}\",\"started_at\":\"{}\",\"duration_ms\":{},\"details\":\"{}\",\"artifacts\":[{}]}}",
            escape(&self.schema_version),
            escape(&self.evidence_id),
            self.kind.as_str(),
            escape(&self.source),
            escape(&self.case_id),
            self.status.as_str(),
            escape(&self.commit),
            escape(&self.toolchain),
            escape(&self.lore_sha),
            escape(&self.runner_version),
            escape(&self.started_at),
            self.duration_ms,
            escape(&self.details),
            artifacts.join(",")
        )
    }
}

pub struct Case {
    pub id: &'static str,
    pub suite: &'static str,
    pub run: fn() -> Result<(), String>,
    pub artifacts: fn() -> Vec<Artifact>,
}

fn case_domain() -> Result<(), String> {
    let mut task = Task::new(TaskId::parse("task-conformance").map_err(|e| e.to_string())?);
    for state in [
        TaskState::Validating,
        TaskState::Planned,
        TaskState::Running,
        TaskState::OutcomeUnknown,
    ] {
        task.apply(state).map_err(|e| e.to_string())?;
    }
    if task.apply(TaskState::Running).is_ok() {
        return Err("retry must be blocked while outcome is unknown".into());
    }
    task.apply(TaskState::FailedRetryable)
        .map_err(|e| e.to_string())?;
    task.apply(TaskState::Running).map_err(|e| e.to_string())?;
    task.apply(TaskState::Completed)
        .map_err(|e| e.to_string())?;
    if !task.state.is_terminal() {
        return Err("completed task must be terminal".into());
    }
    Ok(())
}

fn case_host() -> Result<(), String> {
    let base = base_capabilities();
    if !base.supports(Capability::Storage) || !base.supports(Capability::Task) {
        return Err("base host must support storage and task".into());
    }
    let caps = HostCapabilities::new()
        .with(Capability::Storage, CapabilityLevel::Stable)
        .with(Capability::Uri, CapabilityLevel::Partial);
    caps.require(Capability::Storage)
        .map_err(|e| e.to_string())?;
    if caps.require(Capability::Uri).is_ok() {
        return Err("partial capability must not satisfy a required capability".into());
    }
    Ok(())
}

fn case_sdk() -> Result<(), String> {
    let handle = TaskHandle::new(TaskId::parse("task-sdk").map_err(|e| e.to_string())?);
    for state in [
        TaskState::Validating,
        TaskState::Planned,
        TaskState::Running,
    ] {
        handle.transition(state).map_err(|e| e.to_string())?;
    }
    handle.mark_outcome_unknown().map_err(|e| e.to_string())?;
    match handle.resume() {
        Err(e) if e.code == "QUERY_REQUIRED" => {}
        Ok(_) => return Err("resume must require outcome query".into()),
        Err(e) => return Err(e.to_string()),
    }
    handle
        .resolve_outcome(lo_api::ObservedOutcome::Completed)
        .map_err(|e| e.to_string())?;
    if handle.snapshot().state != TaskState::Completed {
        return Err("task should resolve to completed".into());
    }
    Ok(())
}

fn case_storage() -> Result<(), String> {
    let mut store = Store::open_in_memory().map_err(|e| e.to_string())?;
    store.migrate().map_err(|e| e.to_string())?;
    let hash = lo_state_store::hash_request(b"fixture");
    if store
        .begin_operation("op-fixture", &hash)
        .map_err(|e| e.to_string())?
        != BeginOutcome::Started
    {
        return Err("first operation should start".into());
    }
    store
        .complete_operation("op-fixture", "{}")
        .map_err(|e| e.to_string())?;
    match store
        .begin_operation("op-fixture", &hash)
        .map_err(|e| e.to_string())?
    {
        BeginOutcome::Existing { status, .. } if status == "COMPLETED" => {}
        other => return Err(format!("replay should return completed op, got {other:?}")),
    }
    if store
        .append_event("ev-1", "task.state_changed", None, "{}")
        .map_err(|e| e.to_string())?
        != true
    {
        return Err("first event append should insert".into());
    }
    if store
        .append_event("ev-1", "task.state_changed", None, "{}")
        .map_err(|e| e.to_string())?
    {
        return Err("duplicate event replay must be a no-op".into());
    }
    Ok(())
}

pub fn cases() -> Vec<Case> {
    vec![
        Case {
            id: "domain-task-contract",
            suite: "domain",
            run: case_domain,
            artifacts: || vec![],
        },
        Case {
            id: "host-capability-contract",
            suite: "host",
            run: case_host,
            artifacts: || vec![],
        },
        Case {
            id: "sdk-task-handle-contract",
            suite: "sdk",
            run: case_sdk,
            artifacts: || vec![],
        },
        Case {
            id: "storage-idempotency-contract",
            suite: "storage",
            run: case_storage,
            artifacts: || vec![],
        },
    ]
}

fn now_secs() -> String {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs().to_string())
        .unwrap_or_else(|_| "0".into())
}

pub fn run_suites(
    suite_filter: Option<&str>,
    kind: EvidenceKind,
    identity: &BuildIdentity,
) -> Vec<EvidenceRecord> {
    let mut records = Vec::new();
    for case in cases() {
        if suite_filter.is_some_and(|s| s != case.suite && s != "all") {
            continue;
        }
        let started = Instant::now();
        let result = (case.run)();
        let duration_ms = started.elapsed().as_millis() as u64;
        let source = match case.suite {
            "domain" => "domain",
            "host" => "host",
            "sdk" => "sdk",
            "storage" => "state-store",
            _ => case.suite,
        };
        let record = EvidenceRecord {
            schema_version: "1.0".into(),
            evidence_id: format!(
                "ev-{}-{}-{}",
                case.suite,
                case.id,
                kind.as_str().to_ascii_lowercase()
            ),
            kind,
            source: source.to_string(),
            case_id: case.id.to_string(),
            status: if result.is_ok() {
                EvidenceStatus::Pass
            } else {
                EvidenceStatus::Fail
            },
            commit: identity.commit.clone(),
            toolchain: identity.toolchain.clone(),
            lore_sha: identity.lore_sha.clone(),
            runner_version: identity.runner_version.clone(),
            started_at: now_secs(),
            duration_ms,
            details: match result {
                Ok(()) => "conformance case passed".into(),
                Err(e) => e,
            },
            artifacts: (case.artifacts)(),
        };
        records.push(record);
    }
    records
}

/// Explicitly separated REAL placeholder: not run in Phase 0 without a real
/// device/Lore environment; it must never be conflated with MOCK passes.
pub fn real_placeholder(identity: &BuildIdentity) -> EvidenceRecord {
    EvidenceRecord {
        schema_version: "1.0".into(),
        evidence_id: "ev-real-environment-pending".into(),
        kind: EvidenceKind::Real,
        source: "real-environment".into(),
        case_id: "real-device-lore-conformance".into(),
        status: EvidenceStatus::NotRun,
        commit: identity.commit.clone(),
        toolchain: identity.toolchain.clone(),
        lore_sha: identity.lore_sha.clone(),
        runner_version: identity.runner_version.clone(),
        started_at: now_secs(),
        duration_ms: 0,
        details:
            "REAL environment conformance is not run in Phase 0; run on authorized device/Lore host"
                .into(),
        artifacts: vec![],
    }
}

// ---------------------------------------------------------------------------
// Fault injection interfaces: network, clock, filesystem, process.
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FaultError {
    NetworkUnavailable,
    FilesystemFull,
    ProcessKilled,
}

impl FaultError {
    pub fn as_str(self) -> &'static str {
        match self {
            FaultError::NetworkUnavailable => "NETWORK_UNAVAILABLE",
            FaultError::FilesystemFull => "FILESYSTEM_FULL",
            FaultError::ProcessKilled => "PROCESS_KILLED",
        }
    }
}

pub trait Clock {
    fn now_ms(&self) -> u64;
}

pub trait NetworkFault {
    fn request(&mut self, target: &str) -> Result<(), FaultError>;
}

pub trait FilesystemFault {
    fn write(&mut self, path: &str, bytes: &[u8]) -> Result<(), FaultError>;
}

pub trait ProcessFault {
    fn next_operation(&mut self) -> Result<(), FaultError>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FaultPlan {
    pub clock_start_ms: u64,
    pub fail_network_after: Option<usize>,
    pub fail_fs_after_writes: Option<usize>,
    pub kill_process_after_ops: Option<usize>,
}

impl Default for FaultPlan {
    fn default() -> Self {
        Self {
            clock_start_ms: 1_700_000_000_000,
            fail_network_after: Some(1),
            fail_fs_after_writes: Some(1),
            kill_process_after_ops: Some(2),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FaultSummary {
    pub clock_ms: u64,
    pub network_calls: usize,
    pub fs_writes: usize,
    pub process_ops: usize,
    pub failures: Vec<String>,
    pub cleaned: bool,
}

#[derive(Debug, Clone)]
pub struct FaultHarness {
    plan: FaultPlan,
    now_ms: u64,
    network_calls: usize,
    fs_writes: usize,
    process_ops: usize,
    failures: Vec<String>,
    sink: Vec<(String, usize)>,
    cleaned: bool,
}

impl FaultHarness {
    pub fn new(plan: FaultPlan) -> Self {
        Self {
            now_ms: plan.clock_start_ms,
            plan,
            network_calls: 0,
            fs_writes: 0,
            process_ops: 0,
            failures: Vec::new(),
            sink: Vec::new(),
            cleaned: false,
        }
    }

    pub fn advance(&mut self, ms: u64) {
        self.now_ms = self.now_ms.saturating_add(ms);
    }

    pub fn record_failure(&mut self, reason: &str) {
        self.failures.push(reason.to_string());
    }

    pub fn cleanup(&mut self) {
        self.sink.clear();
        self.cleaned = true;
    }

    pub fn finish(mut self) -> FaultSummary {
        self.cleanup();
        FaultSummary {
            clock_ms: self.now_ms,
            network_calls: self.network_calls,
            fs_writes: self.fs_writes,
            process_ops: self.process_ops,
            failures: self.failures.clone(),
            cleaned: self.cleaned,
        }
    }

    fn sink_len(&self) -> usize {
        self.sink.len()
    }
}

impl Clock for FaultHarness {
    fn now_ms(&self) -> u64 {
        self.now_ms
    }
}

impl NetworkFault for FaultHarness {
    fn request(&mut self, target: &str) -> Result<(), FaultError> {
        self.network_calls += 1;
        if self
            .plan
            .fail_network_after
            .is_some_and(|limit| self.network_calls > limit)
        {
            self.failures.push(format!("network:{target}:unavailable"));
            Err(FaultError::NetworkUnavailable)
        } else {
            Ok(())
        }
    }
}

impl FilesystemFault for FaultHarness {
    fn write(&mut self, path: &str, bytes: &[u8]) -> Result<(), FaultError> {
        if self
            .plan
            .fail_fs_after_writes
            .is_some_and(|limit| self.fs_writes >= limit)
        {
            self.failures.push(format!("fs:{path}:full"));
            return Err(FaultError::FilesystemFull);
        }
        self.fs_writes += 1;
        self.sink.push((path.to_string(), bytes.len()));
        Ok(())
    }
}

impl ProcessFault for FaultHarness {
    fn next_operation(&mut self) -> Result<(), FaultError> {
        self.process_ops += 1;
        if self
            .plan
            .kill_process_after_ops
            .is_some_and(|limit| self.process_ops >= limit)
        {
            self.failures.push("process:killed".into());
            Err(FaultError::ProcessKilled)
        } else {
            Ok(())
        }
    }
}

/// Runs the same deterministic scenario; identical plans yield identical
/// summaries and leave no buffered writes behind.
pub fn run_fault_scenario(plan: FaultPlan) -> FaultSummary {
    let mut h = FaultHarness::new(plan);
    h.advance(250);
    let _ = h.request("https://fixture.invalid/a");
    let _ = h.request("https://fixture.invalid/b");
    let _ = h.write("fixture-a.bin", b"abc");
    let _ = h.write("fixture-b.bin", b"def");
    let _ = h.next_operation();
    let _ = h.next_operation();
    h.cleanup();
    if h.sink_len() != 0 {
        h.record_failure("cleanup:leftover-sink");
    }
    h.finish()
}

/// Small RAII cleanup guard used by the fault demo and tests.
pub struct CleanupDir {
    path: PathBuf,
}

impl CleanupDir {
    pub fn create(path: impl AsRef<Path>) -> Result<Self, String> {
        let path = path.as_ref().to_path_buf();
        if path.exists() {
            fs::remove_dir_all(&path).map_err(|e| e.to_string())?;
        }
        fs::create_dir_all(&path).map_err(|e| e.to_string())?;
        Ok(Self { path })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for CleanupDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unified_runner_runs_domain_host_sdk_and_storage_contracts() {
        let identity = BuildIdentity::from_env();
        let records = run_suites(None, EvidenceKind::Mock, &identity);
        assert_eq!(records.len(), 4);
        for r in &records {
            assert_eq!(
                r.status,
                EvidenceStatus::Pass,
                "{}: {}",
                r.case_id,
                r.details
            );
            assert_eq!(r.kind, EvidenceKind::Mock);
            r.validate().unwrap();
            assert!(!r.commit.is_empty() && !r.toolchain.is_empty() && !r.lore_sha.is_empty());
            assert!(r.to_json().contains("\"kind\":\"MOCK\""));
        }
        assert!(records.iter().any(|r| r.suite_source() == "domain"));
        assert!(records.iter().any(|r| r.suite_source() == "host"));
        assert!(records.iter().any(|r| r.suite_source() == "sdk"));
    }

    #[test]
    fn mock_and_real_evidence_types_are_separated() {
        let identity = BuildIdentity::from_env();
        let real = real_placeholder(&identity);
        assert_eq!(real.kind, EvidenceKind::Real);
        assert_eq!(real.status, EvidenceStatus::NotRun);
        real.validate().unwrap();
        let mut fake = real.clone();
        fake.kind = EvidenceKind::Mock;
        // Mock with a real-environment source is rejected; mock cannot claim real.
        assert!(fake.validate().is_err());
        fake.source = "domain".into();
        fake.validate().unwrap();
    }

    #[test]
    fn fault_injection_is_repeatable_and_cleans_up() {
        let plan = FaultPlan::default();
        let a = run_fault_scenario(plan.clone());
        let b = run_fault_scenario(plan);
        assert_eq!(a, b);
        assert_eq!(a.clock_ms, 1_700_000_000_250);
        assert_eq!(a.network_calls, 2);
        assert_eq!(a.fs_writes, 1);
        assert_eq!(a.process_ops, 2);
        assert!(a.cleaned);
        assert_eq!(
            a.failures,
            vec![
                "network:https://fixture.invalid/b:unavailable",
                "fs:fixture-b.bin:full",
                "process:killed"
            ]
        );
        let guard =
            CleanupDir::create(std::env::temp_dir().join("lo-testkit-cleanup-test")).unwrap();
        let file = guard.path().join("x");
        fs::write(&file, b"x").unwrap();
        let path = guard.path().to_path_buf();
        drop(guard);
        assert!(!path.exists());
    }

    #[test]
    fn evidence_removed_after_cleanup_and_validated_records_json_shape() {
        let identity = BuildIdentity::from_env();
        let rec = run_suites(Some("domain"), EvidenceKind::Mock, &identity)
            .into_iter()
            .next()
            .unwrap();
        let json = rec.to_json();
        assert!(json.starts_with('{') && json.ends_with('}'));
        assert!(json.contains("\"schema_version\":\"1.0\""));
        assert!(json.contains("\"case_id\":\"domain-task-contract\""));
        let mut bad = rec.clone();
        bad.artifacts.push(Artifact {
            path: "a".into(),
            sha256: "xyz".into(),
        });
        assert!(bad.validate().is_err());
    }
}

impl EvidenceRecord {
    fn suite_source(&self) -> &str {
        &self.source
    }
}
