//! Host capability contract. Hosts are described by explicit capabilities and
//! handles, never by an assumed POSIX path, atomic rename or resident process.

use std::fmt;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Capability {
    Storage,
    File,
    Uri,
    Fd,
    Bookmark,
    Opfs,
    Credential,
    Network,
    Task,
    Runtime,
}

impl Capability {
    pub fn as_str(self) -> &'static str {
        match self {
            Capability::Storage => "storage",
            Capability::File => "file",
            Capability::Uri => "uri",
            Capability::Fd => "fd",
            Capability::Bookmark => "bookmark",
            Capability::Opfs => "opfs",
            Capability::Credential => "credential",
            Capability::Network => "network",
            Capability::Task => "task",
            Capability::Runtime => "runtime",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CapabilityLevel {
    Stable,
    Partial,
    Unavailable,
    Unknown,
}

impl CapabilityLevel {
    pub fn as_str(self) -> &'static str {
        match self {
            CapabilityLevel::Stable => "stable",
            CapabilityLevel::Partial => "partial",
            CapabilityLevel::Unavailable => "unavailable",
            CapabilityLevel::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct HostCapabilities {
    entries: Vec<(Capability, CapabilityLevel)>,
}

impl HostCapabilities {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with(mut self, cap: Capability, level: CapabilityLevel) -> Self {
        self.set(cap, level);
        self
    }

    pub fn set(&mut self, cap: Capability, level: CapabilityLevel) {
        if let Some((_, l)) = self.entries.iter_mut().find(|(c, _)| *c == cap) {
            *l = level;
        } else {
            self.entries.push((cap, level));
        }
    }

    pub fn level(&self, cap: Capability) -> CapabilityLevel {
        self.entries
            .iter()
            .find(|(c, _)| *c == cap)
            .map(|(_, l)| *l)
            .unwrap_or(CapabilityLevel::Unknown)
    }

    pub fn supports(&self, cap: Capability) -> bool {
        self.level(cap) == CapabilityLevel::Stable
    }

    /// Required capabilities must be Stable; optional missing capabilities are
    /// reported as Unknown/Unavailable and never silently emulated.
    pub fn require(&self, cap: Capability) -> Result<(), HostError> {
        if self.supports(cap) {
            Ok(())
        } else {
            Err(HostError::new(
                "CAPABILITY_UNAVAILABLE",
                format!("{} is {}", cap.as_str(), self.level(cap).as_str()),
            ))
        }
    }

    pub fn entries(&self) -> &[(Capability, CapabilityLevel)] {
        &self.entries
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileHandle {
    pub opaque_id: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UriHandle {
    pub uri: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FdHandle {
    pub fd: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BookmarkHandle {
    pub token: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpfsHandle {
    pub opaque_id: String,
}

/// Handles stay opaque at the contract boundary; no contract exposes `Path`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResourceHandle {
    File(FileHandle),
    Uri(UriHandle),
    Fd(FdHandle),
    Bookmark(BookmarkHandle),
    Opfs(OpfsHandle),
}

impl ResourceHandle {
    pub fn kind(&self) -> &'static str {
        match self {
            ResourceHandle::File(_) => "file",
            ResourceHandle::Uri(_) => "uri",
            ResourceHandle::Fd(_) => "fd",
            ResourceHandle::Bookmark(_) => "bookmark",
            ResourceHandle::Opfs(_) => "opfs",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CallbackThread {
    Main,
    Worker,
    Any,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HostExecutorContract {
    pub foreground_only: bool,
    pub supports_background: bool,
    pub callback_thread: CallbackThread,
}

impl HostExecutorContract {
    pub fn documented_default() -> Self {
        Self {
            foreground_only: true,
            supports_background: false,
            callback_thread: CallbackThread::Any,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostError {
    pub code: &'static str,
    pub message: String,
}

impl HostError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

impl fmt::Display for HostError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for HostError {}

pub trait Host: Send + Sync {
    fn capabilities(&self) -> &HostCapabilities;

    fn open_uri(&self, uri: &str) -> Result<ResourceHandle, HostError>;

    fn resolve_bookmark(&self, bookmark: &BookmarkHandle) -> Result<ResourceHandle, HostError> {
        self.capabilities().require(Capability::Bookmark)?;
        Ok(ResourceHandle::File(FileHandle {
            opaque_id: format!("bookmark:{}", bookmark.token.len()),
        }))
    }

    fn close(&self, handle: ResourceHandle) -> Result<(), HostError> {
        let cap = match &handle {
            ResourceHandle::File(_) => Capability::File,
            ResourceHandle::Uri(_) => Capability::Uri,
            ResourceHandle::Fd(_) => Capability::Fd,
            ResourceHandle::Bookmark(_) => Capability::Bookmark,
            ResourceHandle::Opfs(_) => Capability::Opfs,
        };
        self.capabilities().require(cap)
    }
}

pub trait HostExecutor: Send + Sync {
    fn execute(&self, job: Box<dyn FnOnce() + Send + 'static>);
    fn cancel(&self, task_id: &str) -> bool;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdapterStatus {
    pub platform: &'static str,
    pub release_level: &'static str,
    pub stable_gate: &'static str,
    pub capabilities: HostCapabilities,
}

impl AdapterStatus {
    pub fn to_json(&self) -> String {
        let caps = self
            .capabilities
            .entries()
            .iter()
            .map(|(c, l)| format!("\"{}\":\"{}\"", c.as_str(), l.as_str()))
            .collect::<Vec<_>>()
            .join(",");
        format!(
            "{{\"platform\":\"{}\",\"release_level\":\"{}\",\"stable_gate\":\"{}\",\"capabilities\":{{{}}}}}",
            self.platform, self.release_level, self.stable_gate, caps
        )
    }
}

pub fn base_capabilities() -> HostCapabilities {
    HostCapabilities::new()
        .with(Capability::Storage, CapabilityLevel::Stable)
        .with(Capability::File, CapabilityLevel::Stable)
        .with(Capability::Uri, CapabilityLevel::Unavailable)
        .with(Capability::Fd, CapabilityLevel::Unavailable)
        .with(Capability::Bookmark, CapabilityLevel::Unavailable)
        .with(Capability::Opfs, CapabilityLevel::Unavailable)
        .with(Capability::Credential, CapabilityLevel::Unavailable)
        .with(Capability::Network, CapabilityLevel::Stable)
        .with(Capability::Task, CapabilityLevel::Stable)
        .with(Capability::Runtime, CapabilityLevel::Stable)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct DummyHost {
        caps: HostCapabilities,
    }

    impl Host for DummyHost {
        fn capabilities(&self) -> &HostCapabilities {
            &self.caps
        }

        fn open_uri(&self, uri: &str) -> Result<ResourceHandle, HostError> {
            if self.caps.supports(Capability::Uri) {
                Ok(ResourceHandle::Uri(UriHandle {
                    uri: uri.to_string(),
                }))
            } else {
                Err(HostError::new(
                    "CAPABILITY_UNAVAILABLE",
                    "uri is unavailable",
                ))
            }
        }
    }

    #[test]
    fn missing_required_capability_is_explicit_error() {
        let host = DummyHost {
            caps: base_capabilities(),
        };
        assert!(host.capabilities().require(Capability::Storage).is_ok());
        assert!(host.capabilities().require(Capability::File).is_ok());
        let err = host.capabilities().require(Capability::Fd).unwrap_err();
        assert_eq!(err.code, "CAPABILITY_UNAVAILABLE");
        assert!(host.open_uri("content://x").is_err());
    }

    #[test]
    fn partial_is_not_stable() {
        let caps = base_capabilities().with(Capability::Uri, CapabilityLevel::Partial);
        assert!(!caps.supports(Capability::Uri));
        assert!(caps.require(Capability::Uri).is_err());
    }

    #[test]
    fn handles_are_opaque_not_paths() {
        let handles = [
            ResourceHandle::File(FileHandle {
                opaque_id: "f1".into(),
            }),
            ResourceHandle::Uri(UriHandle {
                uri: "content://doc/1".into(),
            }),
            ResourceHandle::Fd(FdHandle { fd: 7 }),
            ResourceHandle::Bookmark(BookmarkHandle { token: vec![1, 2] }),
            ResourceHandle::Opfs(OpfsHandle {
                opaque_id: "opfs:/x".into(),
            }),
        ];
        assert_eq!(
            handles.iter().map(|h| h.kind()).collect::<Vec<_>>(),
            vec!["file", "uri", "fd", "bookmark", "opfs"]
        );
    }

    #[test]
    fn executor_contract_documents_foreground_only() {
        let c = HostExecutorContract::documented_default();
        assert!(c.foreground_only);
        assert!(!c.supports_background);
    }
}
