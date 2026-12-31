use crate::error::ObjectStoreError;
use crate::peer::validate_segment;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const REPO_INDEX_SCHEMA_VERSION: u32 = 1;
pub const INDEX_LEASE_SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RepoIndexEntry {
    pub name: String,
    pub key: String,
    pub size: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub content_sha256: Option<String>,
    pub updated_at_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RepoIndex {
    pub schema_version: u32,
    pub repo_id: String,
    pub revision: u64,
    pub updated_at_ms: u64,
    #[serde(default)]
    pub replicas: BTreeMap<String, RepoIndexEntry>,
}

impl RepoIndex {
    pub fn empty(repo_id: impl Into<String>, now_ms: u64) -> Self {
        Self {
            schema_version: REPO_INDEX_SCHEMA_VERSION,
            repo_id: repo_id.into(),
            revision: 0,
            updated_at_ms: now_ms,
            replicas: BTreeMap::new(),
        }
    }

    pub fn validate(&self, expected_repo: &str) -> Result<(), ObjectStoreError> {
        if self.schema_version != REPO_INDEX_SCHEMA_VERSION {
            return Err(ObjectStoreError::InvalidConfig(format!(
                "unsupported repository index schema {}",
                self.schema_version
            )));
        }
        if self.repo_id != expected_repo {
            return Err(ObjectStoreError::InvalidConfig(format!(
                "repository index belongs to {}, not {expected_repo}",
                self.repo_id
            )));
        }
        for (replica, entry) in &self.replicas {
            validate_segment(replica, "replica")?;
            validate_segment(&entry.name, "bundle name")?;
            if entry.key.trim().is_empty() || entry.key.contains("..") {
                return Err(ObjectStoreError::InvalidConfig(
                    "repository index contains an invalid bundle key".to_string(),
                ));
            }
            if let Some(hash) = &entry.content_sha256 {
                if hash.len() != 64 || !hash.bytes().all(|b| b.is_ascii_hexdigit()) {
                    return Err(ObjectStoreError::InvalidConfig(
                        "repository index contains an invalid content hash".to_string(),
                    ));
                }
            }
        }
        Ok(())
    }

    pub fn to_json(&self) -> Result<Vec<u8>, ObjectStoreError> {
        serde_json::to_vec(self)
            .map_err(|error| ObjectStoreError::InvalidConfig(format!("encode index: {error}")))
    }

    pub fn from_slice(bytes: &[u8], expected_repo: &str) -> Result<Self, ObjectStoreError> {
        let index: Self = serde_json::from_slice(bytes).map_err(|error| {
            ObjectStoreError::InvalidConfig(format!("decode repository index: {error}"))
        })?;
        index.validate(expected_repo)?;
        Ok(index)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct IndexLease {
    pub schema_version: u32,
    pub repo_id: String,
    pub owner: String,
    pub fencing_token: u64,
    pub acquired_at_ms: u64,
    pub expires_at_ms: u64,
    #[serde(default)]
    pub released: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexLeaseHandle {
    pub lease: IndexLease,
    pub etag: String,
}

impl IndexLease {
    pub fn is_active(&self, now_ms: u64) -> bool {
        !self.released && self.expires_at_ms > now_ms
    }

    pub fn validate(&self, expected_repo: &str) -> Result<(), ObjectStoreError> {
        if self.schema_version != INDEX_LEASE_SCHEMA_VERSION {
            return Err(ObjectStoreError::InvalidConfig(format!(
                "unsupported index lease schema {}",
                self.schema_version
            )));
        }
        if self.repo_id != expected_repo {
            return Err(ObjectStoreError::InvalidConfig(format!(
                "index lease belongs to {}, not {expected_repo}",
                self.repo_id
            )));
        }
        validate_segment(&self.owner, "replica")?;
        if self.fencing_token == 0 {
            return Err(ObjectStoreError::InvalidConfig(
                "index lease fencing token must be positive".to_string(),
            ));
        }
        if self.expires_at_ms <= self.acquired_at_ms && !self.released {
            return Err(ObjectStoreError::InvalidConfig(
                "index lease expiry must be after acquisition".to_string(),
            ));
        }
        Ok(())
    }

    pub fn to_json(&self) -> Result<Vec<u8>, ObjectStoreError> {
        serde_json::to_vec(self)
            .map_err(|error| ObjectStoreError::InvalidConfig(format!("encode lease: {error}")))
    }

    pub fn from_slice(bytes: &[u8], expected_repo: &str) -> Result<Self, ObjectStoreError> {
        let lease: Self = serde_json::from_slice(bytes).map_err(|error| {
            ObjectStoreError::InvalidConfig(format!("decode index lease: {error}"))
        })?;
        lease.validate(expected_repo)?;
        Ok(lease)
    }
}
