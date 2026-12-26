use crate::{
    base_capabilities, Capability, FileHandle, HostCapabilities, HostError, ResourceHandle,
    SeekWhence, UriHandle,
};
use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// A concrete host implementation for local filesystems. Handles are opaque
/// tokens held here; callers never receive or forge a filesystem path.
pub struct LocalHost {
    pub caps: HostCapabilities,
    files: Mutex<HashMap<String, Arc<Mutex<File>>>>,
    credentials: Mutex<HashMap<String, Vec<u8>>>,
    tasks: Mutex<HashMap<String, Arc<AtomicBool>>>,
    next_id: AtomicU64,
}

impl LocalHost {
    pub fn new() -> Self {
        let caps = base_capabilities()
            .with(Capability::File, crate::CapabilityLevel::Stable)
            .with(Capability::Fd, crate::CapabilityLevel::Stable)
            .with(Capability::Uri, crate::CapabilityLevel::Partial)
            .with(Capability::Credential, crate::CapabilityLevel::Partial)
            .with(Capability::Clock, crate::CapabilityLevel::Stable)
            .with(Capability::Executor, crate::CapabilityLevel::Stable);
        Self::with_caps(caps)
    }

    pub fn with_caps(caps: HostCapabilities) -> Self {
        Self {
            caps,
            files: Mutex::new(HashMap::new()),
            credentials: Mutex::new(HashMap::new()),
            tasks: Mutex::new(HashMap::new()),
            next_id: AtomicU64::new(1),
        }
    }

    fn token(&self, prefix: &str) -> String {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        format!("{prefix}-{id}")
    }

    fn file(&self, handle: &FileHandle) -> Result<Arc<Mutex<File>>, HostError> {
        self.caps.require(Capability::File)?;
        self.files
            .lock()
            .map_err(|_| HostError::new("LOCK_POISONED", "host file table poisoned"))?
            .get(&handle.opaque_id)
            .cloned()
            .ok_or_else(|| HostError::new("INVALID_HANDLE", "file handle is closed or unknown"))
    }

    fn path_from_uri(uri: &str) -> Result<PathBuf, HostError> {
        let path = uri.strip_prefix("file://").unwrap_or(uri);
        if path.is_empty() {
            return Err(HostError::new("INVALID_URI", "empty file URI"));
        }
        if path.contains("://") {
            return Err(HostError::new(
                "CAPABILITY_UNAVAILABLE",
                "only local file URIs are supported by this host",
            ));
        }
        Ok(PathBuf::from(path))
    }

    pub fn open_file(
        &self,
        uri: &str,
        read: bool,
        write: bool,
    ) -> Result<ResourceHandle, HostError> {
        self.caps.require(Capability::File)?;
        let path = Self::path_from_uri(uri)?;
        let mut opts = OpenOptions::new();
        opts.read(read).write(write);
        if write {
            opts.create(true);
        }
        let file = opts
            .open(&path)
            .map_err(|e| HostError::new("IO_ERROR", format!("open {}: {e}", path.display())))?;
        let token = self.token("file");
        self.files
            .lock()
            .map_err(|_| HostError::new("LOCK_POISONED", "host file table poisoned"))?
            .insert(token.clone(), Arc::new(Mutex::new(file)));
        Ok(ResourceHandle::File(FileHandle { opaque_id: token }))
    }

    pub fn read_file(
        &self,
        handle: &FileHandle,
        offset: u64,
        len: usize,
    ) -> Result<Vec<u8>, HostError> {
        let f = self.file(handle)?;
        let mut f = f
            .lock()
            .map_err(|_| HostError::new("LOCK_POISONED", "file handle poisoned"))?;
        f.seek(SeekFrom::Start(offset))
            .map_err(|e| HostError::new("IO_ERROR", e.to_string()))?;
        let mut out = vec![0u8; len];
        let mut n = 0;
        while n < len {
            let r = f
                .read(&mut out[n..])
                .map_err(|e| HostError::new("IO_ERROR", e.to_string()))?;
            if r == 0 {
                break;
            }
            n += r;
        }
        out.truncate(n);
        Ok(out)
    }

