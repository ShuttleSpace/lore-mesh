// The lore-mesh object-storage peer.
//
// A bucket/prefix is a multi-repository backend: each repository owns a
// namespace, each replica of that repository owns a sub-namespace, and a
// publish is one immutable Bundle V1 object for that (repository, replica)
// pair. The mutable repository index is coordinated with a fencing-token
// lease plus conditional ETag writes; immutable bundle objects remain the
// source of truth and can always be reconciled by listing or downloading.

use crate::error::ObjectStoreError;
use crate::index::{IndexLease, IndexLeaseHandle, RepoIndex, RepoIndexEntry};
use crate::s3::{Credentials, ObjectInfo, Provider, PutPrecondition, S3Client, S3Config, UploadedPart};
use crate::sigv4::sha256_hex;
use std::time::{SystemTime, UNIX_EPOCH};

pub const DEFAULT_BASE_PREFIX: &str = "lore-mesh/v1";
pub const CONTENT_SHA256_METADATA: &str = "lore-mesh-content-sha256";
pub const BUNDLE_CONTENT_TYPE: &str = "application/vnd.lore-mesh.bundle";
pub const DEFAULT_INDEX_LEASE_TTL_MS: u64 = 30_000;
pub const MAX_INDEX_LEASE_TTL_MS: u64 = 300_000;
const INDEX_UPDATE_MAX_ATTEMPTS: usize = 5;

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

    fn wasm_repo_prefix(&self, repository: &str) -> Result<String, ObjectStoreError> {
        validate_segment(repository, "repository")?;
        Ok(format!("{}/wasm-repos/{}/", self.base_prefix, repository))
    }

    pub fn wasm_repo_replicas_prefix(&self, repository: &str) -> Result<String, ObjectStoreError> {
        Ok(format!("{}replicas/", self.wasm_repo_prefix(repository)?))
    }

    pub fn wasm_repo_index_key(&self, repository: &str) -> Result<String, ObjectStoreError> {
        Ok(format!("{}index.json", self.wasm_repo_prefix(repository)?))
    }

    pub fn wasm_repo_lease_key(&self, repository: &str) -> Result<String, ObjectStoreError> {
        Ok(format!("{}lease.json", self.wasm_repo_prefix(repository)?))
    }
}

impl Default for PeerLayout {
    fn default() -> Self {
        Self::new(DEFAULT_BASE_PREFIX)
    }
}

