use lo_host::{
    AdapterStatus, BookmarkHandle, Capability, CapabilityLevel, FileHandle, Host, HostCapabilities,
    HostError, LocalHost, ResourceHandle, SeekWhence,
};

/// OHOS native host bridge backed by OHOS-supported local filesystem APIs
/// (`std::fs` on the OpenHarmony NDK). Handles are opaque tokens held by the
/// wrapped host; callers never receive filesystem paths.
pub struct OhosHost {
    inner: LocalHost,
}

impl OhosHost {
    pub fn new() -> Self {
        let caps = HostCapabilities::new()
            .with(Capability::Storage, CapabilityLevel::Stable)
            .with(Capability::File, CapabilityLevel::Stable)
            .with(Capability::Uri, CapabilityLevel::Partial)
            .with(Capability::Fd, CapabilityLevel::Stable)
            .with(Capability::Bookmark, CapabilityLevel::Unknown)
            .with(Capability::Opfs, CapabilityLevel::Unavailable)
            .with(Capability::Credential, CapabilityLevel::Partial)
            .with(Capability::Network, CapabilityLevel::Stable)
            .with(Capability::Task, CapabilityLevel::Stable)
            .with(Capability::Runtime, CapabilityLevel::Stable)
            .with(Capability::Clock, CapabilityLevel::Stable)
            .with(Capability::Executor, CapabilityLevel::Stable);
        Self {
            inner: LocalHost::with_caps(caps),
        }
    }

    pub fn open_file(
        &self,
        uri: &str,
        read: bool,
        write: bool,
    ) -> Result<ResourceHandle, HostError> {
        self.inner.open_file(uri, read, write)
    }

    pub fn read_file(
        &self,
        handle: &FileHandle,
        offset: u64,
        len: usize,
    ) -> Result<Vec<u8>, HostError> {
        self.inner.read_file(handle, offset, len)
    }

    pub fn write_file(
        &self,
        handle: &FileHandle,
        offset: u64,
        data: &[u8],
    ) -> Result<usize, HostError> {
        self.inner.write_file(handle, offset, data)
    }

    pub fn seek_file(
        &self,
        handle: &FileHandle,
        offset: i64,
        whence: SeekWhence,
    ) -> Result<u64, HostError> {
        self.inner.seek_file(handle, offset, whence)
    }

    pub fn file_size(&self, handle: &FileHandle) -> Result<u64, HostError> {
        self.inner.file_size(handle)
    }

    pub fn fsync_file(&self, handle: &FileHandle) -> Result<(), HostError> {
        self.inner.fsync_file(handle)
    }

    pub fn lock_file(&self, handle: &FileHandle, exclusive: bool) -> Result<(), HostError> {
        self.inner.lock_file(handle, exclusive)
    }

    pub fn unlock_file(&self, handle: &FileHandle) -> Result<(), HostError> {
        self.inner.unlock_file(handle)
    }

    pub fn atomic_replace_file(&self, uri: &str, data: &[u8]) -> Result<(), HostError> {
        self.inner.atomic_replace_file(uri, data)
    }
}

impl Default for OhosHost {
    fn default() -> Self {
        Self::new()
    }
}

impl Host for OhosHost {
    fn capabilities(&self) -> &HostCapabilities {
        self.inner.capabilities()
    }

    fn open_uri(&self, uri: &str) -> Result<ResourceHandle, HostError> {
        self.inner.open_uri(uri)
    }

    fn resolve_bookmark(&self, bookmark: &BookmarkHandle) -> Result<ResourceHandle, HostError> {
        self.inner.resolve_bookmark(bookmark)
    }

    fn open_file(&self, uri: &str, read: bool, write: bool) -> Result<ResourceHandle, HostError> {
        self.inner.open_file(uri, read, write)
    }

    fn read_file(
        &self,
        handle: &FileHandle,
        offset: u64,
        len: usize,
    ) -> Result<Vec<u8>, HostError> {
        self.inner.read_file(handle, offset, len)
    }

    fn write_file(
        &self,
        handle: &FileHandle,
        offset: u64,
        data: &[u8],
    ) -> Result<usize, HostError> {
        self.inner.write_file(handle, offset, data)
    }

    fn seek_file(
        &self,
        handle: &FileHandle,
        offset: i64,
        whence: SeekWhence,
    ) -> Result<u64, HostError> {
        self.inner.seek_file(handle, offset, whence)
    }

    fn file_size(&self, handle: &FileHandle) -> Result<u64, HostError> {
        self.inner.file_size(handle)
    }

    fn fsync_file(&self, handle: &FileHandle) -> Result<(), HostError> {
        self.inner.fsync_file(handle)
    }

    fn lock_file(&self, handle: &FileHandle, exclusive: bool) -> Result<(), HostError> {
        self.inner.lock_file(handle, exclusive)
    }

    fn unlock_file(&self, handle: &FileHandle) -> Result<(), HostError> {
        self.inner.unlock_file(handle)
    }

    fn atomic_replace_file(&self, uri: &str, data: &[u8]) -> Result<(), HostError> {
        self.inner.atomic_replace_file(uri, data)
    }

    fn close(&self, handle: ResourceHandle) -> Result<(), HostError> {
        self.inner.close(handle)
    }

    fn now_unix_ms(&self) -> Result<u64, HostError> {
        self.inner.now_unix_ms()
    }

    fn credential_set(&self, name: &str, value: &[u8]) -> Result<(), HostError> {
        self.inner.credential_set(name, value)
    }

    fn credential_get(&self, name: &str) -> Result<Option<Vec<u8>>, HostError> {
        self.inner.credential_get(name)
    }

    fn credential_delete(&self, name: &str) -> Result<bool, HostError> {
        self.inner.credential_delete(name)
    }

    fn spawn_task(
        &self,
        task_id: &str,
        job: Box<dyn FnOnce() + Send + 'static>,
    ) -> Result<(), HostError> {
        self.inner.spawn_task(task_id, job)
    }

    fn cancel_task(&self, task_id: &str) -> bool {
        self.inner.cancel_task(task_id)
    }

    fn network_connect(&self, host: &str, port: u16, timeout_ms: u64) -> Result<(), HostError> {
        self.inner.network_connect(host, port, timeout_ms)
    }
}

pub fn status() -> AdapterStatus {
    AdapterStatus {
        platform: "ohos-arm64",
        release_level: "Experimental",
        stable_gate: "NOT_RUN",
        capabilities: OhosHost::new().capabilities().clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ohos_host_file_roundtrip_and_atomic_replace() {
        let host = OhosHost::new();
        let dir = std::env::temp_dir().join(format!("lo-ohos-host-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("state.bin");
        let uri = path.to_string_lossy().to_string();
        host.atomic_replace_file(&uri, b"abc").unwrap();
        let handle = host.open_file(&uri, true, true).unwrap();
        let ResourceHandle::File(fh) = handle else {
            panic!("expected file handle")
        };
        assert_eq!(host.file_size(&fh).unwrap(), 3);
        assert_eq!(host.read_file(&fh, 1, 2).unwrap(), b"bc");
        host.write_file(&fh, 1, b"XY").unwrap();
        host.fsync_file(&fh).unwrap();
        host.lock_file(&fh, true).unwrap();
        host.unlock_file(&fh).unwrap();
        assert_eq!(host.read_file(&fh, 0, 3).unwrap(), b"aXY");
        host.close(ResourceHandle::File(fh)).unwrap();
        assert!(host
            .read_file(
                &FileHandle {
                    opaque_id: "closed".into()
                },
                0,
                1
            )
            .is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
