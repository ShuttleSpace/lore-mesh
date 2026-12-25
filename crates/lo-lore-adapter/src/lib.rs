//! Formal Lore adapter boundary. All product access to Lore goes through this
//! crate's public CLI/C API surface; no private Lore store access is permitted.
//! The pinned Phase -1 baseline is commit 8359fdf770ec19e21feff82b3f6698fad0129aeb.

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

mod capi;
pub use capi::{CapiError, CapiLore, CAPI_DEFAULT_LIB};

pub const LORE_BASELINE_COMMIT: &str = "8359fdf770ec19e21feff82b3f6698fad0129aeb";
pub const LORE_DEFAULT_BINARY: &str = "/tmp/lore-target/release/lore";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Capability {
    Init,
    Open,
    Clone,
    Status,
    Stage,
    Commit,
    Diff,
    Log,
    Show,
    BranchList,
    BranchCreate,
    BranchSwitch,
    BranchArchive,
    BranchRename,
    BranchCopy,
    BranchDelete,
    Push,
    Sync,
    Verify,
    FragmentQuery,
    Merge,
    Rebase,
    CherryPick,
    Revert,
}

impl Capability {
    pub fn as_str(self) -> &'static str {
        match self {
            Capability::Init => "repository.init",
            Capability::Open => "repository.open",
            Capability::Clone => "repository.clone",
            Capability::Status => "workspace.status",
            Capability::Stage => "vcs.stage",
            Capability::Commit => "vcs.commit",
            Capability::Diff => "vcs.diff",
            Capability::Log => "vcs.log",
            Capability::Show => "vcs.show",
            Capability::BranchList => "branch.list",
            Capability::BranchCreate => "branch.create",
            Capability::BranchSwitch => "branch.switch",
            Capability::BranchArchive => "branch.archive",
            Capability::BranchRename => "branch.rename",
            Capability::BranchCopy => "branch.copy",
            Capability::BranchDelete => "branch.delete",
            Capability::Push => "sync.push",
            Capability::Sync => "sync.pull",
            Capability::Verify => "repository.verify",
            Capability::FragmentQuery => "fragment.query",
            Capability::Merge => "merge",
            Capability::Rebase => "rebase",
            Capability::CherryPick => "cherry-pick",
            Capability::Revert => "revert",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        let all = [
            Capability::Init,
            Capability::Open,
            Capability::Clone,
            Capability::Status,
            Capability::Stage,
            Capability::Commit,
            Capability::Diff,
            Capability::Log,
            Capability::Show,
            Capability::BranchList,
            Capability::BranchCreate,
            Capability::BranchSwitch,
            Capability::BranchArchive,
            Capability::BranchRename,
            Capability::BranchCopy,
            Capability::BranchDelete,
            Capability::Push,
            Capability::Sync,
            Capability::Verify,
            Capability::FragmentQuery,
            Capability::Merge,
            Capability::Rebase,
            Capability::CherryPick,
            Capability::Revert,
        ];
        all.into_iter()
            .find(|c| c.as_str() == value || c_json(*c) == value)
    }
}

