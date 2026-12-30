//! Object-storage peer for lore-mesh.
//!
//! The peer lets a replica publish and fetch Bundle V1 artifacts in any
//! S3-compatible bucket (AWS S3, Cloudflare R2, Alibaba OSS, Tencent COS and
//! compatible services). A peer is addressed by an `s3://bucket/prefix`
//! target and signed with AWS Signature Version 4, which every one of those
//! services accepts.
//!
//! The peer is a transport, not a second source of truth: published objects
//! are immutable, content addressed bundles, and the bytes are verified
//! against the hash recorded with the object before they are returned.

mod error;
mod http;
mod peer;
mod s3;
mod sigv4;

pub use error::ObjectStoreError;
pub use http::{Endpoint, HttpResponse, TcpTransport, Transport};
pub use peer::{
    FetchedBundle, ObjectStorePeer, PeerLayout, PeerTarget, PublishedBundle, BUNDLE_CONTENT_TYPE,
    CONTENT_SHA256_METADATA, DEFAULT_BASE_PREFIX,
};
pub use s3::{Credentials, ObjectData, ObjectInfo, Provider, S3Client, S3Config};
pub use sigv4::sha256_hex as content_sha256_hex;

/// Parse an `s3://bucket/prefix` peer target.
pub fn parse_target(url: &str) -> Result<PeerTarget, ObjectStoreError> {
    PeerTarget::parse(url)
}
