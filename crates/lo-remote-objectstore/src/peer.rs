// The lore-mesh object-storage peer.
//
// A bucket/prefix is a multi-repository backend: each repository owns a
// namespace, each replica of that repository owns a sub-namespace, and a
// publish is one immutable Bundle V1 object for that (repository, replica)
// pair. Other peers list the replica namespace and download what they need.
// Objects are immutable and content addressed, so publishing twice is safe
// and no index object needs to be coordinated.

use crate::error::ObjectStoreError;
use crate::s3::{Credentials, ObjectInfo, Provider, S3Client, S3Config};
use crate::sigv4::sha256_hex;

pub const DEFAULT_BASE_PREFIX: &str = "lore-mesh/v1";
pub const CONTENT_SHA256_METADATA: &str = "lore-mesh-content-sha256";
pub const BUNDLE_CONTENT_TYPE: &str = "application/vnd.lore-mesh.bundle";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerLayout {
    base_prefix: String,
}

impl PeerLayout {
    pub fn new(base_prefix: impl Into<String>) -> Self {
        let base = base_prefix.into().trim_matches('/').to_string();
        Self {
            base_prefix: if base.is_empty() {
                DEFAULT_BASE_PREFIX.to_string()
            } else {
                base
            },
        }
    }

    pub fn base_prefix(&self) -> &str {
        &self.base_prefix
    }

    pub fn repo_prefix(&self, repository: &str) -> Result<String, ObjectStoreError> {
        validate_segment(repository, "repository")?;
        Ok(format!("{}/repos/{}", self.base_prefix, repository))
    }

    pub fn replica_prefix(
        &self,
        repository: &str,
        replica: &str,
    ) -> Result<String, ObjectStoreError> {
        validate_segment(replica, "replica")?;
        Ok(format!(
            "{}/replicas/{}",
            self.repo_prefix(repository)?,
            replica
        ))
    }

    pub fn bundle_key(
        &self,
        repository: &str,
        replica: &str,
        name: &str,
    ) -> Result<String, ObjectStoreError> {
        validate_segment(name, "bundle name")?;
        Ok(format!(
            "{}/bundles/{}",
            self.replica_prefix(repository, replica)?,
            name
        ))
    }

    /// Key for an experimental browser `LMWB1` local-VCS bundle.
    ///
    /// Kept in a sibling namespace so `lo objectstore list/pull` (which
    /// verifies Lore Bundle V1 artifacts) never mixes with browser bundles.
    pub fn wasm_bundle_key(
        &self,
        repository: &str,
        replica: &str,
        name: &str,
    ) -> Result<String, ObjectStoreError> {
        validate_segment(repository, "repository")?;
        validate_segment(replica, "replica")?;
        validate_segment(name, "bundle name")?;
        Ok(format!(
            "{}/wasm-repos/{}/replicas/{}/bundles/{}",
            self.base_prefix, repository, replica, name
        ))
    }

    fn wasm_replica_prefix(
        &self,
        repository: &str,
        replica: &str,
    ) -> Result<String, ObjectStoreError> {
        validate_segment(repository, "repository")?;
        validate_segment(replica, "replica")?;
        Ok(format!(
            "{}/wasm-repos/{}/replicas/{}/bundles/",
            self.base_prefix, repository, replica
        ))
    }
}

impl Default for PeerLayout {
    fn default() -> Self {
        Self::new(DEFAULT_BASE_PREFIX)
    }
}

