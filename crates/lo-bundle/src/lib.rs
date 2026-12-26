//! Bundle V1: streaming container with Header + canonical CBOR Manifest +
//! Frames + Index + Footer, bounded verification, safe import and explicit
//! clone deferral. No Lore store internals are touched.
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{ChaCha20Poly1305, Key as AeadKey, Nonce as AeadNonce};
use ed25519_dalek::{Signature, Signer, SigningKey, Verifier, VerifyingKey};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use x25519_dalek::{PublicKey as XPublicKey, StaticSecret};

pub const MAGIC: &[u8; 8] = b"LOB1\r\n\x1a\n";
pub const HEADER_LEN: usize = 20;
pub const FOOTER_LEN: usize = 48;
pub const FORMAT_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BundleError {
    Io(String),
    InvalidContainer(String),
    UnsupportedVersion(u32),
    NonCanonical(String),
    BadHash {
        object: String,
        expected: String,
        actual: String,
    },
    Truncated(String),
    CompressionBomb,
    UnsupportedCompression(String),
    UnsupportedSemantics(String),
    PathTraversal(String),
    ResourceLimit(String),
    RefConflict {
        ref_name: String,
        existing: String,
        expected: Option<String>,
    },
    Corrupt(String),
    EncryptedBundleRequiresKey,
    Cryptography(String),
}
impl std::fmt::Display for BundleError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for BundleError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleLimits {
    pub max_bundle_bytes: u64,
    pub max_manifest_bytes: usize,
    pub max_frame_payload: usize,
    pub max_objects: usize,
    pub max_object_bytes: usize,
    pub max_total_bytes: u64,
    pub max_compression_ratio: u64,
    pub max_index_entries: usize,
    pub max_cbor_depth: usize,
}
impl Default for BundleLimits {
    fn default() -> Self {
        Self {
            max_bundle_bytes: 256 * 1024 * 1024,
            max_manifest_bytes: 4 * 1024 * 1024,
            max_frame_payload: 1024 * 1024,
            max_objects: 10_000,
            max_object_bytes: 64 * 1024 * 1024,
            max_total_bytes: 256 * 1024 * 1024,
            max_compression_ratio: 100,
            max_index_entries: 100_000,
            max_cbor_depth: 32,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManifestObject {
    pub object_id: String,
    pub content_hash: String,
    pub size: u64,
    pub compression: String,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleLink {
    pub link_id: String,
    pub source_revision: String,
    pub target_revision: String,
    pub target_path: Option<String>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleRevision {
    pub revision_id: String,
    pub parent_revision_id: String,
    pub fragment_ids: Vec<String>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleSignature {
    pub algorithm: String,
    pub key_id: String,
    pub public_key: String,
    pub signature: String,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleEncryption {
    pub algorithm: String,
    pub key_id: String,
    pub recipient_public_key: Option<String>,
    pub ephemeral_public_key: Option<String>,
    pub salt: Option<String>,
    pub iterations: Option<u64>,
    pub wrapped_key_nonce: String,
    pub wrapped_key: String,
    pub frame_nonce_base: String,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VolumeInfo {
    pub index: u32,
    pub count: u32,
    pub bytes: u64,
    pub sha256: String,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleManifest {
    pub bundle_id: String,
    pub format_version: u32,
    pub created_by: String,
    pub objects: Vec<ManifestObject>,
    pub links: Vec<BundleLink>,
    pub revisions: Vec<BundleRevision>,
    pub requires_clone_semantics: bool,
    pub signature: Option<BundleSignature>,
    pub encryption: Option<BundleEncryption>,
    /// Non-empty only for multi-volume containers; single-volume manifests omit it.
    pub volumes: Vec<VolumeInfo>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BundleObject {
    pub object_id: String,
    pub bytes: Vec<u8>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexEntry {
    pub object_id: String,
    pub frame_offset: u64,
    pub frame_len: u32,
    pub content_hash: String,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Index {
    pub entries: BTreeMap<String, Vec<IndexEntry>>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefUpdate {
    pub ref_name: String,
    pub expected_head: Option<String>,
    pub new_head: String,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportReport {
    pub bundle_id: String,
    pub imported_objects: usize,
    pub verified_bytes: u64,
    pub refs_updated: Vec<String>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CloneSupport {
    Deferred { reason: String },
}

// ---------------- canonical CBOR subset ----------------
#[derive(Debug, Clone, PartialEq, Eq)]
enum Cbor {
    UInt(u64),
    Bytes(Vec<u8>),
    Text(String),
    Array(Vec<Cbor>),
    Map(Vec<(Cbor, Cbor)>),
    Bool(bool),
    Null,
}

fn cbor_head(major: u8, n: u64, out: &mut Vec<u8>) {
    if n < 24 {
        out.push((major << 5) | n as u8);
    } else if n <= 0xff {
        out.push((major << 5) | 24);
        out.push(n as u8);
    } else if n <= 0xffff {
        out.push((major << 5) | 25);
        out.extend_from_slice(&(n as u16).to_be_bytes());
    } else if n <= 0xffff_ffff {
        out.push((major << 5) | 26);
        out.extend_from_slice(&(n as u32).to_be_bytes());
    } else {
        out.push((major << 5) | 27);
        out.extend_from_slice(&n.to_be_bytes());
    }
}
fn cbor_encode(v: &Cbor) -> Vec<u8> {
    let mut out = Vec::new();
    encode_into(v, &mut out);
    out
}
fn encode_into(v: &Cbor, out: &mut Vec<u8>) {
    match v {
        Cbor::UInt(n) => cbor_head(0, *n, out),
        Cbor::Bytes(b) => {
            cbor_head(2, b.len() as u64, out);
            out.extend_from_slice(b);
        }
        Cbor::Text(s) => {
            cbor_head(3, s.len() as u64, out);
            out.extend_from_slice(s.as_bytes());
        }
        Cbor::Array(a) => {
            cbor_head(4, a.len() as u64, out);
            for x in a {
                encode_into(x, out);
            }
        }
        Cbor::Map(m) => {
            cbor_head(5, m.len() as u64, out);
            let mut pairs: Vec<(Vec<u8>, Vec<u8>)> = m
                .iter()
                .map(|(k, v)| (cbor_encode(k), cbor_encode(v)))
                .collect();
            pairs.sort_by(|a, b| a.0.len().cmp(&b.0.len()).then_with(|| a.0.cmp(&b.0)));
            for (k, v) in pairs {
                out.extend_from_slice(&k);
                out.extend_from_slice(&v);
            }
        }
        Cbor::Bool(b) => out.push(if *b { 0xf5 } else { 0xf4 }),
        Cbor::Null => out.push(0xf6),
    }
}
fn read_uint_arg(data: &[u8], pos: &mut usize, ai: u8) -> Result<u64, BundleError> {
    let n = match ai {
        0..=23 => ai as u64,
        24 => {
            if *pos + 1 > data.len() {
                return Err(BundleError::Truncated("cbor uint8".into()));
            }
            let v = data[*pos] as u64;
            *pos += 1;
            v
        }
        25 => {
            if *pos + 2 > data.len() {
                return Err(BundleError::Truncated("cbor uint16".into()));
            }
            let v = u16::from_be_bytes([data[*pos], data[*pos + 1]]) as u64;
            *pos += 2;
            v
        }
        26 => {
            if *pos + 4 > data.len() {
                return Err(BundleError::Truncated("cbor uint32".into()));
            }
            let v = u32::from_be_bytes([data[*pos], data[*pos + 1], data[*pos + 2], data[*pos + 3]])
                as u64;
            *pos += 4;
            v
        }
        27 => {
            if *pos + 8 > data.len() {
                return Err(BundleError::Truncated("cbor uint64".into()));
            }
            let mut b = [0u8; 8];
            b.copy_from_slice(&data[*pos..*pos + 8]);
            *pos += 8;
            u64::from_be_bytes(b)
        }
        _ => {
            return Err(BundleError::InvalidContainer(
                "indefinite or reserved cbor length".into(),
            ))
        }
    };
    // canonical minimal integer encoding enforcement
    match ai {
        24 if n < 24 => return Err(BundleError::NonCanonical("overlong uint".into())),
        25 if n <= 0xff => return Err(BundleError::NonCanonical("overlong uint".into())),
        26 if n <= 0xffff => return Err(BundleError::NonCanonical("overlong uint".into())),
        27 if n <= 0xffff_ffff => return Err(BundleError::NonCanonical("overlong uint".into())),
        _ => {}
    }
    Ok(n)
}
fn decode_cbor_at(
    data: &[u8],
    pos: &mut usize,
    depth: usize,
    max_depth: usize,
) -> Result<Cbor, BundleError> {
    if depth > max_depth {
        return Err(BundleError::InvalidContainer(
            "cbor nesting too deep".into(),
        ));
    }
    if *pos >= data.len() {
        return Err(BundleError::Truncated("cbor value".into()));
    }
    let first = data[*pos];
    *pos += 1;
    let major = first >> 5;
    let ai = first & 0x1f;
    match major {
        0 => Ok(Cbor::UInt(read_uint_arg(data, pos, ai)?)),
        1 => Err(BundleError::InvalidContainer(
            "negative integers not used in v1".into(),
        )),
        2 => {
            let len = read_uint_arg(data, pos, ai)? as usize;
            if *pos + len > data.len() {
                return Err(BundleError::Truncated("cbor bytes".into()));
            }
            let v = data[*pos..*pos + len].to_vec();
            *pos += len;
            Ok(Cbor::Bytes(v))
        }
        3 => {
            let len = read_uint_arg(data, pos, ai)? as usize;
            if *pos + len > data.len() {
                return Err(BundleError::Truncated("cbor text".into()));
            }
            let s = String::from_utf8(data[*pos..*pos + len].to_vec())
                .map_err(|_| BundleError::InvalidContainer("invalid utf8".into()))?;
            *pos += len;
            Ok(Cbor::Text(s))
        }
        4 => {
            let len = read_uint_arg(data, pos, ai)? as usize;
            if len > 1_000_000 {
                return Err(BundleError::ResourceLimit("cbor array too large".into()));
            }
            let mut a = Vec::with_capacity(len.min(1024));
            for _ in 0..len {
                a.push(decode_cbor_at(data, pos, depth + 1, max_depth)?);
            }
            Ok(Cbor::Array(a))
        }
        5 => {
            let len = read_uint_arg(data, pos, ai)? as usize;
            if len > 1_000_000 {
                return Err(BundleError::ResourceLimit("cbor map too large".into()));
            }
            let mut m = Vec::with_capacity(len.min(1024));
            let mut seen = BTreeSet::new();
            for _ in 0..len {
                let k = decode_cbor_at(data, pos, depth + 1, max_depth)?;
                let kb = cbor_encode(&k);
                if !seen.insert(kb) {
                    return Err(BundleError::NonCanonical("duplicate map key".into()));
                }
                let v = decode_cbor_at(data, pos, depth + 1, max_depth)?;
                m.push((k, v));
            }
            Ok(Cbor::Map(m))
        }
        7 => match ai {
            20 => Ok(Cbor::Bool(false)),
            21 => Ok(Cbor::Bool(true)),
            22 => Ok(Cbor::Null),
            _ => Err(BundleError::InvalidContainer(
                "unsupported cbor simple value".into(),
            )),
        },
        _ => Err(BundleError::InvalidContainer(
            "unsupported cbor major".into(),
        )),
    }
}
fn decode_cbor_canonical(data: &[u8], max_depth: usize) -> Result<Cbor, BundleError> {
    let mut pos = 0;
    let v = decode_cbor_at(data, &mut pos, 0, max_depth)?;
    if pos != data.len() {
        return Err(BundleError::NonCanonical("trailing cbor bytes".into()));
    }
    if cbor_encode(&v) != data {
        return Err(BundleError::NonCanonical(
            "cbor map/encoding is not canonical".into(),
        ));
    }
    Ok(v)
}
fn map_get<'a>(m: &'a [(Cbor, Cbor)], key: &str) -> Option<&'a Cbor> {
    m.iter()
        .find(|(k, _)| matches!(k, Cbor::Text(s) if s == key))
        .map(|(_, v)| v)
}
fn as_text(v: &Cbor) -> Result<&str, BundleError> {
    match v {
        Cbor::Text(s) => Ok(s),
        _ => Err(BundleError::InvalidContainer("expected text".into())),
    }
}
fn as_uint(v: &Cbor) -> Result<u64, BundleError> {
    match v {
        Cbor::UInt(n) => Ok(*n),
        _ => Err(BundleError::InvalidContainer("expected uint".into())),
    }
}
fn as_str(v: &Cbor) -> Result<String, BundleError> {
    Ok(as_text(v)?.to_string())
}
fn as_map(v: &Cbor) -> Result<&[(Cbor, Cbor)], BundleError> {
    match v {
        Cbor::Map(m) => Ok(m),
        _ => Err(BundleError::InvalidContainer("expected map".into())),
    }
}
fn must_get<'a>(m: &'a [(Cbor, Cbor)], k: &str) -> Result<&'a Cbor, BundleError> {
    map_get(m, k).ok_or_else(|| BundleError::InvalidContainer(format!("missing manifest key {k}")))
}

// ---------------- zstd raw-block subset (bounded) ----------------
fn zstd_raw_encode(data: &[u8]) -> Result<Vec<u8>, BundleError> {
    let mut out = Vec::with_capacity(data.len() + 16);
    out.extend_from_slice(&[0x28, 0xb5, 0x2f, 0xfd]);
    out.push(0xa0); // single segment, 4-byte content size
    out.extend_from_slice(&(data.len() as u32).to_le_bytes());
    if data.is_empty() {
        out.extend_from_slice(&[1, 0, 0]); // last raw block of size 0
    } else {
        for (i, chunk) in data.chunks(128 * 1024).enumerate() {
            let last = (i + 1) * 128 * 1024 >= data.len();
            let hdr: u32 = ((chunk.len() as u32) << 3) | (if last { 1 } else { 0 });
            out.push((hdr & 0xff) as u8);
            out.push(((hdr >> 8) & 0xff) as u8);
            out.push(((hdr >> 16) & 0xff) as u8);
            out.extend_from_slice(chunk);
        }
    }
    Ok(out)
}
fn zstd_raw_decode(
    data: &[u8],
    declared: u64,
    max_out: usize,
    max_ratio: u64,
) -> Result<Vec<u8>, BundleError> {
    if data.len() < 6 || data[0..4] != [0x28, 0xb5, 0x2f, 0xfd] {
        return Err(BundleError::InvalidContainer("bad zstd frame magic".into()));
    }
    let fhd = data[4];
    if fhd & 0x20 == 0 {
        return Err(BundleError::UnsupportedCompression(
            "zstd window descriptor form not supported".into(),
        ));
    }
    if fhd & 0x03 != 0 {
        return Err(BundleError::UnsupportedCompression(
            "zstd dictionary frames not supported".into(),
        ));
    }
    let fcs_flag = fhd >> 6;
    let mut pos = 5;
    let fcs_size = match fcs_flag {
        0 => 1,
        1 => 2,
        2 => 4,
        _ => 8,
    };
    if pos + fcs_size > data.len() {
        return Err(BundleError::Truncated("zstd header".into()));
    }
    let size = match fcs_size {
        1 => data[pos] as u64,
        2 => u16::from_le_bytes([data[pos], data[pos + 1]]) as u64 + 256,
        4 => u32::from_le_bytes([data[pos], data[pos + 1], data[pos + 2], data[pos + 3]]) as u64,
        _ => {
            let mut b = [0u8; 8];
            b.copy_from_slice(&data[pos..pos + 8]);
            u64::from_le_bytes(b)
        }
    };
    pos += fcs_size;
    if declared != 0 && declared != size {
        return Err(BundleError::InvalidContainer(
            "declared size mismatch".into(),
        ));
    }
    if size > max_out as u64 {
        return Err(BundleError::CompressionBomb);
    }
    if data.len() > 0 && size / (data.len() as u64).max(1) > max_ratio {
        return Err(BundleError::CompressionBomb);
    }
    let mut out = Vec::with_capacity((size as usize).min(1024 * 1024));
    loop {
        if pos + 3 > data.len() {
            return Err(BundleError::Truncated("zstd block header".into()));
        }
        let h = data[pos] as u32 | ((data[pos + 1] as u32) << 8) | ((data[pos + 2] as u32) << 16);
        pos += 3;
        let last = h & 1 == 1;
        let btype = (h >> 1) & 3;
        let bsize = (h >> 3) as usize;
        match btype {
            0 => {
                if pos + bsize > data.len() {
                    return Err(BundleError::Truncated("zstd raw block".into()));
                }
                if out.len() + bsize > max_out {
                    return Err(BundleError::CompressionBomb);
                }
                out.extend_from_slice(&data[pos..pos + bsize]);
                pos += bsize;
            }
            1 => {
                // RLE block
                if pos + 1 > data.len() {
                    return Err(BundleError::Truncated("zstd rle block".into()));
                }
                if out.len() + bsize > max_out {
                    return Err(BundleError::CompressionBomb);
                }
                out.extend(std::iter::repeat(data[pos]).take(bsize));
                pos += 1;
            }
            _ => {
                return Err(BundleError::UnsupportedCompression(
                    "compressed zstd blocks are not decoded in V0.1".into(),
                ))
            }
        }
        if last {
            break;
        }
    }
    if out.len() as u64 != size {
        return Err(BundleError::InvalidContainer(
            "zstd output size mismatch".into(),
        ));
    }
    Ok(out)
}

fn zstd_encode(data: &[u8]) -> Result<Vec<u8>, BundleError> {
    zstd::stream::encode_all(data, 3).map_err(|e| BundleError::Io(format!("zstd encode: {e}")))
}
fn zstd_decode(
    data: &[u8],
    declared: u64,
    max_out: usize,
    max_ratio: u64,
) -> Result<Vec<u8>, BundleError> {
    if declared > max_out as u64 {
        return Err(BundleError::CompressionBomb);
    }
    let limit = declared.saturating_mul(max_ratio).min(max_out as u64);
    let dec = zstd::stream::read::Decoder::new(std::io::Cursor::new(data))
        .map_err(|_| BundleError::InvalidContainer("bad zstd stream".into()))?;
    let mut out = Vec::new();
    dec.take(limit.saturating_add(1))
        .read_to_end(&mut out)
        .map_err(|_| BundleError::InvalidContainer("bad zstd stream".into()))?;
    if out.len() as u64 > limit {
        return Err(BundleError::CompressionBomb);
    }
    if out.len() as u64 != declared {
        return Err(BundleError::InvalidContainer(
            "zstd output size mismatch".into(),
        ));
    }
    Ok(out)
}

// ---------------- path / id safety ----------------
pub fn safe_id(s: &str) -> Result<(), BundleError> {
    if s.is_empty() || s.len() > 256 {
        return Err(BundleError::PathTraversal(format!(
            "invalid id length: {s}"
        )));
    }
    if s.starts_with('/')
        || s.contains('\\')
        || s.contains('\0')
        || s.chars().any(|c| c.is_control())
    {
        return Err(BundleError::PathTraversal(s.into()));
    }
    for seg in s.split('/') {
        if seg == ".." || seg == "." || seg.is_empty() {
            return Err(BundleError::PathTraversal(s.into()));
        }
    }
    if !s
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"-._:@/+".contains(&b))
    {
        return Err(BundleError::PathTraversal(s.into()));
    }
    Ok(())
}
fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    format!("{:x}", h.finalize())
}
fn valid_hash(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}
fn valid_hex(s: &str, bytes: usize) -> bool {
    s.len() == bytes * 2 && s.bytes().all(|b| b.is_ascii_hexdigit())
}
fn decode_hex(s: &str) -> Result<Vec<u8>, BundleError> {
    if s.len() % 2 != 0 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(BundleError::InvalidContainer("invalid hex".into()));
    }
    let mut out = Vec::with_capacity(s.len() / 2);
    for pair in s.as_bytes().chunks(2) {
        let hi = (pair[0] as char).to_digit(16).unwrap() as u8;
        let lo = (pair[1] as char).to_digit(16).unwrap() as u8;
        out.push((hi << 4) | lo);
    }
    Ok(out)
}

// ---------------- manifest encode/decode ----------------
fn manifest_to_cbor(m: &BundleManifest) -> Cbor {
    let objects = m
        .objects
        .iter()
        .map(|o| {
            Cbor::Map(vec![
                (
                    Cbor::Text("object_id".into()),
                    Cbor::Text(o.object_id.clone()),
                ),
                (
                    Cbor::Text("content_hash".into()),
                    Cbor::Text(o.content_hash.clone()),
                ),
                (Cbor::Text("size".into()), Cbor::UInt(o.size)),
                (
                    Cbor::Text("compression".into()),
                    Cbor::Text(o.compression.clone()),
                ),
            ])
        })
        .collect();
    let links = m
        .links
        .iter()
        .map(|l| {
            Cbor::Map(vec![
                (Cbor::Text("link_id".into()), Cbor::Text(l.link_id.clone())),
                (
                    Cbor::Text("source_revision".into()),
                    Cbor::Text(l.source_revision.clone()),
                ),
                (
                    Cbor::Text("target_revision".into()),
                    Cbor::Text(l.target_revision.clone()),
                ),
                (
                    Cbor::Text("target_path".into()),
                    l.target_path.clone().map(Cbor::Text).unwrap_or(Cbor::Null),
                ),
            ])
        })
        .collect();
    let revs = m
        .revisions
        .iter()
        .map(|r| {
            Cbor::Map(vec![
                (
                    Cbor::Text("revision_id".into()),
                    Cbor::Text(r.revision_id.clone()),
                ),
                (
                    Cbor::Text("parent_revision_id".into()),
                    Cbor::Text(r.parent_revision_id.clone()),
                ),
                (
                    Cbor::Text("fragment_ids".into()),
                    Cbor::Array(r.fragment_ids.iter().cloned().map(Cbor::Text).collect()),
                ),
            ])
        })
        .collect();
    let mut pairs = vec![
        (
            Cbor::Text("bundle_id".into()),
            Cbor::Text(m.bundle_id.clone()),
        ),
        (
            Cbor::Text("format_version".into()),
            Cbor::UInt(m.format_version as u64),
        ),
        (
            Cbor::Text("created_by".into()),
            Cbor::Text(m.created_by.clone()),
        ),
        (Cbor::Text("objects".into()), Cbor::Array(objects)),
        (Cbor::Text("links".into()), Cbor::Array(links)),
        (Cbor::Text("revisions".into()), Cbor::Array(revs)),
        (
            Cbor::Text("requires_clone_semantics".into()),
            Cbor::Bool(m.requires_clone_semantics),
        ),
    ];
    if !m.volumes.is_empty() {
        let vols = m
            .volumes
            .iter()
            .map(|v| {
                Cbor::Map(vec![
                    (Cbor::Text("index".into()), Cbor::UInt(v.index as u64)),
                    (Cbor::Text("count".into()), Cbor::UInt(v.count as u64)),
                    (Cbor::Text("bytes".into()), Cbor::UInt(v.bytes)),
                    (Cbor::Text("sha256".into()), Cbor::Text(v.sha256.clone())),
                ])
            })
            .collect();
        pairs.push((Cbor::Text("volumes".into()), Cbor::Array(vols)));
    }
    if let Some(enc) = &m.encryption {
        pairs.push((
            Cbor::Text("encryption".into()),
            Cbor::Map(vec![
                (
                    Cbor::Text("algorithm".into()),
                    Cbor::Text(enc.algorithm.clone()),
                ),
                (Cbor::Text("key_id".into()), Cbor::Text(enc.key_id.clone())),
                (
                    Cbor::Text("recipient_public_key".into()),
                    enc.recipient_public_key
                        .clone()
                        .map(Cbor::Text)
                        .unwrap_or(Cbor::Null),
                ),
                (
                    Cbor::Text("ephemeral_public_key".into()),
                    enc.ephemeral_public_key
                        .clone()
                        .map(Cbor::Text)
                        .unwrap_or(Cbor::Null),
                ),
                (
                    Cbor::Text("salt".into()),
                    enc.salt.clone().map(Cbor::Text).unwrap_or(Cbor::Null),
                ),
                (
                    Cbor::Text("iterations".into()),
                    enc.iterations.map(Cbor::UInt).unwrap_or(Cbor::Null),
                ),
                (
                    Cbor::Text("wrapped_key_nonce".into()),
                    Cbor::Text(enc.wrapped_key_nonce.clone()),
                ),
                (
                    Cbor::Text("wrapped_key".into()),
                    Cbor::Text(enc.wrapped_key.clone()),
                ),
                (
                    Cbor::Text("frame_nonce_base".into()),
                    Cbor::Text(enc.frame_nonce_base.clone()),
                ),
            ]),
        ));
    }
    if let Some(sig) = &m.signature {
        pairs.push((
            Cbor::Text("signature".into()),
            Cbor::Map(vec![
                (
                    Cbor::Text("algorithm".into()),
                    Cbor::Text(sig.algorithm.clone()),
                ),
                (Cbor::Text("key_id".into()), Cbor::Text(sig.key_id.clone())),
                (
                    Cbor::Text("public_key".into()),
                    Cbor::Text(sig.public_key.clone()),
                ),
                (
                    Cbor::Text("signature".into()),
                    Cbor::Text(sig.signature.clone()),
                ),
            ]),
        ));
    }
    Cbor::Map(pairs)
}
pub fn manifest_cbor(m: &BundleManifest) -> Vec<u8> {
    cbor_encode(&manifest_to_cbor(m))
}
pub fn manifest_signing_bytes(m: &BundleManifest) -> Vec<u8> {
    let mut unsigned = m.clone();
    unsigned.signature = None;
    manifest_cbor(&unsigned)
}

fn random_bytes<const N: usize>() -> Result<[u8; N], BundleError> {
    let mut out = [0u8; N];
    getrandom::getrandom(&mut out)
        .map_err(|e| BundleError::Cryptography(format!("rng failed: {e}")))?;
    Ok(out)
}

#[derive(Clone)]
pub struct BundleSigningKey {
    key: SigningKey,
}
impl BundleSigningKey {
    pub fn from_seed(seed: [u8; 32]) -> Self {
        Self {
            key: SigningKey::from_bytes(&seed),
        }
    }
    pub fn generate() -> Result<Self, BundleError> {
        Ok(Self::from_seed(random_bytes::<32>()?))
    }
    pub fn public_key_hex(&self) -> String {
        hex_bytes(self.key.verifying_key().as_bytes())
    }
    pub fn sign_manifest(
        &self,
        manifest: &mut BundleManifest,
        key_id: &str,
    ) -> Result<(), BundleError> {
        if safe_id(key_id).is_err() {
            return Err(BundleError::InvalidContainer(
                "invalid signing key_id".into(),
            ));
        }
        let payload = manifest_signing_bytes(manifest);
        let sig = self.key.sign(&payload);
        manifest.signature = Some(BundleSignature {
            algorithm: "ed25519".into(),
            key_id: key_id.to_string(),
            public_key: self.public_key_hex(),
            signature: hex_bytes(&sig.to_bytes()),
        });
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BundleEncryptionTarget {
    Recipient { key_id: String, public_key: String },
    Password { key_id: String, password: String },
}
#[derive(Debug, Clone)]
pub enum BundleSecret {
    Recipient { secret: [u8; 32] },
    Password { password: String },
}
#[derive(Default)]
pub struct BundleWriteSecurity {
    pub signing_key: Option<(BundleSigningKey, String)>,
    pub encryption: Option<BundleEncryptionTarget>,
}

pub fn verify_manifest_signature(manifest: &BundleManifest) -> Result<(), BundleError> {
    let Some(sig) = &manifest.signature else {
        return Ok(());
    };
    if sig.algorithm != "ed25519" {
        return Err(BundleError::Cryptography(format!(
            "unsupported signature algorithm {}",
            sig.algorithm
        )));
    }
    let pub_bytes: [u8; 32] = decode_hex(&sig.public_key)?
        .try_into()
        .map_err(|_| BundleError::InvalidContainer("bad signature public key".into()))?;
    let sig_bytes: [u8; 64] = decode_hex(&sig.signature)?
        .try_into()
        .map_err(|_| BundleError::InvalidContainer("bad signature bytes".into()))?;
    let verifying = VerifyingKey::from_bytes(&pub_bytes)
        .map_err(|e| BundleError::Cryptography(format!("bad public key: {e}")))?;
    let signature = Signature::from_bytes(&sig_bytes);
    verifying
        .verify(&manifest_signing_bytes(manifest), &signature)
        .map_err(|_| BundleError::Cryptography("manifest signature mismatch".into()))
}

fn frame_nonce(base_hex: &str, offset: u64) -> Result<[u8; 12], BundleError> {
    let base = decode_hex(base_hex)?;
    let mut nonce: [u8; 12] = base
        .try_into()
        .map_err(|_| BundleError::InvalidContainer("bad frame nonce base".into()))?;
    let off = offset.to_be_bytes();
    for (i, b) in off.iter().enumerate() {
        nonce[4 + i] ^= b;
    }
    Ok(nonce)
}
fn frame_aad(object_id: &str, content_hash: &str, offset: u64) -> Vec<u8> {
    format!("LOB1-enc-frame-v1|{object_id}|{content_hash}|{offset}").into_bytes()
}
fn encrypt_frame(
    key: &[u8; 32],
    plaintext: Vec<u8>,
    enc: &BundleEncryption,
    object_id: &str,
    content_hash: &str,
    offset: u64,
) -> Result<Vec<u8>, BundleError> {
    let cipher = ChaCha20Poly1305::new(AeadKey::from_slice(key));
    let nonce = frame_nonce(&enc.frame_nonce_base, offset)?;
    cipher
        .encrypt(
            AeadNonce::from_slice(&nonce),
            Payload {
                msg: &plaintext,
                aad: &frame_aad(object_id, content_hash, offset),
            },
        )
        .map_err(|_| BundleError::Cryptography("frame encryption failed".into()))
}
fn decrypt_frame(
    key: &[u8; 32],
    ciphertext: &[u8],
    enc: &BundleEncryption,
    object_id: &str,
    content_hash: &str,
    offset: u64,
) -> Result<Vec<u8>, BundleError> {
    let cipher = ChaCha20Poly1305::new(AeadKey::from_slice(key));
    let nonce = frame_nonce(&enc.frame_nonce_base, offset)?;
    cipher
        .decrypt(
            AeadNonce::from_slice(&nonce),
            Payload {
                msg: ciphertext,
                aad: &frame_aad(object_id, content_hash, offset),
            },
        )
        .map_err(|_| BundleError::Cryptography("frame authentication failed".into()))
}
fn derive_hkdf_key(ikm: &[u8], salt: Option<&[u8]>, info: &[u8]) -> Result<[u8; 32], BundleError> {
    let hk = hkdf::Hkdf::<Sha256>::new(salt, ikm);
    let mut out = [0u8; 32];
    hk.expand(info, &mut out)
        .map_err(|_| BundleError::Cryptography("hkdf expand failed".into()))?;
    Ok(out)
}
fn encrypt_manifest(
    manifest: &mut BundleManifest,
    target: &BundleEncryptionTarget,
) -> Result<[u8; 32], BundleError> {
    let data_key = random_bytes::<32>()?;
    let frame_nonce_base = hex_bytes(&random_bytes::<12>()?);
    let wrapped_nonce = hex_bytes(&random_bytes::<12>()?);
    let (
        algorithm,
        key_id,
        recipient_public_key,
        ephemeral_public_key,
        salt,
        iterations,
        aad,
        wrap_key,
    ) = match target {
        BundleEncryptionTarget::Recipient { key_id, public_key } => {
            if safe_id(key_id).is_err() || !valid_hex(public_key, 32) {
                return Err(BundleError::InvalidContainer(
                    "invalid recipient encryption target".into(),
                ));
            }
            let recipient: [u8; 32] = decode_hex(public_key)?
                .try_into()
                .map_err(|_| BundleError::InvalidContainer("bad recipient key".into()))?;
            let ephemeral_secret = StaticSecret::from(random_bytes::<32>()?);
            let ephemeral_public = XPublicKey::from(&ephemeral_secret);
            let recipient_public = XPublicKey::from(recipient);
            let shared = ephemeral_secret.diffie_hellman(&recipient_public);
            if !shared.was_contributory() {
                return Err(BundleError::Cryptography(
                    "recipient public key produced low-order shared secret".into(),
                ));
            }
            let ephemeral_hex = hex_bytes(ephemeral_public.as_bytes());
            let wrap_key = derive_hkdf_key(
                shared.as_bytes(),
                Some(recipient_public.as_bytes()),
                b"lo-bundle-data-key-v1",
            )?;
            let aad = format!("LOB1-key-wrap-v1|{public_key}|{ephemeral_hex}").into_bytes();
            (
                "x25519-chacha20poly1305-v1".to_string(),
                key_id.clone(),
                Some(public_key.clone()),
                Some(ephemeral_hex),
                None,
                None,
                aad,
                wrap_key,
            )
        }
        BundleEncryptionTarget::Password { key_id, password } => {
            if safe_id(key_id).is_err() || password.is_empty() {
                return Err(BundleError::InvalidContainer(
                    "invalid password encryption target".into(),
                ));
            }
            let salt = random_bytes::<16>()?;
            let iterations = 200_000u64;
            let mut wrap_key = [0u8; 32];
            pbkdf2::pbkdf2_hmac::<Sha256>(
                password.as_bytes(),
                &salt,
                iterations as u32,
                &mut wrap_key,
            );
            let salt_hex = hex_bytes(&salt);
            let aad = format!("LOB1-key-wrap-pw-v1|{salt_hex}|{iterations}").into_bytes();
            (
                "pbkdf2-chacha20poly1305-v1".to_string(),
                key_id.clone(),
                None,
                None,
                Some(salt_hex),
                Some(iterations),
                aad,
                wrap_key,
            )
        }
    };
    let cipher = ChaCha20Poly1305::new(AeadKey::from_slice(&wrap_key));
    let wrapped = cipher
        .encrypt(
            AeadNonce::from_slice(&decode_hex(&wrapped_nonce)?),
            Payload {
                msg: &data_key,
                aad: &aad,
            },
        )
        .map_err(|_| BundleError::Cryptography("data key wrapping failed".into()))?;
    manifest.encryption = Some(BundleEncryption {
        algorithm,
        key_id,
        recipient_public_key,
        ephemeral_public_key,
        salt,
        iterations,
        wrapped_key_nonce: wrapped_nonce,
        wrapped_key: hex_bytes(&wrapped),
        frame_nonce_base,
    });
    Ok(data_key)
}
fn decrypt_manifest_key(
    enc: &BundleEncryption,
    secret: &BundleSecret,
) -> Result<[u8; 32], BundleError> {
    let (aad, wrap_key) = match (enc.algorithm.as_str(), secret) {
        ("x25519-chacha20poly1305-v1", BundleSecret::Recipient { secret }) => {
            let recipient_hex = enc
                .recipient_public_key
                .as_deref()
                .ok_or_else(|| BundleError::InvalidContainer("missing recipient key".into()))?;
            let ephemeral_hex = enc
                .ephemeral_public_key
                .as_deref()
                .ok_or_else(|| BundleError::InvalidContainer("missing ephemeral key".into()))?;
            let ephemeral: [u8; 32] = decode_hex(ephemeral_hex)?
                .try_into()
                .map_err(|_| BundleError::InvalidContainer("bad ephemeral key".into()))?;
            let recipient_public: [u8; 32] = decode_hex(recipient_hex)?
                .try_into()
                .map_err(|_| BundleError::InvalidContainer("bad recipient key".into()))?;
            let static_secret = StaticSecret::from(*secret);
            let expected_public = XPublicKey::from(&static_secret);
            if expected_public.as_bytes() != &recipient_public {
                return Err(BundleError::Cryptography(
                    "recipient secret does not match envelope".into(),
                ));
            }
            let shared = static_secret.diffie_hellman(&XPublicKey::from(ephemeral));
            if !shared.was_contributory() {
                return Err(BundleError::Cryptography(
                    "low-order shared secret rejected".into(),
                ));
            }
            let wrap_key = derive_hkdf_key(
                shared.as_bytes(),
                Some(&recipient_public),
                b"lo-bundle-data-key-v1",
            )?;
            let aad = format!("LOB1-key-wrap-v1|{recipient_hex}|{ephemeral_hex}").into_bytes();
            (aad, wrap_key)
        }
        ("pbkdf2-chacha20poly1305-v1", BundleSecret::Password { password }) => {
            let salt_hex = enc
                .salt
                .as_deref()
                .ok_or_else(|| BundleError::InvalidContainer("missing salt".into()))?;
            let salt = decode_hex(salt_hex)?;
            let iterations = enc
                .iterations
                .ok_or_else(|| BundleError::InvalidContainer("missing iterations".into()))?;
            let mut wrap_key = [0u8; 32];
            pbkdf2::pbkdf2_hmac::<Sha256>(
                password.as_bytes(),
                &salt,
                iterations as u32,
                &mut wrap_key,
            );
            let aad = format!("LOB1-key-wrap-pw-v1|{salt_hex}|{iterations}").into_bytes();
            (aad, wrap_key)
        }
        _ => {
            return Err(BundleError::Cryptography(
                "secret type does not match encryption algorithm".into(),
            ))
        }
    };
    let cipher = ChaCha20Poly1305::new(AeadKey::from_slice(&wrap_key));
    let plain = cipher
        .decrypt(
            AeadNonce::from_slice(&decode_hex(&enc.wrapped_key_nonce)?),
            Payload {
                msg: &decode_hex(&enc.wrapped_key)?,
                aad: &aad,
            },
        )
        .map_err(|_| BundleError::Cryptography("data key unwrap failed".into()))?;
    plain
        .try_into()
        .map_err(|_| BundleError::Cryptography("bad data key length".into()))
}
fn cbor_to_manifest(v: &Cbor, limits: &BundleLimits) -> Result<BundleManifest, BundleError> {
    let m = as_map(v)?;
    let bundle_id = as_str(must_get(m, "bundle_id")?)?;
    safe_id(&bundle_id)?;
    let format_version = as_uint(must_get(m, "format_version")?)? as u32;
    if format_version != FORMAT_VERSION {
        return Err(BundleError::UnsupportedVersion(format_version));
    }
    let created_by = as_str(must_get(m, "created_by")?)?;
    let objects = match must_get(m, "objects")? {
        Cbor::Array(a) => a,
        _ => {
            return Err(BundleError::InvalidContainer(
                "objects must be array".into(),
            ))
        }
    };
    if objects.len() > limits.max_objects {
        return Err(BundleError::ResourceLimit("too many objects".into()));
    }
    let mut out_objects = Vec::new();
    let mut total = 0u64;
    let mut ids = BTreeSet::new();
    for o in objects {
        let om = as_map(o)?;
        let object_id = as_str(must_get(om, "object_id")?)?;
        safe_id(&object_id)?;
        if !ids.insert(object_id.clone()) {
            return Err(BundleError::InvalidContainer("duplicate object id".into()));
        }
        let content_hash = as_str(must_get(om, "content_hash")?)?;
        if !valid_hash(&content_hash) {
            return Err(BundleError::InvalidContainer("bad content hash".into()));
        }
        let size = as_uint(must_get(om, "size")?)?;
        if size > limits.max_object_bytes as u64 {
            return Err(BundleError::ResourceLimit("object too large".into()));
        }
        total = total.saturating_add(size);
        if total > limits.max_total_bytes {
            return Err(BundleError::ResourceLimit(
                "bundle total size exceeded".into(),
            ));
        }
        let compression = as_str(must_get(om, "compression")?)?;
        if !matches!(compression.as_str(), "none" | "zstd-raw" | "zstd") {
            return Err(BundleError::UnsupportedCompression(compression));
        }
        out_objects.push(ManifestObject {
            object_id,
            content_hash,
            size,
            compression,
        });
    }
    let links = match must_get(m, "links")? {
        Cbor::Array(a) => a,
        _ => return Err(BundleError::InvalidContainer("links must be array".into())),
    };
    let mut out_links = Vec::new();
    for l in links {
        let lm = as_map(l)?;
        let lid = as_str(must_get(lm, "link_id")?)?;
        safe_id(&lid)?;
        let sr = as_str(must_get(lm, "source_revision")?)?;
        safe_id(&sr)?;
        let tr = as_str(must_get(lm, "target_revision")?)?;
        safe_id(&tr)?;
        let tp = match map_get(lm, "target_path") {
            Some(Cbor::Text(s)) => {
                safe_id(s)?;
                Some(s.clone())
            }
            Some(Cbor::Null) | None => None,
            _ => return Err(BundleError::InvalidContainer("bad target_path".into())),
        };
        out_links.push(BundleLink {
            link_id: lid,
            source_revision: sr,
            target_revision: tr,
            target_path: tp,
        });
    }
    let revs = match must_get(m, "revisions")? {
        Cbor::Array(a) => a,
        _ => {
            return Err(BundleError::InvalidContainer(
                "revisions must be array".into(),
            ))
        }
    };
    let mut out_revs = Vec::new();
    for r in revs {
        let rm = as_map(r)?;
        let rid = as_str(must_get(rm, "revision_id")?)?;
        safe_id(&rid)?;
        let parent = as_str(must_get(rm, "parent_revision_id")?)?;
        if !parent.is_empty() {
            safe_id(&parent)?;
        }
        let fids = match must_get(rm, "fragment_ids")? {
            Cbor::Array(a) => a.iter().map(|x| as_str(x)).collect::<Result<Vec<_>, _>>()?,
            _ => {
                return Err(BundleError::InvalidContainer(
                    "fragment_ids must be array".into(),
                ))
            }
        };
        for f in &fids {
            safe_id(f)?;
        }
        out_revs.push(BundleRevision {
            revision_id: rid,
            parent_revision_id: parent,
            fragment_ids: fids,
        });
    }
    let requires = match must_get(m, "requires_clone_semantics")? {
        Cbor::Bool(b) => *b,
        _ => {
            return Err(BundleError::InvalidContainer(
                "requires_clone_semantics must be bool".into(),
            ))
        }
    };
    let volumes = match map_get(m, "volumes") {
        None | Some(Cbor::Null) => Vec::new(),
        Some(v) => {
            let arr = match v {
                Cbor::Array(a) => a,
                _ => {
                    return Err(BundleError::InvalidContainer(
                        "volumes must be array".into(),
                    ))
                }
            };
            if arr.len() > 1024 {
                return Err(BundleError::ResourceLimit("too many volumes".into()));
            }
            let mut out = Vec::new();
            let mut total_bytes = 0u64;
            for (pos, item) in arr.iter().enumerate() {
                let vm = as_map(item)?;
                let index = as_uint(must_get(vm, "index")?)? as u32;
                let count = as_uint(must_get(vm, "count")?)? as u32;
                let bytes = as_uint(must_get(vm, "bytes")?)?;
                let sha = as_str(must_get(vm, "sha256")?)?;
                if count as usize != arr.len()
                    || index as usize != pos
                    || bytes == 0
                    || !valid_hash(&sha)
                {
                    return Err(BundleError::InvalidContainer("invalid volume table".into()));
                }
                total_bytes = total_bytes.saturating_add(bytes);
                if total_bytes > limits.max_bundle_bytes {
                    return Err(BundleError::ResourceLimit(
                        "volumes exceed bundle limit".into(),
                    ));
                }
                out.push(VolumeInfo {
                    index,
                    count,
                    bytes,
                    sha256: sha,
                });
            }
            if arr.len() == 1 {
                return Err(BundleError::InvalidContainer(
                    "multi-volume table must list >1 volume".into(),
                ));
            }
            out
        }
    };
    let signature = match map_get(m, "signature") {
        None | Some(Cbor::Null) => None,
        Some(v) => {
            let sm = as_map(v)?;
            let algorithm = as_str(must_get(sm, "algorithm")?)?;
            if algorithm != "ed25519" {
                return Err(BundleError::Cryptography(format!(
                    "unsupported signature algorithm {algorithm}"
                )));
            }
            let key_id = as_str(must_get(sm, "key_id")?)?;
            let public_key = as_str(must_get(sm, "public_key")?)?;
            let signature = as_str(must_get(sm, "signature")?)?;
            if !valid_hex(&public_key, 32) || !valid_hex(&signature, 64) {
                return Err(BundleError::InvalidContainer(
                    "invalid signature encoding".into(),
                ));
            }
            Some(BundleSignature {
                algorithm,
                key_id,
                public_key,
                signature,
            })
        }
    };
    let encryption = match map_get(m, "encryption") {
        None | Some(Cbor::Null) => None,
        Some(v) => {
            let em = as_map(v)?;
            let algorithm = as_str(must_get(em, "algorithm")?)?;
            if !matches!(
                algorithm.as_str(),
                "x25519-chacha20poly1305-v1" | "pbkdf2-chacha20poly1305-v1"
            ) {
                return Err(BundleError::Cryptography(format!(
                    "unsupported encryption algorithm {algorithm}"
                )));
            }
            let key_id = as_str(must_get(em, "key_id")?)?;
            let opt_text = |k: &str| -> Result<Option<String>, BundleError> {
                match map_get(em, k) {
                    None | Some(Cbor::Null) => Ok(None),
                    Some(Cbor::Text(s)) => Ok(Some(s.clone())),
                    _ => Err(BundleError::InvalidContainer(format!("bad {k}"))),
                }
            };
            let recipient_public_key = opt_text("recipient_public_key")?;
            let ephemeral_public_key = opt_text("ephemeral_public_key")?;
            let salt = opt_text("salt")?;
            let iterations = match map_get(em, "iterations") {
                None | Some(Cbor::Null) => None,
                Some(Cbor::UInt(n)) => Some(*n),
                _ => return Err(BundleError::InvalidContainer("bad iterations".into())),
            };
            let wrapped_key_nonce = as_str(must_get(em, "wrapped_key_nonce")?)?;
            let wrapped_key = as_str(must_get(em, "wrapped_key")?)?;
            let frame_nonce_base = as_str(must_get(em, "frame_nonce_base")?)?;
            if !valid_hex(&wrapped_key_nonce, 12)
                || !valid_hex(&wrapped_key, 48)
                || !valid_hex(&frame_nonce_base, 12)
            {
                return Err(BundleError::InvalidContainer(
                    "invalid encryption encoding".into(),
                ));
            }
            if algorithm == "x25519-chacha20poly1305-v1" {
                if recipient_public_key.as_deref().map(|s| valid_hex(s, 32)) != Some(true)
                    || ephemeral_public_key.as_deref().map(|s| valid_hex(s, 32)) != Some(true)
                {
                    return Err(BundleError::InvalidContainer("bad x25519 keys".into()));
                }
            } else if salt.as_deref().map(|s| valid_hex(s, 16)) != Some(true)
                || iterations.map(|n| n < 10_000 || n > 10_000_000) != Some(false)
            {
                return Err(BundleError::InvalidContainer(
                    "bad password encryption parameters".into(),
                ));
            }
            Some(BundleEncryption {
                algorithm,
                key_id,
                recipient_public_key,
                ephemeral_public_key,
                salt,
                iterations,
                wrapped_key_nonce,
                wrapped_key,
                frame_nonce_base,
            })
        }
    };
    Ok(BundleManifest {
        bundle_id,
        format_version,
        created_by,
        objects: out_objects,
        links: out_links,
        revisions: out_revs,
        requires_clone_semantics: requires,
        signature,
        encryption,
        volumes,
    })
}

// ---------------- Writer ----------------
/// Hash bytes the same way bundle objects and IDs are bound.
pub fn content_hash(bytes: &[u8]) -> String {
    sha256_hex(bytes)
}

#[derive(Debug, Clone)]
pub struct WrittenVolumes {
    pub paths: Vec<PathBuf>,
    pub index: Index,
}

pub struct BundleWriter;
impl BundleWriter {
    pub fn write(
        path: &Path,
        manifest: &BundleManifest,
        objects: &[BundleObject],
        limits: &BundleLimits,
    ) -> Result<Index, BundleError> {
        Self::write_with_security(
            path,
            manifest,
            objects,
            limits,
            BundleWriteSecurity::default(),
        )
    }
    pub fn write_with_security(
        path: &Path,
        manifest: &BundleManifest,
        objects: &[BundleObject],
        limits: &BundleLimits,
        security: BundleWriteSecurity,
    ) -> Result<Index, BundleError> {
        if manifest.signature.is_some() || manifest.encryption.is_some() {
            return Err(BundleError::InvalidContainer(
                "manifest security metadata must be produced by the writer".into(),
            ));
        }
        let mut owned = manifest.clone();
        let data_key = match &security.encryption {
            Some(target) => Some(encrypt_manifest(&mut owned, target)?),
            None => None,
        };
        if let Some((key, key_id)) = &security.signing_key {
            key.sign_manifest(&mut owned, key_id)?;
        }
        let manifest = &owned;
        if manifest.format_version != FORMAT_VERSION {
            return Err(BundleError::UnsupportedVersion(manifest.format_version));
        }
        // Validate manifest before writing anything.
        let canonical_manifest = manifest_cbor(manifest);
        if canonical_manifest.len() > limits.max_manifest_bytes {
            return Err(BundleError::ResourceLimit("manifest too large".into()));
        }
        let _ = cbor_to_manifest(
            &decode_cbor_canonical(&canonical_manifest, limits.max_cbor_depth)?,
            limits,
        )?;
        let by_id: BTreeMap<&str, &BundleObject> =
            objects.iter().map(|o| (o.object_id.as_str(), o)).collect();
        if by_id.len() != objects.len() {
            return Err(BundleError::InvalidContainer(
                "duplicate object payload".into(),
            ));
        }
        if by_id.len() > limits.max_objects {
            return Err(BundleError::ResourceLimit("too many objects".into()));
        }
        fs::create_dir_all(parent_dir(path)).map_err(|e| BundleError::Io(e.to_string()))?;
        let (tmp, mut f) = create_temp(path)?;
        let _tmp_guard = TempFilesGuard::from_path(&tmp);
        let mut hasher = Sha256::new();
        let mut write_all =
            |bytes: &[u8], f: &mut File, hasher: &mut Sha256| -> Result<(), BundleError> {
                f.write_all(bytes)
                    .map_err(|e| BundleError::Io(e.to_string()))?;
                hasher.update(bytes);
                Ok(())
            };
        let header = {
            let mut h = Vec::new();
            h.extend_from_slice(MAGIC);
            h.extend_from_slice(&(FORMAT_VERSION as u16).to_le_bytes());
            h.extend_from_slice(&0u16.to_le_bytes());
            h.extend_from_slice(&(canonical_manifest.len() as u32).to_le_bytes());
            h.extend_from_slice(&(manifest.objects.len() as u32).to_le_bytes());
            h
        };
        write_all(&header, &mut f, &mut hasher)?;
        write_all(&canonical_manifest, &mut f, &mut hasher)?;
        let mut file_pos = (HEADER_LEN + canonical_manifest.len()) as u64;
        let mut index = Index {
            entries: BTreeMap::new(),
        };
        let mut total_payload = 0u64;
        for obj_meta in &manifest.objects {
            let obj = by_id.get(obj_meta.object_id.as_str()).ok_or_else(|| {
                BundleError::InvalidContainer(format!("missing payload for {}", obj_meta.object_id))
            })?;
            if obj.bytes.len() as u64 > limits.max_object_bytes as u64 {
                return Err(BundleError::ResourceLimit("object too large".into()));
            }
            if obj.bytes.len() as u64 != obj_meta.size {
                return Err(BundleError::InvalidContainer("object size mismatch".into()));
            }
            if sha256_hex(&obj.bytes) != obj_meta.content_hash {
                return Err(BundleError::BadHash {
                    object: obj_meta.object_id.clone(),
                    expected: obj_meta.content_hash.clone(),
                    actual: sha256_hex(&obj.bytes),
                });
            }
            total_payload += obj_meta.size;
            if total_payload > limits.max_total_bytes {
                return Err(BundleError::ResourceLimit(
                    "bundle total size exceeded".into(),
                ));
            }
            let payload = match obj_meta.compression.as_str() {
                "none" => obj.bytes.clone(),
                "zstd-raw" => zstd_raw_encode(&obj.bytes)?,
                "zstd" => zstd_encode(&obj.bytes)?,
                _ => {
                    return Err(BundleError::UnsupportedCompression(
                        obj_meta.compression.clone(),
                    ))
                }
            };
            let frame_offset = file_pos;
            let payload = if let Some(key) = &data_key {
                let enc = manifest.encryption.as_ref().ok_or_else(|| {
                    BundleError::InvalidContainer("missing encryption metadata".into())
                })?;
                encrypt_frame(
                    key,
                    payload,
                    enc,
                    &obj_meta.object_id,
                    &obj_meta.content_hash,
                    frame_offset,
                )?
            } else {
                payload
            };
            if payload.len() > limits.max_frame_payload {
                return Err(BundleError::ResourceLimit("frame payload too large".into()));
            }
            let frame = Cbor::Map(vec![
                (
                    Cbor::Text("object_id".into()),
                    Cbor::Text(obj_meta.object_id.clone()),
                ),
                (
                    Cbor::Text("content_hash".into()),
                    Cbor::Text(obj_meta.content_hash.clone()),
                ),
                (
                    Cbor::Text("compression".into()),
                    Cbor::Text(obj_meta.compression.clone()),
                ),
                (
                    Cbor::Text("declared_uncompressed_len".into()),
                    Cbor::UInt(obj_meta.size),
                ),
                (Cbor::Text("payload".into()), Cbor::Bytes(payload)),
            ]);
            let frame_bytes = cbor_encode(&frame);
            let frame_len = u32::try_from(frame_bytes.len())
                .map_err(|_| BundleError::ResourceLimit("frame too large".into()))?;
            if frame_bytes.len() > limits.max_frame_payload + 1024 {
                return Err(BundleError::ResourceLimit("frame too large".into()));
            }
            write_all(&frame_len.to_le_bytes(), &mut f, &mut hasher)?;
            write_all(&frame_bytes, &mut f, &mut hasher)?;
            file_pos += 4 + frame_len as u64;
            index
                .entries
                .entry(obj_meta.object_id.clone())
                .or_default()
                .push(IndexEntry {
                    object_id: obj_meta.object_id.clone(),
                    frame_offset,
                    frame_len,
                    content_hash: obj_meta.content_hash.clone(),
                });
        }
        let index_cbor = index_to_cbor(&index);
        let index_offset = file_pos;
        write_all(&index_cbor, &mut f, &mut hasher)?;
        let bundle_hash = hasher.finalize();
        let mut footer = Vec::new();
        footer.extend_from_slice(&index_offset.to_le_bytes());
        footer.extend_from_slice(&(index_cbor.len() as u32).to_le_bytes());
        footer.extend_from_slice(&(index.entries.len() as u32).to_le_bytes());
        footer.extend_from_slice(&bundle_hash);
        f.write_all(&footer)
            .map_err(|e| BundleError::Io(e.to_string()))?;
        f.sync_all().map_err(|e| BundleError::Io(e.to_string()))?;
        drop(f);
        replace_file(&tmp, path).map_err(|e| BundleError::Io(e.to_string()))?;
        sync_parent(path).map_err(|e| BundleError::Io(e.to_string()))?;
        Ok(index)
    }
    /// Write a multi-volume container. Volumes are named `<base>.part000`,
    /// `.part001`, ... and concatenated frames form the logical stream described
    /// by the manifest `volumes` table. Volume 0 also holds header+manifest;
    /// the last volume holds index+footer.
    pub fn write_volumes(
        base_path: &Path,
        manifest: &BundleManifest,
        objects: &[BundleObject],
        limits: &BundleLimits,
        security: BundleWriteSecurity,
        max_volume_bytes: u64,
    ) -> Result<WrittenVolumes, BundleError> {
        if manifest.signature.is_some()
            || manifest.encryption.is_some()
            || !manifest.volumes.is_empty()
        {
            return Err(BundleError::InvalidContainer(
                "manifest security/volume metadata must be produced by the writer".into(),
            ));
        }
        if max_volume_bytes == 0 {
            return Err(BundleError::ResourceLimit(
                "max_volume_bytes must be > 0".into(),
            ));
        }
        if manifest.format_version != FORMAT_VERSION {
            return Err(BundleError::UnsupportedVersion(manifest.format_version));
        }
        let mut owned = manifest.clone();
        let data_key = match &security.encryption {
            Some(target) => Some(encrypt_manifest(&mut owned, target)?),
            None => None,
        };
        if let Some((key, key_id)) = &security.signing_key {
            owned.signature = Some(BundleSignature {
                algorithm: "ed25519".into(),
                key_id: key_id.clone(),
                public_key: key.public_key_hex(),
                signature: "0".repeat(128),
            });
        }
        let by_id: BTreeMap<&str, &BundleObject> =
            objects.iter().map(|o| (o.object_id.as_str(), o)).collect();
        if by_id.len() != objects.len() {
            return Err(BundleError::InvalidContainer(
                "duplicate object payload".into(),
            ));
        }
        if by_id.len() > limits.max_objects {
            return Err(BundleError::ResourceLimit("too many objects".into()));
        }
        let mut prepared: Vec<(Vec<u8>, Vec<u8>)> = Vec::new();
        let mut frame_lengths: Vec<u64> = Vec::new();
        let mut total_payload = 0u64;
        for obj_meta in &owned.objects {
            let obj = by_id.get(obj_meta.object_id.as_str()).ok_or_else(|| {
                BundleError::InvalidContainer(format!("missing payload for {}", obj_meta.object_id))
            })?;
            if obj.bytes.len() as u64 > limits.max_object_bytes as u64 {
                return Err(BundleError::ResourceLimit("object too large".into()));
            }
            if obj.bytes.len() as u64 != obj_meta.size {
                return Err(BundleError::InvalidContainer("object size mismatch".into()));
            }
            if sha256_hex(&obj.bytes) != obj_meta.content_hash {
                return Err(BundleError::BadHash {
                    object: obj_meta.object_id.clone(),
                    expected: obj_meta.content_hash.clone(),
                    actual: sha256_hex(&obj.bytes),
                });
            }
            total_payload += obj_meta.size;
            if total_payload > limits.max_total_bytes {
                return Err(BundleError::ResourceLimit(
                    "bundle total size exceeded".into(),
                ));
            }
            let payload = match obj_meta.compression.as_str() {
                "none" => obj.bytes.clone(),
                "zstd-raw" => zstd_raw_encode(&obj.bytes)?,
                "zstd" => zstd_encode(&obj.bytes)?,
                _ => {
                    return Err(BundleError::UnsupportedCompression(
                        obj_meta.compression.clone(),
                    ))
                }
            };
            let enc_len = if data_key.is_some() { 16usize } else { 0 };
            let payload_len = payload.len() + enc_len;
            if payload_len > limits.max_frame_payload {
                return Err(BundleError::ResourceLimit("frame payload too large".into()));
            }
            let dummy_frame = Cbor::Map(vec![
                (
                    Cbor::Text("object_id".into()),
                    Cbor::Text(obj_meta.object_id.clone()),
                ),
                (
                    Cbor::Text("content_hash".into()),
                    Cbor::Text(obj_meta.content_hash.clone()),
                ),
                (
                    Cbor::Text("compression".into()),
                    Cbor::Text(obj_meta.compression.clone()),
                ),
                (
                    Cbor::Text("declared_uncompressed_len".into()),
                    Cbor::UInt(obj_meta.size),
                ),
                (
                    Cbor::Text("payload".into()),
                    Cbor::Bytes(vec![0u8; payload_len]),
                ),
            ]);
            let frame_len = cbor_encode(&dummy_frame).len() as u64;
            if 4 + frame_len > max_volume_bytes {
                return Err(BundleError::ResourceLimit(
                    "frame exceeds volume size".into(),
                ));
            }
            frame_lengths.push(4 + frame_len);
            prepared.push((payload, obj_meta.object_id.as_bytes().to_vec()));
        }
        // Plan deterministic volume boundaries over frame bytes.
        let mut chunks: Vec<(usize, usize, u64)> = Vec::new();
        let mut start = 0usize;
        let mut bytes = 0u64;
        for (i, flen) in frame_lengths.iter().enumerate() {
            if bytes > 0 && bytes + flen > max_volume_bytes {
                chunks.push((start, i, bytes));
                start = i;
                bytes = 0;
            }
            bytes += flen;
        }
        if start < frame_lengths.len() {
            chunks.push((start, frame_lengths.len(), bytes));
        }
        if chunks.len() < 2 {
            return Err(BundleError::ResourceLimit(
                "multi-volume write requires at least two volumes".into(),
            ));
        }
        let count = chunks.len() as u32;
        owned.volumes = chunks
            .iter()
            .enumerate()
            .map(|(i, (_, _, b))| VolumeInfo {
                index: i as u32,
                count,
                bytes: *b,
                sha256: "0".repeat(64),
            })
            .collect();
        let placeholder_manifest = manifest_cbor(&owned);
        if placeholder_manifest.len() > limits.max_manifest_bytes {
            return Err(BundleError::ResourceLimit("manifest too large".into()));
        }
        let _ = cbor_to_manifest(
            &decode_cbor_canonical(&placeholder_manifest, limits.max_cbor_depth)?,
            limits,
        )?;
        let base = (HEADER_LEN + placeholder_manifest.len()) as u64;
        let mut frames: Vec<Vec<u8>> = Vec::new();
        let mut index = Index {
            entries: BTreeMap::new(),
        };
        let mut offset = base;
        for (pos, obj_meta) in owned.objects.iter().enumerate() {
            let payload = prepared[pos].0.clone();
            let payload = if let Some(key) = &data_key {
                let enc = owned.encryption.as_ref().ok_or_else(|| {
                    BundleError::InvalidContainer("missing encryption metadata".into())
                })?;
                encrypt_frame(
                    key,
                    payload,
                    enc,
                    &obj_meta.object_id,
                    &obj_meta.content_hash,
                    offset,
                )?
            } else {
                payload
            };
            let frame = Cbor::Map(vec![
                (
                    Cbor::Text("object_id".into()),
                    Cbor::Text(obj_meta.object_id.clone()),
                ),
                (
                    Cbor::Text("content_hash".into()),
                    Cbor::Text(obj_meta.content_hash.clone()),
                ),
                (
                    Cbor::Text("compression".into()),
                    Cbor::Text(obj_meta.compression.clone()),
                ),
                (
                    Cbor::Text("declared_uncompressed_len".into()),
                    Cbor::UInt(obj_meta.size),
                ),
                (Cbor::Text("payload".into()), Cbor::Bytes(payload)),
            ]);
            let frame_bytes = cbor_encode(&frame);
            let frame_len = u32::try_from(frame_bytes.len())
                .map_err(|_| BundleError::ResourceLimit("frame too large".into()))?;
            if frame_bytes.len() > limits.max_frame_payload + 1024 {
                return Err(BundleError::ResourceLimit("frame too large".into()));
            }
            let mut prefixed = Vec::with_capacity(4 + frame_bytes.len());
            prefixed.extend_from_slice(&frame_len.to_le_bytes());
            prefixed.extend_from_slice(&frame_bytes);
            if prefixed.len() as u64 != frame_lengths[pos] {
                return Err(BundleError::InvalidContainer("frame length changed".into()));
            }
            index
                .entries
                .entry(obj_meta.object_id.clone())
                .or_default()
                .push(IndexEntry {
                    object_id: obj_meta.object_id.clone(),
                    frame_offset: offset,
                    frame_len,
                    content_hash: obj_meta.content_hash.clone(),
                });
            offset += prefixed.len() as u64;
            frames.push(prefixed);
        }
        // Finalize volume payload hashes.
        let mut chunks_bytes: Vec<Vec<u8>> = Vec::new();
        for (i, (s, e, expect_len)) in chunks.iter().enumerate() {
            let mut chunk = Vec::new();
            for f in &frames[*s..*e] {
                chunk.extend_from_slice(f);
            }
            if chunk.len() as u64 != *expect_len {
                return Err(BundleError::InvalidContainer("volume size changed".into()));
            }
            owned.volumes[i].sha256 = sha256_hex(&chunk);
            chunks_bytes.push(chunk);
        }
        let unsigned_len = manifest_cbor(&owned).len();
        if unsigned_len != placeholder_manifest.len() {
            return Err(BundleError::InvalidContainer(
                "manifest length changed".into(),
            ));
        }
        if let Some((key, key_id)) = &security.signing_key {
            key.sign_manifest(&mut owned, key_id)?;
        }
        let final_manifest = manifest_cbor(&owned);
        if final_manifest.len() != placeholder_manifest.len() {
            return Err(BundleError::InvalidContainer(
                "signed manifest length changed".into(),
            ));
        }
        let header = {
            let mut h = Vec::new();
            h.extend_from_slice(MAGIC);
            h.extend_from_slice(&(FORMAT_VERSION as u16).to_le_bytes());
            h.extend_from_slice(&0u16.to_le_bytes());
            h.extend_from_slice(&(final_manifest.len() as u32).to_le_bytes());
            h.extend_from_slice(&(owned.objects.len() as u32).to_le_bytes());
            h
        };
        let index_cbor = index_to_cbor(&index);
        let index_offset = base + chunks.iter().map(|c| c.2).sum::<u64>();
        let mut hasher = Sha256::new();
        let mut paths = Vec::new();
        let mut temps = TempFilesGuard::new();
        for i in 0..count as usize {
            let path = PathBuf::from(format!("{}.part{:03}", base_path.display(), i));
            fs::create_dir_all(parent_dir(&path)).map_err(|e| BundleError::Io(e.to_string()))?;
            let (tmp, mut f) = create_temp(&path)?;
            temps.push(tmp);
            if i == 0 {
                f.write_all(&header)
                    .map_err(|e| BundleError::Io(e.to_string()))?;
                hasher.update(&header);
                f.write_all(&final_manifest)
                    .map_err(|e| BundleError::Io(e.to_string()))?;
                hasher.update(&final_manifest);
            }
            f.write_all(&chunks_bytes[i])
                .map_err(|e| BundleError::Io(e.to_string()))?;
            hasher.update(&chunks_bytes[i]);
            if i + 1 == count as usize {
                f.write_all(&index_cbor)
                    .map_err(|e| BundleError::Io(e.to_string()))?;
                hasher.update(&index_cbor);
            }
            f.sync_all().map_err(|e| BundleError::Io(e.to_string()))?;
            drop(f);
            paths.push(path);
        }
        let bundle_hash = hasher.finalize();
        let mut footer = Vec::new();
        footer.extend_from_slice(&index_offset.to_le_bytes());
        footer.extend_from_slice(&(index_cbor.len() as u32).to_le_bytes());
        footer.extend_from_slice(&(index.entries.len() as u32).to_le_bytes());
        footer.extend_from_slice(&bundle_hash);
        if let Some(last_tmp) = temps.paths().last() {
            let mut f = OpenOptions::new()
                .append(true)
                .open(last_tmp)
                .map_err(|e| BundleError::Io(e.to_string()))?;
            f.write_all(&footer)
                .map_err(|e| BundleError::Io(e.to_string()))?;
            f.sync_all().map_err(|e| BundleError::Io(e.to_string()))?;
        }
        for path in &paths {
            if path.is_dir() {
                return Err(BundleError::Io(format!(
                    "destination is a directory: {}",
                    path.display()
                )));
            }
        }
        let mut backups: Vec<(PathBuf, PathBuf)> = Vec::new();
        let mut placed: Vec<PathBuf> = Vec::new();
        let promote = (|| -> Result<(), BundleError> {
            for path in &paths {
                let backup = sidecar_path(path, "bak")?;
                match fs::rename(path, &backup) {
                    Ok(()) => backups.push((path.clone(), backup)),
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => return Err(BundleError::Io(e.to_string())),
                }
            }
            for (tmp, path) in temps.paths().iter().zip(paths.iter()) {
                fs::rename(tmp, path).map_err(|e| BundleError::Io(e.to_string()))?;
                placed.push(path.clone());
            }
            Ok(())
        })();
        if let Err(e) = promote {
            for path in placed.iter().rev() {
                let _ = fs::remove_file(path);
            }
            for (target, backup) in backups.iter().rev() {
                let _ = fs::rename(backup, target);
            }
            return Err(e);
        }
        for (_, backup) in &backups {
            let _ = fs::remove_file(backup);
        }
        sync_parent(base_path).map_err(|e| BundleError::Io(e.to_string()))?;
        Ok(WrittenVolumes { paths, index })
    }
}
fn parent_dir(path: &Path) -> &Path {
    path.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
}

fn sidecar_path(path: &Path, kind: &str) -> Result<PathBuf, BundleError> {
    let nonce = hex_bytes(&random_bytes::<16>()?);
    Ok(PathBuf::from(format!("{}.{kind}-{nonce}", path.display())))
}

fn temp_path(path: &Path) -> Result<PathBuf, BundleError> {
    sidecar_path(path, "tmp")
}

fn create_temp(path: &Path) -> Result<(PathBuf, File), BundleError> {
    for _ in 0..8 {
        let tmp = temp_path(path)?;
        match OpenOptions::new().write(true).create_new(true).open(&tmp) {
            Ok(file) => return Ok((tmp, file)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(BundleError::Io(e.to_string())),
        }
    }
    Err(BundleError::Io(
        "could not allocate a unique temporary bundle file".into(),
    ))
}

struct TempFilesGuard {
    paths: Vec<PathBuf>,
}

impl TempFilesGuard {
    fn new() -> Self {
        Self { paths: Vec::new() }
    }

    fn from_path(path: &Path) -> Self {
        Self {
            paths: vec![path.to_path_buf()],
        }
    }

    fn push(&mut self, path: PathBuf) {
        self.paths.push(path);
    }

    fn paths(&self) -> &[PathBuf] {
        &self.paths
    }
}

impl Drop for TempFilesGuard {
    fn drop(&mut self) {
        for path in &self.paths {
            let _ = fs::remove_file(path);
        }
    }
}

fn sync_dir(dir: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        File::open(dir)?.sync_all()?;
    }
    #[cfg(not(unix))]
    let _ = dir;
    Ok(())
}

fn sync_parent(path: &Path) -> std::io::Result<()> {
    sync_dir(parent_dir(path))
}

fn replace_file(tmp: &Path, dst: &Path) -> std::io::Result<()> {
    fs::rename(tmp, dst)
}

fn index_to_cbor(index: &Index) -> Vec<u8> {
    let mut map = Vec::new();
    for (oid, entries) in &index.entries {
        let arr = entries
            .iter()
            .map(|e| {
                Cbor::Map(vec![
                    (
                        Cbor::Text("frame_offset".into()),
                        Cbor::UInt(e.frame_offset),
                    ),
                    (
                        Cbor::Text("frame_len".into()),
                        Cbor::UInt(e.frame_len as u64),
                    ),
                    (
                        Cbor::Text("content_hash".into()),
                        Cbor::Text(e.content_hash.clone()),
                    ),
                ])
            })
            .collect();
        map.push((Cbor::Text(oid.clone()), Cbor::Array(arr)));
    }
    cbor_encode(&Cbor::Map(map))
}
fn index_from_cbor(v: &Cbor, limits: &BundleLimits) -> Result<Index, BundleError> {
    let m = as_map(v)?;
    if m.len() > limits.max_index_entries {
        return Err(BundleError::ResourceLimit("index too large".into()));
    }
    let mut entries = BTreeMap::new();
    for (k, v) in m {
        let oid = as_text(k)?.to_string();
        safe_id(&oid)?;
        let arr = match v {
            Cbor::Array(a) => a,
            _ => {
                return Err(BundleError::InvalidContainer(
                    "index entry must be array".into(),
                ))
            }
        };
        let mut v_entries = Vec::new();
        for e in arr {
            let em = as_map(e)?;
            let off = as_uint(must_get(em, "frame_offset")?)?;
            let len = as_uint(must_get(em, "frame_len")?)?;
            let hash = as_str(must_get(em, "content_hash")?)?;
            if !valid_hash(&hash) {
                return Err(BundleError::InvalidContainer("bad index hash".into()));
            }
            v_entries.push(IndexEntry {
                object_id: oid.clone(),
                frame_offset: off,
                frame_len: u32::try_from(len)
                    .map_err(|_| BundleError::ResourceLimit("index frame length".into()))?,
                content_hash: hash,
            });
        }
        entries.insert(oid, v_entries);
    }
    Ok(Index { entries })
}

// ---------------- Reader ----------------
#[derive(Debug, Clone)]
pub struct VolumeSlice {
    pub path: PathBuf,
    pub logical_start: u64,
    pub file_start: u64,
    pub len: u64,
}
fn read_exact_slices(
    slices: &[VolumeSlice],
    mut offset: u64,
    mut buf: &mut [u8],
) -> Result<(), BundleError> {
    while !buf.is_empty() {
        let sl = slices
            .iter()
            .find(|s| offset >= s.logical_start && offset < s.logical_start.saturating_add(s.len))
            .ok_or_else(|| BundleError::Truncated("logical offset outside bundle".into()))?;
        let within = offset - sl.logical_start;
        let avail = (sl.len - within).min(buf.len() as u64) as usize;
        let mut f = File::open(&sl.path).map_err(|e| BundleError::Io(e.to_string()))?;
        f.seek(SeekFrom::Start(sl.file_start + within))
            .map_err(|e| BundleError::Io(e.to_string()))?;
        let (head, tail) = buf.split_at_mut(avail);
        f.read_exact(head)
            .map_err(|_| BundleError::Truncated("unexpected eof".into()))?;
        offset += avail as u64;
        buf = tail;
    }
    Ok(())
}
fn hash_slices(slices: &[VolumeSlice], start: u64, end: u64) -> Result<[u8; 32], BundleError> {
    let mut hasher = Sha256::new();
    let mut pos = start;
    let mut buf = [0u8; 64 * 1024];
    while pos < end {
        let n = ((end - pos).min(buf.len() as u64)) as usize;
        read_exact_slices(slices, pos, &mut buf[..n])?;
        hasher.update(&buf[..n]);
        pos += n as u64;
    }
    let out = hasher.finalize();
    let mut arr = [0u8; 32];
    arr.copy_from_slice(&out);
    Ok(arr)
}

#[derive(Debug)]
pub struct BundleReader {
    path: PathBuf,
    pub slices: Vec<VolumeSlice>,
    limits: BundleLimits,
    pub manifest: BundleManifest,
    pub index: Index,
    pub footer_hash: String,
    pub index_offset: u64,
    pub index_len: u32,
    data_key: Option<[u8; 32]>,
}
impl BundleReader {
    pub fn open(path: &Path, limits: BundleLimits) -> Result<Self, BundleError> {
        Self::open_impl(&[path.to_path_buf()], limits, None, false)
    }
    pub fn open_with_secret(
        path: &Path,
        limits: BundleLimits,
        secret: &BundleSecret,
    ) -> Result<Self, BundleError> {
        Self::open_impl(&[path.to_path_buf()], limits, Some(secret), false)
    }
    pub fn open_volumes(paths: &[PathBuf], limits: BundleLimits) -> Result<Self, BundleError> {
        Self::open_impl(paths, limits, None, true)
    }
    pub fn open_volumes_with_secret(
        paths: &[PathBuf],
        limits: BundleLimits,
        secret: &BundleSecret,
    ) -> Result<Self, BundleError> {
        Self::open_impl(paths, limits, Some(secret), true)
    }
    fn open_impl(
        paths: &[PathBuf],
        limits: BundleLimits,
        secret: Option<&BundleSecret>,
        allow_multi: bool,
    ) -> Result<Self, BundleError> {
        if paths.is_empty() {
            return Err(BundleError::InvalidContainer("no bundle volume".into()));
        }
        let path = &paths[0];
        let meta = fs::metadata(path).map_err(|e| BundleError::Io(e.to_string()))?;
        let file_len = meta.len();
        if file_len < HEADER_LEN as u64 {
            return Err(BundleError::Truncated("bundle shorter than header".into()));
        }
        if !allow_multi && file_len > limits.max_bundle_bytes {
            return Err(BundleError::ResourceLimit("bundle too large".into()));
        }
        let mut f = File::open(path).map_err(|e| BundleError::Io(e.to_string()))?;
        let mut header = [0u8; HEADER_LEN];
        f.read_exact(&mut header)
            .map_err(|e| BundleError::Io(e.to_string()))?;
        if &header[0..8] != MAGIC {
            return Err(BundleError::InvalidContainer("bad bundle magic".into()));
        }
        let version = u16::from_le_bytes([header[8], header[9]]) as u32;
        if version != FORMAT_VERSION {
            return Err(BundleError::UnsupportedVersion(version));
        }
        let manifest_len =
            u32::from_le_bytes([header[12], header[13], header[14], header[15]]) as usize;
        if manifest_len > limits.max_manifest_bytes {
            return Err(BundleError::ResourceLimit("manifest too large".into()));
        }
        if (HEADER_LEN + manifest_len) as u64 > file_len {
            return Err(BundleError::Truncated("manifest exceeds container".into()));
        }
        let mut manifest_bytes = vec![0u8; manifest_len];
        f.read_exact(&mut manifest_bytes)
            .map_err(|e| BundleError::Io(e.to_string()))?;
        let manifest_val = decode_cbor_canonical(&manifest_bytes, limits.max_cbor_depth)?;
        let manifest = cbor_to_manifest(&manifest_val, &limits)?;
        verify_manifest_signature(&manifest)?;
        let data_key = match &manifest.encryption {
            Some(enc) => {
                let secret = secret.ok_or(BundleError::EncryptedBundleRequiresKey)?;
                Some(decrypt_manifest_key(enc, secret)?)
            }
            None => None,
        };
        let base = (HEADER_LEN + manifest_len) as u64;
        let mut slices: Vec<VolumeSlice> = Vec::new();
        let mut footer = [0u8; FOOTER_LEN];
        let mut index_offset;
        let mut index_len;
        let mut index_count;
        let mut bundle_hash: [u8; 32];
        if manifest.volumes.is_empty() {
            if paths.len() != 1 || !allow_multi && false {
                return Err(BundleError::InvalidContainer(
                    "unexpected extra volume paths".into(),
                ));
            }
            if file_len < (HEADER_LEN + FOOTER_LEN) as u64 {
                return Err(BundleError::Truncated(
                    "bundle shorter than header+footer".into(),
                ));
            }
            slices.push(VolumeSlice {
                path: path.clone(),
                logical_start: 0,
                file_start: 0,
                len: file_len,
            });
            read_exact_slices(&slices, file_len - FOOTER_LEN as u64, &mut footer)?;
            index_offset = u64::from_le_bytes(footer[0..8].try_into().unwrap());
            index_len = u32::from_le_bytes(footer[8..12].try_into().unwrap());
            index_count = u32::from_le_bytes(footer[12..16].try_into().unwrap());
            bundle_hash = footer[16..48].try_into().unwrap();
            let data_end = file_len - FOOTER_LEN as u64;
            if index_offset > data_end || index_offset + index_len as u64 != data_end {
                return Err(BundleError::Truncated(
                    "index bounds outside container".into(),
                ));
            }
            if index_offset < base {
                return Err(BundleError::InvalidContainer(
                    "index overlaps manifest".into(),
                ));
            }
        } else {
            if !allow_multi {
                return Err(BundleError::InvalidContainer(
                    "multi-volume bundle requires open_volumes".into(),
                ));
            }
            let vols = &manifest.volumes;
            if paths.len() != vols.len() {
                return Err(BundleError::InvalidContainer(
                    "multi-volume bundle is missing volumes".into(),
                ));
            }
            let mut seen = BTreeSet::new();
            for p in paths {
                let canon = fs::canonicalize(p)
                    .map_err(|e| BundleError::Io(e.to_string()))?
                    .to_string_lossy()
                    .to_string();
                if !seen.insert(canon) {
                    return Err(BundleError::InvalidContainer(
                        "duplicate volume path".into(),
                    ));
                }
            }
            let n = vols.len();
            if n < 2 {
                return Err(BundleError::InvalidContainer("invalid volume count".into()));
            }
            let last_meta =
                fs::metadata(&paths[n - 1]).map_err(|e| BundleError::Io(e.to_string()))?;
            if last_meta.len() < FOOTER_LEN as u64 {
                return Err(BundleError::Truncated(
                    "last volume shorter than footer".into(),
                ));
            }
            let mut lf = File::open(&paths[n - 1]).map_err(|e| BundleError::Io(e.to_string()))?;
            lf.seek(SeekFrom::End(-(FOOTER_LEN as i64)))
                .map_err(|e| BundleError::Io(e.to_string()))?;
            lf.read_exact(&mut footer)
                .map_err(|e| BundleError::Io(e.to_string()))?;
            index_offset = u64::from_le_bytes(footer[0..8].try_into().unwrap());
            index_len = u32::from_le_bytes(footer[8..12].try_into().unwrap());
            index_count = u32::from_le_bytes(footer[12..16].try_into().unwrap());
            bundle_hash = footer[16..48].try_into().unwrap();
            slices.push(VolumeSlice {
                path: paths[0].clone(),
                logical_start: 0,
                file_start: 0,
                len: base,
            });
            let mut total = 0u64;
            for i in 0..n {
                let v = &vols[i];
                if v.index != i as u32 || v.count != n as u32 || v.bytes == 0 {
                    return Err(BundleError::InvalidContainer("invalid volume table".into()));
                }
                let md = fs::metadata(&paths[i]).map_err(|e| BundleError::Io(e.to_string()))?;
                if i == 0 {
                    if md.len() != base + v.bytes {
                        return Err(BundleError::Truncated("volume 0 size mismatch".into()));
                    }
                } else if i + 1 < n {
                    if md.len() != v.bytes {
                        return Err(BundleError::Truncated("middle volume size mismatch".into()));
                    }
                } else {
                    if md.len() != v.bytes + index_len as u64 + FOOTER_LEN as u64 {
                        return Err(BundleError::Truncated("last volume size mismatch".into()));
                    }
                }
                let logical_start = base + total;
                let file_start = if i == 0 { base } else { 0 };
                slices.push(VolumeSlice {
                    path: paths[i].clone(),
                    logical_start,
                    file_start,
                    len: v.bytes,
                });
                total = total.saturating_add(v.bytes);
                if total > limits.max_bundle_bytes {
                    return Err(BundleError::ResourceLimit(
                        "volumes exceed bundle limit".into(),
                    ));
                }
            }
            let data_end = base + total;
            if index_offset != data_end
                || index_offset
                    .saturating_add(index_len as u64)
                    .saturating_add(FOOTER_LEN as u64)
                    != data_end
                        .saturating_add(index_len as u64)
                        .saturating_add(FOOTER_LEN as u64)
                || data_end
                    .saturating_add(index_len as u64)
                    .saturating_add(FOOTER_LEN as u64)
                    > limits.max_bundle_bytes
            {
                return Err(BundleError::Truncated(
                    "volume index bounds outside container".into(),
                ));
            }
            let last = &vols[n - 1];
            slices.push(VolumeSlice {
                path: paths[n - 1].clone(),
                logical_start: data_end,
                file_start: last.bytes,
                len: index_len as u64,
            });
        }
        let data_end = index_offset;
        let content_end = data_end
            .checked_add(index_len as u64)
            .ok_or_else(|| BundleError::Truncated("bundle offsets overflow".into()))?;
        let actual_hash = hash_slices(&slices, 0, content_end)?;
        if actual_hash.as_slice() != bundle_hash {
            return Err(BundleError::BadHash {
                object: "bundle-footer".into(),
                expected: hex_bytes(&bundle_hash),
                actual: format!("{:x}", Sha256::digest(actual_hash)),
            });
        }
        if !manifest.volumes.is_empty() {
            for (i, v) in manifest.volumes.iter().enumerate() {
                let sl = &slices[i + 1];
                let actual = sha256_hex(&{
                    let mut buf = vec![0u8; v.bytes as usize];
                    read_exact_slices(&slices, sl.logical_start, &mut buf)?;
                    buf
                });
                if actual != v.sha256 {
                    return Err(BundleError::BadHash {
                        object: format!("volume-{i}"),
                        expected: v.sha256.clone(),
                        actual,
                    });
                }
            }
        }
        let mut index_bytes = vec![0u8; index_len as usize];
        read_exact_slices(&slices, data_end, &mut index_bytes)?;
        let index_val = decode_cbor_canonical(&index_bytes, limits.max_cbor_depth)?;
        let index = index_from_cbor(&index_val, &limits)?;
        if index.entries.len() != index_count as usize {
            return Err(BundleError::InvalidContainer("index count mismatch".into()));
        }
        for (oid, entries) in &index.entries {
            if !manifest.objects.iter().any(|o| &o.object_id == oid) {
                return Err(BundleError::InvalidContainer(
                    "index object missing from manifest".into(),
                ));
            }
            for e in entries {
                if e.frame_offset < base || e.frame_offset + 4 + e.frame_len as u64 > index_offset {
                    return Err(BundleError::Truncated(
                        "index frame offset out of range".into(),
                    ));
                }
            }
        }
        for o in &manifest.objects {
            if !index.entries.contains_key(&o.object_id) {
                return Err(BundleError::InvalidContainer(
                    "manifest object missing from index".into(),
                ));
            }
        }
        Ok(Self {
            path: path.to_path_buf(),
            slices,
            limits,
            manifest,
            index,
            footer_hash: hex_bytes(&bundle_hash),
            index_offset,
            index_len,
            data_key,
        })
    }

    pub fn frame_at(&self, offset: u64) -> Result<(String, Vec<u8>), BundleError> {
        let mut lenb = [0u8; 4];
        read_exact_slices(&self.slices, offset, &mut lenb)?;
        let len = u32::from_le_bytes(lenb) as usize;
        if len > self.limits.max_frame_payload + 1024 {
            return Err(BundleError::ResourceLimit("frame too large".into()));
        }
        if offset + 4 + len as u64 > self.index_offset {
            return Err(BundleError::Truncated("frame extends past index".into()));
        }
        let mut bytes = vec![0u8; len];
        read_exact_slices(&self.slices, offset + 4, &mut bytes)?;
        let val = decode_cbor_canonical(&bytes, self.limits.max_cbor_depth)?;
        let m = as_map(&val)?;
        let object_id = as_str(must_get(m, "object_id")?)?;
        let content_hash = as_str(must_get(m, "content_hash")?)?;
        let compression = as_str(must_get(m, "compression")?)?;
        let declared = as_uint(must_get(m, "declared_uncompressed_len")?)?;
        let mut payload = match must_get(m, "payload")? {
            Cbor::Bytes(b) => b.clone(),
            _ => {
                return Err(BundleError::InvalidContainer(
                    "frame payload must be bytes".into(),
                ))
            }
        };
        if let Some(enc) = &self.manifest.encryption {
            let key = self
                .data_key
                .as_ref()
                .ok_or(BundleError::EncryptedBundleRequiresKey)?;
            payload = decrypt_frame(key, &payload, enc, &object_id, &content_hash, offset)?;
        }
        if payload.len() > self.limits.max_frame_payload {
            return Err(BundleError::ResourceLimit("frame payload too large".into()));
        }
        let data = match compression.as_str() {
            "none" => {
                if declared != payload.len() as u64 {
                    return Err(BundleError::InvalidContainer(
                        "declared length mismatch".into(),
                    ));
                }
                payload
            }
            "zstd-raw" => zstd_raw_decode(
                &payload,
                declared,
                self.limits.max_object_bytes,
                self.limits.max_compression_ratio,
            )?,
            "zstd" => zstd_decode(
                &payload,
                declared,
                self.limits.max_object_bytes,
                self.limits.max_compression_ratio,
            )?,
            other => return Err(BundleError::UnsupportedCompression(other.into())),
        };
        let actual = sha256_hex(&data);
        if actual != content_hash {
            return Err(BundleError::BadHash {
                object: object_id.clone(),
                expected: content_hash,
                actual,
            });
        }
        Ok((object_id, data))
    }

    pub fn verify_all(&self) -> Result<u64, BundleError> {
        let mut verified = 0u64;
        let mut seen = BTreeSet::new();
        let mut frame_cursor = (HEADER_LEN + manifest_cbor(&self.manifest).len()) as u64;
        let mut totals: BTreeMap<&str, u64> = BTreeMap::new();
        let mut physical: Vec<(&str, &IndexEntry)> = self
            .index
            .entries
            .iter()
            .flat_map(|(oid, entries)| entries.iter().map(move |e| (oid.as_str(), e)))
            .collect();
        physical.sort_by_key(|(_, e)| e.frame_offset);
        for (oid, e) in physical {
            let meta = self
                .manifest
                .objects
                .iter()
                .find(|o| o.object_id == oid)
                .ok_or_else(|| {
                    BundleError::InvalidContainer("index object absent from manifest".into())
                })?;
            if e.content_hash != meta.content_hash {
                return Err(BundleError::BadHash {
                    object: oid.to_string(),
                    expected: meta.content_hash.clone(),
                    actual: e.content_hash.clone(),
                });
            }
            if e.frame_offset != frame_cursor {
                return Err(BundleError::InvalidContainer(
                    "non-contiguous frame order".into(),
                ));
            }
            let (f_oid, data) = self.frame_at(e.frame_offset)?;
            if f_oid != oid {
                return Err(BundleError::InvalidContainer(
                    "frame object id mismatch".into(),
                ));
            }
            let total = totals.entry(oid).or_insert(0);
            *total += data.len() as u64;
            if *total > self.limits.max_object_bytes as u64 {
                return Err(BundleError::ResourceLimit("object too large".into()));
            }
            seen.insert(oid.to_string());
            frame_cursor = e.frame_offset + 4 + e.frame_len as u64;
        }
        for meta in &self.manifest.objects {
            let total = totals.get(meta.object_id.as_str()).copied().unwrap_or(0);
            if total != meta.size {
                return Err(BundleError::InvalidContainer(
                    "object assembled size mismatch".into(),
                ));
            }
            if sha256_hex(&self.read_object(&meta.object_id)?.1) != meta.content_hash {
                return Err(BundleError::BadHash {
                    object: meta.object_id.clone(),
                    expected: meta.content_hash.clone(),
                    actual: "mismatch".into(),
                });
            }
            verified += total;
        }
        if frame_cursor != self.index_offset {
            return Err(BundleError::Truncated(
                "trailing frame bytes before index".into(),
            ));
        }
        if seen.len() != self.manifest.objects.len() {
            return Err(BundleError::InvalidContainer(
                "manifest object has no frames".into(),
            ));
        }
        Ok(verified)
    }

    pub fn read_object(&self, object_id: &str) -> Result<(ManifestObject, Vec<u8>), BundleError> {
        let meta = self
            .manifest
            .objects
            .iter()
            .find(|o| o.object_id == object_id)
            .cloned()
            .ok_or_else(|| BundleError::InvalidContainer("object not in manifest".into()))?;
        let entries = self
            .index
            .entries
            .get(object_id)
            .ok_or_else(|| BundleError::InvalidContainer("object not in index".into()))?;
        let mut data = Vec::new();
        for e in entries {
            let (oid, part) = self.frame_at(e.frame_offset)?;
            if oid != object_id {
                return Err(BundleError::InvalidContainer(
                    "frame object mismatch".into(),
                ));
            }
            data.extend_from_slice(&part);
        }
        if data.len() as u64 != meta.size {
            return Err(BundleError::InvalidContainer("object size mismatch".into()));
        }
        let actual = sha256_hex(&data);
        if actual != meta.content_hash {
            return Err(BundleError::BadHash {
                object: object_id.into(),
                expected: meta.content_hash,
                actual,
            });
        }
        Ok((meta, data))
    }

    pub fn stream_frames<F: FnMut(&str, &[u8]) -> Result<(), BundleError>>(
        &self,
        mut cb: F,
    ) -> Result<(), BundleError> {
        let mut offset = (HEADER_LEN + manifest_cbor(&self.manifest).len()) as u64;
        while offset < self.index_offset {
            let mut lb = [0u8; 4];
            read_exact_slices(&self.slices, offset, &mut lb)?;
            let len = u32::from_le_bytes(lb) as usize;
            if offset + 4 + len as u64 > self.index_offset {
                return Err(BundleError::Truncated("stream frame beyond index".into()));
            }
            let (oid, data) = self.frame_at(offset)?;
            let next = offset + 4 + len as u64;
            cb(&oid, &data)?;
            offset = next;
        }
        Ok(())
    }
}
fn hex_bytes(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

// ---------------- safe importer ----------------
pub struct BundleImporter {
    pub root: PathBuf,
}
impl BundleImporter {
    pub fn new(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
        }
    }
    fn objects_dir(&self) -> PathBuf {
        self.root.join("objects")
    }
    fn refs_file(&self) -> PathBuf {
        self.root.join("refs.toml")
    }
    fn staging_root(&self) -> PathBuf {
        self.root.join(".lo").join("bundle-staging")
    }
    fn object_filename(object_id: &str) -> String {
        sha256_hex(object_id.as_bytes())
    }

    pub fn read_refs(&self) -> Result<BTreeMap<String, String>, BundleError> {
        let mut out = BTreeMap::new();
        let p = self.refs_file();
        if !p.exists() {
            return Ok(out);
        }
        let text = fs::read_to_string(p).map_err(|e| BundleError::Io(e.to_string()))?;
        for line in text.lines() {
            if line.trim().is_empty() {
                continue;
            }
            if let Some((r, h)) = line.split_once('\t') {
                out.insert(r.to_string(), h.to_string());
            }
        }
        Ok(out)
    }
    fn write_refs_atomic(&self, refs: &BTreeMap<String, String>) -> Result<(), BundleError> {
        fs::create_dir_all(&self.root).map_err(|e| BundleError::Io(e.to_string()))?;
        let refs_path = self.refs_file();
        let text: String = refs.iter().map(|(r, h)| format!("{r}\t{h}\n")).collect();
        let (tmp, mut f) = create_temp(&refs_path)?;
        let write = (|| -> std::io::Result<()> {
            f.write_all(text.as_bytes())?;
            f.sync_all()
        })();
        drop(f);
        if let Err(e) = write {
            let _ = fs::remove_file(&tmp);
            return Err(BundleError::Io(e.to_string()));
        }
        if let Err(e) = replace_file(&tmp, &refs_path) {
            let _ = fs::remove_file(&tmp);
            return Err(BundleError::Io(e.to_string()));
        }
        sync_parent(&refs_path).map_err(|e| BundleError::Io(e.to_string()))
    }

    fn create_staging_dir(&self) -> Result<PathBuf, BundleError> {
        let root = self.staging_root();
        fs::create_dir_all(&root).map_err(|e| BundleError::Io(e.to_string()))?;
        for _ in 0..8 {
            let staging = root.join(format!("stage-{}", hex_bytes(&random_bytes::<16>()?)));
            match fs::create_dir(&staging) {
                Ok(()) => return Ok(staging),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(BundleError::Io(e.to_string())),
            }
        }
        Err(BundleError::Io(
            "could not allocate a unique bundle staging directory".into(),
        ))
    }

    /// Remove abandoned staging directories and temporary ref files left by an
    /// interrupted import. Idempotent and safe to call before retry.
    pub fn recover_incomplete(&self) -> Result<Vec<String>, BundleError> {
        let mut recovered = Vec::new();
        let sroot = self.staging_root();
        if sroot.exists() {
            for entry in fs::read_dir(&sroot).map_err(|e| BundleError::Io(e.to_string()))? {
                let entry = entry.map_err(|e| BundleError::Io(e.to_string()))?;
                let p = entry.path();
                if p.is_dir() {
                    fs::remove_dir_all(&p).map_err(|e| BundleError::Io(e.to_string()))?;
                } else {
                    fs::remove_file(&p).map_err(|e| BundleError::Io(e.to_string()))?;
                }
                recovered.push(p.display().to_string());
            }
        }
        if self.root.exists() {
            for entry in fs::read_dir(&self.root).map_err(|e| BundleError::Io(e.to_string()))? {
                let entry = entry.map_err(|e| BundleError::Io(e.to_string()))?;
                let name = entry.file_name().to_string_lossy().to_string();
                if name.starts_with("refs.tmp.") || name.starts_with("refs.toml.tmp-") {
                    fs::remove_file(entry.path()).map_err(|e| BundleError::Io(e.to_string()))?;
                    recovered.push(entry.path().display().to_string());
                }
            }
        }
        Ok(recovered)
    }

    pub fn import(
        &self,
        bundle_path: &Path,
        ref_updates: &[RefUpdate],
        limits: BundleLimits,
    ) -> Result<ImportReport, BundleError> {
        let reader = BundleReader::open(bundle_path, limits)?;
        if reader.manifest.requires_clone_semantics {
            return Err(BundleError::UnsupportedSemantics(
                "bundle requires clone semantics; V0.1 import only updates refs in an existing Replica (see ADR-015)".into(),
            ));
        }
        // Fully verify before touching target refs or committing objects.
        let verified_bytes = reader.verify_all()?;
        // Validate requested ref updates and object references.
        let mut refs = self.read_refs()?;
        for upd in ref_updates {
            safe_id(&upd.ref_name)?;
            if !reader
                .manifest
                .objects
                .iter()
                .any(|o| o.object_id == upd.new_head)
            {
                // refs in this format point to object/revision IDs listed in manifest
                if !reader
                    .manifest
                    .revisions
                    .iter()
                    .any(|r| r.revision_id == upd.new_head)
                {
                    return Err(BundleError::InvalidContainer(format!(
                        "ref target {} is not present in bundle",
                        upd.new_head
                    )));
                }
            }
            match refs.get(&upd.ref_name) {
                Some(existing) => {
                    if let Some(expected) = &upd.expected_head {
                        if existing != expected {
                            return Err(BundleError::RefConflict {
                                ref_name: upd.ref_name.clone(),
                                existing: existing.clone(),
                                expected: Some(expected.clone()),
                            });
                        }
                    } else if existing != &upd.new_head {
                        return Err(BundleError::RefConflict {
                            ref_name: upd.ref_name.clone(),
                            existing: existing.clone(),
                            expected: None,
                        });
                    }
                }
                None => {
                    if let Some(expected) = &upd.expected_head {
                        return Err(BundleError::RefConflict {
                            ref_name: upd.ref_name.clone(),
                            existing: String::new(),
                            expected: Some(expected.clone()),
                        });
                    }
                }
            }
        }
        // Stage objects atomically. Existing object with same id is verified to
        // be identical; mismatch rejects import without overwriting anything.
        let staging = self.create_staging_dir()?;
        let marker = staging.join("IN_PROGRESS");
        fs::write(&marker, &reader.footer_hash).map_err(|e| BundleError::Io(e.to_string()))?;
        sync_dir(&staging).map_err(|e| BundleError::Io(e.to_string()))?;
        let result = (|| -> Result<usize, BundleError> {
            let objects_dir = self.objects_dir();
            fs::create_dir_all(&objects_dir).map_err(|e| BundleError::Io(e.to_string()))?;
            let mut count = 0usize;
            for meta in &reader.manifest.objects {
                let (_, data) = reader.read_object(&meta.object_id)?;
                let fname = Self::object_filename(&meta.object_id);
                let stage_file = staging.join(&fname);
                let mut f = OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&stage_file)
                    .map_err(|e| BundleError::Io(e.to_string()))?;
                f.write_all(&data)
                    .map_err(|e| BundleError::Io(e.to_string()))?;
                f.sync_all().map_err(|e| BundleError::Io(e.to_string()))?;
                drop(f);
                let target = objects_dir.join(&fname);
                if target.exists() {
                    let existing = fs::read(&target).map_err(|e| BundleError::Io(e.to_string()))?;
                    if sha256_hex(&existing) != meta.content_hash {
                        return Err(BundleError::BadHash {
                            object: meta.object_id.clone(),
                            expected: meta.content_hash.clone(),
                            actual: sha256_hex(&existing),
                        });
                    }
                    fs::remove_file(&stage_file).map_err(|e| BundleError::Io(e.to_string()))?;
                } else {
                    replace_file(&stage_file, &target)
                        .map_err(|e| BundleError::Io(e.to_string()))?;
                }
                count += 1;
            }
            sync_dir(&objects_dir).map_err(|e| BundleError::Io(e.to_string()))?;
            // Apply ref updates atomically only after all objects verified/staged.
            for upd in ref_updates {
                refs.insert(upd.ref_name.clone(), upd.new_head.clone());
            }
            self.write_refs_atomic(&refs)?;
            Ok(count)
        })();
        match result {
            Ok(count) => {
                let _ = fs::remove_dir_all(&staging);
                let _ = sync_dir(&self.staging_root());
                Ok(ImportReport {
                    bundle_id: reader.manifest.bundle_id.clone(),
                    imported_objects: count,
                    verified_bytes,
                    refs_updated: ref_updates.iter().map(|u| u.ref_name.clone()).collect(),
                })
            }
            Err(e) => {
                // Leave staging for recover_incomplete to clean; never touch refs.
                Err(e)
            }
        }
    }
}

pub fn clone_support() -> CloneSupport {
    CloneSupport::Deferred { reason: "Lore pinned public API has no official Bundle Clone operation; V0.1 only supports import into an existing Replica. Clone remains DEFERRED until Lore exposes a supported clone API and an ADR accepts it.".into() }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn manifest() -> BundleManifest {
        BundleManifest {
            bundle_id: "bundle-1".into(),
            format_version: 1,
            created_by: "test".into(),
            objects: vec![ManifestObject {
                object_id: "obj/a".into(),
                content_hash: sha256_hex(b"hello bundle"),
                size: 12,
                compression: "none".into(),
            }],
            links: vec![],
            revisions: vec![BundleRevision {
                revision_id: "rev1".into(),
                parent_revision_id: "".into(),
                fragment_ids: vec!["obj/a".into()],
            }],
            requires_clone_semantics: false,
            signature: None,
            encryption: None,
            volumes: vec![],
        }
    }
    #[test]
    fn writer_reader_stream_index_roundtrip_and_canonical() {
        let dir = std::env::temp_dir().join(format!("lo-bundle-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("b.lo");
        let m = manifest();
        let index = BundleWriter::write(
            &path,
            &m,
            &[BundleObject {
                object_id: "obj/a".into(),
                bytes: b"hello bundle".to_vec(),
            }],
            &BundleLimits::default(),
        )
        .unwrap();
        assert_eq!(index.entries.len(), 1);
        let r = BundleReader::open(&path, BundleLimits::default()).unwrap();
        assert_eq!(r.manifest.bundle_id, "bundle-1");
        assert_eq!(r.verify_all().unwrap(), 12);
        let (_, data) = r.read_object("obj/a").unwrap();
        assert_eq!(data, b"hello bundle");
        let mut seen = 0;
        r.stream_frames(|oid, d| {
            assert_eq!(oid, "obj/a");
            assert_eq!(d, b"hello bundle");
            seen += 1;
            Ok(())
        })
        .unwrap();
        assert_eq!(seen, 1);
        // bad canonical map rejected directly
        let noncanon: Vec<u8> = vec![0xa2, 0x61, 0x62, 0x01, 0x61, 0x61, 0x02]; // b before a, wrong order
                                                                                // map is canonical order by encoded key length then bytes (a then b), so swapped encoding must fail
        assert!(decode_cbor_canonical(&noncanon, 8).is_err());
        let _ = fs::remove_dir_all(&dir);
    }
    #[test]
    fn verify_all_accepts_many_objects_in_non_lexicographic_manifest_order() {
        let dir = std::env::temp_dir().join(format!("lo-bundle-many-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("many.lo");
        let mut objects = Vec::new();
        let mut metadatas = Vec::new();
        for i in 0..25 {
            let oid = format!("obj/{}", i);
            let bytes = format!("payload-{}", i).into_bytes();
            metadatas.push(ManifestObject {
                object_id: oid.clone(),
                content_hash: sha256_hex(&bytes),
                size: bytes.len() as u64,
                compression: "none".into(),
            });
            objects.push(BundleObject {
                object_id: oid,
                bytes,
            });
        }
        let m = BundleManifest {
            bundle_id: "bundle-many".into(),
            format_version: 1,
            created_by: "test".into(),
            objects: metadatas,
            links: vec![],
            revisions: vec![],
            requires_clone_semantics: false,
            signature: None,
            encryption: None,
            volumes: vec![],
        };
        BundleWriter::write(&path, &m, &objects, &BundleLimits::default()).unwrap();
        let r = BundleReader::open(&path, BundleLimits::default()).unwrap();
        let total: u64 = objects.iter().map(|o| o.bytes.len() as u64).sum();
        assert_eq!(r.verify_all().unwrap(), total);
        for o in &objects {
            assert_eq!(r.read_object(&o.object_id).unwrap().1, o.bytes);
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rejects_bad_hash_truncation_path_traversal_bomb_and_limits() {
        let dir = std::env::temp_dir().join(format!("lo-bundle-neg-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("b.lo");
        let m = manifest();
        BundleWriter::write(
            &path,
            &m,
            &[BundleObject {
                object_id: "obj/a".into(),
                bytes: b"hello bundle".to_vec(),
            }],
            &BundleLimits::default(),
        )
        .unwrap();
        let good = fs::read(&path).unwrap();
        // truncation
        fs::write(dir.join("trunc.lo"), &good[..good.len() - 10]).unwrap();
        assert!(BundleReader::open(&dir.join("trunc.lo"), BundleLimits::default()).is_err());
        // corrupt byte -> footer hash mismatch
        let mut bad = good.clone();
        let mid = bad.len() / 2;
        bad[mid] ^= 0xff;
        fs::write(dir.join("bad.lo"), &bad).unwrap();
        assert!(matches!(
            BundleReader::open(&dir.join("bad.lo"), BundleLimits::default()),
            Err(BundleError::BadHash { .. })
                | Err(BundleError::NonCanonical(_))
                | Err(BundleError::InvalidContainer(_))
        ));
        // path traversal manifest rejected by writer/reader
        let mut badm = manifest();
        badm.objects[0].object_id = "../escape".into();
        badm.revisions[0].fragment_ids = vec!["../escape".into()];
        assert!(matches!(
            BundleWriter::write(
                &dir.join("trav.lo"),
                &badm,
                &[BundleObject {
                    object_id: "../escape".into(),
                    bytes: b"hello bundle".to_vec()
                }],
                &BundleLimits::default()
            ),
            Err(BundleError::PathTraversal(_))
        ));
        // oversized resource / compression bomb limits
        let mut tiny = BundleLimits::default();
        tiny.max_bundle_bytes = 10;
        assert!(matches!(
            BundleReader::open(&path, tiny),
            Err(BundleError::ResourceLimit(_))
        ));
        let mut bomb_m = manifest();
        bomb_m.objects[0].content_hash = sha256_hex(b"abc");
        bomb_m.objects[0].size = 3;
        let bomb_payload = zstd_raw_encode(&vec![0u8; 1000]).unwrap();
        let _ = bomb_m;
        assert_eq!(
            zstd_raw_decode(&bomb_payload, 1000, 100, 100).unwrap_err(),
            BundleError::CompressionBomb
        );
        let _ = fs::remove_dir_all(&dir);
    }
    #[test]
    fn zstd_raw_roundtrip_and_import_preserves_refs_on_failure_and_recovers() {
        let data = vec![7u8; 300];
        let enc = zstd_raw_encode(&data).unwrap();
        assert_eq!(
            zstd_raw_decode(&enc, data.len() as u64, 1000, 100).unwrap(),
            data
        );
        let dir = std::env::temp_dir().join(format!("lo-bundle-import-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let bpath = dir.join("b.lo");
        let m = manifest();
        let mut mz = m.clone();
        mz.objects[0].compression = "zstd-raw".into();
        BundleWriter::write(
            &bpath,
            &mz,
            &[BundleObject {
                object_id: "obj/a".into(),
                bytes: b"hello bundle".to_vec(),
            }],
            &BundleLimits::default(),
        )
        .unwrap();
        let imp = BundleImporter::new(&dir.join("target"));
        // Seed existing ref to rev1; importing same new_head without expected conflict should be allowed only if same; different target fails
        fs::create_dir_all(dir.join("target")).unwrap();
        fs::write(dir.join("target/refs.toml"), "main\toldrev\n").unwrap();
        let err = imp
            .import(
                &bpath,
                &[RefUpdate {
                    ref_name: "main".into(),
                    expected_head: Some("other".into()),
                    new_head: "rev1".into(),
                }],
                BundleLimits::default(),
            )
            .unwrap_err();
        assert!(matches!(err, BundleError::RefConflict { .. }));
        assert_eq!(imp.read_refs().unwrap().get("main").unwrap(), "oldrev");
        // failed/malformed import leaves existing refs untouched
        fs::write(dir.join("corrupt.lo"), &fs::read(&bpath).unwrap()[..50]).unwrap();
        assert!(imp
            .import(
                &dir.join("corrupt.lo"),
                &[RefUpdate {
                    ref_name: "main".into(),
                    expected_head: Some("oldrev".into()),
                    new_head: "rev1".into()
                }],
                BundleLimits::default()
            )
            .is_err());
        assert_eq!(imp.read_refs().unwrap().get("main").unwrap(), "oldrev");
        // incomplete staging recoverable then import succeeds
        fs::create_dir_all(imp.staging_root().join("abandoned")).unwrap();
        fs::write(imp.staging_root().join("abandoned/IN_PROGRESS"), "x").unwrap();
        fs::write(dir.join("target/refs.tmp.999"), "stale").unwrap();
        fs::write(dir.join("target/refs.toml.tmp-stale"), "stale").unwrap();
        let recovered = imp.recover_incomplete().unwrap();
        assert!(recovered.len() >= 3);
        assert!(!dir.join("target/refs.tmp.999").exists());
        assert!(!dir.join("target/refs.toml.tmp-stale").exists());
        let rep = imp
            .import(
                &bpath,
                &[RefUpdate {
                    ref_name: "main".into(),
                    expected_head: Some("oldrev".into()),
                    new_head: "rev1".into(),
                }],
                BundleLimits::default(),
            )
            .unwrap();
        assert_eq!(rep.imported_objects, 1);
        assert_eq!(imp.read_refs().unwrap().get("main").unwrap(), "rev1");
        assert!(!fs::read_dir(dir.join("target"))
            .unwrap()
            .filter_map(|e| e.ok())
            .any(|e| e.file_name().to_string_lossy().contains(".tmp-")));
        assert_eq!(fs::read_dir(imp.staging_root()).unwrap().count(), 0);
        assert!(matches!(clone_support(), CloneSupport::Deferred { .. }));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn clone_semantics_bundle_is_verifiable_but_import_fails_closed() {
        let dir =
            std::env::temp_dir().join(format!("lo-bundle-clone-deferred-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let bpath = dir.join("clone-required.lo");
        let mut m = manifest();
        m.requires_clone_semantics = true;
        BundleWriter::write(
            &bpath,
            &m,
            &[BundleObject {
                object_id: "obj/a".into(),
                bytes: b"hello bundle".to_vec(),
            }],
            &BundleLimits::default(),
        )
        .unwrap();
        let reader = BundleReader::open(&bpath, BundleLimits::default()).unwrap();
        assert!(reader.manifest.requires_clone_semantics);
        assert_eq!(reader.verify_all().unwrap(), b"hello bundle".len() as u64);
        let target = dir.join("target");
        fs::create_dir_all(&target).unwrap();
        fs::write(target.join("refs.toml"), "main\toldrev\n").unwrap();
        let err = BundleImporter::new(&target)
            .import(
                &bpath,
                &[RefUpdate {
                    ref_name: "main".into(),
                    expected_head: Some("oldrev".into()),
                    new_head: "rev1".into(),
                }],
                BundleLimits::default(),
            )
            .unwrap_err();
        assert!(
            matches!(err, BundleError::UnsupportedSemantics(_)),
            "got {err:?}"
        );
        assert_eq!(
            BundleImporter::new(&target)
                .read_refs()
                .unwrap()
                .get("main")
                .unwrap(),
            "oldrev"
        );
        assert!(!target.join("objects").exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn signed_and_encrypted_bundle_roundtrip_and_failures() {
        let dir = std::env::temp_dir().join(format!("lo-bundle-crypto-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let objects = [BundleObject {
            object_id: "obj/a".into(),
            bytes: b"hello bundle".to_vec(),
        }];
        let signer = BundleSigningKey::from_seed([9u8; 32]);
        let other = BundleSigningKey::from_seed([8u8; 32]);

        // Signature-only bundle verifies on open; altered manifest fails signature.
        let signed_path = dir.join("signed.lo");
        BundleWriter::write_with_security(
            &signed_path,
            &manifest(),
            &objects,
            &BundleLimits::default(),
            BundleWriteSecurity {
                signing_key: Some((signer.clone(), "key-1".into())),
                encryption: None,
            },
        )
        .unwrap();
        let r = BundleReader::open(&signed_path, BundleLimits::default()).unwrap();
        assert!(r.manifest.signature.is_some());
        assert_eq!(r.verify_all().unwrap(), 12);
        let mut altered = r.manifest.clone();
        altered.bundle_id = "bundle-tampered".into();
        assert!(matches!(
            verify_manifest_signature(&altered),
            Err(BundleError::Cryptography(_))
        ));
        let mut bad_sig = r.manifest.clone();
        bad_sig.signature.as_mut().unwrap().signature = "00".repeat(64);
        assert!(verify_manifest_signature(&bad_sig).is_err());
        // A signature is verifiable, not trusted: callers must pin expected public keys.
        let mut resigned = r.manifest.clone();
        other.sign_manifest(&mut resigned, "key-1").unwrap();
        assert!(verify_manifest_signature(&resigned).is_ok());
        assert_ne!(
            resigned.signature.as_ref().unwrap().public_key,
            r.manifest.signature.as_ref().unwrap().public_key
        );

        // Recipient encryption: wrong/missing key fails, correct key verifies and reads.
        let recipient_secret = [7u8; 32];
        let recipient_pub =
            hex_bytes(XPublicKey::from(&StaticSecret::from(recipient_secret)).as_bytes());
        let recipient_path = dir.join("recipient.lo");
        BundleWriter::write_with_security(
            &recipient_path,
            &manifest(),
            &objects,
            &BundleLimits::default(),
            BundleWriteSecurity {
                signing_key: Some((signer.clone(), "key-1".into())),
                encryption: Some(BundleEncryptionTarget::Recipient {
                    key_id: "recipient-1".into(),
                    public_key: recipient_pub.clone(),
                }),
            },
        )
        .unwrap();
        assert!(matches!(
            BundleReader::open(&recipient_path, BundleLimits::default()),
            Err(BundleError::EncryptedBundleRequiresKey)
        ));
        assert!(BundleReader::open_with_secret(
            &recipient_path,
            BundleLimits::default(),
            &BundleSecret::Recipient { secret: [6u8; 32] }
        )
        .is_err());
        let rr = BundleReader::open_with_secret(
            &recipient_path,
            BundleLimits::default(),
            &BundleSecret::Recipient {
                secret: recipient_secret,
            },
        )
        .unwrap();
        assert_eq!(
            rr.manifest.encryption.as_ref().unwrap().algorithm,
            "x25519-chacha20poly1305-v1"
        );
        assert_eq!(rr.verify_all().unwrap(), 12);
        assert_eq!(rr.read_object("obj/a").unwrap().1, b"hello bundle");
        assert!(verify_manifest_signature(&rr.manifest).is_ok());

        // Frame AEAD rejects wrong key and altered associated data.
        let enc = rr.manifest.encryption.as_ref().unwrap();
        let key = [3u8; 32];
        let ct = encrypt_frame(
            &key,
            b"payload".to_vec(),
            enc,
            "obj/a",
            &rr.manifest.objects[0].content_hash,
            64,
        )
        .unwrap();
        assert_eq!(
            decrypt_frame(
                &key,
                &ct,
                enc,
                "obj/a",
                &rr.manifest.objects[0].content_hash,
                64
            )
            .unwrap(),
            b"payload"
        );
        assert!(decrypt_frame(
            &[4u8; 32],
            &ct,
            enc,
            "obj/a",
            &rr.manifest.objects[0].content_hash,
            64
        )
        .is_err());
        assert!(decrypt_frame(
            &key,
            &ct,
            enc,
            "obj/b",
            &rr.manifest.objects[0].content_hash,
            64
        )
        .is_err());
        assert!(decrypt_frame(
            &key,
            &ct,
            enc,
            "obj/a",
            &rr.manifest.objects[0].content_hash,
            65
        )
        .is_err());

        // Password encryption: wrong password fails, correct password reads.
        let pw_path = dir.join("password.lo");
        BundleWriter::write_with_security(
            &pw_path,
            &manifest(),
            &objects,
            &BundleLimits::default(),
            BundleWriteSecurity {
                signing_key: None,
                encryption: Some(BundleEncryptionTarget::Password {
                    key_id: "bundle-password".into(),
                    password: "correct horse".into(),
                }),
            },
        )
        .unwrap();
        assert!(BundleReader::open_with_secret(
            &pw_path,
            BundleLimits::default(),
            &BundleSecret::Password {
                password: "wrong".into()
            }
        )
        .is_err());
        let pr = BundleReader::open_with_secret(
            &pw_path,
            BundleLimits::default(),
            &BundleSecret::Password {
                password: "correct horse".into(),
            },
        )
        .unwrap();
        assert_eq!(
            pr.manifest.encryption.as_ref().unwrap().algorithm,
            "pbkdf2-chacha20poly1305-v1"
        );
        assert_eq!(pr.verify_all().unwrap(), 12);
        assert_eq!(pr.read_object("obj/a").unwrap().1, b"hello bundle");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn standard_zstd_roundtrip_and_bounded_decode() {
        let dir = std::env::temp_dir().join(format!("lo-bundle-zstd-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let data = vec![42u8; 4096];
        let mut m = manifest();
        m.objects[0].compression = "zstd".into();
        m.objects[0].size = data.len() as u64;
        m.objects[0].content_hash = sha256_hex(&data);
        let path = dir.join("zstd.lo");
        BundleWriter::write(
            &path,
            &m,
            &[BundleObject {
                object_id: "obj/a".into(),
                bytes: data.clone(),
            }],
            &BundleLimits::default(),
        )
        .unwrap();
        let r = BundleReader::open(&path, BundleLimits::default()).unwrap();
        assert_eq!(r.verify_all().unwrap(), data.len() as u64);
        assert_eq!(r.read_object("obj/a").unwrap().1, data);
        assert!(zstd_decode(&zstd_encode(b"abcdef").unwrap(), 99, 1000, 100).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn multi_volume_roundtrip_rejects_single_reader_and_malformed_volumes() {
        let dir = std::env::temp_dir().join(format!("lo-bundle-vol-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let mut m = manifest();
        m.bundle_id = "bundle-vol".into();
        m.objects.clear();
        let mut objects = Vec::new();
        for i in 0..3 {
            let bytes = vec![(i + 1) as u8; 220];
            let oid = format!("obj/{i}");
            m.objects.push(ManifestObject {
                object_id: oid.clone(),
                content_hash: sha256_hex(&bytes),
                size: bytes.len() as u64,
                compression: "none".into(),
            });
            objects.push(BundleObject {
                object_id: oid,
                bytes,
            });
        }
        let base = dir.join("multi.lo");
        let written = BundleWriter::write_volumes(
            &base,
            &m,
            &objects,
            &BundleLimits::default(),
            BundleWriteSecurity::default(),
            512,
        )
        .unwrap();
        assert!(written.paths.len() >= 2);
        let r = BundleReader::open_volumes(&written.paths, BundleLimits::default()).unwrap();
        assert_eq!(r.manifest.volumes.len(), written.paths.len());
        let total: u64 = objects.iter().map(|o| o.bytes.len() as u64).sum();
        assert_eq!(r.verify_all().unwrap(), total);
        for o in &objects {
            assert_eq!(r.read_object(&o.object_id).unwrap().1, o.bytes);
        }
        // single-volume reader explicitly refuses multi-volume input
        assert!(matches!(
            BundleReader::open(&written.paths[0], BundleLimits::default()),
            Err(BundleError::InvalidContainer(_))
        ));
        // missing volume / duplicate / out-of-order / corrupted volume
        assert!(BundleReader::open_volumes(
            &written.paths[..written.paths.len() - 1],
            BundleLimits::default()
        )
        .is_err());
        let mut dup = written.paths.clone();
        dup[1] = dup[0].clone();
        assert!(BundleReader::open_volumes(&dup, BundleLimits::default()).is_err());
        let mut swapped = written.paths.clone();
        swapped.swap(0, 1);
        assert!(BundleReader::open_volumes(&swapped, BundleLimits::default()).is_err());
        let mut bad = fs::read(&written.paths[1]).unwrap();
        bad[0] ^= 0xff;
        fs::write(&written.paths[1], bad).unwrap();
        assert!(BundleReader::open_volumes(&written.paths, BundleLimits::default()).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn relative_parent_sync_and_temp_names_are_safe() {
        assert_eq!(parent_dir(Path::new("bundle.lo")), Path::new("."));
        assert_eq!(
            parent_dir(Path::new("nested/bundle.lo")),
            Path::new("nested")
        );
        sync_parent(Path::new("bundle.lo")).unwrap();
        let dir = std::env::temp_dir().join(format!("lo-bundle-tmp-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let base = dir.join("b.lo");
        let (a, fa) = create_temp(&base).unwrap();
        drop(fa);
        let (b, fb) = create_temp(&base).unwrap();
        drop(fb);
        assert_ne!(a, b);
        assert!(a.exists() && b.exists());
        let _ = fs::remove_file(a);
        let _ = fs::remove_file(b);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn failed_single_write_cleans_temporary_file() {
        let dir = std::env::temp_dir().join(format!("lo-bundle-fail-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let target = dir.join("b.lo");
        fs::create_dir(&target).unwrap();
        let err = BundleWriter::write(
            &target,
            &manifest(),
            &[BundleObject {
                object_id: "obj/a".into(),
                bytes: b"hello bundle".to_vec(),
            }],
            &BundleLimits::default(),
        )
        .unwrap_err();
        assert!(matches!(err, BundleError::Io(_)));
        assert!(target.is_dir());
        let leftovers = fs::read_dir(&dir)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| {
                let n = e.file_name().to_string_lossy().into_owned();
                n.contains(".tmp-") || n.contains(".bak-")
            })
            .count();
        assert_eq!(leftovers, 0);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn failed_multi_volume_write_cleans_temps_and_preserves_existing_volume() {
        let dir = std::env::temp_dir().join(format!("lo-bundle-volfail-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let mut m = manifest();
        m.bundle_id = "bundle-vol".into();
        m.objects.clear();
        let mut objects = Vec::new();
        for i in 0..3 {
            let bytes = vec![(i + 1) as u8; 220];
            let oid = format!("obj/{i}");
            m.objects.push(ManifestObject {
                object_id: oid.clone(),
                content_hash: sha256_hex(&bytes),
                size: bytes.len() as u64,
                compression: "none".into(),
            });
            objects.push(BundleObject {
                object_id: oid,
                bytes,
            });
        }
        let base = dir.join("multi.lo");
        let first = PathBuf::from(format!("{}.part000", base.display()));
        let blocked = PathBuf::from(format!("{}.part001", base.display()));
        fs::write(&first, b"old-volume").unwrap();
        fs::create_dir(&blocked).unwrap();
        let err = BundleWriter::write_volumes(
            &base,
            &m,
            &objects,
            &BundleLimits::default(),
            BundleWriteSecurity::default(),
            512,
        )
        .unwrap_err();
        assert!(matches!(err, BundleError::Io(_)));
        assert_eq!(fs::read(&first).unwrap(), b"old-volume");
        assert!(blocked.is_dir());
        let leftovers = fs::read_dir(&dir)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| {
                let n = e.file_name().to_string_lossy().into_owned();
                n.contains(".tmp-") || n.contains(".bak-")
            })
            .count();
        assert_eq!(leftovers, 0);
        let _ = fs::remove_dir_all(&dir);
    }
}