    pub fn write_file(
        &self,
        handle: &FileHandle,
        offset: u64,
        data: &[u8],
    ) -> Result<usize, HostError> {
        let f = self.file(handle)?;
        let mut f = f
            .lock()
            .map_err(|_| HostError::new("LOCK_POISONED", "file handle poisoned"))?;
        f.seek(SeekFrom::Start(offset))
            .map_err(|e| HostError::new("IO_ERROR", e.to_string()))?;
        f.write_all(data)
            .map_err(|e| HostError::new("IO_ERROR", e.to_string()))?;
        Ok(data.len())
    }

    pub fn seek_file(
        &self,
        handle: &FileHandle,
        offset: i64,
        whence: SeekWhence,
    ) -> Result<u64, HostError> {
        let f = self.file(handle)?;
        let mut f = f
            .lock()
            .map_err(|_| HostError::new("LOCK_POISONED", "file handle poisoned"))?;
        let pos = match whence {
            SeekWhence::Start => SeekFrom::Start(offset.max(0) as u64),
            SeekWhence::Current => SeekFrom::Current(offset),
            SeekWhence::End => SeekFrom::End(offset),
        };
        f.seek(pos)
            .map_err(|e| HostError::new("IO_ERROR", e.to_string()))
    }

    pub fn file_size(&self, handle: &FileHandle) -> Result<u64, HostError> {
        let f = self.file(handle)?;
        let f = f
            .lock()
            .map_err(|_| HostError::new("LOCK_POISONED", "file handle poisoned"))?;
        f.metadata()
            .map(|m| m.len())
            .map_err(|e| HostError::new("IO_ERROR", e.to_string()))
    }

    pub fn fsync_file(&self, handle: &FileHandle) -> Result<(), HostError> {
        let f = self.file(handle)?;
        let f = f
            .lock()
            .map_err(|_| HostError::new("LOCK_POISONED", "file handle poisoned"))?;
        f.sync_all()
            .map_err(|e| HostError::new("IO_ERROR", e.to_string()))
    }

    pub fn lock_file(&self, handle: &FileHandle, exclusive: bool) -> Result<(), HostError> {
        let f = self.file(handle)?;
        let f = f
            .lock()
            .map_err(|_| HostError::new("LOCK_POISONED", "file handle poisoned"))?;
        let res = if exclusive {
            f.try_lock()
        } else {
            f.try_lock_shared()
        };
        res.map_err(|_| HostError::new("LOCK_BUSY", "file lock is already held"))
    }

    pub fn unlock_file(&self, handle: &FileHandle) -> Result<(), HostError> {
        let f = self.file(handle)?;
        let f = f
            .lock()
            .map_err(|_| HostError::new("LOCK_POISONED", "file handle poisoned"))?;
        f.unlock()
            .map_err(|e| HostError::new("IO_ERROR", e.to_string()))
    }

    pub fn atomic_replace_file(&self, uri: &str, data: &[u8]) -> Result<(), HostError> {
        self.caps.require(Capability::File)?;
        let path = Self::path_from_uri(uri)?;
        let parent = parent_dir(&path);
        std::fs::create_dir_all(parent).map_err(|e| HostError::new("IO_ERROR", e.to_string()))?;
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("file");
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let mut created = None;
        for _ in 0..8 {
            let tmp = parent.join(format!(
                ".{name}.tmp-{}-{nanos}-{}",
                std::process::id(),
                self.next_id.fetch_add(1, Ordering::Relaxed)
            ));
            match OpenOptions::new().create_new(true).write(true).open(&tmp) {
                Ok(f) => {
                    created = Some((tmp, f));
                    break;
                }
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(HostError::new("IO_ERROR", e.to_string())),
            }
        }
        let (tmp, mut f) = created.ok_or_else(|| {
            HostError::new("IO_ERROR", "could not allocate a unique temporary file")
        })?;
        let result = (|| -> Result<(), HostError> {
            f.write_all(data)
                .map_err(|e| HostError::new("IO_ERROR", e.to_string()))?;
            f.sync_all()
                .map_err(|e| HostError::new("IO_ERROR", e.to_string()))?;
            drop(f);
            std::fs::rename(&tmp, &path).map_err(|e| HostError::new("IO_ERROR", e.to_string()))?;
            #[cfg(unix)]
            {
                let dir =
                    File::open(parent).map_err(|e| HostError::new("IO_ERROR", e.to_string()))?;
                dir.sync_all()
                    .map_err(|e| HostError::new("IO_ERROR", e.to_string()))?;
            }
            Ok(())
        })();
        if result.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        result
    }

