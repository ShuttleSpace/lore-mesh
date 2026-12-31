//! Browser WASM local repository core (experimental Lore-free adapter).
//!
//! Persistence is split: this crate owns repository objects/commits/trees and
//! validates state; the browser host stores blobs/worktree files in OPFS and
//! metadata in IndexedDB. No filesystem, process or network access is used.

use std::collections::{BTreeMap, BTreeSet, VecDeque};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use wasm_bindgen::prelude::*;

pub const SCHEMA_VERSION: u32 = 1;
pub const BUNDLE_FORMAT: &str = "loremesh-wasm-bundle-v1";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Commit {
    pub id: String,
    pub parent: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub second_parent: Option<String>,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    second_parent: Option<String>,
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

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct DivergedBranch {
    name: String,
    local_tip: String,
    remote_tip: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct SyncReport {
    status: String,
    previous_head: Option<String>,
    head: Option<String>,
    commits_imported: usize,
    added_branches: Vec<String>,
    fast_forwarded_branches: Vec<String>,
    diverged_branches: Vec<DivergedBranch>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
struct SyncResult {
    state: RepoState,
    report: SyncReport,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct MergePlan {
    status: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    base_tree: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    ours_tree: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    theirs_tree: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize)]
struct TextMergeConflict {
    base_start: usize,
    base_end: usize,
    ours: bool,
    theirs: bool,
    replacement_lines: usize,
}

#[derive(Debug, Clone, Serialize)]
struct TextMergeResult {
    status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    merged: Option<String>,
    conflicts: Vec<TextMergeConflict>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct LineHunk {
    start: usize,
    end: usize,
    replacement: Vec<String>,
    side: &'static str,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LineOp<'a> {
    Equal(&'a str),
    Delete(&'a str),
    Insert(&'a str),
}

const MAX_TEXT_MERGE_BYTES: usize = 16 * 1024 * 1024;
const MAX_TEXT_MERGE_LINES: usize = 100_000;
const MAX_TEXT_EDIT_DISTANCE: usize = 2_048;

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
        if let Some(parent) = &commit.second_parent {
            if !state.commits.contains_key(parent) {
                return Err(format!("commit {id} second parent missing"));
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
        second_parent: commit.second_parent.clone(),
        tree: commit.tree.clone(),
        message: commit.message.clone(),
        author: commit.author.clone(),
        timestamp: commit.timestamp,
    };
    let bytes = serde_json::to_vec(&body).map_err(|e| format!("encode commit: {e}"))?;
    Ok(sha256_hex(&bytes))
}

fn validate_commit_meta(message: &str, author: &str) -> Result<(), String> {
    if message.trim().is_empty() || message.len() > 4096 {
        return Err("invalid commit message".into());
    }
    if author.trim().is_empty() || author.len() > 256 {
        return Err("invalid author".into());
    }
    Ok(())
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
    validate_commit_meta(message, author)?;
    let mut state = RepoState::parse(state_json)?;
    let parent = state
        .branches
        .get(&state.head)
        .ok_or_else(|| "head branch missing".to_string())?
        .clone();
    let mut commit = Commit {
        id: String::new(),
        parent,
        second_parent: None,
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
    if state.head == branch {
        return state.to_json();
    }
    ensure_clean(&state)?;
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

fn ensure_clean(state: &RepoState) -> Result<(), String> {
    if !status_report(state)?.clean {
        return Err("working tree has uncommitted changes".into());
    }
    Ok(())
}

fn ancestors_with_depth(
    state: &RepoState,
    start: &str,
) -> Result<BTreeMap<String, usize>, String> {
    if !state.commits.contains_key(start) {
        return Err(format!("commit {start} missing"));
    }
    let mut depths = BTreeMap::new();
    let mut queue = VecDeque::new();
    depths.insert(start.to_string(), 0usize);
    queue.push_back((start.to_string(), 0usize));
    while let Some((id, depth)) = queue.pop_front() {
        let commit = state
            .commits
            .get(&id)
            .ok_or_else(|| format!("commit {id} missing"))?;
        for parent in [&commit.parent, &commit.second_parent]
            .into_iter()
            .flatten()
        {
            if !depths.contains_key(parent) {
                depths.insert(parent.clone(), depth + 1);
                queue.push_back((parent.clone(), depth + 1));
            }
        }
    }
    Ok(depths)
}

fn is_ancestor(state: &RepoState, ancestor: &str, descendant: &str) -> Result<bool, String> {
    if ancestor == descendant {
        return Ok(true);
    }
    Ok(ancestors_with_depth(state, descendant)?.contains_key(ancestor))
}

fn merge_base(state: &RepoState, a: &str, b: &str) -> Result<Option<String>, String> {
    let from_a = ancestors_with_depth(state, a)?;
    let from_b = ancestors_with_depth(state, b)?;
    let mut best: Option<(usize, usize, u64, String)> = None;
    for (id, &depth_a) in &from_a {
        let Some(&depth_b) = from_b.get(id) else {
            continue;
        };
        let timestamp = state.commits.get(id).map(|c| c.timestamp).unwrap_or(0);
        let candidate = (depth_a.max(depth_b), depth_a + depth_b, timestamp, id.clone());
        let better = match &best {
            None => true,
            Some((max_depth, sum_depth, best_ts, best_id)) => {
                candidate.0 < *max_depth
                    || (candidate.0 == *max_depth && candidate.1 < *sum_depth)
                    || (candidate.0 == *max_depth
                        && candidate.1 == *sum_depth
                        && (candidate.2 > *best_ts
                            || (candidate.2 == *best_ts && candidate.3 > *best_id)))
            }
        };
        if better {
            best = Some(candidate);
        }
    }
    Ok(best.map(|(_, _, _, id)| id))
}

fn merge_trees_for_commits(
    state: &RepoState,
    ours: &str,
    theirs: &str,
) -> Result<(BTreeMap<String, String>, BTreeMap<String, String>, BTreeMap<String, String>), String> {
    let base_tree = match merge_base(state, ours, theirs)? {
        Some(base_id) => state
            .commits
            .get(&base_id)
            .ok_or_else(|| format!("commit {base_id} missing"))?
            .tree
            .clone(),
        None => BTreeMap::new(),
    };
    let ours_tree = state
        .commits
        .get(ours)
        .ok_or_else(|| format!("commit {ours} missing"))?
        .tree
        .clone();
    let theirs_tree = state
        .commits
        .get(theirs)
        .ok_or_else(|| format!("commit {theirs} missing"))?
        .tree
        .clone();
    Ok((base_tree, ours_tree, theirs_tree))
}

fn plan_merge_trees(
    state: &RepoState,
    ours: Option<&str>,
    theirs: Option<&str>,
) -> Result<MergePlan, String> {
    let Some(theirs) = theirs else {
        return Ok(MergePlan {
            status: "up_to_date".into(),
            base_tree: BTreeMap::new(),
            ours_tree: BTreeMap::new(),
            theirs_tree: BTreeMap::new(),
        });
    };
    let Some(ours) = ours else {
        return Ok(MergePlan {
            status: "fast_forward".into(),
            base_tree: BTreeMap::new(),
            ours_tree: BTreeMap::new(),
            theirs_tree: BTreeMap::new(),
        });
    };
    if ours == theirs || is_ancestor(state, theirs, ours)? {
        return Ok(MergePlan {
            status: "up_to_date".into(),
            base_tree: BTreeMap::new(),
            ours_tree: BTreeMap::new(),
            theirs_tree: BTreeMap::new(),
        });
    }
    if is_ancestor(state, ours, theirs)? {
        return Ok(MergePlan {
            status: "fast_forward".into(),
            base_tree: BTreeMap::new(),
            ours_tree: BTreeMap::new(),
            theirs_tree: BTreeMap::new(),
        });
    }
    let (base_tree, ours_tree, theirs_tree) = merge_trees_for_commits(state, ours, theirs)?;
    Ok(MergePlan {
        status: "merge".into(),
        base_tree,
        ours_tree,
        theirs_tree,
    })
}

pub fn merge_plan_core(state_json: &str, rev: &str) -> Result<String, String> {
    let state = RepoState::parse(state_json)?;
    let theirs = resolve_commit(&state, rev)?.map(|commit| commit.id.as_str());
    let ours = state.branches.get(&state.head).cloned().flatten();
    let plan = plan_merge_trees(&state, ours.as_deref(), theirs)?;
    serde_json::to_string(&plan).map_err(|e| format!("serialize merge plan: {e}"))
}

pub fn sync_merge_plan_core(
    state_json: &str,
    incoming_state_json: &str,
) -> Result<String, String> {
    let state = RepoState::parse(state_json)?;
    let incoming = RepoState::parse(incoming_state_json)?;
    if incoming.repo_id != state.repo_id {
        return Err(format!(
            "repository id mismatch: bundle {} != local {}",
            incoming.repo_id, state.repo_id
        ));
    }
    let ours = state.branches.get(&state.head).cloned().flatten();
    let theirs = incoming.branches.get(&state.head).cloned().flatten();
    let union_state = if theirs
        .as_ref()
        .is_some_and(|tip| !state.commits.contains_key(tip))
    {
        let mut merged = state.clone();
        merged.commits.extend(incoming.commits.clone());
        merged
    } else {
        state.clone()
    };
    let plan = plan_merge_trees(&union_state, ours.as_deref(), theirs.as_deref())?;
    serde_json::to_string(&plan).map_err(|e| format!("serialize merge plan: {e}"))
}

fn split_text_lines(text: &str) -> Vec<&str> {
    text.split_inclusive('\n').collect()
}

fn diff_lines<'a>(a: &[&'a str], b: &[&'a str]) -> Option<Vec<LineOp<'a>>> {
    let n = a.len() as isize;
    let m = b.len() as isize;
    if n == 0 {
        return Some(b.iter().map(|line| LineOp::Insert(line)).collect());
    }
    if m == 0 {
        return Some(a.iter().map(|line| LineOp::Delete(line)).collect());
    }
    let limit = MAX_TEXT_EDIT_DISTANCE.min((a.len() + b.len()).max(1)) as isize;
    let offset = limit;
    let mut v = vec![0i32; (2 * limit + 1) as usize];
    let mut trace: Vec<Vec<i32>> = Vec::new();
    let mut found = None;
    'outer: for d in 0..=limit {
        for k in (-d..=d).step_by(2) {
            let idx = (k + offset) as usize;
            let down = k == -d || (k != d && v[idx - 1] < v[idx + 1]);
            let mut x = if down {
                v[idx + 1] as isize
            } else {
                v[idx - 1] as isize + 1
            };
            let mut y = x - k;
            while x < n && y < m && a[x as usize] == b[y as usize] {
                x += 1;
                y += 1;
            }
            v[idx] = x as i32;
            if x == n && y == m {
                trace.push(v.clone());
                found = Some(d);
                break 'outer;
            }
        }
        trace.push(v.clone());
    }
    let distance = found?;
    let mut x = n;
    let mut y = m;
    let mut rev = Vec::new();
    for d in (1..=distance).rev() {
        let previous = &trace[(d - 1) as usize];
        let k = x - y;
        let prev_k = if k == -d
            || (k != d
                && previous[(k - 1 + offset) as usize] < previous[(k + 1 + offset) as usize])
        {
            k + 1
        } else {
            k - 1
        };
        let prev_x = previous[(prev_k + offset) as usize] as isize;
        let prev_y = prev_x - prev_k;
        while x > prev_x && y > prev_y {
            x -= 1;
            y -= 1;
            rev.push(LineOp::Equal(a[x as usize]));
        }
        if x == prev_x {
            y -= 1;
            rev.push(LineOp::Insert(b[y as usize]));
        } else {
            x -= 1;
            rev.push(LineOp::Delete(a[x as usize]));
        }
    }
    while x > 0 && y > 0 {
        x -= 1;
        y -= 1;
        rev.push(LineOp::Equal(a[x as usize]));
    }
    while x > 0 {
        x -= 1;
        rev.push(LineOp::Delete(a[x as usize]));
    }
    while y > 0 {
        y -= 1;
        rev.push(LineOp::Insert(b[y as usize]));
    }
    rev.reverse();
    Some(rev)
}

fn lines_to_hunks(base: &[&str], side: &[&str], label: &'static str) -> Option<Vec<LineHunk>> {
    let ops = diff_lines(base, side)?;
    let mut hunks = Vec::new();
    let mut position = 0usize;
    let mut pending: Option<(usize, Vec<String>)> = None;
    for op in ops {
        match op {
            LineOp::Equal(_) => {
                if let Some((start, replacement)) = pending.take() {
                    hunks.push(LineHunk {
                        start,
                        end: position,
                        replacement,
                        side: label,
                    });
                }
                position += 1;
            }
            LineOp::Delete(_) => {
                if pending.is_none() {
                    pending = Some((position, Vec::new()));
                }
                position += 1;
            }
            LineOp::Insert(line) => {
                let (_, replacement) = pending.get_or_insert_with(|| (position, Vec::new()));
                replacement.push(line.to_string());
            }
        }
    }
    if let Some((start, replacement)) = pending {
        hunks.push(LineHunk {
            start,
            end: position,
            replacement,
            side: label,
        });
    }
    Some(hunks)
}

fn split_line_preserving_hunks(hunks: Vec<LineHunk>) -> Vec<LineHunk> {
    let mut out = Vec::new();
    for hunk in hunks {
        let base_len = hunk.end - hunk.start;
        if base_len > 1 && base_len == hunk.replacement.len() {
            for (offset, line) in hunk.replacement.into_iter().enumerate() {
                out.push(LineHunk {
                    start: hunk.start + offset,
                    end: hunk.start + offset + 1,
                    replacement: vec![line],
                    side: hunk.side,
                });
            }
        } else {
            out.push(hunk);
        }
    }
    out
}

fn hunks_conflict(a: &LineHunk, b: &LineHunk) -> bool {
    if a.start == b.start && a.end == b.end && a.replacement == b.replacement {
        return false;
    }
    let a_insert = a.start == a.end;
    let b_insert = b.start == b.end;
    match (a_insert, b_insert) {
        (true, true) => a.start == b.start && a.replacement != b.replacement,
        (true, false) => b.start < a.start && a.start < b.end,
        (false, true) => a.start < b.start && b.start < a.end,
        (false, false) => a.start < b.end && b.start < a.end,
    }
}

fn conflict_record(a: &LineHunk, b: &LineHunk) -> TextMergeConflict {
    TextMergeConflict {
        base_start: a.start.min(b.start),
        base_end: a.end.max(b.end),
        ours: a.side == "ours" || b.side == "ours",
        theirs: a.side == "theirs" || b.side == "theirs",
        replacement_lines: a.replacement.len() + b.replacement.len(),
    }
}

fn apply_merged_hunks(
    base: &[&str],
    ours: &[LineHunk],
    theirs: &[LineHunk],
) -> Result<String, Vec<TextMergeConflict>> {
    let mut conflicts = Vec::new();
    for ours_hunk in ours {
        for theirs_hunk in theirs {
            if hunks_conflict(ours_hunk, theirs_hunk) {
                conflicts.push(conflict_record(ours_hunk, theirs_hunk));
            }
        }
    }
    if !conflicts.is_empty() {
        conflicts.sort_by_key(|c| (c.base_start, c.base_end, c.replacement_lines));
        conflicts.dedup_by_key(|c| (c.base_start, c.base_end, c.ours, c.theirs));
        return Err(conflicts);
    }
    let mut combined: BTreeMap<(usize, usize), Vec<String>> = BTreeMap::new();
    for hunk in ours.iter().chain(theirs.iter()) {
        combined
            .entry((hunk.start, hunk.end))
            .or_insert_with(|| hunk.replacement.clone());
    }
    let mut output = String::new();
    let mut cursor = 0usize;
    for ((start, end), replacement) in combined {
        if start < cursor || end < start || end > base.len() {
            return Err(vec![TextMergeConflict {
                base_start: start,
                base_end: end,
                ours: true,
                theirs: true,
                replacement_lines: replacement.len(),
            }]);
        }
        for line in &base[cursor..start] {
            output.push_str(line);
        }
        for line in &replacement {
            output.push_str(line);
        }
        cursor = end;
    }
    for line in &base[cursor..] {
        output.push_str(line);
    }
    Ok(output)
}

fn merge_text_result(base: &[u8], ours: &[u8], theirs: &[u8]) -> TextMergeResult {
    if base.len() > MAX_TEXT_MERGE_BYTES
        || ours.len() > MAX_TEXT_MERGE_BYTES
        || theirs.len() > MAX_TEXT_MERGE_BYTES
    {
        return TextMergeResult {
            status: "limit".into(),
            merged: None,
            conflicts: Vec::new(),
        };
    }
    if [base, ours, theirs]
        .iter()
        .any(|bytes| bytes.contains(&0) || std::str::from_utf8(bytes).is_err())
    {
        return TextMergeResult {
            status: "binary".into(),
            merged: None,
            conflicts: Vec::new(),
        };
    }
    if ours == theirs {
        return text_merge_clean(ours);
    }
    if ours == base {
        return text_merge_clean(theirs);
    }
    if theirs == base {
        return text_merge_clean(ours);
    }
    let base_text = std::str::from_utf8(base).expect("validated UTF-8");
    let ours_text = std::str::from_utf8(ours).expect("validated UTF-8");
    let theirs_text = std::str::from_utf8(theirs).expect("validated UTF-8");
    let base_lines = split_text_lines(base_text);
    let ours_lines = split_text_lines(ours_text);
    let theirs_lines = split_text_lines(theirs_text);
    if [base_lines.len(), ours_lines.len(), theirs_lines.len()]
        .iter()
        .any(|lines| *lines > MAX_TEXT_MERGE_LINES)
    {
        return TextMergeResult {
            status: "limit".into(),
            merged: None,
            conflicts: Vec::new(),
        };
    }
    let Some(ours_hunks) = lines_to_hunks(&base_lines, &ours_lines, "ours")
        .map(split_line_preserving_hunks)
    else {
        return TextMergeResult {
            status: "limit".into(),
            merged: None,
            conflicts: Vec::new(),
        };
    };
    let Some(theirs_hunks) = lines_to_hunks(&base_lines, &theirs_lines, "theirs")
        .map(split_line_preserving_hunks)
    else {
        return TextMergeResult {
            status: "limit".into(),
            merged: None,
            conflicts: Vec::new(),
        };
    };
    match apply_merged_hunks(&base_lines, &ours_hunks, &theirs_hunks) {
        Ok(merged) => TextMergeResult {
            status: "clean".into(),
            merged: Some(merged),
            conflicts: Vec::new(),
        },
        Err(conflicts) => TextMergeResult {
            status: "conflict".into(),
            merged: None,
            conflicts,
        },
    }
}

fn text_merge_clean(bytes: &[u8]) -> TextMergeResult {
    TextMergeResult {
        status: "clean".into(),
        merged: Some(std::str::from_utf8(bytes).expect("validated UTF-8").to_string()),
        conflicts: Vec::new(),
    }
}

fn parse_resolutions(resolutions_json: &str) -> Result<BTreeMap<String, Option<String>>, String> {
    let raw: BTreeMap<String, Option<String>> = serde_json::from_str(resolutions_json)
        .map_err(|e| format!("bad resolutions: {e}"))?;
    for (path, value) in &raw {
        valid_path(path)?;
        if let Some(hash) = value {
            if !valid_hash(hash) {
                return Err(format!("invalid resolution hash for {path}"));
            }
        }
    }
    Ok(raw)
}

fn three_way_merge(
    base: &BTreeMap<String, String>,
    ours: &BTreeMap<String, String>,
    theirs: &BTreeMap<String, String>,
    resolutions: &BTreeMap<String, Option<String>>,
) -> Result<BTreeMap<String, String>, String> {
    let mut paths = BTreeSet::new();
    paths.extend(base.keys().cloned());
    paths.extend(ours.keys().cloned());
    paths.extend(theirs.keys().cloned());
    let mut merged = BTreeMap::new();
    let mut conflicts = Vec::new();
    let mut used_resolutions = BTreeSet::new();
    for path in paths {
        let base_hash = base.get(&path);
        let ours_hash = ours.get(&path);
        let theirs_hash = theirs.get(&path);
        let chosen = if ours_hash == theirs_hash {
            ours_hash
        } else if ours_hash == base_hash {
            theirs_hash
        } else if theirs_hash == base_hash {
            ours_hash
        } else if let Some(resolution) = resolutions.get(&path) {
            used_resolutions.insert(path.clone());
            match resolution {
                Some(hash) => {
                    merged.insert(path, hash.clone());
                }
                None => {}
            }
            continue;
        } else {
            conflicts.push(path);
            continue;
        };
        if let Some(hash) = chosen {
            merged.insert(path, hash.clone());
        }
    }
    if !conflicts.is_empty() {
        return Err(format!("merge conflict: {}", conflicts.join(", ")));
    }
    for path in resolutions.keys() {
        if !used_resolutions.contains(path) {
            return Err(format!("resolution for non-conflicting path {path}"));
        }
    }
    Ok(merged)
}

pub fn merge_core(
    state_json: &str,
    rev: &str,
    message: &str,
    author: &str,
    timestamp: u64,
    resolutions_json: &str,
) -> Result<String, String> {
    let mut state = RepoState::parse(state_json)?;
    let resolutions = parse_resolutions(resolutions_json)?;
    let target = resolve_commit(&state, rev)?;
    let Some(target_id) = target.map(|c| c.id.clone()) else {
        return state.to_json();
    };
    let head_tip = state.branches.get(&state.head).cloned().flatten();
    if let Some(current) = &head_tip {
        if current == &target_id || is_ancestor(&state, &target_id, current)? {
            return state.to_json();
        }
    }
    ensure_clean(&state)?;
    let fast_forward = match &head_tip {
        None => true,
        Some(current) => is_ancestor(&state, current, &target_id)?,
    };
    if fast_forward {
        let tree = state
            .commits
            .get(&target_id)
            .ok_or_else(|| format!("commit {target_id} missing"))?
            .tree
            .clone();
        state.branches.insert(state.head.clone(), Some(target_id));
        state.index = tree.clone();
        state.worktree = tree;
        return state.to_json();
    }
    validate_commit_meta(message, author)?;
    let current = head_tip.expect("non-fast-forward merge requires a current commit");
    let base_tree = match merge_base(&state, &current, &target_id)? {
        Some(base_id) => state
            .commits
            .get(&base_id)
            .ok_or_else(|| format!("commit {base_id} missing"))?
            .tree
            .clone(),
        None => BTreeMap::new(),
    };
    let ours_tree = state
        .commits
        .get(&current)
        .ok_or_else(|| format!("commit {current} missing"))?
        .tree
        .clone();
    let theirs_tree = state
        .commits
        .get(&target_id)
        .ok_or_else(|| format!("commit {target_id} missing"))?
        .tree
        .clone();
    let merged_tree = three_way_merge(&base_tree, &ours_tree, &theirs_tree, &resolutions)?;
    let mut commit = Commit {
        id: String::new(),
        parent: Some(current),
        second_parent: Some(target_id),
        tree: merged_tree.clone(),
        message: message.to_string(),
        author: author.to_string(),
        timestamp,
    };
    commit.id = commit_id(&commit)?;
    let id = commit.id.clone();
    state.commits.insert(id.clone(), commit);
    state.branches.insert(state.head.clone(), Some(id));
    state.index = merged_tree.clone();
    state.worktree = merged_tree;
    state.to_json()
}

pub fn delete_branch_core(state_json: &str, name: &str) -> Result<String, String> {
    valid_branch(name)?;
    let mut state = RepoState::parse(state_json)?;
    if name == state.head {
        return Err(format!("cannot delete current branch {name}"));
    }
    if state.branches.remove(name).is_none() {
        return Err(format!("branch {name} does not exist"));
    }
    state.to_json()
}

pub fn import_bundle_state_core(
    state_json: &str,
    incoming_state_json: &str,
    message: &str,
    author: &str,
    timestamp: u64,
    resolutions_json: &str,
) -> Result<String, String> {
    let mut state = RepoState::parse(state_json)?;
    let incoming = RepoState::parse(incoming_state_json)?;
    let resolutions = parse_resolutions(resolutions_json)?;
    if incoming.repo_id != state.repo_id {
        return Err(format!(
            "repository id mismatch: bundle {} != local {}",
            incoming.repo_id, state.repo_id
        ));
    }
    ensure_clean(&state)?;
    let previous_head = state.branches.get(&state.head).cloned().flatten();

    let mut commits_imported = 0usize;
    for (id, incoming_commit) in &incoming.commits {
        match state.commits.get(id) {
            Some(existing) if existing != incoming_commit => {
                return Err(format!("commit {id} content mismatch"));
            }
            Some(_) => {}
            None => {
                state.commits.insert(id.clone(), incoming_commit.clone());
                commits_imported += 1;
            }
        }
    }

    let mut added_branches = Vec::new();
    let mut fast_forwarded_branches = Vec::new();
    let mut diverged_branches = Vec::new();
    let mut head_merged = false;
    let mut head_fast_forwarded = false;
    let incoming_branches: Vec<(String, Option<String>)> = incoming
        .branches
        .iter()
        .map(|(name, tip)| (name.clone(), tip.clone()))
        .collect();
    for (name, incoming_tip) in incoming_branches {
        let Some(incoming_tip) = incoming_tip else {
            continue;
        };
        match state.branches.get(&name).cloned() {
            None => {
                state.branches.insert(name.clone(), Some(incoming_tip));
                added_branches.push(name);
            }
            Some(Some(existing)) if existing == incoming_tip => {}
            Some(local_tip) => {
                let is_head = name == state.head;
                let local_is_ancestor = match &local_tip {
                    Some(existing) => is_ancestor(&state, existing, &incoming_tip)?,
                    None => true,
                };
                if local_is_ancestor {
                    state
                        .branches
                        .insert(name.clone(), Some(incoming_tip.clone()));
                    fast_forwarded_branches.push(name.clone());
                    if is_head {
                        head_fast_forwarded = true;
                    }
                } else {
                    let existing = local_tip.expect("non-ancestor local tip exists");
                    if is_ancestor(&state, &incoming_tip, &existing)? {
                        continue;
                    }
                    if !is_head {
                        diverged_branches.push(DivergedBranch {
                            name,
                            local_tip: existing,
                            remote_tip: incoming_tip,
                        });
                        continue;
                    }
                    validate_commit_meta(message, author)?;
                    let base_tree = match merge_base(&state, &existing, &incoming_tip)? {
                        Some(base_id) => state
                            .commits
                            .get(&base_id)
                            .ok_or_else(|| format!("commit {base_id} missing"))?
                            .tree
                            .clone(),
                        None => BTreeMap::new(),
                    };
                    let ours_tree = state
                        .commits
                        .get(&existing)
                        .ok_or_else(|| format!("commit {existing} missing"))?
                        .tree
                        .clone();
                    let theirs_tree = state
                        .commits
                        .get(&incoming_tip)
                        .ok_or_else(|| format!("commit {incoming_tip} missing"))?
                        .tree
                        .clone();
                    let merged_tree =
                        three_way_merge(&base_tree, &ours_tree, &theirs_tree, &resolutions)?;
                    let mut commit = Commit {
                        id: String::new(),
                        parent: Some(existing),
                        second_parent: Some(incoming_tip),
                        tree: merged_tree,
                        message: message.to_string(),
                        author: author.to_string(),
                        timestamp,
                    };
                    commit.id = commit_id(&commit)?;
                    let id = commit.id.clone();
                    state.commits.insert(id.clone(), commit);
                    state.branches.insert(state.head.clone(), Some(id));
                    head_merged = true;
                }
            }
        }
    }

    let new_head = state.branches.get(&state.head).cloned().flatten();
    if new_head != previous_head {
        let tree = match &new_head {
            Some(id) => state
                .commits
                .get(id)
                .ok_or_else(|| format!("commit {id} missing"))?
                .tree
                .clone(),
            None => BTreeMap::new(),
        };
        state.index = tree.clone();
        state.worktree = tree;
    }
    validate_state_value(&state)?;
    let status = if head_merged {
        "merged"
    } else if head_fast_forwarded {
        "fast_forward"
    } else {
        "up_to_date"
    };
    let result = SyncResult {
        state,
        report: SyncReport {
            status: status.to_string(),
            previous_head,
            head: new_head,
            commits_imported,
            added_branches,
            fast_forwarded_branches,
            diverged_branches,
        },
    };
    serde_json::to_string(&result).map_err(|e| format!("serialize sync result: {e}"))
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
    let mut reachable = BTreeSet::new();
    let mut queue = VecDeque::new();
    if let Some(tip) = state.branches.get(&state.head).cloned().flatten() {
        reachable.insert(tip.clone());
        queue.push_back(tip);
    }
    while let Some(id) = queue.pop_front() {
        let Some(commit) = state.commits.get(&id) else {
            break;
        };
        for parent in [&commit.parent, &commit.second_parent]
            .into_iter()
            .flatten()
        {
            if reachable.insert(parent.clone()) {
                queue.push_back(parent.clone());
            }
        }
    }
    let mut commits: Vec<&Commit> = reachable
        .iter()
        .filter_map(|id| state.commits.get(id))
        .collect();
    commits.sort_by(|a, b| b.timestamp.cmp(&a.timestamp).then_with(|| a.id.cmp(&b.id)));
    let max = if limit == 0 { usize::MAX } else { limit };
    let result: Vec<&Commit> = commits.into_iter().take(max).collect();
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
pub fn merge(
    state_json: &str,
    rev: &str,
    message: &str,
    author: &str,
    timestamp: u64,
    resolutions_json: &str,
) -> Result<String, JsValue> {
    merge_core(state_json, rev, message, author, timestamp, resolutions_json).map_err(js_err)
}

#[wasm_bindgen]
pub fn merge_plan(state_json: &str, rev: &str) -> Result<String, JsValue> {
    merge_plan_core(state_json, rev).map_err(js_err)
}

#[wasm_bindgen]
pub fn sync_merge_plan(
    state_json: &str,
    incoming_state_json: &str,
) -> Result<String, JsValue> {
    sync_merge_plan_core(state_json, incoming_state_json).map_err(js_err)
}

#[wasm_bindgen]
pub fn merge_text(base: &[u8], ours: &[u8], theirs: &[u8]) -> Result<String, JsValue> {
    serde_json::to_string(&merge_text_result(base, ours, theirs))
        .map_err(|error| js_err(format!("serialize text merge: {error}")))
}

#[wasm_bindgen]
pub fn delete_branch(state_json: &str, name: &str) -> Result<String, JsValue> {
    delete_branch_core(state_json, name).map_err(js_err)
}

#[wasm_bindgen]
pub fn import_bundle_state(
    state_json: &str,
    incoming_state_json: &str,
    message: &str,
    author: &str,
    timestamp: u64,
    resolutions_json: &str,
) -> Result<String, JsValue> {
    import_bundle_state_core(
        state_json,
        incoming_state_json,
        message,
        author,
        timestamp,
        resolutions_json,
    )
    .map_err(js_err)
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

/// Typed WASM adapter: open an OPFS file through `WebAsyncHost`, returning the
/// bridge's opaque handle id.
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen]
pub async fn host_open_opfs(name: String) -> Result<String, JsValue> {
    let host = lo_host_web::wasm_bridge::WebAsyncHost::new();
    host.open_opfs_id(&name)
        .await
        .map_err(|error| js_err(error.message))
}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen]
pub async fn host_read(handle_id: String, offset: f64, len: f64) -> Result<Vec<u8>, JsValue> {
    let offset = offset.max(0.0) as u64;
    let len = len.max(0.0) as u64;
    let host = lo_host_web::wasm_bridge::WebAsyncHost::new();
    host.read(&lo_host_web::FileHandle { opaque_id: handle_id }, offset, len)
        .await
        .map_err(|error| js_err(error.message))
}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen]
pub async fn host_write(handle_id: String, offset: f64, data: Vec<u8>) -> Result<f64, JsValue> {
    let offset = offset.max(0.0) as u64;
    let host = lo_host_web::wasm_bridge::WebAsyncHost::new();
    host.write(&lo_host_web::FileHandle { opaque_id: handle_id }, offset, &data)
        .await
        .map(|written| written as f64)
        .map_err(|error| js_err(error.message))
}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen]
pub async fn host_size(handle_id: String) -> Result<f64, JsValue> {
    let host = lo_host_web::wasm_bridge::WebAsyncHost::new();
    host.size(&lo_host_web::FileHandle { opaque_id: handle_id })
        .await
        .map(|size| size as f64)
        .map_err(|error| js_err(error.message))
}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen]
pub async fn host_fsync(handle_id: String) -> Result<(), JsValue> {
    let host = lo_host_web::wasm_bridge::WebAsyncHost::new();
    host.fsync(&lo_host_web::FileHandle { opaque_id: handle_id })
        .await
        .map_err(|error| js_err(error.message))
}

#[cfg(target_arch = "wasm32")]
#[wasm_bindgen]
pub async fn host_close(handle_id: String) -> Result<(), JsValue> {
    let host = lo_host_web::wasm_bridge::WebAsyncHost::new();
    host.close(&lo_host_web::FileHandle { opaque_id: handle_id })
        .await
        .map_err(|error| js_err(error.message))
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

    fn commit_file(
        state: &str,
        path: &str,
        content: &[u8],
        message: &str,
        timestamp: u64,
    ) -> String {
        let hash = sha256_hex(content);
        let staged = stage_core(state, path, &hash).unwrap();
        let record = record_worktree_core(&staged, path, &hash).unwrap();
        commit_core(&record, message, "alice", timestamp).unwrap()
    }

    fn delete_file(state: &str, path: &str, message: &str, timestamp: u64) -> String {
        let staged = stage_delete_core(state, path).unwrap();
        let record = remove_worktree_core(&staged, path).unwrap();
        commit_core(&record, message, "alice", timestamp).unwrap()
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

    #[test]
    fn merge_fast_forward_three_way_and_conflicts() {
        let mut state = repo();
        state = commit_file(&state, "a.txt", b"a1", "base", 1);
        state = create_branch_core(&state, "feature").unwrap();
        state = checkout_core(&state, "feature").unwrap();
        state = commit_file(&state, "b.txt", b"b1", "feature", 2);
        let feature_tip = RepoState::parse(&state).unwrap().branches["feature"].clone();
        state = checkout_core(&state, "main").unwrap();

        let fast_forward = merge_core(&state, "feature", "merge feature", "alice", 3, "{}").unwrap();
        let ff_data = RepoState::parse(&fast_forward).unwrap();
        assert_eq!(ff_data.branches["main"], feature_tip);
        assert_eq!(ff_data.worktree["b.txt"], sha256_hex(b"b1"));
        let again = merge_core(&fast_forward, "feature", "again", "alice", 4, "{}").unwrap();
        assert_eq!(RepoState::parse(&again).unwrap().branches["main"], feature_tip);

        state = commit_file(&fast_forward, "a.txt", b"a2", "main a", 5);
        state = create_branch_core(&state, "side").unwrap();
        state = checkout_core(&state, "side").unwrap();
        state = commit_file(&state, "c.txt", b"c1", "side c", 6);
        state = checkout_core(&state, "main").unwrap();
        state = commit_file(&state, "d.txt", b"d1", "main d", 7);

        let merged = merge_core(&state, "side", "merge side", "alice", 8, "{}").unwrap();
        let merged_data = RepoState::parse(&merged).unwrap();
        let main_tip = merged_data.branches["main"].clone().unwrap();
        let merge_commit = &merged_data.commits[&main_tip];
        assert_eq!(
            merge_commit.parent.clone().unwrap(),
            RepoState::parse(&state).unwrap().branches["main"].clone().unwrap()
        );
        assert_eq!(
            merge_commit.second_parent.clone().unwrap(),
            RepoState::parse(&state).unwrap().branches["side"].clone().unwrap()
        );
        assert_eq!(merge_commit.tree["a.txt"], sha256_hex(b"a2"));
        assert_eq!(merge_commit.tree["c.txt"], sha256_hex(b"c1"));
        assert_eq!(merge_commit.tree["d.txt"], sha256_hex(b"d1"));
        assert_eq!(merged_data.worktree["c.txt"], sha256_hex(b"c1"));
        let log: Vec<Commit> = serde_json::from_str(&log_core(&merged, 20).unwrap()).unwrap();
        assert_eq!(log.len(), 6);
        assert_eq!(log[0].id, main_tip);

        let mut conflict = repo();
        conflict = commit_file(&conflict, "a.txt", b"a1", "base", 1);
        conflict = create_branch_core(&conflict, "feature").unwrap();
        conflict = checkout_core(&conflict, "feature").unwrap();
        conflict = commit_file(&conflict, "a.txt", b"feature", "feature", 2);
        conflict = checkout_core(&conflict, "main").unwrap();
        conflict = commit_file(&conflict, "a.txt", b"main", "main", 3);
        let conflict_err = merge_core(&conflict, "feature", "merge", "alice", 4, "{}").unwrap_err();
        assert!(conflict_err.starts_with("merge conflict: a.txt"));
        let resolved_hash = sha256_hex(b"resolved");
        let resolution = format!("{{\"a.txt\":\"{resolved_hash}\"}}");
        let resolved =
            merge_core(&conflict, "feature", "merge", "alice", 4, &resolution).unwrap();
        assert_eq!(
            show_path_core(&resolved, "HEAD", "a.txt").unwrap(),
            resolved_hash
        );
        let unknown = format!(
            "{{\"a.txt\":\"{resolved_hash}\",\"z.txt\":\"{}\"}}",
            sha256_hex(b"z")
        );
        let unknown_err = merge_core(&conflict, "feature", "merge", "alice", 4, &unknown).unwrap_err();
        assert!(unknown_err.contains("non-conflicting path z.txt"));

        let mut delete_conflict = repo();
        delete_conflict = commit_file(&delete_conflict, "x.txt", b"x1", "base", 1);
        delete_conflict = create_branch_core(&delete_conflict, "del").unwrap();
        delete_conflict = checkout_core(&delete_conflict, "del").unwrap();
        delete_conflict = delete_file(&delete_conflict, "x.txt", "delete", 2);
        delete_conflict = checkout_core(&delete_conflict, "main").unwrap();
        delete_conflict = commit_file(&delete_conflict, "x.txt", b"x2", "change", 3);
        let delete_err =
            merge_core(&delete_conflict, "del", "merge", "alice", 4, "{}").unwrap_err();
        assert!(delete_err.contains("merge conflict: x.txt"));
        let delete_resolved =
            merge_core(&delete_conflict, "del", "merge", "alice", 4, "{\"x.txt\":null}").unwrap();
        let resolved_data = RepoState::parse(&delete_resolved).unwrap();
        assert!(resolved_data.worktree.get("x.txt").is_none());
        assert!(resolved_data.index.get("x.txt").is_none());
    }

    #[test]
    fn text_merge_handles_disjoint_edits_identical_edits_and_conflicts() {
        let base = b"one\ntwo\nthree\nfour\n";
        let ours = b"ONE\ntwo\nthree\nfour\n";
        let theirs = b"one\ntwo\nthree\nFOUR\n";
        let merged = merge_text_result(base, ours, theirs);
        assert_eq!(merged.status, "clean");
        assert_eq!(
            merged.merged.as_deref(),
            Some("ONE\ntwo\nthree\nFOUR\n")
        );

        let identical = merge_text_result(base, ours, ours);
        assert_eq!(identical.status, "clean");
        assert_eq!(identical.merged.as_deref(), Some("ONE\ntwo\nthree\nfour\n"));

        let crlf_base = b"a\r\nb\r\nc\r\n";
        let crlf_ours = b"a\r\nb\r\nc\r\nours\r\n";
        let crlf_theirs = b"theirs\r\na\r\nb\r\nc\r\n";
        let crlf = merge_text_result(crlf_base, crlf_ours, crlf_theirs);
        assert_eq!(crlf.status, "clean");
        assert_eq!(crlf.merged.as_deref(), Some("theirs\r\na\r\nb\r\nc\r\nours\r\n"));

        let adjacent = merge_text_result(
            b"a\nb\nc\nd\n",
            b"A\nX\nc\nd\n",
            b"a\nX\nC\nd\n",
        );
        assert_eq!(adjacent.status, "clean");
        assert_eq!(adjacent.merged.as_deref(), Some("A\nX\nC\nd\n"));

        let conflict = merge_text_result(base, ours, b"one-theirs\ntwo\nthree\nfour\n");
        assert_eq!(conflict.status, "conflict");
        assert!(conflict.merged.is_none());
        assert!(!conflict.conflicts.is_empty());
    }

    #[test]
    fn text_merge_rejects_binary_and_same_position_ambiguous_insertions() {
        let binary = merge_text_result(b"\0base", b"\0ours", b"\0theirs");
        assert_eq!(binary.status, "binary");
        assert!(binary.merged.is_none());

        let base = b"a\nb\n";
        let ours = b"a\nours\nb\n";
        let theirs = b"a\ntheirs\nb\n";
        let conflict = merge_text_result(base, ours, theirs);
        assert_eq!(conflict.status, "conflict");

        let same = merge_text_result(base, ours, ours);
        assert_eq!(same.status, "clean");
        assert_eq!(same.merged.as_deref(), Some("a\nours\nb\n"));
    }

    #[test]
    fn merge_plans_expose_three_way_trees_for_local_and_sync_merges() {
        let mut initial = repo();
        initial = commit_file(&initial, "shared.txt", b"base\n", "base", 1);
        let mut local = initial.clone();
        local = create_branch_core(&local, "feature").unwrap();
        local = checkout_core(&local, "feature").unwrap();
        local = commit_file(&local, "feature.txt", b"feature\n", "feature", 2);
        local = checkout_core(&local, "main").unwrap();
        local = commit_file(&local, "main.txt", b"main\n", "main", 3);

        let local_plan: MergePlan =
            serde_json::from_str(&merge_plan_core(&local, "feature").unwrap()).unwrap();
        assert_eq!(local_plan.status, "merge");
        assert_eq!(local_plan.base_tree["shared.txt"], sha256_hex(b"base\n"));
        assert_eq!(local_plan.ours_tree["main.txt"], sha256_hex(b"main\n"));
        assert_eq!(
            local_plan.theirs_tree["feature.txt"],
            sha256_hex(b"feature\n")
        );

        let mut incoming = initial.clone();
        incoming = commit_file(&incoming, "feature.txt", b"feature\n", "feature", 2);
        let sync_plan: MergePlan =
            serde_json::from_str(&sync_merge_plan_core(&local, &incoming).unwrap()).unwrap();
        assert_eq!(sync_plan.status, "merge");
        assert_eq!(sync_plan.ours_tree["main.txt"], sha256_hex(b"main\n"));
        assert_eq!(
            sync_plan.theirs_tree["feature.txt"],
            sha256_hex(b"feature\n")
        );

        let ff_plan: MergePlan =
            serde_json::from_str(&sync_merge_plan_core(&initial, &incoming).unwrap()).unwrap();
        assert_eq!(ff_plan.status, "fast_forward");
    }

    #[test]
    fn checkout_and_merge_respect_dirty_worktree() {
        let mut state = repo();
        state = commit_file(&state, "a.txt", b"a1", "base", 1);
        state = create_branch_core(&state, "feature").unwrap();
        state = checkout_core(&state, "feature").unwrap();
        state = commit_file(&state, "b.txt", b"b1", "feature", 2);
        state = checkout_core(&state, "main").unwrap();
        let dirty = record_worktree_core(&state, "a.txt", &sha256_hex(b"dirty")).unwrap();
        let checkout_err = checkout_core(&dirty, "feature").unwrap_err();
        assert!(checkout_err.contains("uncommitted"));
        let merge_err = merge_core(&dirty, "feature", "merge", "alice", 3, "{}").unwrap_err();
        assert!(merge_err.contains("uncommitted"));
        let same = checkout_core(&dirty, "main").unwrap();
        assert_eq!(
            RepoState::parse(&same).unwrap().worktree["a.txt"],
            sha256_hex(b"dirty")
        );
    }

    #[test]
    fn delete_branch_rejects_current_and_missing() {
        let mut state = repo();
        state = commit_file(&state, "a.txt", b"a1", "base", 1);
        state = create_branch_core(&state, "feature").unwrap();
        let current_err = delete_branch_core(&state, "main").unwrap_err();
        assert!(current_err.contains("current branch"));
        let missing_err = delete_branch_core(&state, "missing").unwrap_err();
        assert!(missing_err.contains("does not exist"));
        let deleted = delete_branch_core(&state, "feature").unwrap();
        assert!(!RepoState::parse(&deleted).unwrap().branches.contains_key("feature"));
    }

    #[test]
    fn bundle_state_sync_merges_diverged_replicas() {
        let mut replica_a = repo();
        replica_a = commit_file(&replica_a, "base.txt", b"base", "base", 1);
        let mut replica_b = replica_a.clone();
        replica_a = commit_file(&replica_a, "a.txt", b"a1", "a change", 2);
        replica_b = commit_file(&replica_b, "b.txt", b"b1", "b change", 2);

        let result_json = import_bundle_state_core(
            &replica_b,
            &replica_a,
            "sync merge",
            "bob",
            3,
            "{}",
        )
        .unwrap();
        let result: SyncResult = serde_json::from_str(&result_json).unwrap();
        assert_eq!(result.report.status, "merged");
        assert_eq!(result.report.commits_imported, 1);
        let tip = result.state.branches["main"].clone().unwrap();
        let merge_commit = &result.state.commits[&tip];
        assert_eq!(
            merge_commit.second_parent.clone().unwrap(),
            RepoState::parse(&replica_a).unwrap().branches["main"]
                .clone()
                .unwrap()
        );
        assert_eq!(merge_commit.tree["a.txt"], sha256_hex(b"a1"));
        assert_eq!(merge_commit.tree["b.txt"], sha256_hex(b"b1"));
        assert_eq!(result.state.worktree["a.txt"], sha256_hex(b"a1"));
        assert_eq!(result.state.worktree["b.txt"], sha256_hex(b"b1"));

        let merged_state_json = serde_json::to_string(&result.state).unwrap();
        let again: SyncResult = serde_json::from_str(
            &import_bundle_state_core(
                &merged_state_json,
                &replica_a,
                "sync merge",
                "bob",
                4,
                "{}",
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(again.report.status, "up_to_date");
        assert_eq!(again.report.commits_imported, 0);

        let mut conflict = repo();
        conflict = commit_file(&conflict, "a.txt", b"base", "base", 1);
        let mut peer = conflict.clone();
        conflict = commit_file(&conflict, "a.txt", b"origin", "origin", 2);
        peer = commit_file(&peer, "a.txt", b"peer", "peer", 2);
        let err =
            import_bundle_state_core(&peer, &conflict, "sync", "bob", 3, "{}").unwrap_err();
        assert!(err.starts_with("merge conflict: a.txt"));
        let resolved_hash = sha256_hex(b"resolved");
        let resolution = format!("{{\"a.txt\":\"{resolved_hash}\"}}");
        let resolved: SyncResult = serde_json::from_str(
            &import_bundle_state_core(&peer, &conflict, "sync", "bob", 3, &resolution).unwrap(),
        )
        .unwrap();
        assert_eq!(resolved.report.status, "merged");
        assert_eq!(
            resolved.state.worktree["a.txt"],
            resolved_hash
        );
    }

    #[test]
    fn bundle_state_sync_fast_forwards_adds_branches_and_checks_identity() {
        let mut replica_a = repo();
        replica_a = commit_file(&replica_a, "a.txt", b"a1", "base", 1);
        let replica_b = replica_a.clone();
        replica_a = commit_file(&replica_a, "a.txt", b"a2", "a2", 2);
        replica_a = create_branch_core(&replica_a, "feature").unwrap();
        replica_a = checkout_core(&replica_a, "feature").unwrap();
        replica_a = commit_file(&replica_a, "f.txt", b"f1", "feature", 3);
        replica_a = checkout_core(&replica_a, "main").unwrap();

        let result: SyncResult = serde_json::from_str(
            &import_bundle_state_core(
                &replica_b,
                &replica_a,
                "sync merge",
                "bob",
                4,
                "{}",
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(result.report.status, "fast_forward");
        assert_eq!(result.report.fast_forwarded_branches, vec!["main".to_string()]);
        assert_eq!(result.report.added_branches, vec!["feature".to_string()]);
        assert_eq!(result.state.worktree["a.txt"], sha256_hex(b"a2"));
        assert!(result.state.worktree.get("f.txt").is_none());
        let feature_tip = result.state.branches["feature"].clone().unwrap();
        assert_eq!(
            result.state.commits[&feature_tip].tree["f.txt"],
            sha256_hex(b"f1")
        );

        let other = init_core("other", "repo-other").unwrap();
        let mismatch = import_bundle_state_core(&replica_a, &other, "sync", "bob", 5, "{}")
            .unwrap_err();
        assert!(mismatch.contains("repository id mismatch"));

        let dirty = record_worktree_core(&replica_b, "a.txt", &sha256_hex(b"dirty")).unwrap();
        let dirty_err = import_bundle_state_core(&dirty, &replica_a, "sync", "bob", 5, "{}")
            .unwrap_err();
        assert!(dirty_err.contains("uncommitted"));
    }

    #[test]
    fn sync_reports_diverged_non_head_branch_tip() {
        let mut replica_a = repo();
        replica_a = commit_file(&replica_a, "base.txt", b"base", "base", 1);
        let mut replica_b = replica_a.clone();
        replica_a = create_branch_core(&replica_a, "feature").unwrap();
        replica_a = checkout_core(&replica_a, "feature").unwrap();
        replica_a = commit_file(&replica_a, "f.txt", b"a-feature", "a feature", 2);
        replica_a = checkout_core(&replica_a, "main").unwrap();
        replica_b = create_branch_core(&replica_b, "feature").unwrap();
        replica_b = checkout_core(&replica_b, "feature").unwrap();
        replica_b = commit_file(&replica_b, "f.txt", b"b-feature", "b feature", 2);
        replica_b = checkout_core(&replica_b, "main").unwrap();

        let result: SyncResult = serde_json::from_str(
            &import_bundle_state_core(
                &replica_b,
                &replica_a,
                "sync merge",
                "bob",
                3,
                "{}",
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(result.report.status, "up_to_date");
        assert_eq!(result.report.diverged_branches.len(), 1);
        let diverged = &result.report.diverged_branches[0];
        assert_eq!(diverged.name, "feature");
        assert_eq!(
            diverged.local_tip,
            RepoState::parse(&replica_b).unwrap().branches["feature"]
                .clone()
                .unwrap()
        );
        assert_eq!(
            diverged.remote_tip,
            RepoState::parse(&replica_a).unwrap().branches["feature"]
                .clone()
                .unwrap()
        );

        let mut synced = serde_json::to_string(&result.state).unwrap();
        synced = checkout_core(&synced, "feature").unwrap();
        let conflict_err =
            merge_core(&synced, &diverged.remote_tip, "merge feature", "bob", 4, "{}").unwrap_err();
        assert!(conflict_err.starts_with("merge conflict: f.txt"));
        let resolved_hash = sha256_hex(b"resolved-feature");
        let resolutions = format!("{{\"f.txt\":\"{resolved_hash}\"}}");
        let merged = merge_core(
            &synced,
            &diverged.remote_tip,
            "merge feature",
            "bob",
            4,
            &resolutions,
        )
        .unwrap();
        assert_eq!(
            show_path_core(&merged, "HEAD", "f.txt").unwrap(),
            resolved_hash
        );
    }
}
