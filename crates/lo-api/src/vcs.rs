//! Local VCS use cases over the formal Lore adapter boundary. No store
//! internals are accessed here; unsupported capabilities stay structured errors.

use std::path::Path;
use std::sync::Arc;

use lo_lore_adapter::{
    AdapterCapabilities, AdapterError, CancelToken, CommandOutput, LorePort, ProgressEvent,
};

use crate::{ApiError, ErrorCategory};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VcsResult {
    pub stdout: String,
    /// Exact stdout bytes when the operation is binary-sensitive (`show`, `diff`).
    pub stdout_bytes: Option<Vec<u8>>,
    pub stderr: String,
    pub exit_code: i32,
    pub events: Vec<ProgressEvent>,
}

impl From<CommandOutput> for VcsResult {
    fn from(out: CommandOutput) -> Self {
        Self {
            stdout: out.stdout,
            stdout_bytes: None,
            stderr: out.stderr,
            exit_code: out.exit_code,
            events: Vec::new(),
        }
    }
}

pub fn map_adapter_error(err: AdapterError) -> ApiError {
    let category = match &err {
        AdapterError::Unsupported { .. } => ErrorCategory::Unsupported,
        AdapterError::InvalidInput(_) => ErrorCategory::Validation,
        AdapterError::NotFound(_) => ErrorCategory::NotFound,
        AdapterError::Conflict(_) => ErrorCategory::Conflict,
        AdapterError::Permission(_) => ErrorCategory::Permission,
        AdapterError::Unavailable(_) | AdapterError::Process { .. } => ErrorCategory::Unavailable,
        AdapterError::OutcomeUnknown(_) => ErrorCategory::OutcomeUnknown,
        AdapterError::Cancelled {
            outcome_unknown: true,
        } => ErrorCategory::OutcomeUnknown,
        AdapterError::Cancelled {
            outcome_unknown: false,
        } => ErrorCategory::Unavailable,
    };
    ApiError::new(err.code(), category, err.message())
}

#[derive(Clone)]
pub struct LocalVcs {
    port: Arc<dyn LorePort>,
}

impl LocalVcs {
    pub fn new(port: Arc<dyn LorePort>) -> Self {
        Self { port }
    }

    pub fn capabilities(&self) -> AdapterCapabilities {
        self.port.capabilities()
    }

    fn call<F>(&self, mut f: F) -> Result<VcsResult, ApiError>
    where
        F: FnMut(&mut dyn FnMut(ProgressEvent)) -> Result<CommandOutput, AdapterError>,
    {
        let mut events = Vec::new();
        let mut cb = |e: ProgressEvent| events.push(e);
        match f(&mut cb) {
            Ok(out) => Ok(VcsResult {
                stdout: out.stdout,
                stdout_bytes: None,
                stderr: out.stderr,
                exit_code: out.exit_code,
                events,
            }),
            Err(e) => Err(map_adapter_error(e)),
        }
    }