    pub fn close_file(&self, handle: &FileHandle) -> Result<(), HostError> {
        let removed = self
            .files
            .lock()
            .map_err(|_| HostError::new("LOCK_POISONED", "host file table poisoned"))?
            .remove(&handle.opaque_id);
        if removed.is_some() {
            Ok(())
        } else {
            Err(HostError::new(
                "INVALID_HANDLE",
                "file handle is closed or unknown",
            ))
        }
    }

    pub fn close_handle(&self, handle: ResourceHandle) -> Result<(), HostError> {
        match handle {
            ResourceHandle::File(f) => self.close_file(&f),
            other => self.caps.require(other_capability(&other)),
        }
    }

    pub fn now_unix_ms(&self) -> Result<u64, HostError> {
        self.caps.require(Capability::Clock)?;
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .map_err(|e| HostError::new("CLOCK_ERROR", e.to_string()))
    }

    fn credential_supported(&self) -> Result<(), HostError> {
        match self.caps.level(Capability::Credential) {
            crate::CapabilityLevel::Stable | crate::CapabilityLevel::Partial => Ok(()),
            level => Err(HostError::new(
                "CAPABILITY_UNAVAILABLE",
                format!("credential is {}", level.as_str()),
            )),
        }
    }

    pub fn credential_set(&self, name: &str, value: &[u8]) -> Result<(), HostError> {
        self.credential_supported()?;
        self.credentials
            .lock()
            .map_err(|_| HostError::new("LOCK_POISONED", "credential store poisoned"))?
            .insert(name.to_string(), value.to_vec());
        Ok(())
    }

    pub fn credential_get(&self, name: &str) -> Result<Option<Vec<u8>>, HostError> {
        self.credential_supported()?;
        Ok(self
            .credentials
            .lock()
            .map_err(|_| HostError::new("LOCK_POISONED", "credential store poisoned"))?
            .get(name)
            .cloned())
    }

    pub fn credential_delete(&self, name: &str) -> Result<bool, HostError> {
        self.credential_supported()?;
        Ok(self
            .credentials
            .lock()
            .map_err(|_| HostError::new("LOCK_POISONED", "credential store poisoned"))?
            .remove(name)
            .is_some())
    }

    pub fn spawn_task(
        &self,
        task_id: &str,
        job: Box<dyn FnOnce() + Send + 'static>,
    ) -> Result<(), HostError> {
        self.caps.require(Capability::Executor)?;
        let cancel = Arc::new(AtomicBool::new(false));
        self.tasks
            .lock()
            .map_err(|_| HostError::new("LOCK_POISONED", "task table poisoned"))?
            .insert(task_id.to_string(), cancel);
        std::thread::spawn(move || {
            job();
        });
        Ok(())
    }

    pub fn cancel_task(&self, task_id: &str) -> bool {
        if let Ok(tasks) = self.tasks.lock() {
            if let Some(flag) = tasks.get(task_id) {
                flag.store(true, Ordering::Relaxed);
                return true;
            }
        }
        false
    }

    pub fn network_connect(&self, host: &str, port: u16, timeout_ms: u64) -> Result<(), HostError> {
        self.caps.require(Capability::Network)?;
        let addr_text = format!("{host}:{port}");
        let addr: std::net::SocketAddr =
            addr_text.parse().map_err(|e: std::net::AddrParseError| {
                HostError::new("INVALID_ADDRESS", e.to_string())
            })?;
        let timeout = Duration::from_millis(timeout_ms.max(1));
        TcpStream::connect_timeout(&addr, timeout)
            .map(|_| ())
            .map_err(|e| HostError::new("NETWORK_ERROR", e.to_string()))
    }
}

