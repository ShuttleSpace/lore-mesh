//! Bundle V1: streaming container with Header + canonical CBOR Manifest +
//! Frames + Index + Footer, bounded verification, safe import and explicit
//! clone deferral. No Lore store internals are touched.
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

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
    PathTraversal(String),
    ResourceLimit(String),
    RefConflict {
        ref_name: String,
        existing: String,
        expected: Option<String>,
    },
    Corrupt(String),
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
pub struct BundleManifest {
    pub bundle_id: String,
    pub format_version: u32,
    pub created_by: String,
    pub objects: Vec<ManifestObject>,
    pub links: Vec<BundleLink>,
    pub revisions: Vec<BundleRevision>,
    pub requires_clone_semantics: bool,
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
    Cbor::Map(vec![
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
    ])
}
pub fn manifest_cbor(m: &BundleManifest) -> Vec<u8> {
    cbor_encode(&manifest_to_cbor(m))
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
        if !matches!(compression.as_str(), "none" | "zstd-raw") {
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
    Ok(BundleManifest {
        bundle_id,
        format_version,
        created_by,
        objects: out_objects,
        links: out_links,
        revisions: out_revs,
        requires_clone_semantics: requires,
    })
}

// ---------------- Writer ----------------
/// Hash bytes the same way bundle objects and IDs are bound.
pub fn content_hash(bytes: &[u8]) -> String {
    sha256_hex(bytes)
}

pub struct BundleWriter;
impl BundleWriter {
    pub fn write(
        path: &Path,
        manifest: &BundleManifest,
        objects: &[BundleObject],
        limits: &BundleLimits,
    ) -> Result<Index, BundleError> {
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
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| BundleError::Io(e.to_string()))?;
        }
        let tmp = temp_path(path);
        let mut f = File::create(&tmp).map_err(|e| BundleError::Io(e.to_string()))?;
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
                _ => {
                    return Err(BundleError::UnsupportedCompression(
                        obj_meta.compression.clone(),
                    ))
                }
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
            let frame_offset = file_pos;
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
        f.sync_all()
            .map_err(|e| BundleError::Io(e.to_string()))?;
        drop(f);
        if let Err(e) = replace_file(&tmp, path) {
            let _ = fs::remove_file(&tmp);
            return Err(BundleError::Io(e.to_string()));
        }
        sync_parent(path).map_err(|e| BundleError::Io(e.to_string()))?;
        Ok(index)
    }
}
static TMP_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn temp_path(path: &Path) -> std::path::PathBuf {
    let n = TMP_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    std::path::PathBuf::from(format!(
        "{}.tmp-{}-{}",
        path.display(),
        std::process::id(),
        n
    ))
}