fn validate_segment(value: &str, label: &str) -> Result<(), ObjectStoreError> {
    if value.is_empty() || value.len() > 200 || value != value.trim() {
        return Err(ObjectStoreError::InvalidName(format!(
            "{label} must be 1..200 characters with no surrounding whitespace"
        )));
    }
    if value == "." || value == ".." {
        return Err(ObjectStoreError::InvalidName(format!(
            "{label} must not be a relative path segment"
        )));
    }
    let valid = value
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.');
    if !valid {
        return Err(ObjectStoreError::InvalidName(format!(
            "{label} may only contain ASCII letters, digits, '-', '_' and '.'"
        )));
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublishedBundle {
    pub key: String,
    pub size: u64,
    pub content_sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchedBundle {
    pub key: String,
    pub bytes: Vec<u8>,
    pub content_sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeerTarget {
    pub bucket: String,
    pub prefix: String,
}

impl PeerTarget {
    /// Parse `s3://bucket/prefix`.
    pub fn parse(url: &str) -> Result<Self, ObjectStoreError> {
        let trimmed = url.trim();
        let rest = trimmed.strip_prefix("s3://").ok_or_else(|| {
            ObjectStoreError::InvalidConfig(format!(
                "object store target must start with s3:// (got {url})"
            ))
        })?;
        if rest.is_empty() {
            return Err(ObjectStoreError::InvalidConfig(
                "object store target has no bucket".to_string(),
            ));
        }
        let (bucket, prefix) = match rest.split_once('/') {
            Some((bucket, prefix)) => (bucket, prefix),
            None => (rest, ""),
        };
        if bucket.trim().is_empty() {
            return Err(ObjectStoreError::InvalidConfig(
                "object store target has no bucket".to_string(),
            ));
        }
        Ok(Self {
            bucket: bucket.trim().to_string(),
            prefix: prefix.trim_matches('/').to_string(),
        })
    }
}

pub struct ObjectStorePeer {
    client: S3Client,
    layout: PeerLayout,
}

impl ObjectStorePeer {
    pub fn new(client: S3Client, layout: PeerLayout) -> Self {
        Self { client, layout }
    }

    /// Build a peer from a target URL and provider defaults.
    pub fn from_target(
        target: &PeerTarget,
        provider: Provider,
        region: &str,
        endpoint: Option<String>,
        path_style: Option<bool>,
        credentials: Credentials,
        layout: PeerLayout,
    ) -> Result<Self, ObjectStoreError> {
        let mut config = S3Config::new(target.bucket.clone(), credentials);
        config.key_prefix = target.prefix.clone();
        config.provider = provider;
        config.region = region.to_string();
        config.endpoint = endpoint;
        config.path_style = path_style;
        Ok(Self::new(S3Client::new(config)?, layout))
    }

    pub fn layout(&self) -> &PeerLayout {
        &self.layout
    }

    pub fn client(&self) -> &S3Client {
        &self.client
    }

    /// Upload one bundle artifact into the replica namespace.
    pub fn publish_bundle(
        &self,
        repository: &str,
        replica: &str,
        name: &str,
        bytes: &[u8],
    ) -> Result<PublishedBundle, ObjectStoreError> {
        let key = self.layout.bundle_key(repository, replica, name)?;
        let content_sha256 = sha256_hex(bytes);
        let metadata = vec![(CONTENT_SHA256_METADATA.to_string(), content_sha256.clone())];
        let info = self
            .client
            .put_object(&key, bytes, BUNDLE_CONTENT_TYPE, &metadata)?;
        Ok(PublishedBundle {
            key: info.key,
            size: info.size,
            content_sha256,
        })
    }

    /// List the bundle objects published for a replica.
    pub fn list_bundles(
        &self,
        repository: &str,
        replica: &str,
    ) -> Result<Vec<ObjectInfo>, ObjectStoreError> {
        let prefix = format!(
            "{}/bundles/",
            self.layout.replica_prefix(repository, replica)?
        );
        self.client.list_objects(&prefix)
    }

    /// Download one bundle artifact and verify the hash recorded with it.
    pub fn fetch_bundle(
        &self,
        repository: &str,
        replica: &str,
        name: &str,
    ) -> Result<FetchedBundle, ObjectStoreError> {
        let key = self.layout.bundle_key(repository, replica, name)?;
        let object = self.client.get_object(&key)?;
        let actual = sha256_hex(&object.bytes);
        if let Some(expected) = &object.content_sha256 {
            if expected != &actual {
                return Err(ObjectStoreError::IntegrityMismatch {
                    key: object.key,
                    expected: expected.clone(),
                    actual,
                });
            }
        }
        Ok(FetchedBundle {
            key: object.key,
            bytes: object.bytes,
            content_sha256: actual,
        })
    }

    /// Upload an experimental browser `LMWB1` bundle.
    pub fn publish_wasm_bundle(
        &self,
        repository: &str,
        replica: &str,
        name: &str,
        bytes: &[u8],
    ) -> Result<PublishedBundle, ObjectStoreError> {
        let key = self.layout.wasm_bundle_key(repository, replica, name)?;
        let content_sha256 = sha256_hex(bytes);
        let metadata = vec![(CONTENT_SHA256_METADATA.to_string(), content_sha256.clone())];
        let info = self.client.put_object(
            &key,
            bytes,
            "application/octet-stream",
            &metadata,
        )?;
        Ok(PublishedBundle {
            key: info.key,
            size: info.size,
            content_sha256,
        })
    }

    /// List browser `LMWB1` bundles published by a replica.
    pub fn list_wasm_bundles(
        &self,
        repository: &str,
        replica: &str,
    ) -> Result<Vec<ObjectInfo>, ObjectStoreError> {
        let prefix = self.layout.wasm_replica_prefix(repository, replica)?;
        self.client.list_objects(&prefix)
    }

    /// Return the newest browser bundle, ordered by provider `LastModified`
    /// with the object key as a deterministic tie-breaker.
    pub fn latest_wasm_bundle(
        &self,
        repository: &str,
        replica: &str,
    ) -> Result<Option<ObjectInfo>, ObjectStoreError> {
        Ok(self
            .list_wasm_bundles(repository, replica)?
            .into_iter()
            .max_by(|left, right| {
                left.last_modified
                    .cmp(&right.last_modified)
                    .then_with(|| left.key.cmp(&right.key))
            }))
    }

    /// Download and verify one experimental browser bundle.
    pub fn fetch_wasm_bundle(
        &self,
        repository: &str,
        replica: &str,
        name: &str,
    ) -> Result<FetchedBundle, ObjectStoreError> {
        let key = self.layout.wasm_bundle_key(repository, replica, name)?;
        let object = self.client.get_object(&key)?;
        let actual = sha256_hex(&object.bytes);
        if let Some(expected) = &object.content_sha256 {
            if expected != &actual {
                return Err(ObjectStoreError::IntegrityMismatch {
                    key: object.key,
                    expected: expected.clone(),
                    actual,
                });
            }
        }
        Ok(FetchedBundle {
            key: object.key,
            bytes: object.bytes,
            content_sha256: actual,
        })
    }
}