impl Default for LocalHost {
    fn default() -> Self {
        Self::new()
    }
}

impl crate::Host for LocalHost {
    fn capabilities(&self) -> &HostCapabilities {
        &self.caps
    }

    fn open_uri(&self, uri: &str) -> Result<ResourceHandle, HostError> {
        self.caps.require(Capability::Uri)?;
        Ok(ResourceHandle::Uri(UriHandle {
            uri: uri.to_string(),
        }))
    }

    fn open_file(&self, uri: &str, read: bool, write: bool) -> Result<ResourceHandle, HostError> {
        LocalHost::open_file(self, uri, read, write)
    }

    fn read_file(
        &self,
        handle: &FileHandle,
        offset: u64,
        len: usize,
    ) -> Result<Vec<u8>, HostError> {
        LocalHost::read_file(self, handle, offset, len)
    }

    fn write_file(
        &self,
        handle: &FileHandle,
        offset: u64,
        data: &[u8],
    ) -> Result<usize, HostError> {
        LocalHost::write_file(self, handle, offset, data)
    }

    fn seek_file(
        &self,
        handle: &FileHandle,
        offset: i64,
        whence: SeekWhence,
    ) -> Result<u64, HostError> {
        LocalHost::seek_file(self, handle, offset, whence)
    }

    fn file_size(&self, handle: &FileHandle) -> Result<u64, HostError> {
        LocalHost::file_size(self, handle)
    }

    fn fsync_file(&self, handle: &FileHandle) -> Result<(), HostError> {
        LocalHost::fsync_file(self, handle)
    }

    fn lock_file(&self, handle: &FileHandle, exclusive: bool) -> Result<(), HostError> {
        LocalHost::lock_file(self, handle, exclusive)
    }

    fn unlock_file(&self, handle: &FileHandle) -> Result<(), HostError> {
        LocalHost::unlock_file(self, handle)
    }

    fn atomic_replace_file(&self, uri: &str, data: &[u8]) -> Result<(), HostError> {
        LocalHost::atomic_replace_file(self, uri, data)
    }

    fn close(&self, handle: ResourceHandle) -> Result<(), HostError> {
        self.close_handle(handle)
    }

    fn now_unix_ms(&self) -> Result<u64, HostError> {
        LocalHost::now_unix_ms(self)
    }

    fn credential_set(&self, name: &str, value: &[u8]) -> Result<(), HostError> {
        LocalHost::credential_set(self, name, value)
    }

    fn credential_get(&self, name: &str) -> Result<Option<Vec<u8>>, HostError> {
        LocalHost::credential_get(self, name)
    }

    fn credential_delete(&self, name: &str) -> Result<bool, HostError> {
        LocalHost::credential_delete(self, name)
    }

    fn spawn_task(
        &self,
        task_id: &str,
        job: Box<dyn FnOnce() + Send + 'static>,
    ) -> Result<(), HostError> {
        LocalHost::spawn_task(self, task_id, job)
    }

    fn cancel_task(&self, task_id: &str) -> bool {
        LocalHost::cancel_task(self, task_id)
    }

    fn network_connect(&self, host: &str, port: u16, timeout_ms: u64) -> Result<(), HostError> {
        LocalHost::network_connect(self, host, port, timeout_ms)
    }
}

fn parent_dir(path: &Path) -> &Path {
    path.parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
}

