use std::fmt;

/// Errors raised by the object-storage peer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ObjectStoreError {
    /// The target URL or configuration is not usable.
    InvalidConfig(String),
    /// A replica or object name is not a safe path segment.
    InvalidName(String),
    /// No credentials were available for the request.
    MissingCredentials,
    /// Transport-level failure (DNS, TCP, TLS, HTTP framing).
    Transport(String),
    /// The object store answered with a non-success status.
    Status {
        status: u16,
        code: String,
        message: String,
    },
    /// The object was not found.
    NotFound(String),
    /// The stored bytes did not match the hash recorded with the object.
    IntegrityMismatch {
        key: String,
        expected: String,
        actual: String,
    },
}

impl ObjectStoreError {
    pub fn code(&self) -> &'static str {
        match self {
            ObjectStoreError::InvalidConfig(_) => "INVALID_CONFIG",
            ObjectStoreError::InvalidName(_) => "INVALID_NAME",
            ObjectStoreError::MissingCredentials => "MISSING_CREDENTIALS",
            ObjectStoreError::Transport(_) => "TRANSPORT_ERROR",
            ObjectStoreError::Status { .. } => "REMOTE_STATUS",
            ObjectStoreError::NotFound(_) => "NOT_FOUND",
            ObjectStoreError::IntegrityMismatch { .. } => "INTEGRITY_MISMATCH",
        }
    }

    pub fn message(&self) -> String {
        match self {
            ObjectStoreError::InvalidConfig(m)
            | ObjectStoreError::InvalidName(m)
            | ObjectStoreError::Transport(m)
            | ObjectStoreError::NotFound(m) => m.clone(),
            ObjectStoreError::MissingCredentials => {
                "no object store credentials configured".to_string()
            }
            ObjectStoreError::Status {
                status,
                code,
                message,
            } => format!("object store returned HTTP {status} ({code}): {message}"),
            ObjectStoreError::IntegrityMismatch {
                key,
                expected,
                actual,
            } => format!(
                "object {key} failed integrity check: expected sha256 {expected}, computed {actual}"
            ),
        }
    }
}

impl fmt::Display for ObjectStoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.message())
    }
}

impl std::error::Error for ObjectStoreError {}