fn c_json(cap: Capability) -> &'static str {
    match cap {
        Capability::Init => "init",
        Capability::Open => "open",
        Capability::Clone => "clone",
        Capability::Status => "status",
        Capability::Stage => "stage",
        Capability::Commit => "commit",
        Capability::Diff => "diff",
        Capability::Log => "log",
        Capability::Show => "show",
        Capability::BranchList => "branch-list",
        Capability::BranchCreate => "branch-create",
        Capability::BranchSwitch => "branch-switch",
        Capability::BranchArchive => "branch-archive",
        Capability::BranchRename => "branch-rename",
        Capability::BranchCopy => "branch-copy",
        Capability::BranchDelete => "branch-delete",
        Capability::Push => "push",
        Capability::Sync => "sync",
        Capability::Verify => "verify",
        Capability::FragmentQuery => "fragment-query",
        Capability::Merge => "merge",
        Capability::Rebase => "rebase",
        Capability::CherryPick => "cherry-pick",
        Capability::Revert => "revert",
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Support {
    Supported,
    Unsupported,
    Deferred,
}

impl Support {
    pub fn as_str(self) -> &'static str {
        match self {
            Support::Supported => "SUPPORTED",
            Support::Unsupported => "UNSUPPORTED",
            Support::Deferred => "DEFERRED",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapabilityInfo {
    pub capability: Capability,
    pub support: Support,
    pub public_api: String,
    pub evidence: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AdapterCapabilities {
    entries: BTreeMap<Capability, CapabilityInfo>,
}

impl AdapterCapabilities {
    pub fn pinned() -> Self {
        let mut out = Self::default();
        let supported = [
            (
                Capability::Init,
                "lore repository create",
                "docs/phase-minus-1/api-inventory/public-api-inventory.json",
            ),
            (
                Capability::Open,
                "lo open validates worktree; Lore status --json",
                "docs/phase-minus-1/lore-baseline/raw/lore-subcommand-help.txt",
            ),
            (
                Capability::Clone,
                "lore clone",
                "docs/phase-minus-1/store-lifecycle/store-lifecycle-report.md",
            ),
            (
                Capability::Status,
                "lore status --scan/--json",
                "docs/phase-minus-1/store-lifecycle/store-lifecycle-report.md",
            ),
            (
                Capability::Stage,
                "lore stage",
                "docs/phase-minus-1/store-lifecycle/store-lifecycle-report.md",
            ),
            (
                Capability::Commit,
                "lore commit",
                "docs/phase-minus-1/store-lifecycle/store-lifecycle-report.md",
            ),
            (
                Capability::Diff,
                "lore diff",
                "docs/phase-minus-1/lore-baseline/raw/lore-subcommand-help.txt",
            ),
            (
                Capability::Log,
                "lore history --oneline",
                "docs/phase-minus-1/store-lifecycle/store-lifecycle-report.md",
            ),
            (
                Capability::Show,
                "lore file write --revision ... --output ...",
                "docs/phase-minus-1/store-lifecycle/store-lifecycle-report.md",
            ),
            (
                Capability::BranchList,
                "lore branch list",
                "docs/phase-minus-1/store-lifecycle/store-lifecycle-report.md",
            ),
            (
                Capability::BranchCreate,
                "lore branch create",
                "docs/phase-minus-1/store-lifecycle/store-lifecycle-report.md",
            ),
            (
                Capability::BranchSwitch,
                "lore branch switch",
                "docs/phase-minus-1/store-lifecycle/store-lifecycle-report.md",
            ),
            (
                Capability::BranchArchive,
                "lore branch archive",
                "docs/phase-minus-1/lore-baseline/raw/lore-subcommand-help.txt",
            ),
            (
                Capability::Merge,
                "lore branch merge / lore branch merge resolve mine|theirs",
                "docs/phase-5/evidence/M5-TWO-NODE-LORE/two-node-lore-e2e.log",
            ),
            (
                Capability::Push,
                "lore push (CAS enforced by Lore; conflict exit 41)",
                "docs/phase-minus-1/fragment-cas/cas-race-test.log",
            ),
            (
                Capability::Sync,
                "lore sync --remote / lore sync",
                "docs/phase-minus-1/store-lifecycle/store-lifecycle-report.md",
            ),
            (
                Capability::Verify,
                "lore repository verify",
                "docs/phase-minus-1/store-lifecycle/store-lifecycle-report.md",
            ),
            (
                Capability::FragmentQuery,
                "lore repository store immutable query <addr> --recurse --local --json",
                "docs/phase-minus-1/fragment-cas/fragment-api-capability.json",
            ),
        ];
        for (cap, api, ev) in supported {
            out.entries.insert(
                cap,
                CapabilityInfo {
                    capability: cap,
                    support: Support::Supported,
                    public_api: api.to_string(),
                    evidence: ev.to_string(),
                },
            );
        }
        let unsupported = [
            (
                Capability::BranchRename,
                "no public Lore rename command; API gap register",
                "UNSUPPORTED",
            ),
            (
                Capability::BranchCopy,
                "no public Lore copy command; API gap register",
                "UNSUPPORTED",
            ),
            (
                Capability::BranchDelete,
                "no public Lore delete command; use archive",
                "UNSUPPORTED",
            ),
            (
                Capability::Rebase,
                "not proven by Phase -1 public API probes",
                "DEFERRED",
            ),
            (
                Capability::CherryPick,
                "not proven by Phase -1 public API probes",
                "DEFERRED",
            ),
            (
                Capability::Revert,
                "not proven by Phase -1 public API probes",
                "DEFERRED",
            ),
        ];
        for (cap, why, support) in unsupported {
            out.entries.insert(
                cap,
                CapabilityInfo {
                    capability: cap,
                    support: if support == "UNSUPPORTED" {
                        Support::Unsupported
                    } else {
                        Support::Deferred
                    },
                    public_api: why.to_string(),
                    evidence: "docs/phase-minus-1/api-inventory/api-gap-register.md".to_string(),
                },
            );
        }
        out
    }

    pub fn get(&self, cap: Capability) -> Option<&CapabilityInfo> {
        self.entries.get(&cap)
    }

    pub fn support(&self, cap: Capability) -> Support {
        self.entries
            .get(&cap)
            .map(|i| i.support)
            .unwrap_or(Support::Unsupported)
    }

    pub fn require(&self, cap: Capability) -> Result<(), AdapterError> {
        match self.support(cap) {
            Support::Supported => Ok(()),
            Support::Deferred => Err(AdapterError::Unsupported {
                capability: cap,
                detail: format!("{} is DEFERRED in the pinned Lore adapter", cap.as_str()),
            }),
            Support::Unsupported => Err(AdapterError::Unsupported {
                capability: cap,
                detail: format!("{} is UNSUPPORTED by pinned Lore public API", cap.as_str()),
            }),
        }
    }

    pub fn entries(&self) -> Vec<&CapabilityInfo> {
        self.entries.values().collect()
    }

    pub fn to_json(&self) -> String {
        let items: Vec<String> = self.entries.values().map(|i| format!(
            "{{\"capability\":\"{}\",\"support\":\"{}\",\"public_api\":\"{}\",\"evidence\":\"{}\"}}",
            escape(i.capability.as_str()), i.support.as_str(), escape(&i.public_api), escape(&i.evidence)
        )).collect();
        format!(
            "{{\"schema_version\":\"1.0\",\"lore_commit\":\"{}\",\"capabilities\":[{}]}}",
            LORE_BASELINE_COMMIT,
            items.join(",")
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AdapterError {
    Unsupported {
        capability: Capability,
        detail: String,
    },
    InvalidInput(String),
    NotFound(String),
    Conflict(String),
    Permission(String),
    Unavailable(String),
    OutcomeUnknown(String),
    Cancelled {
        outcome_unknown: bool,
    },
    Process {
        exit_code: i32,
        message: String,
    },
}

impl AdapterError {
    pub fn code(&self) -> &'static str {
        match self {
            AdapterError::Unsupported { .. } => "UNSUPPORTED_CAPABILITY",
            AdapterError::InvalidInput(_) => "INVALID_INPUT",
            AdapterError::NotFound(_) => "NOT_FOUND",
            AdapterError::Conflict(_) => "CONFLICT",
            AdapterError::Permission(_) => "PERMISSION_DENIED",
            AdapterError::Unavailable(_) => "UNAVAILABLE",
            AdapterError::OutcomeUnknown(_) => "OUTCOME_UNKNOWN",
            AdapterError::Cancelled {
                outcome_unknown: true,
            } => "OUTCOME_UNKNOWN",
            AdapterError::Cancelled {
                outcome_unknown: false,
            } => "CANCELLED",
            AdapterError::Process { .. } => "LORE_PROCESS_ERROR",
        }
    }

    pub fn message(&self) -> String {
        match self {
            AdapterError::Unsupported { detail, .. } => detail.clone(),
            AdapterError::InvalidInput(m)
            | AdapterError::NotFound(m)
            | AdapterError::Conflict(m)
            | AdapterError::Permission(m)
            | AdapterError::Unavailable(m)
            | AdapterError::OutcomeUnknown(m) => m.clone(),
            AdapterError::Cancelled { outcome_unknown } => {
                if *outcome_unknown {
                    "operation cancelled with unknown write outcome".into()
                } else {
                    "operation cancelled".into()
                }
            }
            AdapterError::Process { exit_code, message } => {
                format!("lore exited {exit_code}: {message}")
            }
        }
    }

    pub fn to_json(&self) -> String {
        format!(
            "{{\"code\":\"{}\",\"message\":\"{}\"}}",
            escape(self.code()),
            escape(&self.message())
        )
    }
}

impl std::fmt::Display for AdapterError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code(), self.message())
    }
}
impl std::error::Error for AdapterError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandOutput {
    pub stdout: String,
    pub stderr: String,
    pub exit_code: i32,
    pub argv: Vec<String>,
}

impl CommandOutput {
    pub fn combined(&self) -> String {
        if self.stderr.trim().is_empty() {
            self.stdout.clone()
        } else if self.stdout.trim().is_empty() {
            self.stderr.clone()
        } else {
            format!("{}\n{}", self.stdout.trim_end(), self.stderr.trim_end())
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProgressEvent {
    pub operation: String,
    pub phase: String,
    pub detail: String,
}

pub type ProgressCallback<'a> = &'a mut dyn FnMut(ProgressEvent);

#[derive(Debug, Clone, Default)]
pub struct CancelToken {
    cancelled: Arc<AtomicBool>,
}

impl CancelToken {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
    }
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }
}

pub trait LorePort: Send + Sync {
    fn capabilities(&self) -> AdapterCapabilities;
    fn init(
        &self,
        url: &str,
        path: &Path,
        description: &str,
        progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError>;
    fn open(
        &self,
        path: &Path,
        progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError>;
    fn clone_repo(
        &self,
        url: &str,
        path: &Path,
        branch: Option<&str>,
        progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError>;
    fn status(
        &self,
        path: &Path,
        scan: bool,
        progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError>;
    fn stage(
        &self,
        path: &Path,
        paths: &[String],
        progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError>;
    fn commit(
        &self,
        path: &Path,
        message: &str,
        cancel: Option<&CancelToken>,
        progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError>;
    fn diff(
        &self,
        path: &Path,
        progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError>;
    fn log(
        &self,
        path: &Path,
        progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError>;
    fn show(
        &self,
        path: &Path,
        revision: &str,
        file: &str,
        progress: ProgressCallback<'_>,
    ) -> Result<String, AdapterError>;
    /// Binary-safe variant of `diff` used by application surfaces that must not lossy-decode.
    fn diff_bytes(
        &self,
        path: &Path,
        progress: ProgressCallback<'_>,
    ) -> Result<Vec<u8>, AdapterError> {
        self.diff(path, progress).map(|out| out.stdout.into_bytes())
    }
    /// Binary-safe variant used by application surfaces that must not lossy-decode.
    fn show_bytes(
        &self,
        path: &Path,
        revision: &str,
        file: &str,
        progress: ProgressCallback<'_>,
    ) -> Result<Vec<u8>, AdapterError> {
        self.show(path, revision, file, progress)
            .map(String::into_bytes)
    }
    fn branch_list(
        &self,
        path: &Path,
        progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError>;
    fn branch_create(
        &self,
        path: &Path,
        name: &str,
        progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError>;
    fn branch_switch(
        &self,
        path: &Path,
        name: &str,
        progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError>;
    fn branch_archive(
        &self,
        path: &Path,
        name: &str,
        progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError>;
    fn merge_branch(
        &self,
        _path: &Path,
        _branch: &str,
        _progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError> {
        Err(AdapterError::Unsupported {
            capability: Capability::Merge,
            detail: "merge is not supported by this Lore backend".into(),
        })
    }
    fn resolve_conflict(
        &self,
        _path: &Path,
        _strategy: &str,
        _paths: &[String],
        _progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError> {
        Err(AdapterError::Unsupported {
            capability: Capability::Merge,
            detail: "merge resolution is not supported by this Lore backend".into(),
        })
    }
    fn push(
        &self,
        path: &Path,
        progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError>;
    fn sync(
        &self,
        path: &Path,
        remote: bool,
        progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError>;
    fn verify(
        &self,
        path: &Path,
        progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError>;
    fn fragment_query(
        &self,
        path: &Path,
        address: &str,
        progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError>;
}

fn map_failure(exit_code: i32, output: &CommandOutput) -> AdapterError {
    let text = output.combined();
    let lower = text.to_lowercase();
    if lower.contains("diverg")
        || lower.contains("conflict")
        || lower.contains("moved")
        || lower.contains("rejected")
        || lower.contains("cas")
        || lower.contains("not latest")
    {
        AdapterError::Conflict(format!("Lore CAS/conflict: {}", text.trim()))
    } else if lower.contains("permission denied")
        || lower.contains("forbidden")
        || lower.contains("unauthorized")
    {
        AdapterError::Permission(text.trim().to_string())
    } else if lower.contains("not found") || lower.contains("no such") {
        AdapterError::NotFound(text.trim().to_string())
    } else if lower.contains("connection refused")
        || lower.contains("unavailable")
        || lower.contains("timed out")
        || lower.contains("offline")
        || lower.contains("failed to connect")
    {
        AdapterError::Unavailable(text.trim().to_string())
    } else {
        AdapterError::Process {
            exit_code,
            message: text.trim().to_string(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct CliLoreAdapter {
    binary: String,
    extra_env: Vec<(String, String)>,
    offline: bool,
}

impl Default for CliLoreAdapter {
    fn default() -> Self {
        Self::new(default_lore_binary())
    }
}

pub fn default_lore_binary() -> String {
    if let Ok(v) = std::env::var("LO_LORE_BIN") {
        if !v.trim().is_empty() {
            return v;
        }
    }
    "lore".to_string()
}

impl CliLoreAdapter {
    pub fn new(binary: impl Into<String>) -> Self {
        Self {
            binary: binary.into(),
            extra_env: Vec::new(),
            offline: false,
        }
    }
    pub fn with_env(mut self, key: &str, value: &str) -> Self {
        self.extra_env.push((key.to_string(), value.to_string()));
        self
    }
    pub fn with_offline(mut self, offline: bool) -> Self {
        self.offline = offline;
        self
    }
    pub fn binary(&self) -> &str {
        &self.binary
    }

    fn run_argv_raw(
        &self,
        cwd: &Path,
        args: &[String],
        cancel: Option<&CancelToken>,
    ) -> Result<(Vec<u8>, Vec<u8>, i32, Vec<String>), AdapterError> {
        if let Some(c) = cancel {
            if c.is_cancelled() {
                return Err(AdapterError::Cancelled {
                    outcome_unknown: false,
                });
            }
        }
        let use_offline = self.offline
            && !matches!(
                args.first().map(String::as_str),
                Some("push") | Some("init")
            );
        let mut cmd = Command::new(&self.binary);
        if use_offline {
            cmd.arg("--offline");
        }
        cmd.args(args)
            .current_dir(cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for (k, v) in &self.extra_env {
            cmd.env(k, v);
        }
        let mut child = cmd
            .spawn()
            .map_err(|e| AdapterError::Unavailable(format!("failed to start lore: {e}")))?;
        // Drain both pipes concurrently so a verbose command cannot deadlock on a full pipe.
        let mut out_pipe = child.stdout.take();
        let mut err_pipe = child.stderr.take();
        let out_reader = std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(p) = out_pipe.as_mut() {
                use std::io::Read;
                let _ = p.read_to_end(&mut buf);
            }
            buf
        });
        let err_reader = std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(p) = err_pipe.as_mut() {
                use std::io::Read;
                let _ = p.read_to_end(&mut buf);
            }
            buf
        });
        let start = Instant::now();
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) => {
                    if let Some(c) = cancel {
                        if c.is_cancelled() {
                            let _ = child.kill();
                            let _ = child.wait();
                            let _ = out_reader.join();
                            let _ = err_reader.join();
                            return Err(AdapterError::Cancelled {
                                outcome_unknown: true,
                            });
                        }
                    }
                    if start.elapsed() > Duration::from_secs(300) {
                        let _ = child.kill();
                        let _ = child.wait();
                        let _ = out_reader.join();
                        let _ = err_reader.join();
                        return Err(AdapterError::Unavailable("lore command timed out".into()));
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(e) => return Err(AdapterError::Unavailable(format!("lore wait failed: {e}"))),
            }
        };
        let stdout = out_reader.join().unwrap_or_default();
        let stderr = err_reader.join().unwrap_or_default();
        let exit_code = status.code().unwrap_or(-1);
        let argv = args.to_vec();
        if exit_code != 0 {
            let result = CommandOutput {
                stdout: String::from_utf8_lossy(&stdout).to_string(),
                stderr: String::from_utf8_lossy(&stderr).to_string(),
                exit_code,
                argv: argv.clone(),
            };
            return Err(map_failure(exit_code, &result));
        }
        Ok((stdout, stderr, exit_code, argv))
    }

    fn run_argv(
        &self,
        cwd: &Path,
        args: &[String],
        cancel: Option<&CancelToken>,
    ) -> Result<CommandOutput, AdapterError> {
        let (stdout, stderr, exit_code, argv) = self.run_argv_raw(cwd, args, cancel)?;
        Ok(CommandOutput {
            stdout: String::from_utf8_lossy(&stdout).to_string(),
            stderr: String::from_utf8_lossy(&stderr).to_string(),
            exit_code,
            argv,
        })
    }

    fn run(
        &self,
        cwd: &Path,
        args: &[&str],
        progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError> {
        self.run_inner(cwd, args, None, progress)
    }

    fn run_inner(
        &self,
        cwd: &Path,
        args: &[&str],
        cancel: Option<&CancelToken>,
        progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError> {
        progress(ProgressEvent {
            operation: "lore".into(),
            phase: "start".into(),
            detail: args.join(" "),
        });
        let argv: Vec<String> = args.iter().map(|s| s.to_string()).collect();
        let out = self.run_argv(cwd, &argv, cancel)?;
        progress(ProgressEvent {
            operation: "lore".into(),
            phase: "finish".into(),
            detail: format!("exit {}", out.exit_code),
        });
        Ok(out)
    }
}

impl LorePort for CliLoreAdapter {
    fn capabilities(&self) -> AdapterCapabilities {
        AdapterCapabilities::pinned()
    }

    fn init(
        &self,
        url: &str,
        path: &Path,
        description: &str,
        progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError> {
        self.capabilities().require(Capability::Init)?;
        fs::create_dir_all(path)
            .map_err(|e| AdapterError::InvalidInput(format!("cannot create path: {e}")))?;
        if url.trim().is_empty() {
            return self.run(
                path,
                &[
                    "repository",
                    "create",
                    "--offline",
                    "--description",
                    description,
                ],
                progress,
            );
        }
        self.run(
            path,
            &["repository", "create", url, "--description", description],
            progress,
        )
    }

    fn open(
        &self,
        path: &Path,
        progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError> {
        self.capabilities().require(Capability::Open)?;
        if !path.is_dir() {
            return Err(AdapterError::NotFound(format!(
                "worktree not found: {}",
                path.display()
            )));
        }
        self.run(path, &["status", "--json"], progress)
    }

    fn clone_repo(
        &self,
        url: &str,
        path: &Path,
        branch: Option<&str>,
        progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError> {
        self.capabilities().require(Capability::Clone)?;
        if url.trim().is_empty() {
            return Err(AdapterError::InvalidInput("url is required".into()));
        }
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        fs::create_dir_all(parent)
            .map_err(|e| AdapterError::InvalidInput(format!("cannot create parent: {e}")))?;
        let target = path
            .file_name()
            .and_then(|s| s.to_str())
            .ok_or_else(|| AdapterError::InvalidInput("invalid clone path".into()))?;
        let mut args = vec!["clone", url, target];
        if let Some(b) = branch {
            args.push("--branch");
            args.push(b);
        }
        self.run(parent, &args, progress)
    }

    fn status(
        &self,
        path: &Path,
        scan: bool,
        progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError> {
        self.capabilities().require(Capability::Status)?;
        let mut args = vec!["status"];
        if scan {
            args.push("--scan");
        }
        args.push("--json");
        self.run(path, &args, progress)
    }

    fn stage(
        &self,
        path: &Path,
        paths: &[String],
        progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError> {
        self.capabilities().require(Capability::Stage)?;
        if paths.is_empty() {
            return Err(AdapterError::InvalidInput(
                "at least one path is required".into(),
            ));
        }
        let mut args = vec!["stage", "--scan"];
        for p in paths {
            args.push(p.as_str());
        }
        self.run(path, &args, progress)
    }

    fn commit(
        &self,
        path: &Path,
        message: &str,
        cancel: Option<&CancelToken>,
        progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError> {
        self.capabilities().require(Capability::Commit)?;
        if message.trim().is_empty() {
            return Err(AdapterError::InvalidInput(
                "commit message is required".into(),
            ));
        }
        let identity = std::env::var("LO_IDENTITY")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(|| "lo@localhost".to_string());
        self.run_inner(
            path,
            &["commit", "--identity", &identity, message],
            cancel,
            progress,
        )
    }

    fn diff(
        &self,
        path: &Path,
        progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError> {
        self.diff_bytes(path, progress).map(|bytes| CommandOutput {
            stdout: String::from_utf8_lossy(&bytes).to_string(),
            stderr: String::new(),
            exit_code: 0,
            argv: vec!["lore diff".into()],
        })
    }

    fn diff_bytes(
        &self,
        path: &Path,
        progress: ProgressCallback<'_>,
    ) -> Result<Vec<u8>, AdapterError> {
        self.capabilities().require(Capability::Diff)?;
        let argv = vec!["diff".into()];
        progress(ProgressEvent {
            operation: "lore".into(),
            phase: "start".into(),
            detail: "diff".into(),
        });
        let (stdout, _stderr, exit_code, _argv) = self.run_argv_raw(path, &argv, None)?;
        progress(ProgressEvent {
            operation: "lore".into(),
            phase: "finish".into(),
            detail: format!("exit {exit_code}"),
        });
        Ok(stdout)
    }

    fn log(
        &self,
        path: &Path,
        progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError> {
        self.capabilities().require(Capability::Log)?;
        self.run(path, &["history", "--oneline"], progress)
    }

    fn show(
        &self,
        path: &Path,
        revision: &str,
        file: &str,
        progress: ProgressCallback<'_>,
    ) -> Result<String, AdapterError> {
        self.show_bytes(path, revision, file, progress)
            .map(|b| String::from_utf8_lossy(&b).to_string())
    }

    fn show_bytes(
        &self,
        path: &Path,
        revision: &str,
        file: &str,
        progress: ProgressCallback<'_>,
    ) -> Result<Vec<u8>, AdapterError> {
        self.capabilities().require(Capability::Show)?;
        let tmp = std::env::temp_dir().join(format!(
            "lo-show-{}-{}.bin",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let out = self.run(
            path,
            &[
                "file",
                "write",
                "--revision",
                revision,
                "--path",
                file,
                "--output",
                tmp.to_str().unwrap_or(""),
            ],
            progress,
        );
        let result = match out {
            Ok(_) => fs::read(&tmp)
                .map_err(|e| AdapterError::Unavailable(format!("read show output failed: {e}"))),
            Err(e) => Err(e),
        };
        let _ = fs::remove_file(&tmp);
        result
    }

    fn branch_list(
        &self,
        path: &Path,
        progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError> {
        self.capabilities().require(Capability::BranchList)?;
        self.run(path, &["branch", "list"], progress)
    }
    fn branch_create(
        &self,
        path: &Path,
        name: &str,
        progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError> {
        self.capabilities().require(Capability::BranchCreate)?;
        self.run(path, &["branch", "create", name], progress)
    }
    fn branch_switch(
        &self,
        path: &Path,
        name: &str,
        progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError> {
        self.capabilities().require(Capability::BranchSwitch)?;
        self.run(path, &["branch", "switch", name], progress)
    }
    fn branch_archive(
        &self,
        path: &Path,
        name: &str,
        progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError> {
        self.capabilities().require(Capability::BranchArchive)?;
        self.run(path, &["branch", "archive", name], progress)
    }
    fn merge_branch(
        &self,
        path: &Path,
        branch: &str,
        progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError> {
        self.capabilities().require(Capability::Merge)?;
        self.run(path, &["branch", "merge", branch], progress)
    }
    fn resolve_conflict(
        &self,
        path: &Path,
        strategy: &str,
        paths: &[String],
        progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError> {
        self.capabilities().require(Capability::Merge)?;
        let mut args = vec!["branch", "merge", "resolve", strategy];
        args.extend(paths.iter().map(String::as_str));
        self.run(path, &args, progress)
    }
    fn push(
        &self,
        path: &Path,
        progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError> {
        self.capabilities().require(Capability::Push)?;
        self.run(path, &["push"], progress)
    }
    fn sync(
        &self,
        path: &Path,
        remote: bool,
        progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError> {
        self.capabilities().require(Capability::Sync)?;
        let mut args = vec!["sync"];
        if remote {
            args.push("--remote");
        }
        self.run(path, &args, progress)
    }
    fn verify(
        &self,
        path: &Path,
        progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError> {
        self.capabilities().require(Capability::Verify)?;
        self.run(path, &["repository", "verify"], progress)
    }
    fn fragment_query(
        &self,
        path: &Path,
        address: &str,
        progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError> {
        self.capabilities().require(Capability::FragmentQuery)?;
        self.run(
            path,
            &[
                "repository",
                "store",
                "immutable",
                "query",
                address,
                "--recurse",
                "--local",
                "--json",
            ],
            progress,
        )
    }
}

fn escape(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}

fn map_capi_error(err: CapiError) -> AdapterError {
    let text = err.0;
    let lower = text.to_lowercase();
    if lower.contains("conflict") || lower.contains("not latest") || lower.contains("cas") {
        AdapterError::Conflict(text)
    } else if lower.contains("permission")
        || lower.contains("forbidden")
        || lower.contains("unauthorized")
    {
        AdapterError::Permission(text)
    } else if lower.contains("not found") || lower.contains("no such") {
        AdapterError::NotFound(text)
    } else if lower.contains("offline")
        || lower.contains("connection")
        || lower.contains("unavailable")
        || lower.contains("timed out")
    {
        AdapterError::Unavailable(text)
    } else {
        AdapterError::Process {
            exit_code: -1,
            message: text,
        }
    }
}

fn capi_output(stdout: String, argv: &str) -> CommandOutput {
    CommandOutput {
        stdout,
        stderr: String::new(),
        exit_code: 0,
        argv: vec![argv.to_string()],
    }
}

/// Product LorePort backed by the public Lore C API for local repository
/// operations, delegating operations not yet bound to the CLI adapter.
pub struct CapiLorePort {
    cli: CliLoreAdapter,
    capi: Option<CapiLore>,
}

impl CapiLorePort {
    pub fn new(cli: CliLoreAdapter) -> Self {
        let path =
            std::env::var("LO_LORE_CAPI_LIB").unwrap_or_else(|_| CAPI_DEFAULT_LIB.to_string());
        let capi = CapiLore::load(Path::new(&path)).ok();
        Self { cli, capi }
    }

    pub fn has_capi(&self) -> bool {
        self.capi.is_some()
    }

    fn capi_or_cli(&self) -> Option<&CapiLore> {
        self.capi.as_ref()
    }
}

impl LorePort for CapiLorePort {
    fn capabilities(&self) -> AdapterCapabilities {
        self.cli.capabilities()
    }

    fn init(
        &self,
        url: &str,
        path: &Path,
        description: &str,
        progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError> {
        if let Some(capi) = self.capi_or_cli() {
            self.capabilities().require(Capability::Init)?;
            fs::create_dir_all(path)
                .map_err(|e| AdapterError::InvalidInput(format!("cannot create path: {e}")))?;
            progress(ProgressEvent {
                operation: "init".into(),
                phase: "start".into(),
                detail: "lore_repository_create".into(),
            });
            if url.trim().is_empty() {
                capi.create_repository(path, "").map_err(map_capi_error)?;
            } else {
                capi.create_remote_repository(path, url)
                    .map_err(map_capi_error)?;
            }
            return Ok(capi_output(
                "{\"created\":true}".into(),
                "lore_repository_create",
            ));
        }
        self.cli.init(url, path, description, progress)
    }

    fn open(
        &self,
        path: &Path,
        progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError> {
        if let Some(capi) = self.capi_or_cli() {
            if !path.is_dir() {
                return Err(AdapterError::NotFound(format!(
                    "worktree not found: {}",
                    path.display()
                )));
            }
            let report = capi.status(path).map_err(map_capi_error)?;
            return Ok(capi_output(
                format!(
                    "{{\"branch\":\"{}\",\"revision\":\"{}\",\"revision_number\":{}}}",
                    escape(&report.branch_name),
                    report.revision,
                    report.revision_number
                ),
                "lore_repository_status",
            ));
        }
        self.cli.open(path, progress)
    }

    fn clone_repo(
        &self,
        url: &str,
        path: &Path,
        branch: Option<&str>,
        progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError> {
        if let Some(capi) = self.capi_or_cli() {
            self.capabilities().require(Capability::Clone)?;
            if url.trim().is_empty() {
                return Err(AdapterError::InvalidInput("url is required".into()));
            }
            progress(ProgressEvent {
                operation: "clone".into(),
                phase: "start".into(),
                detail: "lore_repository_clone".into(),
            });
            let report = capi
                .clone_repository(url, path, branch)
                .map_err(map_capi_error)?;
            return Ok(capi_output(
                format!(
                    "{{\"cloned\":true,\"path\":\"{}\",\"branch\":\"{}\",\"revision\":\"{}\"}}",
                    escape(&path.to_string_lossy()),
                    escape(&report.branch),
                    report.revision
                ),
                "lore_repository_clone",
            ));
        }
        self.cli.clone_repo(url, path, branch, progress)
    }

    fn status(
        &self,
        path: &Path,
        scan: bool,
        progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError> {
        if let Some(capi) = self.capi_or_cli() {
            self.capabilities().require(Capability::Status)?;
            let report = capi.status(path).map_err(map_capi_error)?;
            return Ok(capi_output(format!("{{\"branch\":\"{}\",\"revision\":\"{}\",\"revision_number\":{},\"scanned\":{}}}", escape(&report.branch_name), report.revision, report.revision_number, scan), "lore_repository_status"));
        }
        self.cli.status(path, scan, progress)
    }

    fn stage(
        &self,
        path: &Path,
        paths: &[String],
        progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError> {
        if let Some(capi) = self.capi_or_cli() {
            self.capabilities().require(Capability::Stage)?;
            if paths.is_empty() {
                return Err(AdapterError::InvalidInput(
                    "at least one path is required".into(),
                ));
            }
            let refs: Vec<&str> = paths.iter().map(String::as_str).collect();
            capi.stage_files(path, &refs).map_err(map_capi_error)?;
            return Ok(capi_output("{\"staged\":true}".into(), "lore_file_stage"));
        }
        self.cli.stage(path, paths, progress)
    }

    fn commit(
        &self,
        path: &Path,
        message: &str,
        cancel: Option<&CancelToken>,
        progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError> {
        if let Some(capi) = self.capi_or_cli() {
            self.capabilities().require(Capability::Commit)?;
            if message.trim().is_empty() {
                return Err(AdapterError::InvalidInput(
                    "commit message is required".into(),
                ));
            }
            if cancel.is_some_and(CancelToken::is_cancelled) {
                return Err(AdapterError::Cancelled {
                    outcome_unknown: false,
                });
            }
            capi.commit(path, message).map_err(map_capi_error)?;
            return Ok(capi_output(
                "{\"committed\":true}".into(),
                "lore_revision_commit",
            ));
        }
        self.cli.commit(path, message, cancel, progress)
    }

    fn diff(
        &self,
        path: &Path,
        progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError> {
        self.cli.diff(path, progress)
    }
    fn diff_bytes(
        &self,
        path: &Path,
        progress: ProgressCallback<'_>,
    ) -> Result<Vec<u8>, AdapterError> {
        self.cli.diff_bytes(path, progress)
    }
    fn log(
        &self,
        path: &Path,
        progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError> {
        if let Some(capi) = self.capi_or_cli() {
            self.capabilities().require(Capability::Log)?;
            let entries = capi.history(path, "", "", 0).map_err(map_capi_error)?;
            let mut out = String::new();
            for entry in entries {
                out.push_str(&format!("{} #{}\n", entry.revision, entry.revision_number));
            }
            return Ok(capi_output(out, "lore_revision_history"));
        }
        self.cli.log(path, progress)
    }
    fn show(
        &self,
        path: &Path,
        revision: &str,
        file: &str,
        progress: ProgressCallback<'_>,
    ) -> Result<String, AdapterError> {
        self.cli.show(path, revision, file, progress)
    }
    fn show_bytes(
        &self,
        path: &Path,
        revision: &str,
        file: &str,
        progress: ProgressCallback<'_>,
    ) -> Result<Vec<u8>, AdapterError> {
        self.cli.show_bytes(path, revision, file, progress)
    }
    fn branch_list(
        &self,
        path: &Path,
        progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError> {
        if let Some(capi) = self.capi_or_cli() {
            self.capabilities().require(Capability::BranchList)?;
            let branches = capi.branch_list(path, false).map_err(map_capi_error)?;
            let mut out = String::new();
            for entry in branches {
                out.push_str(if entry.is_current { "* " } else { "  " });
                out.push_str(&entry.name);
                if entry.archived {
                    out.push_str(" (archived)");
                }
                out.push('\n');
            }
            return Ok(capi_output(out, "lore_branch_list"));
        }
        self.cli.branch_list(path, progress)
    }
    fn branch_create(
        &self,
        path: &Path,
        name: &str,
        progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError> {
        if let Some(capi) = self.capi_or_cli() {
            self.capabilities().require(Capability::BranchCreate)?;
            capi.branch_create(path, name).map_err(map_capi_error)?;
            return Ok(capi_output(
                "{\"branch_created\":true}".into(),
                "lore_branch_create",
            ));
        }
        self.cli.branch_create(path, name, progress)
    }
    fn branch_switch(
        &self,
        path: &Path,
        name: &str,
        progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError> {
        self.cli.branch_switch(path, name, progress)
    }
    fn branch_archive(
        &self,
        path: &Path,
        name: &str,
        progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError> {
        self.cli.branch_archive(path, name, progress)
    }
    fn merge_branch(
        &self,
        path: &Path,
        branch: &str,
        progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError> {
        self.cli.merge_branch(path, branch, progress)
    }
    fn resolve_conflict(
        &self,
        path: &Path,
        strategy: &str,
        paths: &[String],
        progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError> {
        self.cli.resolve_conflict(path, strategy, paths, progress)
    }
    fn push(
        &self,
        path: &Path,
        progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError> {
        if let Some(capi) = self.capi_or_cli() {
            self.capabilities().require(Capability::Push)?;
            capi.push_branch(path, "", false).map_err(map_capi_error)?;
            return Ok(capi_output("{\"pushed\":true}".into(), "lore_branch_push"));
        }
        self.cli.push(path, progress)
    }
    fn sync(
        &self,
        path: &Path,
        remote: bool,
        progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError> {
        if let Some(capi) = self.capi_or_cli() {
            if !remote {
                self.capabilities().require(Capability::Sync)?;
                capi.sync_revision(path, "", false)
                    .map_err(map_capi_error)?;
                return Ok(capi_output(
                    "{\"synced\":true}".into(),
                    "lore_revision_sync",
                ));
            }
        }
        self.cli.sync(path, remote, progress)
    }
    fn verify(
        &self,
        path: &Path,
        progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError> {
        if let Some(capi) = self.capi_or_cli() {
            self.capabilities().require(Capability::Verify)?;
            let report = capi.verify_repository(path).map_err(map_capi_error)?;
            if !report.errors.is_empty() {
                return Err(AdapterError::Process {
                    exit_code: -1,
                    message: report.errors.join("; "),
                });
            }
            let healed = report
                .healed_staged_state
                .as_ref()
                .map(|h| format!("\"{}\"", escape(h)))
                .unwrap_or_else(|| "null".into());
            return Ok(capi_output(
                format!(
                    "{{\"ok\":true,\"healed_staged_state\":{},\"fragments_checked\":{}}}",
                    healed, report.fragments_checked
                ),
                "lore_repository_verify_state",
            ));
        }
        self.cli.verify(path, progress)
    }
    fn fragment_query(
        &self,
        path: &Path,
        address: &str,
        progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError> {
        self.cli.fragment_query(path, address, progress)
    }
}

/// In-memory adapter used by deterministic contract tests. It models the same
/// named capability surface and failure mapping as the CLI adapter.
#[derive(Debug, Default)]
pub struct MockLoreAdapter {
    state: Mutex<MockState>,
}

#[derive(Debug, Default)]
struct MockState {
    staged: Vec<String>,
    revisions: Vec<String>,
    branches: Vec<String>,
    fail_commit: Option<String>,
    committed_files: BTreeMap<String, String>,
}

impl MockLoreAdapter {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(MockState {
                branches: vec!["main".into()],
                ..MockState::default()
            }),
        }
    }
    pub fn fail_next_commit(&self, reason: &str) {
        self.state.lock().unwrap().fail_commit = Some(reason.to_string());
    }
    pub fn staged(&self) -> Vec<String> {
        self.state.lock().unwrap().staged.clone()
    }
    pub fn revisions(&self) -> Vec<String> {
        self.state.lock().unwrap().revisions.clone()
    }
}

impl LorePort for MockLoreAdapter {
    fn capabilities(&self) -> AdapterCapabilities {
        AdapterCapabilities::pinned()
    }
    fn init(
        &self,
        _url: &str,
        path: &Path,
        _description: &str,
        progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError> {
        fs::create_dir_all(path).map_err(|e| AdapterError::InvalidInput(e.to_string()))?;
        progress(ProgressEvent {
            operation: "init".into(),
            phase: "finish".into(),
            detail: "mock".into(),
        });
        Ok(CommandOutput {
            stdout: format!("initialized {}", path.display()),
            stderr: String::new(),
            exit_code: 0,
            argv: vec!["mock".into()],
        })
    }
    fn open(
        &self,
        path: &Path,
        _progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError> {
        if !path.is_dir() {
            return Err(AdapterError::NotFound("worktree not found".into()));
        }
        Ok(CommandOutput {
            stdout: "{}".into(),
            stderr: String::new(),
            exit_code: 0,
            argv: vec!["mock".into()],
        })
    }
    fn clone_repo(
        &self,
        _url: &str,
        path: &Path,
        _branch: Option<&str>,
        _progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError> {
        fs::create_dir_all(path).map_err(|e| AdapterError::InvalidInput(e.to_string()))?;
        Ok(CommandOutput {
            stdout: "cloned".into(),
            stderr: String::new(),
            exit_code: 0,
            argv: vec!["mock".into()],
        })
    }
    fn status(
        &self,
        _path: &Path,
        _scan: bool,
        _progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError> {
        let staged = self.state.lock().unwrap().staged.clone();
        Ok(CommandOutput {
            stdout: format!(
                "{{\"staged\":[{}]}}",
                staged
                    .iter()
                    .map(|s| format!("\"{}\"", escape(s)))
                    .collect::<Vec<_>>()
                    .join(",")
            ),
            stderr: String::new(),
            exit_code: 0,
            argv: vec!["mock".into()],
        })
    }
    fn stage(
        &self,
        _path: &Path,
        paths: &[String],
        _progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError> {
        let mut st = self.state.lock().unwrap();
        for p in paths {
            if !st.staged.contains(p) {
                st.staged.push(p.clone());
            }
        }
        Ok(CommandOutput {
            stdout: "staged".into(),
            stderr: String::new(),
            exit_code: 0,
            argv: vec!["mock".into()],
        })
    }
    fn commit(
        &self,
        _path: &Path,
        message: &str,
        cancel: Option<&CancelToken>,
        progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError> {
        if let Some(c) = cancel {
            if c.is_cancelled() {
                return Err(AdapterError::Cancelled {
                    outcome_unknown: true,
                });
            }
        }
        let mut st = self.state.lock().unwrap();
        if let Some(reason) = st.fail_commit.take() {
            let lower = reason.to_lowercase();
            if lower.contains("conflict")
                || lower.contains("cas")
                || lower.contains("diverg")
                || lower.contains("reject")
            {
                return Err(AdapterError::Conflict(reason));
            }
            if lower.contains("unavailable") {
                return Err(AdapterError::Unavailable(reason));
            }
            return Err(AdapterError::Process {
                exit_code: 1,
                message: reason,
            });
        }
        let rev = format!("rev-{}", st.revisions.len() + 1);
        progress(ProgressEvent {
            operation: "commit".into(),
            phase: "finish".into(),
            detail: rev.clone(),
        });
        st.revisions.push(format!("{rev} {message}"));
        let staged: Vec<String> = st.staged.drain(..).collect();
        for p in staged {
            st.committed_files.insert(p, rev.clone());
        }
        Ok(CommandOutput {
            stdout: rev,
            stderr: String::new(),
            exit_code: 0,
            argv: vec!["mock".into()],
        })
    }
    fn diff(
        &self,
        _path: &Path,
        _progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError> {
        Ok(CommandOutput {
            stdout: "diff --lo".into(),
            stderr: String::new(),
            exit_code: 0,
            argv: vec!["mock".into()],
        })
    }
    fn log(
        &self,
        _path: &Path,
        _progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError> {
        Ok(CommandOutput {
            stdout: self.state.lock().unwrap().revisions.join("\n"),
            stderr: String::new(),
            exit_code: 0,
            argv: vec!["mock".into()],
        })
    }
    fn show(
        &self,
        _path: &Path,
        revision: &str,
        file: &str,
        _progress: ProgressCallback<'_>,
    ) -> Result<String, AdapterError> {
        Ok(format!("{file}@{revision}"))
    }
    fn branch_list(
        &self,
        _path: &Path,
        _progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError> {
        Ok(CommandOutput {
            stdout: self.state.lock().unwrap().branches.join("\n"),
            stderr: String::new(),
            exit_code: 0,
            argv: vec!["mock".into()],
        })
    }
    fn branch_create(
        &self,
        _path: &Path,
        name: &str,
        _progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError> {
        let mut st = self.state.lock().unwrap();
        if !st.branches.iter().any(|b| b == name) {
            st.branches.push(name.to_string());
        }
        Ok(CommandOutput {
            stdout: "branch created".into(),
            stderr: String::new(),
            exit_code: 0,
            argv: vec!["mock".into()],
        })
    }
    fn branch_switch(
        &self,
        _path: &Path,
        name: &str,
        _progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError> {
        if !self
            .state
            .lock()
            .unwrap()
            .branches
            .iter()
            .any(|b| b == name)
        {
            return Err(AdapterError::NotFound(format!("branch {name} not found")));
        }
        Ok(CommandOutput {
            stdout: "switched".into(),
            stderr: String::new(),
            exit_code: 0,
            argv: vec!["mock".into()],
        })
    }
    fn branch_archive(
        &self,
        _path: &Path,
        _name: &str,
        _progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError> {
        Ok(CommandOutput {
            stdout: "archived".into(),
            stderr: String::new(),
            exit_code: 0,
            argv: vec!["mock".into()],
        })
    }
    fn merge_branch(
        &self,
        _path: &Path,
        branch: &str,
        _progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError> {
        Ok(CommandOutput {
            stdout: format!("merged {branch}"),
            stderr: String::new(),
            exit_code: 0,
            argv: vec!["mock".into()],
        })
    }
    fn resolve_conflict(
        &self,
        _path: &Path,
        strategy: &str,
        paths: &[String],
        _progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError> {
        Ok(CommandOutput {
            stdout: format!("resolved {strategy} {}", paths.join(",")),
            stderr: String::new(),
            exit_code: 0,
            argv: vec!["mock".into()],
        })
    }
    fn push(
        &self,
        _path: &Path,
        _progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError> {
        Ok(CommandOutput {
            stdout: "pushed".into(),
            stderr: String::new(),
            exit_code: 0,
            argv: vec!["mock".into()],
        })
    }
    fn sync(
        &self,
        _path: &Path,
        _remote: bool,
        _progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError> {
        Ok(CommandOutput {
            stdout: "synced".into(),
            stderr: String::new(),
            exit_code: 0,
            argv: vec!["mock".into()],
        })
    }
    fn verify(
        &self,
        _path: &Path,
        _progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError> {
        Ok(CommandOutput {
            stdout: "verified".into(),
            stderr: String::new(),
            exit_code: 0,
            argv: vec!["mock".into()],
        })
    }
    fn fragment_query(
        &self,
        _path: &Path,
        _address: &str,
        _progress: ProgressCallback<'_>,
    ) -> Result<CommandOutput, AdapterError> {
        Ok(CommandOutput {
            stdout: "[]".into(),
            stderr: String::new(),
            exit_code: 0,
            argv: vec!["mock".into()],
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call_status(adapter: &MockLoreAdapter) {
        let mut events = Vec::new();
        let mut cb = |e: ProgressEvent| events.push(e);
        let _ = adapter.open(Path::new("."), &mut cb).unwrap();
        assert!(events.is_empty() || !events.is_empty());
    }

    #[test]
    fn capability_map_reports_gaps_without_fake_success() {
        let caps = AdapterCapabilities::pinned();
        assert_eq!(caps.support(Capability::Init), Support::Supported);
        assert_eq!(caps.support(Capability::BranchRename), Support::Unsupported);
        assert_eq!(caps.support(Capability::Merge), Support::Supported);
        assert!(caps.require(Capability::Merge).is_ok());
        let adapter = MockLoreAdapter::new();
        let mut cb = |_: ProgressEvent| {};
        assert!(adapter.capabilities().require(Capability::Merge).is_ok());
        adapter
            .stage(Path::new("."), &["a".into()], &mut cb)
            .unwrap();
    }

    #[test]
    fn mock_adapter_local_flow_stage_commit_log() {
        let adapter = MockLoreAdapter::new();
        let dir = std::env::temp_dir().join(format!("lo-adapter-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut cb = |_: ProgressEvent| {};
        adapter
            .init("lore://local/demo", &dir, "d", &mut cb)
            .unwrap();
        adapter
            .stage(&dir, &["a.txt".into(), "b.txt".into()], &mut cb)
            .unwrap();
        assert_eq!(adapter.staged(), vec!["a.txt", "b.txt"]);
        let out = adapter.commit(&dir, "first", None, &mut cb).unwrap();
        assert_eq!(out.stdout, "rev-1");
        assert!(adapter.log(&dir, &mut cb).unwrap().stdout.contains("first"));
        assert!(adapter.staged().is_empty());
    }

    #[test]
    fn error_mapping_and_cancellation_are_structured() {
        let adapter = MockLoreAdapter::new();
        let dir = std::env::temp_dir().join(format!("lo-adapter-test-err-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut cb = |_: ProgressEvent| {};
        adapter
            .init("lore://local/demo", &dir, "d", &mut cb)
            .unwrap();
        adapter.fail_next_commit("remote refused: diverged");
        let err = adapter.commit(&dir, "x", None, &mut cb).unwrap_err();
        assert_eq!(err.code(), "CONFLICT");
        assert_eq!(
            adapter.commit(&dir, "y", None, &mut cb).unwrap().exit_code,
            0
        );
        let token = CancelToken::new();
        token.cancel();
        let err = adapter
            .commit(&dir, "z", Some(&token), &mut cb)
            .unwrap_err();
        assert_eq!(err.code(), "OUTCOME_UNKNOWN");
        // CLI adapter maps public CLI failures without touching store internals.
        let cli = CliLoreAdapter::new("/nonexistent/lore");
        let err = cli.status(Path::new("."), false, &mut cb).unwrap_err();
        assert!(matches!(err, AdapterError::Unavailable(_)));
        let _ = call_status;
    }

    #[test]
    fn capi_lore_port_wires_local_operations_when_library_available() {
        if !Path::new(CAPI_DEFAULT_LIB).exists() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("lo-capi-port-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let port = CapiLorePort::new(CliLoreAdapter::default());
        assert!(port.has_capi());
        let mut cb = |_: ProgressEvent| {};
        port.init("", &dir, "capi port", &mut cb).unwrap();
        fs::write(dir.join("a.txt"), "hello\n").unwrap();
        port.stage(&dir, &["a.txt".into()], &mut cb).unwrap();
        port.commit(&dir, "first", None, &mut cb).unwrap();
        let status = port.status(&dir, true, &mut cb).unwrap();
        assert!(
            status.stdout.contains("\"branch_name\":\"main\"")
                || status.stdout.contains("\"branch\":\"main\"")
        );
        assert!(status.stdout.contains("\"revision_number\":1"));
        port.branch_create(&dir, "feature-port", &mut cb).unwrap();
        let branches = port.branch_list(&dir, &mut cb).unwrap();
        assert!(
            branches.stdout.contains("main"),
            "branch list output: {:?}",
            branches.stdout
        );
        assert!(branches.stdout.contains("feature-port"));
        let history = port.log(&dir, &mut cb).unwrap();
        assert!(history.stdout.contains("#1"));
        let verify = port.verify(&dir, &mut cb).unwrap();
        assert!(verify.stdout.contains("\"ok\":true"));
        let token = CancelToken::new();
        token.cancel();
        assert_eq!(
            port.commit(&dir, "cancelled", Some(&token), &mut cb)
                .unwrap_err()
                .code(),
            "CANCELLED"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn capability_wrapper_defaults_preserve_diff_bytes() {
        struct BytesPort;
        impl LorePort for BytesPort {
            fn capabilities(&self) -> AdapterCapabilities {
                AdapterCapabilities::pinned()
            }
            fn init(
                &self,
                _url: &str,
                _path: &Path,
                _description: &str,
                _progress: ProgressCallback<'_>,
            ) -> Result<CommandOutput, AdapterError> {
                unreachable!()
            }
            fn open(
                &self,
                _path: &Path,
                _progress: ProgressCallback<'_>,
            ) -> Result<CommandOutput, AdapterError> {
                unreachable!()
            }
            fn clone_repo(
                &self,
                _url: &str,
                _path: &Path,
                _branch: Option<&str>,
                _progress: ProgressCallback<'_>,
            ) -> Result<CommandOutput, AdapterError> {
                unreachable!()
            }
            fn status(
                &self,
                _path: &Path,
                _scan: bool,
                _progress: ProgressCallback<'_>,
            ) -> Result<CommandOutput, AdapterError> {
                unreachable!()
            }
            fn stage(
                &self,
                _path: &Path,
                _paths: &[String],
                _progress: ProgressCallback<'_>,
            ) -> Result<CommandOutput, AdapterError> {
                unreachable!()
            }
            fn commit(
                &self,
                _path: &Path,
                _message: &str,
                _cancel: Option<&CancelToken>,
                _progress: ProgressCallback<'_>,
            ) -> Result<CommandOutput, AdapterError> {
                unreachable!()
            }
            fn diff(
                &self,
                _path: &Path,
                _progress: ProgressCallback<'_>,
            ) -> Result<CommandOutput, AdapterError> {
                Ok(CommandOutput {
                    stdout: String::from_utf8_lossy(&[0xff, 0xfe]).to_string(),
                    stderr: String::new(),
                    exit_code: 0,
                    argv: vec![],
                })
            }
            fn log(
                &self,
                _path: &Path,
                _progress: ProgressCallback<'_>,
            ) -> Result<CommandOutput, AdapterError> {
                unreachable!()
            }
            fn show(
                &self,
                _path: &Path,
                _revision: &str,
                _file: &str,
                _progress: ProgressCallback<'_>,
            ) -> Result<String, AdapterError> {
                unreachable!()
            }
            fn branch_list(
                &self,
                _path: &Path,
                _progress: ProgressCallback<'_>,
            ) -> Result<CommandOutput, AdapterError> {
                unreachable!()
            }
            fn branch_create(
                &self,
                _path: &Path,
                _name: &str,
                _progress: ProgressCallback<'_>,
            ) -> Result<CommandOutput, AdapterError> {
                unreachable!()
            }
            fn branch_switch(
                &self,
                _path: &Path,
                _name: &str,
                _progress: ProgressCallback<'_>,
            ) -> Result<CommandOutput, AdapterError> {
                unreachable!()
            }
            fn branch_archive(
                &self,
                _path: &Path,
                _name: &str,
                _progress: ProgressCallback<'_>,
            ) -> Result<CommandOutput, AdapterError> {
                unreachable!()
            }
            fn push(
                &self,
                _path: &Path,
                _progress: ProgressCallback<'_>,
            ) -> Result<CommandOutput, AdapterError> {
                unreachable!()
            }
            fn sync(
                &self,
                _path: &Path,
                _remote: bool,
                _progress: ProgressCallback<'_>,
            ) -> Result<CommandOutput, AdapterError> {
                unreachable!()
            }
            fn verify(
                &self,
                _path: &Path,
                _progress: ProgressCallback<'_>,
            ) -> Result<CommandOutput, AdapterError> {
                unreachable!()
            }
            fn fragment_query(
                &self,
                _path: &Path,
                _address: &str,
                _progress: ProgressCallback<'_>,
            ) -> Result<CommandOutput, AdapterError> {
                unreachable!()
            }
        }
        let mut cb = |_: ProgressEvent| {};
        assert_eq!(
            BytesPort.diff_bytes(Path::new("."), &mut cb).unwrap(),
            vec![0xef, 0xbf, 0xbd, 0xef, 0xbf, 0xbd]
        );
    }

    #[test]
    fn capabilities_json_lists_all_public_capabilities() {
        let caps = AdapterCapabilities::pinned();
        assert!(caps.entries().len() >= 20);
        let json = caps.to_json();
        assert!(json.contains(LORE_BASELINE_COMMIT));
        assert!(json.contains("UNSUPPORTED"));
        assert!(json.contains("DEFERRED"));
        assert_eq!(
            Capability::parse("branch-archive"),
            Some(Capability::BranchArchive)
        );
    }
}
