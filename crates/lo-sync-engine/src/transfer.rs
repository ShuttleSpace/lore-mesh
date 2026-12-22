//! Versioned Transfer Frame, scoped Transfer Capability, windowed receiver and
//! resumable state machine. Only remote confirmation marks an object complete.
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

pub const PROTOCOL_VERSION: u16 = 1;
pub const MAX_FRAME_PAYLOAD: usize = 64 * 1024;
pub const MAX_WINDOW_BYTES: usize = 256 * 1024;
pub const MAX_OBJECT_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_COMPRESSION_RATIO: u64 = 100;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FrameType {
    Data,
    Ack,
    Finish,
}
impl FrameType {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Data => "DATA",
            Self::Ack => "ACK",
            Self::Finish => "FINISH",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransferFrame {
    pub protocol_version: u16,
    pub operation_id: String,
    pub session_id: String,
    pub frame_id: u64,
    pub sequence_no: u64,
    pub frame_type: FrameType,
    pub payload_length: u32,
    pub content_hash: String,
    pub compression: String,
    pub dictionary_id: Option<String>,
    pub declared_uncompressed_len: u64,
    pub object_id: String,
    pub offset: u64,
    pub total_size: u64,
    pub payload: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransferError {
    ProtocolVersion(u16),
    FrameTooLarge(usize),
    PayloadLengthMismatch,
    UnsupportedCompression(String),
    CompressionBomb,
    ObjectTooLarge(u64),
    InvalidField(String),
    CapabilityDenied(String),
    CapabilityExpired,
    CapabilitySizeExceeded,
    WindowExceeded {
        outstanding: usize,
        window: usize,
        incoming: usize,
    },
    ConflictingDuplicate,
    NotFinalChunk,
    HashMismatch {
        expected: String,
        actual: String,
    },
    InvalidTransition {
        from: TransferState,
        to: TransferState,
    },
    UnknownObject(String),
}
impl std::fmt::Display for TransferError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for TransferError {}

impl TransferFrame {
    pub fn validate(&self) -> Result<(), TransferError> {
        if self.protocol_version != PROTOCOL_VERSION {
            return Err(TransferError::ProtocolVersion(self.protocol_version));
        }
        if self.payload.len() > MAX_FRAME_PAYLOAD {
            return Err(TransferError::FrameTooLarge(self.payload.len()));
        }
        if self.payload_length as usize != self.payload.len() {
            return Err(TransferError::PayloadLengthMismatch);
        }
        if self.frame_id == 0 || self.operation_id.is_empty() || self.session_id.is_empty() {
            return Err(TransferError::InvalidField(
                "frame_id/operation_id/session_id required".into(),
            ));
        }
        if self.object_id.is_empty() || self.total_size > MAX_OBJECT_BYTES as u64 {
            return Err(TransferError::ObjectTooLarge(self.total_size));
        }
        if self.total_size == 0 && self.frame_type == FrameType::Data {
            return Err(TransferError::InvalidField(
                "total_size must be positive".into(),
            ));
        }
        if self.total_size == 0
            || self.offset > self.total_size
            || self.offset.saturating_add(self.payload.len() as u64) > self.total_size
        {
            return Err(TransferError::InvalidField(
                "offset outside object bounds".into(),
            ));
        }
        if self.content_hash.len() != 64
            || !self.content_hash.bytes().all(|b| b.is_ascii_hexdigit())
        {
            return Err(TransferError::InvalidField(
                "content_hash must be 64 hex chars".into(),
            ));
        }
        match self.compression.as_str() {
            "none" => {
                if self.declared_uncompressed_len != self.payload.len() as u64 {
                    return Err(TransferError::InvalidField(
                        "declared length mismatch".into(),
                    ));
                }
            }
            "zstd-raw" => {
                if self.declared_uncompressed_len > MAX_OBJECT_BYTES as u64
                    || (self.declared_uncompressed_len
                        > MAX_FRAME_PAYLOAD as u64 * MAX_COMPRESSION_RATIO)
                    || (self.payload.len() > 0
                        && self.declared_uncompressed_len / (self.payload.len() as u64).max(1)
                            > MAX_COMPRESSION_RATIO)
                {
                    return Err(TransferError::CompressionBomb);
                }
                if self.declared_uncompressed_len > self.total_size {
                    return Err(TransferError::InvalidField(
                        "uncompressed length exceeds total".into(),
                    ));
                }
            }
            other => return Err(TransferError::UnsupportedCompression(other.to_string())),
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Direction {
    Upload,
    Download,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransferCapability {
    pub capability_id: String,
    pub subject: String,
    pub repo_id: String,
    pub direction: Direction,
    pub max_bytes: u64,
    pub issued_at: u64,
    pub ttl_secs: u64,
    pub operation_id: String,
    pub object_scope: BTreeSet<String>,
}
impl TransferCapability {
    pub fn validate_binding(
        &self,
        subject: &str,
        repo: &str,
        direction: &Direction,
        operation_id: &str,
        object_id: &str,
        now: u64,
    ) -> Result<(), TransferError> {
        if self.subject != subject
            || self.repo_id != repo
            || &self.direction != direction
            || self.operation_id != operation_id
        {
            return Err(TransferError::CapabilityDenied(
                "subject/repo/direction/operation binding mismatch".into(),
            ));
        }
        if now > self.issued_at.saturating_add(self.ttl_secs) {
            return Err(TransferError::CapabilityExpired);
        }
        if !self.object_scope.is_empty() && !self.object_scope.contains(object_id) {
            return Err(TransferError::CapabilityDenied(
                "object outside capability scope".into(),
            ));
        }
        Ok(())
    }
    pub fn charge(&self, used: u64, incoming: u64) -> Result<(), TransferError> {
        if used.saturating_add(incoming) > self.max_bytes {
            return Err(TransferError::CapabilitySizeExceeded);
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TransferState {
    Queued,
    Sent,
    Received,
    HashVerified,
    Registered,
    RemoteConfirmed,
}
impl TransferState {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Queued => "QUEUED",
            Self::Sent => "SENT",
            Self::Received => "RECEIVED",
            Self::HashVerified => "HASH_VERIFIED",
            Self::Registered => "REGISTERED",
            Self::RemoteConfirmed => "REMOTE_CONFIRMED",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransferItem {
    pub object_id: String,
    pub total_size: u64,
    pub content_hash: String,
    pub state: TransferState,
    pub chunks: BTreeMap<u64, Vec<u8>>,
    pub received_bytes: u64,
}
impl TransferItem {
    pub fn assembled(&self) -> Vec<u8> {
        let mut out = Vec::new();
        let mut offset = 0u64;
        while let Some(c) = self.chunks.get(&offset) {
            out.extend_from_slice(c);
            offset += c.len() as u64;
        }
        out
    }
    pub fn contiguous_len(&self) -> u64 {
        let mut offset = 0u64;
        while let Some(c) = self.chunks.get(&offset) {
            offset += c.len() as u64;
        }
        offset
    }
}

pub fn sha256_hex(bytes: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(bytes);
    format!("{:x}", h.finalize())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TransferSession {
    pub session_id: String,
    pub operation_id: String,
    pub subject: String,
    pub repo_id: String,
    pub direction: Direction,
    pub now: u64,
    pub capability: TransferCapability,
    pub window_bytes: usize,
    pub outstanding_bytes: usize,
    pub used_bytes: u64,
    pub items: BTreeMap<String, TransferItem>,
    pub seen_frames: BTreeSet<u64>,
    pub seen_chunks: BTreeSet<(String, u64, String)>,
    pub ack_cursor: u64,
    pub remote_confirmed_bytes: u64,
    pub discontinued: bool,
}

impl TransferSession {
    pub fn new(capability: TransferCapability, window_bytes: usize) -> Self {
        let window = window_bytes.clamp(1, MAX_WINDOW_BYTES);
        Self {
            session_id: capability.capability_id.clone(),
            operation_id: capability.operation_id.clone(),
            subject: capability.subject.clone(),
            repo_id: capability.repo_id.clone(),
            direction: capability.direction.clone(),
            now: capability.issued_at,
            capability,
            window_bytes: window,
            outstanding_bytes: 0,
            used_bytes: 0,
            items: BTreeMap::new(),
            seen_frames: BTreeSet::new(),
            seen_chunks: BTreeSet::new(),
            ack_cursor: 0,
            remote_confirmed_bytes: 0,
            discontinued: false,
        }
    }

    pub fn receive(&mut self, frame: TransferFrame) -> Result<TransferState, TransferError> {
        frame.validate()?;
        self.capability.validate_binding(
            &self.subject,
            &self.repo_id,
            &self.direction,
            &frame.operation_id,
            &frame.object_id,
            self.now,
        )?;
        if frame.session_id != self.session_id {
            return Err(TransferError::CapabilityDenied(
                "session id mismatch".into(),
            ));
        }
        let key = (
            frame.object_id.clone(),
            frame.offset,
            frame.content_hash.clone(),
        );
        if self.seen_frames.contains(&frame.frame_id) || self.seen_chunks.contains(&key) {
            // Idempotent dedupe after reconnect: same Frame/object identity does
            // not consume capability/window twice.
            let state = self
                .items
                .get(&frame.object_id)
                .map(|i| i.state)
                .unwrap_or(TransferState::Received);
            self.ack_cursor = self.ack_cursor.max(frame.sequence_no);
            return Ok(state);
        }
        // Same offset with different hash is a conflicting duplicate, not retry.
        if self
            .items
            .get(&frame.object_id)
            .map(|i| {
                i.chunks.contains_key(&frame.offset)
                    && i.chunks.get(&frame.offset).map(|b| b.len()) != Some(frame.payload.len())
            })
            .unwrap_or(false)
        {
            return Err(TransferError::ConflictingDuplicate);
        }
        if let Some(existing) = self.items.get(&frame.object_id) {
            if existing.chunks.contains_key(&frame.offset) {
                return Err(TransferError::ConflictingDuplicate);
            }
        }
        let incoming = frame.payload.len();
        if self.outstanding_bytes + incoming > self.window_bytes {
            return Err(TransferError::WindowExceeded {
                outstanding: self.outstanding_bytes,
                window: self.window_bytes,
                incoming,
            });
        }
        self.capability.charge(self.used_bytes, incoming as u64)?;
        let item = self
            .items
            .entry(frame.object_id.clone())
            .or_insert_with(|| TransferItem {
                object_id: frame.object_id.clone(),
                total_size: frame.total_size,
                content_hash: frame.content_hash.clone(),
                state: TransferState::Queued,
                chunks: BTreeMap::new(),
                received_bytes: 0,
            });
        if item.total_size != frame.total_size || item.content_hash != frame.content_hash {
            return Err(TransferError::InvalidField(
                "object metadata changed mid-transfer".into(),
            ));
        }
        item.chunks.insert(frame.offset, frame.payload.clone());
        item.received_bytes += incoming as u64;
        item.state = TransferState::Received;
        self.used_bytes += incoming as u64;
        self.outstanding_bytes += incoming;
        self.seen_frames.insert(frame.frame_id);
        self.seen_chunks.insert(key.clone());
        self.ack_cursor = self.ack_cursor.max(frame.sequence_no);
        let contiguous = item.contiguous_len();
        if contiguous == item.total_size {
            let bytes = item.assembled();
            let actual = sha256_hex(&bytes);
            if actual != item.content_hash {
                // Drop corrupt object so a later retry can be accepted; state
                // never advances to HASH_VERIFIED.
                let expected = item.content_hash.clone();
                self.items.remove(&frame.object_id);
                self.seen_frames.remove(&frame.frame_id);
                self.seen_chunks.remove(&key);
                self.outstanding_bytes = self.outstanding_bytes.saturating_sub(incoming);
                return Err(TransferError::HashMismatch { expected, actual });
            }
            item.state = TransferState::HashVerified;
        }
        Ok(self.items.get(&frame.object_id).unwrap().state)
    }

    /// Receiver acknowledges delivered bytes, releasing flow-control credit.
    pub fn ack(
        &mut self,
        sequence_no: u64,
        acknowledged_bytes: usize,
    ) -> Result<(), TransferError> {
        if sequence_no < self.ack_cursor {
            return Err(TransferError::InvalidField("ack sequence regressed".into()));
        }
        self.ack_cursor = sequence_no;
        self.outstanding_bytes = self.outstanding_bytes.saturating_sub(acknowledged_bytes);
        Ok(())
    }

    pub fn register(&mut self, object_id: &str) -> Result<TransferState, TransferError> {
        let item = self
            .items
            .get_mut(object_id)
            .ok_or_else(|| TransferError::UnknownObject(object_id.into()))?;
        if item.state != TransferState::HashVerified {
            return Err(TransferError::InvalidTransition {
                from: item.state,
                to: TransferState::Registered,
            });
        }
        item.state = TransferState::Registered;
        Ok(item.state)
    }

    /// THE only transition that marks a transfer complete/remote confirmed.
    pub fn confirm_remote(&mut self, object_id: &str) -> Result<TransferState, TransferError> {
        let item = self
            .items
            .get_mut(object_id)
            .ok_or_else(|| TransferError::UnknownObject(object_id.into()))?;
        if item.state != TransferState::Registered {
            return Err(TransferError::InvalidTransition {
                from: item.state,
                to: TransferState::RemoteConfirmed,
            });
        }
        item.state = TransferState::RemoteConfirmed;
        self.remote_confirmed_bytes += item.total_size;
        Ok(item.state)
    }

    pub fn is_complete(&self, object_id: &str) -> bool {
        self.items
            .get(object_id)
            .map(|i| i.state == TransferState::RemoteConfirmed)
            .unwrap_or(false)
    }

    pub fn disconnect(&mut self) {
        self.discontinued = true;
    }
    pub fn reconnect(&mut self) {
        self.discontinued = false;
    }

    /// Resume cursor: first missing byte offset for an object, derived from
    /// durable chunk identities rather than in-memory call position.
    pub fn resume_offset(&self, object_id: &str) -> u64 {
        self.items
            .get(object_id)
            .map(|i| i.contiguous_len())
            .unwrap_or(0)
    }
}

/// Round-robin fairness across active sessions with bounded concurrency.
pub struct TransferScheduler {
    pub max_active: usize,
    pub windows: Vec<usize>,
    cursor: usize,
}
impl TransferScheduler {
    pub fn new(max_active: usize, sessions: usize) -> Self {
        let n = max_active.max(1).min(sessions.max(1));
        Self {
            max_active: n,
            windows: vec![MAX_WINDOW_BYTES; sessions],
            cursor: 0,
        }
    }
    pub fn next_session(&mut self, total: usize) -> Option<usize> {
        if total == 0 {
            return None;
        }
        let idx = self.cursor % total;
        self.cursor = (self.cursor + 1) % total;
        Some(idx)
    }
}