fn sync_parent(path: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        let parent = path.parent().unwrap_or_else(|| Path::new("."));
        File::open(parent)?.sync_all()?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

fn replace_file(tmp: &Path, dst: &Path) -> std::io::Result<()> {
    #[cfg(windows)]
    if dst.exists() {
        fs::remove_file(dst)?;
    }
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
#[derive(Debug)]
pub struct BundleReader {
    path: PathBuf,
    limits: BundleLimits,
    pub manifest: BundleManifest,
    pub index: Index,
    pub footer_hash: String,
    pub index_offset: u64,
    pub index_len: u32,
}
impl BundleReader {
    pub fn open(path: &Path, limits: BundleLimits) -> Result<Self, BundleError> {
        let meta = fs::metadata(path).map_err(|e| BundleError::Io(e.to_string()))?;
        let file_len = meta.len();
        if file_len < (HEADER_LEN + FOOTER_LEN) as u64 {
            return Err(BundleError::Truncated(
                "bundle shorter than header+footer".into(),
            ));
        }
        if file_len > limits.max_bundle_bytes {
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
        if (HEADER_LEN + manifest_len) as u64 > file_len - FOOTER_LEN as u64 {
            return Err(BundleError::Truncated("manifest exceeds container".into()));
        }
        let mut manifest_bytes = vec![0u8; manifest_len];
        f.read_exact(&mut manifest_bytes)
            .map_err(|e| BundleError::Io(e.to_string()))?;
        let manifest_val = decode_cbor_canonical(&manifest_bytes, limits.max_cbor_depth)?;
        let manifest = cbor_to_manifest(&manifest_val, &limits)?;
        let mut footer = [0u8; FOOTER_LEN];
        f.seek(SeekFrom::End(-(FOOTER_LEN as i64)))
            .map_err(|e| BundleError::Io(e.to_string()))?;
        f.read_exact(&mut footer)
            .map_err(|e| BundleError::Io(e.to_string()))?;
        let index_offset = u64::from_le_bytes(footer[0..8].try_into().unwrap());
        let index_len = u32::from_le_bytes(footer[8..12].try_into().unwrap());
        let index_count = u32::from_le_bytes(footer[12..16].try_into().unwrap());
        let bundle_hash: [u8; 32] = footer[16..48].try_into().unwrap();
        let data_end = file_len - FOOTER_LEN as u64;
        if index_offset > data_end || index_offset + index_len as u64 != data_end {
            return Err(BundleError::Truncated(
                "index bounds outside container".into(),
            ));
        }
        let frames_start = (HEADER_LEN + manifest_len) as u64;
        if index_offset < frames_start {
            return Err(BundleError::InvalidContainer(
                "index overlaps manifest".into(),
            ));
        }
        // Verify full-container hash by streaming (detects truncation/corruption).
        let mut checker = File::open(path).map_err(|e| BundleError::Io(e.to_string()))?;
        let mut remaining = data_end;
        let mut hasher = Sha256::new();
        let mut buf = [0u8; 64 * 1024];
        while remaining > 0 {
            let want = remaining.min(buf.len() as u64) as usize;
            let n = checker
                .read(&mut buf[..want])
                .map_err(|e| BundleError::Io(e.to_string()))?;
            if n == 0 {
                return Err(BundleError::Truncated("unexpected eof".into()));
            }
            hasher.update(&buf[..n]);
            remaining -= n as u64;
        }
        let actual_hash = hasher.finalize();
        if actual_hash.as_slice() != bundle_hash {
            return Err(BundleError::BadHash {
                object: "bundle-footer".into(),
                expected: hex_bytes(&bundle_hash),
                actual: format!("{:x}", actual_hash),
            });
        }
        let mut index_bytes = vec![0u8; index_len as usize];
        f.seek(SeekFrom::Start(index_offset))
            .map_err(|e| BundleError::Io(e.to_string()))?;
        f.read_exact(&mut index_bytes)
            .map_err(|e| BundleError::Io(e.to_string()))?;
        let index_val = decode_cbor_canonical(&index_bytes, limits.max_cbor_depth)?;
        let index = index_from_cbor(&index_val, &limits)?;
        if index.entries.len() != index_count as usize {
            return Err(BundleError::InvalidContainer("index count mismatch".into()));
        }
        // Verify index offsets are within frames region and correspond to manifest objects.
        for (oid, entries) in &index.entries {
            if !manifest.objects.iter().any(|o| &o.object_id == oid) {
                return Err(BundleError::InvalidContainer(
                    "index object missing from manifest".into(),
                ));
            }
            for e in entries {
                if e.frame_offset < frames_start
                    || e.frame_offset + 4 + e.frame_len as u64 > index_offset
                {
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
            limits,
            manifest,
            index,
            footer_hash: hex_bytes(&bundle_hash),
            index_offset,
            index_len,
        })
    }

    pub fn frame_at(&self, offset: u64) -> Result<(String, Vec<u8>), BundleError> {
        let mut f = File::open(&self.path).map_err(|e| BundleError::Io(e.to_string()))?;
        f.seek(SeekFrom::Start(offset))
            .map_err(|e| BundleError::Io(e.to_string()))?;
        let mut lenb = [0u8; 4];
        f.read_exact(&mut lenb)
            .map_err(|_| BundleError::Truncated("frame header".into()))?;
        let len = u32::from_le_bytes(lenb) as usize;
        if len > self.limits.max_frame_payload + 1024 {
            return Err(BundleError::ResourceLimit("frame too large".into()));
        }
        if offset + 4 + len as u64 > self.index_offset {
            return Err(BundleError::Truncated("frame extends past index".into()));
        }
        let mut bytes = vec![0u8; len];
        f.read_exact(&mut bytes)
            .map_err(|_| BundleError::Truncated("frame body".into()))?;
        let val = decode_cbor_canonical(&bytes, self.limits.max_cbor_depth)?;
        let m = as_map(&val)?;
        let object_id = as_str(must_get(m, "object_id")?)?;
        let compression = as_str(must_get(m, "compression")?)?;
        let declared = as_uint(must_get(m, "declared_uncompressed_len")?)?;
        let payload = match must_get(m, "payload")? {
            Cbor::Bytes(b) => b.clone(),
            _ => {
                return Err(BundleError::InvalidContainer(
                    "frame payload must be bytes".into(),
                ))
            }
        };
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
            other => return Err(BundleError::UnsupportedCompression(other.into())),
        };
        let content_hash = as_str(must_get(m, "content_hash")?)?;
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

    /// Verify manifest, frame bounds, hashes and sizes without materializing
    /// the whole container.
    pub fn verify_all(&self) -> Result<u64, BundleError> {
        let mut verified = 0u64;
        let mut seen = BTreeSet::new();
        let mut frame_cursor = (HEADER_LEN + manifest_cbor(&self.manifest).len()) as u64;
        let mut totals: BTreeMap<&str, u64> = BTreeMap::new();
        // Index entries are keyed by object id (lexicographic), not physical order.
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

    /// Index-directed object read (seek directly to known frame offsets) or
    /// streaming fallback when object has multiple frames concatenated.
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
            let mut f = File::open(&self.path).map_err(|e| BundleError::Io(e.to_string()))?;
            f.seek(SeekFrom::Start(offset))
                .map_err(|e| BundleError::Io(e.to_string()))?;
            let mut lb = [0u8; 4];
            f.read_exact(&mut lb)
                .map_err(|_| BundleError::Truncated("stream frame header".into()))?;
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
        let tmp = self.root.join(format!("refs.tmp.{}", std::process::id()));
        let text: String = refs.iter().map(|(r, h)| format!("{r}\t{h}\n")).collect();
        fs::write(&tmp, text).map_err(|e| BundleError::Io(e.to_string()))?;
        replace_file(&tmp, &self.refs_file()).map_err(|e| BundleError::Io(e.to_string()))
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
                if name.starts_with("refs.tmp.") {
                    let _ = fs::remove_file(entry.path());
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
        let staging = self.staging_root().join(format!(
            "{}-{}",
            reader.manifest.bundle_id,
            std::process::id()
        ));
        if staging.exists() {
            fs::remove_dir_all(&staging).map_err(|e| BundleError::Io(e.to_string()))?;
        }
        fs::create_dir_all(&staging).map_err(|e| BundleError::Io(e.to_string()))?;
        fs::write(staging.join("IN_PROGRESS"), &reader.footer_hash)
            .map_err(|e| BundleError::Io(e.to_string()))?;
        let result = (|| -> Result<usize, BundleError> {
            let objects_dir = self.objects_dir();
            fs::create_dir_all(&objects_dir).map_err(|e| BundleError::Io(e.to_string()))?;
            let mut count = 0usize;
            for meta in &reader.manifest.objects {
                let (_, data) = reader.read_object(&meta.object_id)?;
                let fname = Self::object_filename(&meta.object_id);
                let stage_file = staging.join(&fname);
                fs::write(&stage_file, &data).map_err(|e| BundleError::Io(e.to_string()))?;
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
                    let _ = fs::remove_file(&stage_file);
                } else {
                    fs::rename(&stage_file, &target).map_err(|e| BundleError::Io(e.to_string()))?;
                }
                count += 1;
            }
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
        assert!(!imp.recover_incomplete().unwrap().is_empty());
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
        assert!(matches!(clone_support(), CloneSupport::Deferred { .. }));
        let _ = fs::remove_dir_all(&dir);
    }
}