fn other_capability(handle: &ResourceHandle) -> Capability {
    match handle {
        ResourceHandle::Uri(_) => Capability::Uri,
        ResourceHandle::Fd(_) => Capability::Fd,
        ResourceHandle::Bookmark(_) => Capability::Bookmark,
        ResourceHandle::Opfs(_) => Capability::Opfs,
        ResourceHandle::File(_) => Capability::File,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::BookmarkHandle;
    use crate::Host;

    fn tmp(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!("lo-host-{tag}-{}", std::process::id()))
    }

    #[test]
    fn file_handle_range_seek_atomic_replace_lock_and_close() {
        let dir = tmp("file");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("data.bin");
        let uri = format!("file://{}", path.display());
        let host = LocalHost::new();
        let handle = host.open_file(&uri, true, true).unwrap();
        let fh = match handle {
            ResourceHandle::File(fh) => fh,
            _ => panic!(),
        };
        assert_eq!(host.write_file(&fh, 0, b"abcdef").unwrap(), 6);
        assert_eq!(host.file_size(&fh).unwrap(), 6);
        assert_eq!(host.read_file(&fh, 2, 3).unwrap(), b"cde");
        assert_eq!(host.seek_file(&fh, -2, SeekWhence::End).unwrap(), 4);
        host.fsync_file(&fh).unwrap();
        host.lock_file(&fh, true).unwrap();
        let other = host.open_file(&uri, true, true).unwrap();
        let oh = match other {
            ResourceHandle::File(fh) => fh,
            _ => panic!(),
        };
        assert_eq!(host.lock_file(&oh, true).unwrap_err().code, "LOCK_BUSY");
        host.unlock_file(&fh).unwrap();
        host.lock_file(&oh, true).unwrap();
        host.unlock_file(&oh).unwrap();
        host.close(ResourceHandle::File(oh)).unwrap();
        let closed_fh = fh.clone();
        host.close(ResourceHandle::File(fh)).unwrap();
        assert_eq!(
            host.read_file(&closed_fh, 0, 1).unwrap_err().code,
            "INVALID_HANDLE"
        );
        host.atomic_replace_file(&uri, b"replaced").unwrap();
        let r = host.open_file(&uri, true, false).unwrap();
        let rh = match r {
            ResourceHandle::File(fh) => fh,
            _ => panic!(),
        };
        assert_eq!(host.read_file(&rh, 0, 8).unwrap(), b"replaced");
        host.close(ResourceHandle::File(rh)).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn relative_path_parent_uses_current_directory() {
        assert_eq!(parent_dir(Path::new("data.bin")), Path::new("."));
        let dir = tmp("replace-rel");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("data.bin");
        let host = LocalHost::new();
        host.atomic_replace_file(&format!("file://{}", path.display()), b"one")
            .unwrap();
        host.atomic_replace_file(&format!("file://{}", path.display()), b"two")
            .unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"two");
        let leftovers = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp-"))
            .count();
        assert_eq!(leftovers, 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn atomic_replace_failure_removes_temporary_file() {
        let dir = tmp("replace-fail");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let target = dir.join("target");
        std::fs::create_dir(&target).unwrap();
        std::fs::write(target.join("keep"), b"x").unwrap();
        let host = LocalHost::new();
        let err = host
            .atomic_replace_file(&format!("file://{}", target.display()), b"new")
            .unwrap_err();
        assert_eq!(err.code, "IO_ERROR");
        let leftovers = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| e.file_name().to_string_lossy().contains(".tmp-"))
            .count();
        assert_eq!(leftovers, 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn clock_credentials_task_and_network_are_real_operations() {
        let host = LocalHost::new();
        assert!(host.now_unix_ms().unwrap() > 0);
        host.credential_set("token", b"secret").unwrap();
        assert_eq!(
            host.credential_get("token").unwrap(),
            Some(b"secret".to_vec())
        );
        assert!(host.credential_delete("token").unwrap());
        let (tx, rx) = std::sync::mpsc::channel();
        host.spawn_task(
            "t1",
            Box::new(move || {
                let _ = tx.send(1);
            }),
        )
        .unwrap();
        assert_eq!(rx.recv_timeout(Duration::from_secs(2)).unwrap(), 1);
        assert!(host.cancel_task("t1"));
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let handle = std::thread::spawn(move || {
            let _ = listener.accept();
        });
        host.network_connect("127.0.0.1", addr.port(), 1000)
            .unwrap();
        handle.join().unwrap();
    }

    #[test]
    fn missing_capability_does_not_return_fake_handle() {
        let caps =
            base_capabilities().with(Capability::Bookmark, crate::CapabilityLevel::Unavailable);
        let host = LocalHost::with_caps(caps);
        let err = host
            .resolve_bookmark(&BookmarkHandle { token: vec![1, 2] })
            .unwrap_err();
        assert_eq!(err.code, "CAPABILITY_UNAVAILABLE");
    }
}