pub(crate) fn validate_segment(value: &str, label: &str) -> Result<(), ObjectStoreError> {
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
pub struct ReplicaBundle {
    pub replica: String,
    pub object: ObjectInfo,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoIndexHandle {
    pub index: RepoIndex,
    pub etag: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexedPublishedBundle {
    pub bundle: PublishedBundle,
    pub index: RepoIndexHandle,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MultipartUpload {
    pub repository: String,
    pub replica: String,
    pub name: String,
    pub key: String,
    pub upload_id: String,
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
            key: self.client.relative_key(&info.key),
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
        Ok(self
            .client
            .list_objects(&prefix)?
            .into_iter()
            .map(|mut object| {
                object.key = self.client.relative_key(&object.key);
                object
            })
            .collect())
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
                    key: self.client.relative_key(&object.key),
                    expected: expected.clone(),
                    actual,
                });
            }
        }
        Ok(FetchedBundle {
            key: self.client.relative_key(&object.key),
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
            key: self.client.relative_key(&info.key),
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
        Ok(self
            .client
            .list_objects(&prefix)?
            .into_iter()
            .map(|mut object| {
                object.key = self.client.relative_key(&object.key);
                object
            })
            .collect())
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
                    key: self.client.relative_key(&object.key),
                    expected: expected.clone(),
                    actual,
                });
            }
        }
        Ok(FetchedBundle {
            key: self.client.relative_key(&object.key),
            bytes: object.bytes,
            content_sha256: actual,
        })
    }

    /// Read the mutable repository index. A missing index is the empty,
    /// revision-zero index so callers can create it with `If-None-Match: *`.
    pub fn read_wasm_repo_index(
        &self,
        repository: &str,
    ) -> Result<RepoIndexHandle, ObjectStoreError> {
        let key = self.layout.wasm_repo_index_key(repository)?;
        match self.client.get_object(&key) {
            Ok(object) => {
                let index = RepoIndex::from_slice(&object.bytes, repository)?;
                self.validate_index_entries(repository, &index)?;
                Ok(RepoIndexHandle {
                    index,
                    etag: object.etag,
                })
            }
            Err(ObjectStoreError::NotFound(_)) => Ok(RepoIndexHandle {
                index: RepoIndex::empty(repository, now_ms()),
                etag: None,
            }),
            Err(error) => Err(error),
        }
    }

    /// Compare-and-swap the mutable repository index using its ETag.
    pub fn write_wasm_repo_index_cas(
        &self,
        repository: &str,
        index: &RepoIndex,
        expected_etag: Option<&str>,
    ) -> Result<RepoIndexHandle, ObjectStoreError> {
        index.validate(repository)?;
        self.validate_index_entries(repository, index)?;
        let key = self.layout.wasm_repo_index_key(repository)?;
        let body = index.to_json()?;
        let precondition = match expected_etag {
            Some(etag) => PutPrecondition::IfMatch(etag.to_string()),
            None => PutPrecondition::IfNoneMatchStar,
        };
        let info = self.client.put_object_conditional(
            &key,
            &body,
            "application/json",
            &[],
            &precondition,
        )?;
        let etag = info.etag.ok_or_else(|| {
            ObjectStoreError::Transport("conditional index PUT did not return an ETag".to_string())
        })?;
        Ok(RepoIndexHandle {
            index: index.clone(),
            etag: Some(etag),
        })
    }

    pub fn read_index_lease(
        &self,
        repository: &str,
    ) -> Result<Option<IndexLeaseHandle>, ObjectStoreError> {
        let key = self.layout.wasm_repo_lease_key(repository)?;
        match self.client.get_object(&key) {
            Ok(object) => Ok(Some(IndexLeaseHandle {
                lease: IndexLease::from_slice(&object.bytes, repository)?,
                etag: object.etag.ok_or_else(|| {
                    ObjectStoreError::Transport("lease GET did not return an ETag".to_string())
                })?,
            })),
            Err(ObjectStoreError::NotFound(_)) => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// Acquire the repository index lease, taking over an expired or released
    /// lease with a monotonically increasing fencing token.
    pub fn acquire_index_lease(
        &self,
        repository: &str,
        owner: &str,
        ttl_ms: u64,
    ) -> Result<IndexLeaseHandle, ObjectStoreError> {
        self.acquire_index_lease_at(repository, owner, ttl_ms, now_ms())
    }

    pub fn acquire_index_lease_at(
        &self,
        repository: &str,
        owner: &str,
        ttl_ms: u64,
        now_ms: u64,
    ) -> Result<IndexLeaseHandle, ObjectStoreError> {
        validate_segment(owner, "replica")?;
        validate_lease_ttl(ttl_ms)?;
        let key = self.layout.wasm_repo_lease_key(repository)?;
        for _ in 0..INDEX_UPDATE_MAX_ATTEMPTS {
            let current = self.read_index_lease(repository)?;
            let (lease, precondition) = match current {
                Some(handle) if handle.lease.is_active(now_ms) => {
                    if handle.lease.owner == owner {
                        return Ok(handle);
                    }
                    return Err(ObjectStoreError::LeaseUnavailable {
                        owner: handle.lease.owner,
                        expires_at_ms: handle.lease.expires_at_ms,
                    });
                }
                Some(handle) => (
                    IndexLease {
                        schema_version: crate::index::INDEX_LEASE_SCHEMA_VERSION,
                        repo_id: repository.to_string(),
                        owner: owner.to_string(),
                        fencing_token: handle.lease.fencing_token.saturating_add(1),
                        acquired_at_ms: now_ms,
                        expires_at_ms: now_ms.saturating_add(ttl_ms),
                        released: false,
                    },
                    PutPrecondition::IfMatch(handle.etag),
                ),
                None => (
                    IndexLease {
                        schema_version: crate::index::INDEX_LEASE_SCHEMA_VERSION,
                        repo_id: repository.to_string(),
                        owner: owner.to_string(),
                        fencing_token: 1,
                        acquired_at_ms: now_ms,
                        expires_at_ms: now_ms.saturating_add(ttl_ms),
                        released: false,
                    },
                    PutPrecondition::IfNoneMatchStar,
                ),
            };
            lease.validate(repository)?;
            let body = lease.to_json()?;
            match self.client.put_object_conditional(
                &key,
                &body,
                "application/json",
                &[],
                &precondition,
            ) {
                Ok(info) => {
                    let etag = info.etag.ok_or_else(|| {
                        ObjectStoreError::Transport(
                            "conditional lease PUT did not return an ETag".to_string(),
                        )
                    })?;
                    return Ok(IndexLeaseHandle { lease, etag });
                }
                Err(ObjectStoreError::PreconditionFailed(_)) => continue,
                Err(error) => return Err(error),
            }
        }
        Err(ObjectStoreError::PreconditionFailed(format!(
            "could not acquire index lease for {repository} after {INDEX_UPDATE_MAX_ATTEMPTS} attempts"
        )))
    }

    pub fn renew_index_lease(
        &self,
        handle: &IndexLeaseHandle,
        ttl_ms: u64,
    ) -> Result<IndexLeaseHandle, ObjectStoreError> {
        self.renew_index_lease_at(handle, ttl_ms, now_ms())
    }

    pub fn renew_index_lease_at(
        &self,
        handle: &IndexLeaseHandle,
        ttl_ms: u64,
        now_ms: u64,
    ) -> Result<IndexLeaseHandle, ObjectStoreError> {
        validate_lease_ttl(ttl_ms)?;
        handle.lease.validate(&handle.lease.repo_id)?;
        if !handle.lease.is_active(now_ms) {
            return Err(ObjectStoreError::LeaseLost(format!(
                "lease for {} expired at {}",
                handle.lease.repo_id, handle.lease.expires_at_ms
            )));
        }
        let mut renewed = handle.lease.clone();
        renewed.expires_at_ms = now_ms.saturating_add(ttl_ms);
        let key = self.layout.wasm_repo_lease_key(&handle.lease.repo_id)?;
        let info = self
            .client
            .put_object_conditional(
                &key,
                &renewed.to_json()?,
                "application/json",
                &[],
                &PutPrecondition::IfMatch(handle.etag.clone()),
            )
            .map_err(map_lease_cas_error)?;
        Ok(IndexLeaseHandle {
            lease: renewed,
            etag: info.etag.ok_or_else(|| {
                ObjectStoreError::Transport(
                    "lease renewal PUT did not return an ETag".to_string(),
                )
            })?,
        })
    }

    pub fn release_index_lease(
        &self,
        handle: &IndexLeaseHandle,
    ) -> Result<IndexLeaseHandle, ObjectStoreError> {
        self.release_index_lease_at(handle, now_ms())
    }

    pub fn release_index_lease_at(
        &self,
        handle: &IndexLeaseHandle,
        _now_ms: u64,
    ) -> Result<IndexLeaseHandle, ObjectStoreError> {
        handle.lease.validate(&handle.lease.repo_id)?;
        let mut released = handle.lease.clone();
        released.released = true;
        let key = self.layout.wasm_repo_lease_key(&handle.lease.repo_id)?;
        let info = self
            .client
            .put_object_conditional(
                &key,
                &released.to_json()?,
                "application/json",
                &[],
                &PutPrecondition::IfMatch(handle.etag.clone()),
            )
            .map_err(map_lease_cas_error)?;
        Ok(IndexLeaseHandle {
            lease: released,
            etag: info.etag.ok_or_else(|| {
                ObjectStoreError::Transport(
                    "lease release PUT did not return an ETag".to_string(),
                )
            })?,
        })
    }

    /// Atomically update the mutable index while holding an active lease.
    /// Bundle objects stay immutable; the index is the only mutable object.
    pub fn update_wasm_repo_index<F>(
        &self,
        lease: &IndexLeaseHandle,
        update: F,
    ) -> Result<RepoIndexHandle, ObjectStoreError>
    where
        F: FnMut(&mut RepoIndex),
    {
        self.update_wasm_repo_index_at(lease, now_ms(), update)
    }

    pub fn update_wasm_repo_index_at<F>(
        &self,
        lease: &IndexLeaseHandle,
        now_ms: u64,
        mut update: F,
    ) -> Result<RepoIndexHandle, ObjectStoreError>
    where
        F: FnMut(&mut RepoIndex),
    {
        let repository = &lease.lease.repo_id;
        lease.lease.validate(repository)?;
        for _ in 0..INDEX_UPDATE_MAX_ATTEMPTS {
            let current_lease = self.read_index_lease(repository)?.ok_or_else(|| {
                ObjectStoreError::LeaseLost("index lease no longer exists".into())
            })?;
            if current_lease.etag != lease.etag
                || current_lease.lease.owner != lease.lease.owner
                || current_lease.lease.fencing_token != lease.lease.fencing_token
                || !current_lease.lease.is_active(now_ms)
            {
                return Err(ObjectStoreError::LeaseLost(format!(
                    "lease for {repository} is no longer owned by {} with token {}",
                    lease.lease.owner, lease.lease.fencing_token
                )));
            }
            let mut handle = self.read_wasm_repo_index(repository)?;
            update(&mut handle.index);
            handle.index.revision = handle.index.revision.saturating_add(1);
            handle.index.updated_at_ms = now_ms;
            match self.write_wasm_repo_index_cas(
                repository,
                &handle.index,
                handle.etag.as_deref(),
            ) {
                Ok(written) => return Ok(written),
                Err(ObjectStoreError::PreconditionFailed(_)) => continue,
                Err(error) => return Err(error),
            }
        }
        Err(ObjectStoreError::PreconditionFailed(format!(
            "repository index for {repository} changed {INDEX_UPDATE_MAX_ATTEMPTS} times"
        )))
    }

    /// Publish one immutable browser bundle and update the repository index
    /// under the caller's active lease.
    pub fn publish_indexed_wasm_bundle(
        &self,
        repository: &str,
        replica: &str,
        name: &str,
        bytes: &[u8],
        lease: &IndexLeaseHandle,
    ) -> Result<IndexedPublishedBundle, ObjectStoreError> {
        if lease.lease.repo_id != repository {
            return Err(ObjectStoreError::LeaseLost(format!(
                "lease belongs to {}, not {repository}",
                lease.lease.repo_id
            )));
        }
        let bundle = self.publish_wasm_bundle(repository, replica, name, bytes)?;
        let index_key = self.layout.wasm_bundle_key(repository, replica, name)?;
        let index = self.update_wasm_repo_index(lease, |index| {
            index.replicas.insert(
                replica.to_string(),
                RepoIndexEntry {
                    name: name.to_string(),
                    key: index_key.clone(),
                    size: bundle.size,
                    content_sha256: Some(bundle.content_sha256.clone()),
                    updated_at_ms: now_ms(),
                },
            );
        })?;
        Ok(IndexedPublishedBundle { bundle, index })
    }

    /// Discover the newest browser bundle across every replica of a
    /// repository. The mutable index is preferred; when it is absent the
    /// immutable replica namespaces are listed as a compatibility fallback.
    pub fn latest_wasm_bundle_across_replicas(
        &self,
        repository: &str,
    ) -> Result<Option<ReplicaBundle>, ObjectStoreError> {
        let index = self.read_wasm_repo_index(repository)?;
        if !index.index.replicas.is_empty() {
            return Ok(index
                .index
                .replicas
                .into_iter()
                .max_by(|(left_replica, left), (right_replica, right)| {
                    left.updated_at_ms
                        .cmp(&right.updated_at_ms)
                        .then_with(|| left_replica.cmp(right_replica))
                })
                .map(|(replica, entry)| ReplicaBundle {
                    replica,
                    object: ObjectInfo {
                        key: entry.key,
                        size: entry.size,
                        etag: None,
                        content_sha256: entry.content_sha256,
                        last_modified: None,
                    },
                }));
        }
        let prefix = self.layout.wasm_repo_replicas_prefix(repository)?;
        let mut latest: Option<ReplicaBundle> = None;
        for mut object in self.client.list_objects(&prefix)? {
            object.key = self.client.relative_key(&object.key);
            let Some((_, replica_path)) = object.key.split_once("/replicas/") else {
                continue;
            };
            let Some((replica, bundle_path)) = replica_path.split_once("/bundles/") else {
                continue;
            };
            if bundle_path.is_empty() || bundle_path.contains('/') {
                continue;
            }
            let candidate = ReplicaBundle {
                replica: replica.to_string(),
                object,
            };
            if latest.as_ref().map_or(true, |current| {
                candidate
                    .object
                    .last_modified
                    .cmp(&current.object.last_modified)
                    .then_with(|| candidate.replica.cmp(&current.replica))
                    .then_with(|| candidate.object.key.cmp(&current.object.key))
                    .is_gt()
            }) {
                latest = Some(candidate);
            }
        }
        Ok(latest)
    }

    /// Begin a resumable S3 multipart upload for a browser bundle.
    pub fn start_wasm_multipart_upload(
        &self,
        repository: &str,
        replica: &str,
        name: &str,
        content_sha256: &str,
    ) -> Result<MultipartUpload, ObjectStoreError> {
        validate_sha256_hex(content_sha256)?;
        let key = self.layout.wasm_bundle_key(repository, replica, name)?;
        let metadata = vec![(
            CONTENT_SHA256_METADATA.to_string(),
            content_sha256.to_string(),
        )];
        let upload_id =
            self.client
                .create_multipart_upload(&key, "application/octet-stream", &metadata)?;
        Ok(MultipartUpload {
            repository: repository.to_string(),
            replica: replica.to_string(),
            name: name.to_string(),
            key,
            upload_id,
            content_sha256: content_sha256.to_string(),
        })
    }

    pub fn upload_wasm_multipart_part(
        &self,
        upload: &MultipartUpload,
        part_number: u32,
        bytes: &[u8],
    ) -> Result<UploadedPart, ObjectStoreError> {
        self.validate_multipart_upload(upload)?;
        self.client
            .upload_part(&upload.key, &upload.upload_id, part_number, bytes)
    }

    pub fn list_wasm_multipart_parts(
        &self,
        upload: &MultipartUpload,
    ) -> Result<Vec<UploadedPart>, ObjectStoreError> {
        self.validate_multipart_upload(upload)?;
        self.client
            .list_multipart_parts(&upload.key, &upload.upload_id)
    }

    pub fn presign_wasm_multipart_part_url(
        &self,
        upload: &MultipartUpload,
        part_number: u32,
        expires_seconds: u64,
    ) -> Result<String, ObjectStoreError> {
        self.validate_multipart_upload(upload)?;
        self.client.presign_multipart_part_url(
            &upload.key,
            &upload.upload_id,
            part_number,
            expires_seconds,
        )
    }

    pub fn complete_wasm_multipart_upload(
        &self,
        upload: &MultipartUpload,
        parts: &[UploadedPart],
    ) -> Result<PublishedBundle, ObjectStoreError> {
        self.validate_multipart_upload(upload)?;
        if parts.is_empty() {
            return Err(ObjectStoreError::InvalidConfig(
                "multipart completion requires at least one part".to_string(),
            ));
        }
        let mut ordered = parts.to_vec();
        ordered.sort_by_key(|part| part.part_number);
        for (index, part) in ordered.iter().enumerate() {
            if part.part_number != (index as u32) + 1 {
                return Err(ObjectStoreError::InvalidConfig(
                    "multipart completion requires contiguous parts starting at 1".to_string(),
                ));
            }
        }
        let expected_size: u64 = ordered.iter().map(|part| part.size).sum();
        self.client
            .complete_multipart_upload(&upload.key, &upload.upload_id, &ordered)?;
        let info = self
            .client
            .head_object(&upload.key)?
            .ok_or_else(|| ObjectStoreError::NotFound(upload.key.clone()))?;
        let stored_hash = info.content_sha256.as_deref().unwrap_or_default();
        if stored_hash != upload.content_sha256 {
            return Err(ObjectStoreError::IntegrityMismatch {
                key: upload.key.clone(),
                expected: upload.content_sha256.clone(),
                actual: stored_hash.to_string(),
            });
        }
        if expected_size > 0 && info.size != expected_size {
            return Err(ObjectStoreError::IntegrityMismatch {
                key: upload.key.clone(),
                expected: format!("{expected_size} bytes"),
                actual: format!("{} bytes", info.size),
            });
        }
        Ok(PublishedBundle {
            key: upload.key.clone(),
            size: info.size,
            content_sha256: upload.content_sha256.clone(),
        })
    }

    pub fn abort_wasm_multipart_upload(
        &self,
        upload: &MultipartUpload,
    ) -> Result<(), ObjectStoreError> {
        self.validate_multipart_upload(upload)?;
        self.client
            .abort_multipart_upload(&upload.key, &upload.upload_id)
    }

    fn validate_multipart_upload(&self, upload: &MultipartUpload) -> Result<(), ObjectStoreError> {
        let expected_key =
            self.layout
                .wasm_bundle_key(&upload.repository, &upload.replica, &upload.name)?;
        if upload.key != expected_key {
            return Err(ObjectStoreError::InvalidConfig(
                "multipart upload key does not match repository namespace".to_string(),
            ));
        }
        if upload.upload_id.trim().is_empty() {
            return Err(ObjectStoreError::InvalidConfig(
                "multipart upload id must not be empty".to_string(),
            ));
        }
        validate_sha256_hex(&upload.content_sha256)
    }

    fn validate_index_entries(
        &self,
        repository: &str,
        index: &RepoIndex,
    ) -> Result<(), ObjectStoreError> {
        for (replica, entry) in &index.replicas {
            let expected = self
                .layout
                .wasm_bundle_key(repository, replica, &entry.name)?;
            if entry.key != expected {
                return Err(ObjectStoreError::InvalidConfig(format!(
                    "repository index entry for {replica} points outside its bundle namespace"
                )));
            }
            if let Some(hash) = &entry.content_sha256 {
                validate_sha256_hex(hash)?;
            }
        }
        Ok(())
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis().min(u64::MAX as u128) as u64)
        .unwrap_or(0)
}

fn validate_lease_ttl(ttl_ms: u64) -> Result<(), ObjectStoreError> {
    if ttl_ms == 0 || ttl_ms > MAX_INDEX_LEASE_TTL_MS {
        return Err(ObjectStoreError::InvalidConfig(format!(
            "index lease TTL must be between 1 and {MAX_INDEX_LEASE_TTL_MS} ms"
        )));
    }
    Ok(())
}

fn validate_sha256_hex(value: &str) -> Result<(), ObjectStoreError> {
    if value.len() != 64 || !value.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err(ObjectStoreError::InvalidConfig(
            "content_sha256 must be 64 hexadecimal characters".to_string(),
        ));
    }
    Ok(())
}

fn map_lease_cas_error(error: ObjectStoreError) -> ObjectStoreError {
    match error {
        ObjectStoreError::PreconditionFailed(_) => {
            ObjectStoreError::LeaseLost("lease compare-and-swap lost its owner".to_string())
        }
        ObjectStoreError::NotFound(_) => {
            ObjectStoreError::LeaseLost("lease object no longer exists".to_string())
        }
        other => other,
    }
}
