//! Browser WASM local repository core (experimental Lore-free adapter).
//!
//! Persistence is split: this crate owns repository objects/commits/trees and
//! validates state; the browser host stores blobs/worktree files in OPFS and
//! metadata in IndexedDB. No filesystem, process or network access is used.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use wasm_bindgen::prelude::*;

pub const SCHEMA_VERSION: u32 = 1;
pub const BUNDLE_FORMAT: &str = "loremesh-wasm-bundle-v1";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Commit {
    pub id: String,
    pub parent: Option<String>,
    pub tree: BTreeMap<String, String>,
    pub message: String,
    pub author: String,
    pub timestamp: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RepoState {
    pub schema_version: u32,
    pub repo_id: String,
    pub name: String,
    pub head: String,
    pub branches: BTreeMap<String, Option<String>>,
    pub commits: BTreeMap<String, Commit>,
    pub index: BTreeMap<String, String>,
    pub worktree: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct CommitBody {
    parent: Option<String>,
    tree: BTreeMap<String, String>,
    message: String,
    author: String,
    timestamp: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct StatusEntry {
    path: String,
    status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct StatusReport {
    branch: String,
    head: Option<String>,
    clean: bool,
    staged: Vec<StatusEntry>,
    unstaged: Vec<StatusEntry>,
    untracked: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct DiffEntry {
    path: String,
    status: String,
    old_hash: Option<String>,
    new_hash: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct BundleObjectEntry {
    hash: String,
    size: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct BundleManifest {
    format: String,
    manifest_version: u32,
    state: RepoState,
    objects: Vec<BundleObjectEntry>,
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    format!("{:x}", h.finalize())
}

fn valid_hash(hash: &str) -> bool {
    hash.len() == 64
        && hash
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn valid_path(path: &str) -> Result<(), String> {
    if path.is_empty() || path.len() > 1024 {
        return Err("invalid path length".into());
    }
    if path.starts_with('/') || path.contains('\\') || path.contains('\0') {
        return Err("invalid path".into());
    }
    if path.ends_with('/') || path.contains("//") {
        return Err("invalid path".into());
    }
    for part in path.split('/') {
        if part.is_empty() || part == "." || part == ".." {
            return Err("invalid path component".into());
        }
    }
    Ok(())
}

fn valid_branch(name: &str) -> Result<(), String> {
    if name.is_empty()
        || name.len() > 128
        || name.starts_with('-')
        || name.starts_with('/')
        || name.ends_with('/')
        || name.contains("//")
        || name.contains("..")
    {
        return Err("invalid branch name".into());
    }
    if !name
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'/'))
    {
        return Err("invalid branch name".into());
    }
    Ok(())
}

fn valid_repo_id(id: &str) -> Result<(), String> {
    if id.is_empty()
        || id.len() > 96
        || !id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    {
        return Err("invalid repo id".into());
    }
    Ok(())
}

fn head_commit(state: &RepoState) -> Result<Option<&Commit>, String> {
    let Some(commit_id) = state
        .branches
        .get(&state.head)
        .ok_or_else(|| format!("head branch {} does not exist", state.head))?
    else {
        return Ok(None);
    };
    let commit = state
        .commits
        .get(commit_id)
        .ok_or_else(|| format!("commit {commit_id} missing"))?;
    Ok(Some(commit))
}

impl RepoState {
    fn parse(json: &str) -> Result<Self, String> {
        let state: RepoState = serde_json::from_str(json).map_err(|e| format!("bad state: {e}"))?;
        validate_state_value(&state)?;
        Ok(state)
    }

    fn to_json(&self) -> Result<String, String> {
        serde_json::to_string(self).map_err(|e| format!("serialize state: {e}"))
    }
}

fn validate_state_value(state: &RepoState) -> Result<(), String> {
    if state.schema_version != SCHEMA_VERSION {
        return Err(format!(
            "unsupported schema version {}",
            state.schema_version
        ));
    }
    valid_repo_id(&state.repo_id)?;
    if state.name.trim().is_empty() || state.name.len() > 128 {
        return Err("invalid repository name".into());
    }
    valid_branch(&state.head)?;
    if !state.branches.contains_key(&state.head) {
        return Err("head branch does not exist".into());
    }
    for (branch, tip) in &state.branches {
        valid_branch(branch)?;
        if let Some(id) = tip {
            if !valid_hash(id) || !state.commits.contains_key(id) {
                return Err(format!("branch {branch} has invalid commit"));
            }
        }
    }
    for (id, commit) in &state.commits {
        if !valid_hash(id) || id != &commit.id || commit.id != commit_id(commit)? {
            return Err(format!("commit {id} has invalid id"));
        }
        if let Some(parent) = &commit.parent {
            if !state.commits.contains_key(parent) {
                return Err(format!("commit {id} parent missing"));
            }
        }
        if commit.message.trim().is_empty() || commit.message.len() > 4096 {
            return Err(format!("commit {id} has invalid message"));
        }
        if commit.author.trim().is_empty() || commit.author.len() > 256 {
            return Err(format!("commit {id} has invalid author"));
        }
        for (path, hash) in &commit.tree {
            validate_tree_entry(path, hash)?;
        }
    }
    for (path, hash) in &state.index {
        validate_tree_entry(path, hash)?;
    }
    for (path, hash) in &state.worktree {
        validate_tree_entry(path, hash)?;
    }
    Ok(())
}

fn validate_tree_entry(path: &str, hash: &str) -> Result<(), String> {
    valid_path(path)?;
    if !valid_hash(hash) {
        return Err(format!("invalid object hash for {path}"));
    }
    Ok(())
}

fn commit_id(commit: &Commit) -> Result<String, String> {
    let body = CommitBody {
        parent: commit.parent.clone(),
        tree: commit.tree.clone(),
        message: commit.message.clone(),
        author: commit.author.clone(),
        timestamp: commit.timestamp,
    };
    let bytes = serde_json::to_vec(&body).map_err(|e| format!("encode commit: {e}"))?;
    Ok(sha256_hex(&bytes))
}

pub fn init_core(name: &str, repo_id: &str) -> Result<String, String> {
    if name.trim().is_empty() || name.len() > 128 {
        return Err("invalid repository name".into());
    }
    valid_repo_id(repo_id)?;
    let mut branches = BTreeMap::new();
    branches.insert("main".to_string(), None);
    let state = RepoState {
        schema_version: SCHEMA_VERSION,
        repo_id: repo_id.to_string(),
        name: name.to_string(),
        head: "main".to_string(),
        branches,
        commits: BTreeMap::new(),
        index: BTreeMap::new(),
        worktree: BTreeMap::new(),
    };
    state.to_json()
}

pub fn stage_core(state_json: &str, path: &str, hash: &str) -> Result<String, String> {
    valid_path(path)?;
    if !valid_hash(hash) {
        return Err("invalid object hash".into());
    }
    let mut state = RepoState::parse(state_json)?;
    state.index.insert(path.to_string(), hash.to_string());
    state.to_json()
}

pub fn stage_delete_core(state_json: &str, path: &str) -> Result<String, String> {
    valid_path(path)?;
    let mut state = RepoState::parse(state_json)?;
    state.index.remove(path);
    state.to_json()
}

pub fn unstage_core(state_json: &str, path: &str) -> Result<String, String> {
    valid_path(path)?;
    let mut state = RepoState::parse(state_json)?;
    let head_tree = head_commit(&state)?
        .map(|c| c.tree.clone())
        .unwrap_or_default();
    match head_tree.get(path) {
        Some(hash) => {
            state.index.insert(path.to_string(), hash.clone());
        }
        None => {
            state.index.remove(path);
        }
    }
    state.to_json()
}

pub fn commit_core(
    state_json: &str,
    message: &str,
    author: &str,
    timestamp: u64,
) -> Result<String, String> {
    if message.trim().is_empty() || message.len() > 4096 {
        return Err("invalid commit message".into());
    }
    if author.trim().is_empty() || author.len() > 256 {
        return Err("invalid author".into());
    }
    let mut state = RepoState::parse(state_json)?;
    let parent = state
        .branches
        .get(&state.head)
        .ok_or_else(|| "head branch missing".to_string())?
        .clone();
    let mut commit = Commit {
        id: String::new(),
        parent,
        tree: state.index.clone(),
        message: message.to_string(),
        author: author.to_string(),
        timestamp,
    };
    commit.id = commit_id(&commit)?;
    let id = commit.id.clone();
    state.commits.insert(id.clone(), commit);
    state.branches.insert(state.head.clone(), Some(id));
    state.to_json()
}

fn status_report(state: &RepoState) -> Result<StatusReport, String> {
    let head_tree = head_commit(state)?
        .map(|c| c.tree.clone())
        .unwrap_or_default();
    let mut paths = BTreeSet::new();
    paths.extend(head_tree.keys().cloned());
    paths.extend(state.index.keys().cloned());
    paths.extend(state.worktree.keys().cloned());

    let mut staged = Vec::new();
    let mut unstaged = Vec::new();
    let mut untracked = Vec::new();
    for path in paths {
        let head = head_tree.get(&path);
        let index = state.index.get(&path);
        let work = state.worktree.get(&path);
        match (head, index) {
            (None, Some(_)) => staged.push(StatusEntry {
                path: path.clone(),
                status: "added".into(),
            }),
            (Some(a), Some(b)) if a != b => staged.push(StatusEntry {
                path: path.clone(),
                status: "modified".into(),
            }),
            (Some(_), None) => staged.push(StatusEntry {
                path: path.clone(),
                status: "deleted".into(),
            }),
            _ => {}
        }
        match (index, work) {
            (Some(_), None) => unstaged.push(StatusEntry {
                path: path.clone(),
                status: "deleted".into(),
            }),
            (Some(a), Some(b)) if a != b => unstaged.push(StatusEntry {
                path: path.clone(),
                status: "modified".into(),
            }),
            (None, Some(_)) if head.is_none() => untracked.push(path.clone()),
            (None, Some(_)) => unstaged.push(StatusEntry {
                path: path.clone(),
                status: "added".into(),
            }),
            _ => {}
        }
    }
    let clean = staged.is_empty() && unstaged.is_empty() && untracked.is_empty();
    Ok(StatusReport {
        branch: state.head.clone(),
        head: state.branches.get(&state.head).cloned().flatten(),
        clean,
        staged,
        unstaged,
        untracked,
    })
}

pub fn status_core(state_json: &str) -> Result<String, String> {
    let state = RepoState::parse(state_json)?;
    let report = status_report(&state)?;
    serde_json::to_string(&report).map_err(|e| format!("serialize status: {e}"))
}

pub fn diff_core(state_json: &str) -> Result<String, String> {
    let state = RepoState::parse(state_json)?;
    let head_tree = head_commit(&state)?
        .map(|c| c.tree.clone())
        .unwrap_or_default();
    let mut paths = BTreeSet::new();
    paths.extend(head_tree.keys().cloned());
    paths.extend(state.worktree.keys().cloned());
    let mut changes = Vec::new();
    for path in paths {
        let old = head_tree.get(&path);
        let new = state.worktree.get(&path);
        if old == new {
            continue;
        }
        let status = match (old, new) {
            (None, Some(_)) => "added",
            (Some(_), None) => "deleted",
            _ => "modified",
        };
        changes.push(DiffEntry {
            path,
            status: status.into(),
            old_hash: old.cloned(),
            new_hash: new.cloned(),
        });
    }
    serde_json::to_string(&changes).map_err(|e| format!("serialize diff: {e}"))
}

pub fn create_branch_core(state_json: &str, name: &str) -> Result<String, String> {
    valid_branch(name)?;
    let mut state = RepoState::parse(state_json)?;
    if state.branches.contains_key(name) {
        return Err(format!("branch {name} already exists"));
    }
    let tip = state
        .branches
        .get(&state.head)
        .cloned()
        .ok_or_else(|| "head branch missing".to_string())?;
    state.branches.insert(name.to_string(), tip);
    state.to_json()
}

pub fn checkout_core(state_json: &str, branch: &str) -> Result<String, String> {
    valid_branch(branch)?;
    let mut state = RepoState::parse(state_json)?;
    let Some(target) = state.branches.get(branch).cloned() else {
        return Err(format!("branch {branch} does not exist"));
    };
    let tree = match target {
        Some(id) => state
            .commits
            .get(&id)
            .ok_or_else(|| "target commit missing".to_string())?
            .tree
            .clone(),
        None => BTreeMap::new(),
    };
    state.head = branch.to_string();
    state.index = tree.clone();
    state.worktree = tree;
    state.to_json()
}

fn resolve_commit<'a>(state: &'a RepoState, rev: &str) -> Result<Option<&'a Commit>, String> {
    let id = if rev == "HEAD" {
        state.branches.get(&state.head).cloned().flatten()
    } else if let Some(tip) = state.branches.get(rev) {
        tip.clone()
    } else if valid_hash(rev) {
        Some(rev.to_string())
    } else if rev.len() >= 7 && rev.bytes().all(|b| b.is_ascii_hexdigit()) {
        let matches: Vec<&String> = state
            .commits
            .keys()
            .filter(|k| k.starts_with(rev))
            .collect();
        if matches.len() > 1 {
            return Err(format!("ambiguous revision {rev}"));
        }
        matches.first().map(|s| (*s).clone())
    } else {
        return Err(format!("unknown revision {rev}"));
    };
    match id {
        Some(id) => state
            .commits
            .get(&id)
            .map(Some)
            .ok_or_else(|| format!("commit {id} missing")),
        None => Ok(None),
    }
}

pub fn tree_for_rev_core(state_json: &str, rev: &str) -> Result<String, String> {
    let state = RepoState::parse(state_json)?;
    let tree = match resolve_commit(&state, rev)? {
        Some(c) => c.tree.clone(),
        None => BTreeMap::new(),
    };
    serde_json::to_string(&tree).map_err(|e| format!("serialize tree: {e}"))
}

pub fn log_core(state_json: &str, limit: usize) -> Result<String, String> {
    let state = RepoState::parse(state_json)?;
    let mut result = Vec::new();
    let mut current = state.branches.get(&state.head).cloned().flatten();
    let max = if limit == 0 { usize::MAX } else { limit };
    while let Some(id) = current {
        if result.len() >= max {
            break;
        }
        let Some(commit) = state.commits.get(&id) else {
            break;
        };
        result.push(commit.clone());
        current = commit.parent.clone();
    }
    serde_json::to_string(&result).map_err(|e| format!("serialize log: {e}"))
}

pub fn show_path_core(state_json: &str, rev: &str, path: &str) -> Result<String, String> {
    valid_path(path)?;
    let state = RepoState::parse(state_json)?;
    let commit = resolve_commit(&state, rev)?.ok_or_else(|| "empty repository".to_string())?;
    commit
        .tree
        .get(path)
        .cloned()
        .ok_or_else(|| format!("path {path} not found at {rev}"))
}

pub fn referenced_hashes_core(state_json: &str) -> Result<String, String> {
    let state = RepoState::parse(state_json)?;
    let mut set = BTreeSet::new();
    for c in state.commits.values() {
        set.extend(c.tree.values().cloned());
    }
    set.extend(state.index.values().cloned());
    set.extend(state.worktree.values().cloned());
    serde_json::to_string(&set.into_iter().collect::<Vec<_>>())
        .map_err(|e| format!("serialize hashes: {e}"))
}

pub fn bundle_manifest_core(state_json: &str, objects_json: &str) -> Result<String, String> {
    let state = RepoState::parse(state_json)?;
    let objects: Vec<BundleObjectEntry> =
        serde_json::from_str(objects_json).map_err(|e| format!("bad objects list: {e}"))?;
    let referenced: BTreeSet<String> = serde_json::from_str(&referenced_hashes_core(state_json)?)
        .map_err(|e| format!("hashes: {e}"))?;
    let mut seen = BTreeSet::new();
    for obj in &objects {
        if !valid_hash(&obj.hash) || !seen.insert(obj.hash.clone()) {
            return Err("invalid or duplicate bundle object".into());
        }
    }
    for hash in &referenced {
        if !seen.contains(hash) {
            return Err(format!("bundle missing referenced object {hash}"));
        }
    }
    let manifest = BundleManifest {
        format: BUNDLE_FORMAT.to_string(),
        manifest_version: 1,
        state,
        objects,
    };
    serde_json::to_string(&manifest).map_err(|e| format!("serialize bundle manifest: {e}"))
}

pub fn validate_state_core(state_json: &str) -> Result<(), String> {
    RepoState::parse(state_json).map(|_| ())
}

pub fn rename_state_core(state_json: &str, repo_id: &str, name: &str) -> Result<String, String> {
    if name.trim().is_empty() || name.len() > 128 {
        return Err("invalid repository name".into());
    }
    valid_repo_id(repo_id)?;
    let mut state = RepoState::parse(state_json)?;
    state.repo_id = repo_id.to_string();
    state.name = name.to_string();
    state.to_json()
}

pub fn record_worktree_core(state_json: &str, path: &str, hash: &str) -> Result<String, String> {
    valid_path(path)?;
    if !valid_hash(hash) {
        return Err("invalid object hash".into());
    }
    let mut state = RepoState::parse(state_json)?;
    state.worktree.insert(path.to_string(), hash.to_string());
    state.to_json()
}

pub fn remove_worktree_core(state_json: &str, path: &str) -> Result<String, String> {
    valid_path(path)?;
    let mut state = RepoState::parse(state_json)?;
    state.worktree.remove(path);
    state.to_json()
}

#[wasm_bindgen]
pub fn version() -> String {
    env!("CARGO_PKG_VERSION").to_string()
}

#[wasm_bindgen]
pub fn hash_bytes(bytes: &[u8]) -> String {
    sha256_hex(bytes)
}

#[wasm_bindgen]
pub fn init(name: &str, repo_id: &str) -> Result<String, JsValue> {
    init_core(name, repo_id).map_err(js_err)
}

#[wasm_bindgen]
pub fn stage(state_json: &str, path: &str, hash: &str) -> Result<String, JsValue> {
    stage_core(state_json, path, hash).map_err(js_err)
}

#[wasm_bindgen]
pub fn stage_delete(state_json: &str, path: &str) -> Result<String, JsValue> {
    stage_delete_core(state_json, path).map_err(js_err)
}

#[wasm_bindgen]
pub fn unstage(state_json: &str, path: &str) -> Result<String, JsValue> {
    unstage_core(state_json, path).map_err(js_err)
}

#[wasm_bindgen]
pub fn commit(
    state_json: &str,
    message: &str,
    author: &str,
    timestamp: u64,
) -> Result<String, JsValue> {
    commit_core(state_json, message, author, timestamp).map_err(js_err)
}

#[wasm_bindgen]
pub fn status(state_json: &str) -> Result<String, JsValue> {
    status_core(state_json).map_err(js_err)
}

#[wasm_bindgen]
pub fn diff(state_json: &str) -> Result<String, JsValue> {
    diff_core(state_json).map_err(js_err)
}

#[wasm_bindgen]
pub fn create_branch(state_json: &str, name: &str) -> Result<String, JsValue> {
    create_branch_core(state_json, name).map_err(js_err)
}

#[wasm_bindgen]
pub fn checkout(state_json: &str, branch: &str) -> Result<String, JsValue> {
    checkout_core(state_json, branch).map_err(js_err)
}

#[wasm_bindgen]
pub fn tree_for_rev(state_json: &str, rev: &str) -> Result<String, JsValue> {
    tree_for_rev_core(state_json, rev).map_err(js_err)
}

#[wasm_bindgen]
pub fn log(state_json: &str, limit: usize) -> Result<String, JsValue> {
    log_core(state_json, limit).map_err(js_err)
}

#[wasm_bindgen]
pub fn show_path(state_json: &str, rev: &str, path: &str) -> Result<String, JsValue> {
    show_path_core(state_json, rev, path).map_err(js_err)
}

#[wasm_bindgen]
pub fn referenced_hashes(state_json: &str) -> Result<String, JsValue> {
    referenced_hashes_core(state_json).map_err(js_err)
}

#[wasm_bindgen]
pub fn bundle_manifest(state_json: &str, objects_json: &str) -> Result<String, JsValue> {
    bundle_manifest_core(state_json, objects_json).map_err(js_err)
}

#[wasm_bindgen]
pub fn validate_state(state_json: &str) -> Result<(), JsValue> {
    validate_state_core(state_json).map_err(js_err)
}

#[wasm_bindgen]
pub fn rename_state(state_json: &str, repo_id: &str, name: &str) -> Result<String, JsValue> {
    rename_state_core(state_json, repo_id, name).map_err(js_err)
}

#[wasm_bindgen]
pub fn record_worktree(state_json: &str, path: &str, hash: &str) -> Result<String, JsValue> {
    record_worktree_core(state_json, path, hash).map_err(js_err)
}

#[wasm_bindgen]
pub fn remove_worktree(state_json: &str, path: &str) -> Result<String, JsValue> {
    remove_worktree_core(state_json, path).map_err(js_err)
}

/// Async adapter from Rust/WASM to the browser host bridge
/// (`globalThis.loHostCall(method, args)` installed by `bindings/web/src/host_bridge.js`).
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen]
pub async fn host_call(method: String, args: JsValue) -> Result<JsValue, JsValue> {
    lo_host_web::wasm_bridge::host_call_raw(&method, args).await
}

fn js_err(message: String) -> JsValue {
    JsValue::from_str(&message)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn repo() -> String {
        init_core("demo", "repo-test").unwrap()
    }

    #[test]
    fn local_vcs_flow_and_validation() {
        let mut state = repo();
        let hash = sha256_hex(b"hello\n");
        state = stage_core(&state, "a.txt", &hash).unwrap();
        let status: StatusReport = serde_json::from_str(&status_core(&state).unwrap()).unwrap();
        assert!(!status.clean);
        assert_eq!(status.staged[0].status, "added");
        state = record_worktree_core(&state, "a.txt", &hash).unwrap();
        state = commit_core(&state, "first", "alice", 100).unwrap();
        let log: Vec<Commit> = serde_json::from_str(&log_core(&state, 10).unwrap()).unwrap();
        assert_eq!(log.len(), 1);
        assert_eq!(show_path_core(&state, "HEAD", "a.txt").unwrap(), hash);
        let status: StatusReport = serde_json::from_str(&status_core(&state).unwrap()).unwrap();
        assert!(status.clean);

        state = create_branch_core(&state, "feature").unwrap();
        state = checkout_core(&state, "feature").unwrap();
        state = record_worktree_core(&state, "a.txt", &sha256_hex(b"changed\n")).unwrap();
        state = stage_core(&state, "a.txt", &sha256_hex(b"changed\n")).unwrap();
        state = commit_core(&state, "second", "alice", 101).unwrap();
        state = checkout_core(&state, "main").unwrap();
        assert_eq!(show_path_core(&state, "HEAD", "a.txt").unwrap(), hash);
        let err = stage_core(&state, "../escape", &hash).unwrap_err();
        assert!(err.contains("path"));
    }

    #[test]
    fn bundle_manifest_requires_referenced_objects() {
        let mut state = repo();
        let hash = sha256_hex(b"hello\n");
        state = stage_core(&state, "a.txt", &hash).unwrap();
        state = record_worktree_core(&state, "a.txt", &hash).unwrap();
        state = commit_core(&state, "first", "alice", 1).unwrap();
        let objs = serde_json::to_string(&vec![BundleObjectEntry {
            hash: hash.clone(),
            size: 6,
        }])
        .unwrap();
        let manifest = bundle_manifest_core(&state, &objs).unwrap();
        assert!(manifest.contains(BUNDLE_FORMAT));
        assert!(bundle_manifest_core(&state, "[]").is_err());
        let bad = validate_state_core("{\"schema_version\":1}");
        assert!(bad.is_err());
    }
}
