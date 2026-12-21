//! Deterministic three-way conflict classification. Lore remains the owner of
//! repository objects; this crate only compares supplied entry snapshots.
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Entry {
    File { hash: String, bytes: Vec<u8> },
    Deleted,
    Symlink(String),
    Directory,
    AssetGroup { members: Vec<AssetMember> },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetMember {
    pub name: String,
    pub hash: String,
    pub bytes: Vec<u8>,
}

impl Entry {
    pub fn is_deleted(&self) -> bool {
        matches!(self, Entry::Deleted)
    }
    pub fn is_binary(&self) -> bool {
        match self {
            Entry::File { bytes, .. } => is_binary(bytes),
            Entry::AssetGroup { members } => members.iter().any(|m| is_binary(&m.bytes)),
            _ => false,
        }
    }
    pub fn hash(&self) -> Option<&str> {
        match self {
            Entry::File { hash, .. } => Some(hash),
            Entry::AssetGroup { members } => members.first().map(|m| m.hash.as_str()),
            _ => None,
        }
    }
}

pub fn is_binary(bytes: &[u8]) -> bool {
    bytes.contains(&0) || std::str::from_utf8(bytes).is_err()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConflictKind {
    Content,
    DeleteModify,
    PathCollision,
    Link,
    AssetGroup,
}

impl ConflictKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            ConflictKind::Content => "content",
            ConflictKind::DeleteModify => "delete_modify",
            ConflictKind::PathCollision => "path_collision",
            ConflictKind::Link => "link",
            ConflictKind::AssetGroup => "asset_group",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conflict {
    pub path: String,
    pub kind: ConflictKind,
    pub base: Entry,
    pub ours: Entry,
    pub theirs: Entry,
    pub binary: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RevisionTree {
    pub revision_id: String,
    pub entries: BTreeMap<String, Entry>,
}

impl RevisionTree {
    pub fn new(revision_id: &str, entries: BTreeMap<String, Entry>) -> Self {
        Self {
            revision_id: revision_id.to_string(),
            entries,
        }
    }
}

/// Compare base/ours/theirs and return only paths whose three-way state cannot
/// be resolved by simple fast-forward or one-sided change.
pub fn classify(base: &RevisionTree, ours: &RevisionTree, theirs: &RevisionTree) -> Vec<Conflict> {
    let mut paths = BTreeSet::new();
    paths.extend(base.entries.keys().cloned());
    paths.extend(ours.entries.keys().cloned());
    paths.extend(theirs.entries.keys().cloned());
    let mut out = Vec::new();
    for path in paths {
        let b = base.entries.get(&path).cloned().unwrap_or(Entry::Deleted);
        let o = ours.entries.get(&path).cloned().unwrap_or(Entry::Deleted);
        let t = theirs.entries.get(&path).cloned().unwrap_or(Entry::Deleted);
        if o == t || o == b {
            continue;
        }
        if t == b {
            continue;
        }
        let kind = classify_kind(&b, &o, &t);
        let binary = o.is_binary()
            || t.is_binary()
            || matches!(o, Entry::AssetGroup { .. })
            || matches!(t, Entry::AssetGroup { .. });
        out.push(Conflict {
            path,
            kind,
            base: b,
            ours: o,
            theirs: t,
            binary,
        });
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out
}

fn classify_kind(base: &Entry, ours: &Entry, theirs: &Entry) -> ConflictKind {
    if matches!(ours, Entry::AssetGroup { .. }) || matches!(theirs, Entry::AssetGroup { .. }) {
        return ConflictKind::AssetGroup;
    }
    if (ours.is_deleted() && !theirs.is_deleted()) || (theirs.is_deleted() && !ours.is_deleted()) {
        return ConflictKind::DeleteModify;
    }
    if matches!(ours, Entry::Symlink(_)) || matches!(theirs, Entry::Symlink(_)) {
        if matches!(ours, Entry::Symlink(_)) && matches!(theirs, Entry::Symlink(_)) {
            return ConflictKind::Link;
        }
        return ConflictKind::PathCollision;
    }
    if matches!(ours, Entry::Directory) != matches!(theirs, Entry::Directory) {
        return ConflictKind::PathCollision;
    }
    let _ = base;
    ConflictKind::Content
}

/// Deterministic full-version candidates. Binary and asset-group entries never
/// synthesize a partial merge: each candidate copies one complete side.
pub fn full_version_candidates(
    conflict: &Conflict,
    ours_rev: &str,
    theirs_rev: &str,
) -> Vec<(String, String, Entry)> {
    vec![
        (
            "ours_whole".to_string(),
            ours_rev.to_string(),
            conflict.ours.clone(),
        ),
        (
            "theirs_whole".to_string(),
            theirs_rev.to_string(),
            conflict.theirs.clone(),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    fn tree(id: &str, entries: &[(&str, Entry)]) -> RevisionTree {
        RevisionTree::new(
            id,
            entries
                .iter()
                .map(|(k, v)| (k.to_string(), v.clone()))
                .collect(),
        )
    }
    #[test]
    fn classifies_content_delete_binary_and_path_collision() {
        let base = tree(
            "b",
            &[
                (
                    "a",
                    Entry::File {
                        hash: "1".into(),
                        bytes: vec![b'a'],
                    },
                ),
                (
                    "bin",
                    Entry::File {
                        hash: "b".into(),
                        bytes: vec![0, 1],
                    },
                ),
            ],
        );
        let ours = tree(
            "o",
            &[
                (
                    "a",
                    Entry::File {
                        hash: "2".into(),
                        bytes: vec![b'c'],
                    },
                ),
                (
                    "bin",
                    Entry::File {
                        hash: "x".into(),
                        bytes: vec![0, 2],
                    },
                ),
            ],
        );
        let theirs = tree(
            "t",
            &[
                (
                    "a",
                    Entry::File {
                        hash: "3".into(),
                        bytes: vec![b'd'],
                    },
                ),
                (
                    "bin",
                    Entry::File {
                        hash: "y".into(),
                        bytes: vec![0, 3],
                    },
                ),
            ],
        );
        let cs = classify(&base, &ours, &theirs);
        assert_eq!(cs.len(), 2);
        assert!(cs.iter().all(|c| c.kind == ConflictKind::Content));
        assert!(cs.iter().find(|c| c.path == "bin").unwrap().binary);
        let _ = full_version_candidates(&cs[0], "o", "t");
        assert_eq!(
            classify_kind(
                &Entry::File {
                    hash: "1".into(),
                    bytes: vec![1]
                },
                &Entry::Symlink("x".into()),
                &Entry::Directory
            ),
            ConflictKind::PathCollision
        );
        assert_eq!(
            classify_kind(
                &Entry::Deleted,
                &Entry::Deleted,
                &Entry::File {
                    hash: "1".into(),
                    bytes: vec![1]
                }
            ),
            ConflictKind::DeleteModify
        );
    }
}