    pub fn init(&self, url: &str, path: &Path, description: &str) -> Result<VcsResult, ApiError> {
        self.call(|cb| self.port.init(url, path, description, cb))
    }
    pub fn open(&self, path: &Path) -> Result<VcsResult, ApiError> {
        self.call(|cb| self.port.open(path, cb))
    }
    pub fn clone(
        &self,
        url: &str,
        path: &Path,
        branch: Option<&str>,
    ) -> Result<VcsResult, ApiError> {
        self.call(|cb| self.port.clone_repo(url, path, branch, cb))
    }
    pub fn status(&self, path: &Path, scan: bool) -> Result<VcsResult, ApiError> {
        self.call(|cb| self.port.status(path, scan, cb))
    }
    pub fn stage(&self, path: &Path, paths: &[String]) -> Result<VcsResult, ApiError> {
        self.call(|cb| self.port.stage(path, paths, cb))
    }
    pub fn commit(
        &self,
        path: &Path,
        message: &str,
        cancel: Option<&CancelToken>,
    ) -> Result<VcsResult, ApiError> {
        let mut events = Vec::new();
        let mut cb = |e: ProgressEvent| events.push(e);
        match self.port.commit(path, message, cancel, &mut cb) {
            Ok(out) => Ok(VcsResult {
                stdout: out.stdout,
                stdout_bytes: None,
                stderr: out.stderr,
                exit_code: out.exit_code,
                events,
            }),
            Err(e) => Err(map_adapter_error(e)),
        }
    }
    pub fn diff(&self, path: &Path) -> Result<VcsResult, ApiError> {
        let mut events = Vec::new();
        let mut cb = |e: ProgressEvent| events.push(e);
        self.port
            .diff_bytes(path, &mut cb)
            .map(|bytes| VcsResult {
                stdout: String::from_utf8_lossy(&bytes).to_string(),
                stdout_bytes: Some(bytes),
                stderr: String::new(),
                exit_code: 0,
                events,
            })
            .map_err(map_adapter_error)
    }
    pub fn log(&self, path: &Path) -> Result<VcsResult, ApiError> {
        self.call(|cb| self.port.log(path, cb))
    }
    pub fn show(&self, path: &Path, revision: &str, file: &str) -> Result<VcsResult, ApiError> {
        let mut events = Vec::new();
        let mut cb = |e: ProgressEvent| events.push(e);
        self.port
            .show_bytes(path, revision, file, &mut cb)
            .map(|bytes| VcsResult {
                stdout: String::from_utf8_lossy(&bytes).to_string(),
                stdout_bytes: Some(bytes),
                stderr: String::new(),
                exit_code: 0,
                events,
            })
            .map_err(map_adapter_error)
    }
    pub fn branch_list(&self, path: &Path) -> Result<VcsResult, ApiError> {
        self.call(|cb| self.port.branch_list(path, cb))
    }
    pub fn branch_create(&self, path: &Path, name: &str) -> Result<VcsResult, ApiError> {
        if name.trim().is_empty() {
            return Err(ApiError::new(
                "INVALID_INPUT",
                ErrorCategory::Validation,
                "branch name is required",
            ));
        }
        self.call(|cb| self.port.branch_create(path, name, cb))
    }
    pub fn branch_switch(&self, path: &Path, name: &str) -> Result<VcsResult, ApiError> {
        self.call(|cb| self.port.branch_switch(path, name, cb))
    }
    pub fn branch_archive(&self, path: &Path, name: &str) -> Result<VcsResult, ApiError> {
        self.call(|cb| self.port.branch_archive(path, name, cb))
    }
    pub fn branch_rename(
        &self,
        _path: &Path,
        _old: &str,
        _new: &str,
    ) -> Result<VcsResult, ApiError> {
        Err(unsupported(
            "branch.rename",
            "no public Lore rename command; capability UNSUPPORTED",
        ))
    }
    pub fn branch_copy(
        &self,
        _path: &Path,
        _source: &str,
        _target: &str,
    ) -> Result<VcsResult, ApiError> {
        Err(unsupported(
            "branch.copy",
            "no public Lore copy command; capability UNSUPPORTED",
        ))
    }
    pub fn branch_delete(&self, _path: &Path, _name: &str) -> Result<VcsResult, ApiError> {
        Err(unsupported(
            "branch.delete",
            "no public Lore delete command; use branch archive",
        ))
    }
    pub fn merge(&self, path: &Path, branch: &str) -> Result<VcsResult, ApiError> {
        if branch.trim().is_empty() {
            return Err(ApiError::new(
                "USAGE_ERROR",
                ErrorCategory::Validation,
                "merge requires <revision>",
            ));
        }
        self.call(|cb| self.port.merge_branch(path, branch, cb))
    }
    pub fn resolve_conflict(
        &self,
        path: &Path,
        strategy: &str,
        paths: &[String],
    ) -> Result<VcsResult, ApiError> {
        if !matches!(strategy, "mine" | "theirs") {
            return Err(ApiError::new(
                "USAGE_ERROR",
                ErrorCategory::Validation,
                "resolve requires strategy mine or theirs",
            ));
        }
        self.call(|cb| self.port.resolve_conflict(path, strategy, paths, cb))
    }
    pub fn rebase(&self, _path: &Path, _branch: &str) -> Result<VcsResult, ApiError> {
        Err(unsupported(
            "rebase",
            "rebase is DEFERRED: not proven by public API probes",
        ))
    }
    pub fn cherry_pick(&self, _path: &Path, _rev: &str) -> Result<VcsResult, ApiError> {
        Err(unsupported(
            "cherry-pick",
            "cherry-pick is DEFERRED: not proven by public API probes",
        ))
    }
    pub fn revert(&self, _path: &Path, _rev: &str) -> Result<VcsResult, ApiError> {
        Err(unsupported(
            "revert",
            "revert is DEFERRED: not proven by public API probes",
        ))
    }
    pub fn push(&self, path: &Path) -> Result<VcsResult, ApiError> {
        self.call(|cb| self.port.push(path, cb))
    }
    pub fn sync(&self, path: &Path) -> Result<VcsResult, ApiError> {
        self.call(|cb| self.port.sync(path, true, cb))
    }
    pub fn verify(&self, path: &Path) -> Result<VcsResult, ApiError> {
        self.call(|cb| self.port.verify(path, cb))
    }
    pub fn fragment_query(&self, path: &Path, address: &str) -> Result<VcsResult, ApiError> {
        self.call(|cb| self.port.fragment_query(path, address, cb))
    }
}

