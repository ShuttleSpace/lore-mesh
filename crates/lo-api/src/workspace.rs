//! Workspace index: normalized path entries, incremental watcher refresh with
//! dropped-event fallback, persisted cache and commit-race detection.

use std::collections::BTreeMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use lo_host::{Capability, Host};

use crate::{ApiError, ErrorCategory, LocalVcs};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKind {
    File,
    Symlink,
    Special,
}

impl FileKind {
    pub fn as_str(self) -> &'static str {
        match self {
            FileKind::File => "file",
            FileKind::Symlink => "symlink",
            FileKind::Special => "special",
        }
    }
    fn parse(s: &str) -> Option<Self> {
        match s {
            "file" => Some(FileKind::File),
            "symlink" => Some(FileKind::Symlink),
            "special" => Some(FileKind::Special),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexEntry {
    pub path: String,
    pub kind: FileKind,
    pub size: u64,
    pub modified_ns: u128,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PathIssueKind {
    CaseCollision,
    Symlink,
    SpecialFile,
    InvalidUtf8,
    DuplicatePath,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PathIssue {
    pub path: String,
    pub kind: PathIssueKind,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanReport {
    pub generation: u64,
    pub entries: Vec<IndexEntry>,
    pub issues: Vec<PathIssue>,
    pub full_scan: bool,
    pub persisted: bool,
    pub storage_degraded: bool,
    pub rebuilt: bool,
}

#[derive(Clone)]
pub struct WorkspaceIndex {
    root: PathBuf,
    entries: BTreeMap<String, IndexEntry>,
    issues: Vec<PathIssue>,
    generation: u64,
    cache_path: Option<PathBuf>,
    host: Option<Arc<dyn Host>>,
}

impl WorkspaceIndex {
    pub fn new(root: impl AsRef<Path>) -> Self {
        Self {
            root: root.as_ref().to_path_buf(),
            entries: BTreeMap::new(),
            issues: Vec::new(),
            generation: 0,
            cache_path: None,
            host: None,
        }
    }

    pub fn new_persistent(root: impl AsRef<Path>, cache_path: impl AsRef<Path>) -> Self {
        let mut s = Self::new(root);
        s.cache_path = Some(cache_path.as_ref().to_path_buf());
        s
    }

    pub fn with_host(mut self, host: Arc<dyn Host>) -> Self {
        self.host = Some(host);
        self
    }
    pub fn root(&self) -> &Path {
        &self.root
    }
    pub fn generation(&self) -> u64 {
        self.generation
    }
    pub fn len(&self) -> usize {
        self.entries.len()
    }
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
    pub fn entries(&self) -> Vec<IndexEntry> {
        self.entries.values().cloned().collect()
    }
    pub fn issues(&self) -> &[PathIssue] {
        &self.issues
    }

    fn storage_available(&self) -> bool {
        match &self.host {
            Some(h) => {
                h.capabilities().supports(Capability::Storage)
                    && h.capabilities().supports(Capability::File)
            }
            None => true,
        }
    }

    /// Explicit full rebuild. Always replaces stale/deleted entries.
    pub fn scan_full(&mut self) -> Result<ScanReport, ApiError> {
        if !self.root.is_dir() {
            return Err(ApiError::new(
                "WORKSPACE_NOT_FOUND",
                ErrorCategory::NotFound,
                format!("workspace not found: {}", self.root.display()),
            ));
        }
        let mut entries = BTreeMap::new();
        let mut issues = Vec::new();
        let mut case_seen: BTreeMap<String, String> = BTreeMap::new();
        self.walk(&self.root, "", &mut entries, &mut issues, &mut case_seen)?;
        self.entries = entries;
        self.issues = issues;
        self.generation += 1;
        let persisted = self.persist();
        Ok(self.report(true, self.generation, persisted, false))
    }

    fn walk(
        &self,
        dir: &Path,
        prefix: &str,
        entries: &mut BTreeMap<String, IndexEntry>,
        issues: &mut Vec<PathIssue>,
        case_seen: &mut BTreeMap<String, String>,
    ) -> Result<(), ApiError> {
        let rd = fs::read_dir(dir).map_err(|e| {
            ApiError::new(
                "WORKSPACE_SCAN_FAILED",
                ErrorCategory::Unavailable,
                format!("read_dir {}: {e}", dir.display()),
            )
        })?;
        let mut children: Vec<_> = rd.collect::<Result<Vec<_>, _>>().map_err(|e| {
            ApiError::new(
                "WORKSPACE_SCAN_FAILED",
                ErrorCategory::Unavailable,
                e.to_string(),
            )
        })?;
        children.sort_by_key(|e| e.file_name());
        for child in children {
            let os_name = child.file_name();
            let name = match os_name.to_str() {
                Some(s) => s,
                None => {
                    issues.push(PathIssue {
                        path: format!("{prefix}{}", os_name.to_string_lossy()),
                        kind: PathIssueKind::InvalidUtf8,
                        message: "non-UTF-8 path is not representable".into(),
                    });
                    continue;
                }
            };
            if name == ".lo" || name == ".lore" || name == ".git" {
                continue;
            }
            let rel = if prefix.is_empty() {
                name.to_string()
            } else {
                format!("{prefix}/{name}")
            };
            if rel.contains('\\')
                || rel
                    .split('/')
                    .any(|c| c == ".." || c == "." || c.is_empty())
            {
                issues.push(PathIssue {
                    path: rel,
                    kind: PathIssueKind::InvalidUtf8,
                    message: "unsafe normalized path".into(),
                });
                continue;
            }
            let folded = rel.to_lowercase();
            if let Some(prev) = case_seen.get(&folded) {
                if prev != &rel {
                    issues.push(PathIssue {
                        path: rel.clone(),
                        kind: PathIssueKind::CaseCollision,
                        message: format!("case-insensitive collision with {prev}"),
                    });
                }
            } else {
                case_seen.insert(folded, rel.clone());
            }
            let abs = child.path();
            let meta = match fs::symlink_metadata(&abs) {
                Ok(m) => m,
                Err(e) => {
                    issues.push(PathIssue {
                        path: rel,
                        kind: PathIssueKind::SpecialFile,
                        message: format!("metadata unavailable: {e}"),
                    });
                    continue;
                }
            };
            let ft = meta.file_type();
            if ft.is_symlink() {
                let target = fs::read_link(&abs)
                    .map(|p| p.display().to_string())
                    .unwrap_or_default();
                issues.push(PathIssue {
                    path: rel.clone(),
                    kind: PathIssueKind::Symlink,
                    message: format!("symlink (not followed): {target}"),
                });
                let modified_ns = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_nanos())
                    .unwrap_or(0);
                entries.insert(
                    rel.clone(),
                    IndexEntry {
                        path: rel,
                        kind: FileKind::Symlink,
                        size: meta.len(),
                        modified_ns,
                    },
                );
            } else if ft.is_dir() {
                self.walk(&abs, &rel, entries, issues, case_seen)?;
            } else if ft.is_file() {
                let modified_ns = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_nanos())
                    .unwrap_or(0);
                entries.insert(
                    rel.clone(),
                    IndexEntry {
                        path: rel,
                        kind: FileKind::File,
                        size: meta.len(),
                        modified_ns,
                    },
                );
            } else {
                issues.push(PathIssue {
                    path: rel.clone(),
                    kind: PathIssueKind::SpecialFile,
                    message: "special file (fifo/socket/device) is not indexed".into(),
                });
                entries.insert(
                    rel.clone(),
                    IndexEntry {
                        path: rel,
                        kind: FileKind::Special,
                        size: 0,
                        modified_ns: 0,
                    },
                );
            }
        }
        Ok(())
    }

    /// Apply watcher events. `overflow` means events may have been dropped and
    /// forces an explicit full rescan so the index cannot stay stale.
    pub fn apply_watcher_events(
        &mut self,
        changed: &[String],
        overflow: bool,
    ) -> Result<ScanReport, ApiError> {
        if overflow {
            let mut report = self.scan_full()?;
            report.rebuilt = true;
            report.full_scan = true;
            return Ok(report);
        }
        if changed.is_empty() {
            let persisted = self.persist_if_needed();
            return Ok(self.report(false, self.generation, persisted, false));
        }
        for raw in changed {
            let rel = normalize_rel(raw)?;
            if rel.is_empty() {
                let mut r = self.scan_full()?;
                r.rebuilt = true;
                return Ok(r);
            }
            let abs = self.root.join(&rel);
            match fs::symlink_metadata(&abs) {
                Ok(meta) if meta.file_type().is_dir() => {
                    // Directory added/changed: update all descendants deterministically.
                    self.remove_prefix(&format!("{rel}/"));
                    self.remove_prefix(&rel);
                    let mut entries = BTreeMap::new();
                    let mut issues = Vec::new();
                    let mut case_seen = BTreeMap::new();
                    self.walk(&abs, &rel, &mut entries, &mut issues, &mut case_seen)?;
                    for (k, v) in entries {
                        self.entries.insert(k, v);
                    }
                    self.issues
                        .retain(|i| i.path != rel && !i.path.starts_with(&format!("{rel}/")));
                    self.issues.extend(issues);
                }
                Ok(meta) => {
                    let modified_ns = meta
                        .modified()
                        .ok()
                        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                        .map(|d| d.as_nanos())
                        .unwrap_or(0);
                    let kind = if meta.file_type().is_symlink() {
                        FileKind::Symlink
                    } else if meta.file_type().is_file() {
                        FileKind::File
                    } else {
                        FileKind::Special
                    };
                    self.entries.insert(
                        rel.clone(),
                        IndexEntry {
                            path: rel.clone(),
                            kind,
                            size: meta.len(),
                            modified_ns,
                        },
                    );
                    self.issues.retain(|i| i.path != rel);
                    if kind == FileKind::Symlink {
                        self.issues.push(PathIssue {
                            path: rel.clone(),
                            kind: PathIssueKind::Symlink,
                            message: "symlink (not followed)".into(),
                        });
                    } else if kind == FileKind::Special {
                        self.issues.push(PathIssue {
                            path: rel.clone(),
                            kind: PathIssueKind::SpecialFile,
                            message: "special file (fifo/socket/device) is not indexed".into(),
                        });
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    self.remove_prefix(&format!("{rel}/"));
                    self.entries.remove(&rel);
                    self.issues
                        .retain(|i| i.path != rel && !i.path.starts_with(&format!("{rel}/")));
                }
                Err(e) => {
                    return Err(ApiError::new(
                        "WORKSPACE_EVENT_FAILED",
                        ErrorCategory::Unavailable,
                        format!("stat {rel}: {e}"),
                    ));
                }
            }
        }
        self.dedupe_case_collisions();
        self.generation += 1;
        let persisted = self.persist_if_needed();
        Ok(self.report(false, self.generation, persisted, false))
    }

    fn remove_prefix(&mut self, prefix: &str) {
        let keys: Vec<String> = self
            .entries
            .keys()
            .filter(|k| k.starts_with(prefix))
            .cloned()
            .collect();
        for k in keys {
            self.entries.remove(&k);
        }
    }

    fn dedupe_case_collisions(&mut self) {
        let mut folded: BTreeMap<String, String> = BTreeMap::new();
        let mut new_issues = Vec::new();
        for p in self.entries.keys() {
            let f = p.to_lowercase();
            if let Some(prev) = folded.get(&f) {
                new_issues.push(PathIssue {
                    path: p.clone(),
                    kind: PathIssueKind::CaseCollision,
                    message: format!("case-insensitive collision with {prev}"),
                });
            } else {
                folded.insert(f, p.clone());
            }
        }
        for issue in new_issues {
            if !self
                .issues
                .iter()
                .any(|i| i.path == issue.path && i.kind == issue.kind)
            {
                self.issues.push(issue);
            }
        }
    }

    /// Load persisted index; corrupted/missing cache triggers a full rebuild.
    pub fn load_or_scan(&mut self, force_full: bool) -> Result<ScanReport, ApiError> {
        if force_full || !self.storage_available() {
            let mut r = self.scan_full()?;
            r.storage_degraded = !self.storage_available();
            return Ok(r);
        }
        if let Some(path) = &self.cache_path {
            if path.is_file() {
                match self.load_cache(path) {
                    Ok((gen, entries, issues)) => {
                        self.entries = entries;
                        self.issues = issues;
                        self.generation = gen;
                        return Ok(self.report(false, gen, false, false));
                    }
                    Err(_) => {
                        let mut r = self.scan_full()?;
                        r.rebuilt = true;
                        return Ok(r);
                    }
                }
            } else {
                let mut r = self.scan_full()?;
                r.rebuilt = true;
                return Ok(r);
            }
        }
        self.scan_full()
    }

    fn persist_if_needed(&self) -> bool {
        if self.cache_path.is_some() {
            self.persist()
        } else {
            false
        }
    }

    fn persist(&self) -> bool {
        let Some(path) = &self.cache_path else {
            return false;
        };
        if !self.storage_available() {
            return false;
        }
        let parent = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("."));
        if fs::create_dir_all(parent).is_err() {
            return false;
        }
        let mut out = String::from("LO_INDEX_V1\n");
        out.push_str(&format!("generation\t{}\n", self.generation));
        for e in self.entries.values() {
            out.push_str(&format!(
                "entry\t{}\t{}\t{}\t{}\n",
                e.kind.as_str(),
                e.size,
                e.modified_ns,
                escape_tsv(&e.path)
            ));
        }
        for i in &self.issues {
            out.push_str(&format!(
                "issue\t{:?}\t{}\t{}\n",
                i.kind,
                escape_tsv(&i.path),
                escape_tsv(&i.message)
            ));
        }
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("index");
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let mut tmp = None;
        for attempt in 0..8u32 {
            let candidate = parent.join(format!(
                ".{name}.tmp-{}-{nanos}-{attempt}",
                std::process::id()
            ));
            match OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&candidate)
            {
                Ok(mut f) => {
                    tmp = Some((candidate, f));
                    break;
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(_) => return false,
            }
        }
        let Some((tmp, mut f)) = tmp else {
            return false;
        };
        let result = (|| -> std::io::Result<()> {
            f.write_all(out.as_bytes())?;
            f.sync_all()?;
            drop(f);
            fs::rename(&tmp, path)?;
            #[cfg(unix)]
            {
                fs::File::open(parent)?.sync_all()?;
            }
            Ok(())
        })();
        if result.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        result.is_ok()
    }

    fn load_cache(
        &self,
        path: &Path,
    ) -> Result<(u64, BTreeMap<String, IndexEntry>, Vec<PathIssue>), ()> {
        let text = fs::read_to_string(path).map_err(|_| ())?;
        let mut lines = text.lines();
        if lines.next() != Some("LO_INDEX_V1") {
            return Err(());
        }
        let gen_line = lines.next().ok_or(())?;
        let gen_parts: Vec<&str> = gen_line.split('\t').collect();
        if gen_parts.len() != 2 || gen_parts[0] != "generation" {
            return Err(());
        }
        let generation: u64 = gen_parts[1].parse().map_err(|_| ())?;
        let mut entries = BTreeMap::new();
        let mut issues = Vec::new();
        for line in lines {
            let parts: Vec<&str> = line.split('\t').collect();
            match parts.first().copied() {
                Some("entry") if parts.len() == 5 => {
                    let kind = FileKind::parse(parts[1]).ok_or(())?;
                    let size: u64 = parts[2].parse().map_err(|_| ())?;
                    let modified_ns: u128 = parts[3].parse().map_err(|_| ())?;
                    let p = unescape_tsv(parts[4]);
                    entries.insert(
                        p.clone(),
                        IndexEntry {
                            path: p,
                            kind,
                            size,
                            modified_ns,
                        },
                    );
                }
                Some("issue") if parts.len() == 4 => {
                    let kind = match unescape_tsv(parts[1]).as_str() {
                        "CaseCollision" => PathIssueKind::CaseCollision,
                        "Symlink" => PathIssueKind::Symlink,
                        "SpecialFile" => PathIssueKind::SpecialFile,
                        "InvalidUtf8" => PathIssueKind::InvalidUtf8,
                        "DuplicatePath" => PathIssueKind::DuplicatePath,
                        _ => return Err(()),
                    };
                    issues.push(PathIssue {
                        path: unescape_tsv(parts[2]),
                        kind,
                        message: unescape_tsv(parts[3]),
                    });
                }
                _ => return Err(()),
            }
        }
        Ok((generation, entries, issues))
    }

    fn report(
        &self,
        full_scan: bool,
        generation: u64,
        persisted: bool,
        rebuilt: bool,
    ) -> ScanReport {
        ScanReport {
            generation,
            entries: self.entries.values().cloned().collect(),
            issues: self.issues.clone(),
            full_scan,
            persisted,
            storage_degraded: !self.storage_available(),
            rebuilt,
        }
    }

    /// Guarded commit: snapshot, stage all indexed files, re-snapshot to detect
    /// workspace changes before creating the revision. Aborts on any race.
    pub fn commit_guarded(
        &mut self,
        vcs: &LocalVcs,
        message: &str,
    ) -> Result<crate::vcs::VcsResult, ApiError> {
        self.commit_guarded_with_hook(vcs, message, &mut || Ok(()))
    }

    fn commit_guarded_with_hook(
        &mut self,
        vcs: &LocalVcs,
        message: &str,
        hook: &mut dyn FnMut() -> Result<(), ApiError>,
    ) -> Result<crate::vcs::VcsResult, ApiError> {
        self.scan_full()?;
        let before: Vec<IndexEntry> = self.entries.values().cloned().collect();
        let files: Vec<String> = before
            .iter()
            .filter(|e| e.kind == FileKind::File)
            .map(|e| e.path.clone())
            .collect();
        if files.is_empty() {
            return Err(ApiError::new(
                "NOTHING_TO_COMMIT",
                ErrorCategory::Validation,
                "no indexed files to stage",
            ));
        }
        vcs.stage(&self.root, &files)?;
        hook()?;
        self.scan_full()?;
        let after: Vec<IndexEntry> = self.entries.values().cloned().collect();
        if before != after {
            return Err(ApiError::new(
                "WORKSPACE_CHANGED_DURING_COMMIT",
                ErrorCategory::Conflict,
                "workspace changed while staging; revision not created",
            ));
        }
        let result = vcs.commit(&self.root, message, None)?;
        Ok(result)
    }
}

fn normalize_rel(raw: &str) -> Result<String, ApiError> {
    let normalized = raw.replace('\\', "/");
    let mut parts = Vec::new();
    for seg in normalized.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            return Err(ApiError::new(
                "INVALID_PATH",
                ErrorCategory::Validation,
                format!("path escapes workspace: {raw}"),
            ));
        }
        parts.push(seg);
    }
    Ok(parts.join("/"))
}

fn escape_tsv(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('\t', "\\t")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
}
fn unescape_tsv(s: &str) -> String {
    let mut out = String::new();
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('t') => out.push('\t'),
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use lo_lore_adapter::MockLoreAdapter;
    use std::sync::atomic::{AtomicBool, Ordering};

    fn temp_ws(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("lo-ws-test-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn no_storage_host() -> Arc<dyn Host> {
        struct NoStorage {
            caps: lo_host::HostCapabilities,
        }
        impl Host for NoStorage {
            fn capabilities(&self) -> &lo_host::HostCapabilities {
                &self.caps
            }
            fn open_uri(&self, _uri: &str) -> Result<lo_host::ResourceHandle, lo_host::HostError> {
                Err(lo_host::HostError::new("UNAVAILABLE", "no uri"))
            }
        }
        Arc::new(NoStorage {
            caps: lo_host::HostCapabilities::default()
                .with(Capability::Storage, lo_host::CapabilityLevel::Unavailable),
        })
    }

    #[test]
    fn full_scan_normalizes_paths_and_reports_issues() {
        let ws = temp_ws("scan");
        fs::create_dir_all(ws.join("sub")).unwrap();
        fs::write(ws.join("sub/good.txt"), "ok").unwrap();
        let cache = ws.join(".lo/workspace-index.txt");
        let mut idx = WorkspaceIndex::new_persistent(&ws, &cache);
        let report = idx.scan_full().unwrap();
        assert!(report.entries.iter().any(|e| e.path == "sub/good.txt"));
        assert!(report.persisted);
        assert!(!report.issues.iter().any(|i| i.path == "sub/good.txt"));

        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(ws.join("sub/good.txt"), ws.join("link.txt")).unwrap();
            let r = idx.scan_full().unwrap();
            assert!(r
                .issues
                .iter()
                .any(|i| i.path == "link.txt" && i.kind == PathIssueKind::Symlink));
            assert!(r
                .entries
                .iter()
                .any(|e| e.path == "link.txt" && e.kind == FileKind::Symlink));
            let _ = std::process::Command::new("mkfifo")
                .arg(ws.join("pipe"))
                .status();
            if ws.join("pipe").exists() {
                let r = idx.scan_full().unwrap();
                assert!(r
                    .issues
                    .iter()
                    .any(|i| i.path == "pipe" && i.kind == PathIssueKind::SpecialFile));
            }
        }
    }

    #[test]
    fn case_collision_detected_and_incremental_dropped_event_rebuild() {
        let ws = temp_ws("case");
        fs::write(ws.join("Readme.md"), "A").unwrap();
        fs::write(ws.join("readme.md"), "B").unwrap();
        let cache = ws.join(".lo/index.txt");
        let mut idx = WorkspaceIndex::new_persistent(&ws, &cache);
        let r = idx.scan_full().unwrap();
        // Case-insensitive filesystems (e.g. default macOS APFS) cannot hold both names;
        // exercise collision detection directly with synthetic entries there.
        if !r
            .issues
            .iter()
            .any(|i| i.kind == PathIssueKind::CaseCollision)
        {
            idx.entries.insert(
                "Readme.md".into(),
                IndexEntry {
                    path: "Readme.md".into(),
                    kind: FileKind::File,
                    size: 1,
                    modified_ns: 1,
                },
            );
            idx.entries.insert(
                "readme.md".into(),
                IndexEntry {
                    path: "readme.md".into(),
                    kind: FileKind::File,
                    size: 1,
                    modified_ns: 1,
                },
            );
            idx.dedupe_case_collisions();
            assert!(idx
                .issues
                .iter()
                .any(|i| i.kind == PathIssueKind::CaseCollision));
        }
        assert!(idx
            .issues
            .iter()
            .any(|i| i.kind == PathIssueKind::CaseCollision));
        let gen_before = idx.generation();
        let r = idx.apply_watcher_events(&[], false).unwrap();
        assert_eq!(r.generation, gen_before);
        fs::write(ws.join("added.txt"), "new").unwrap();
        let r = idx
            .apply_watcher_events(&["added.txt".into()], false)
            .unwrap();
        assert!(r.entries.iter().any(|e| e.path == "added.txt"));
        // dropped events: stale entry must disappear only via full rebuild
        fs::remove_file(ws.join("added.txt")).unwrap();
        let r = idx.apply_watcher_events(&[], true).unwrap();
        assert!(r.rebuilt && r.full_scan);
        assert!(!r.entries.iter().any(|e| e.path == "added.txt"));
        // corrupt cache triggers rebuild
        fs::write(&cache, "garbage").unwrap();
        let mut idx2 = WorkspaceIndex::new_persistent(&ws, &cache);
        let r = idx2.load_or_scan(false).unwrap();
        assert!(r.rebuilt);
        assert!(r.entries.iter().any(|e| e.path == "Readme.md"));
    }

    #[test]
    fn persistence_load_and_storage_degradation() {
        let ws = temp_ws("persist");
        fs::write(ws.join("a.txt"), "a").unwrap();
        let cache = ws.join("cache/index.txt");
        let mut idx = WorkspaceIndex::new_persistent(&ws, &cache);
        idx.scan_full().unwrap();
        fs::write(ws.join("b.txt"), "b").unwrap();
        let r = idx.load_or_scan(false).unwrap();
        assert!(!r.full_scan);
        assert!(!r.entries.iter().any(|e| e.path == "b.txt"));
        let r = idx.load_or_scan(true).unwrap();
        assert!(r.entries.iter().any(|e| e.path == "b.txt"));
        let mut degraded = WorkspaceIndex::new_persistent(&ws, &ws.join("degraded.idx"))
            .with_host(no_storage_host());
        let r = degraded.scan_full().unwrap();
        assert!(r.storage_degraded);
        assert!(!r.persisted);
        assert!(r.entries.iter().any(|e| e.path == "a.txt"));
    }

    #[test]
    fn commit_race_aborts_and_guarded_commit_creates_revision() {
        let ws = temp_ws("commit");
        fs::write(ws.join("a.txt"), "a").unwrap();
        let vcs = LocalVcs::new(Arc::new(MockLoreAdapter::new()));
        let mut idx = WorkspaceIndex::new(&ws);
        let mut changed = false;
        let err = idx
            .commit_guarded_with_hook(&vcs, "msg", &mut || {
                fs::write(ws.join("a.txt"), "changed").unwrap();
                changed = true;
                let _ = changed;
                Ok(())
            })
            .unwrap_err();
        assert_eq!(err.code, "WORKSPACE_CHANGED_DURING_COMMIT");
        assert_eq!(err.category, ErrorCategory::Conflict);
        // establish baseline for retry
        let _ = idx.scan_full().unwrap();
        let out = idx
            .commit_guarded_with_hook(&vcs, "msg", &mut || Ok(()))
            .unwrap();
        assert!(out.stdout.starts_with("rev-"));
        let mut idx2 = WorkspaceIndex::new(&ws);
        let out = idx2.commit_guarded(&vcs, "second").unwrap();
        assert!(out.stdout.starts_with("rev-"));
        let _flag = AtomicBool::new(false);
        let _ = _flag.load(Ordering::SeqCst);
    }

    #[test]
    fn persisted_cache_uses_unique_temp_and_cleans_on_failure() {
        let ws = temp_ws("persist-tmp");
        let cache = ws.join(".lo/workspace-index.txt");
        let mut idx = WorkspaceIndex::new_persistent(&ws, &cache);
        fs::write(ws.join("a.txt"), "a").unwrap();
        let report = idx.scan_full().unwrap();
        assert!(report.persisted);
        assert!(cache.is_file());
        let leftovers = || {
            fs::read_dir(ws.join(".lo"))
                .unwrap()
                .filter_map(Result::ok)
                .filter(|e| e.file_name().to_string_lossy().contains(".tmp-"))
                .count()
        };
        assert_eq!(leftovers(), 0);
        let blocked = ws.join("blocked.idx");
        fs::create_dir(&blocked).unwrap();
        let mut bad = WorkspaceIndex::new_persistent(&ws, &blocked);
        assert!(!bad.scan_full().unwrap().persisted);
        assert!(blocked.is_dir());
        let _ = fs::remove_dir_all(&ws);
    }
}