fn unsupported(cap: &str, detail: &str) -> ApiError {
    ApiError::new(
        "UNSUPPORTED_CAPABILITY",
        ErrorCategory::Unsupported,
        format!("{cap}: {detail}"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use lo_lore_adapter::MockLoreAdapter;

    fn vcs() -> LocalVcs {
        LocalVcs::new(Arc::new(MockLoreAdapter::new()))
    }

    #[test]
    fn local_vcs_flows_and_maps_errors() {
        let vcs = vcs();
        let dir = std::env::temp_dir().join(format!("lo-vcs-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        vcs.init("lore://local/demo", &dir, "demo").unwrap();
        vcs.stage(&dir, &["a.txt".into()]).unwrap();
        let out = vcs.commit(&dir, "first", None).unwrap();
        assert_eq!(out.stdout, "rev-1");
        assert!(!out.events.is_empty());
        assert_eq!(vcs.open(&dir).unwrap().exit_code, 0);
        assert_eq!(vcs.log(&dir).unwrap().stdout.trim(), "rev-1 first");
        assert!(vcs.diff(&dir).is_ok());
        assert_eq!(
            vcs.show(&dir, "rev-1", "a.txt").unwrap().stdout,
            "a.txt@rev-1"
        );
    }

    #[test]
    fn unsupported_and_deferred_capabilities_are_explicit() {
        let vcs = vcs();
        let dir = std::env::temp_dir();
        for r in [
            vcs.branch_rename(&dir, "a", "b"),
            vcs.branch_copy(&dir, "a", "b"),
            vcs.branch_delete(&dir, "a"),
        ] {
            let e = r.unwrap_err();
            assert_eq!(e.code, "UNSUPPORTED_CAPABILITY");
            assert_eq!(e.category, ErrorCategory::Unsupported);
        }
        for r in [
            vcs.rebase(&dir, "a"),
            vcs.cherry_pick(&dir, "x"),
            vcs.revert(&dir, "x"),
        ] {
            assert_eq!(r.unwrap_err().category, ErrorCategory::Unsupported);
        }
        assert_eq!(
            vcs.merge(&dir, "").unwrap_err().code.as_str(),
            "USAGE_ERROR"
        );
        assert_eq!(
            vcs.resolve_conflict(&dir, "invalid", &[])
                .unwrap_err()
                .code
                .as_str(),
            "USAGE_ERROR"
        );
        assert!(vcs.merge(&dir, "main").is_ok());
        assert!(vcs
            .resolve_conflict(&dir, "mine", &["a.txt".into()])
            .is_ok());
    }

    #[test]
    fn branch_switch_missing_maps_not_found_and_cancel_is_outcome_unknown() {
        let vcs = vcs();
        let dir = std::env::temp_dir().join(format!("lo-vcs-test2-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        vcs.init("lore://local/demo", &dir, "d").unwrap();
        let e = vcs.branch_switch(&dir, "missing").unwrap_err();
        assert_eq!(e.category, ErrorCategory::NotFound);
        let token = CancelToken::new();
        token.cancel();
        let e = vcs.commit(&dir, "x", Some(&token)).unwrap_err();
        assert_eq!(e.category, ErrorCategory::OutcomeUnknown);
    }
}
