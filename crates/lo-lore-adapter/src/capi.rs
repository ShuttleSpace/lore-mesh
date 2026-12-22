//! Dynamic binding to the public Lore C API (`lore.h`). The library is loaded
//! at runtime so builds without a Lore artifact still work; the CLI adapter
//! remains the fallback until this backend covers every operation.

use std::path::Path;
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};

pub const CAPI_DEFAULT_LIB: &str = "/tmp/lore-target-capi/release/liblore.dylib";

#[repr(C)]
struct LoreString {
    ptr: *const u8,
    len: usize,
}

impl LoreString {
    fn from_bytes(bytes: &str) -> Self {
        Self { ptr: bytes.as_ptr(), len: bytes.len() }
    }
}

/// C layout mirrored from lore.h (`sizeof == 192`). All-zero fields keep the
/// documented defaults; bytes are zeroed before use.
#[repr(C)]
struct LoreGlobalArgs {
    repository_path: LoreString,
    working_directory: LoreString,
    correlation_id: LoreString,
    identity: LoreString,
    force: u8,
    offline: u8,
    local: u8,
    remote: u8,
    dry_run: u8,
    max_connections: u32,
    search_limit: u32,
    search_nearest: u8,
    no_gc: u8,
    in_memory: u8,
    no_background_flush: u8,
    file_count_limit: u64,
    file_size_limit: u64,
    compress_task_limit: u64,
    store_keep_alive: u8,
    store_keep_alive_seconds: u64,
    sync_data: u8,
    cache: u8,
    identity_token: LoreString,
    access_token: LoreString,
    stats: u32,
    cancel_token: u64,
    event_interval_ms: u64,
    auth_mode: u32,
    trust_remote: u8,
    fast_flush: u8,
    no_block: u8,
}

#[repr(C)]
struct LoreRepositoryCreateArgs {
    repository_url: LoreString,
    description: LoreString,
    id: LoreString,
    vfs: u32,
    use_shared_store: u32,
    shared_store_path: LoreString,
}

#[repr(C)]
struct LoreEventComplete {
    status: i32,
}

#[repr(C)]
struct LoreEvent {
    tag: u32,
    _union_align: u32,
    complete: LoreEventComplete,
}

#[repr(C)]
struct LoreEventCallbackConfig {
    user_context: u64,
    func: Option<extern "C" fn(*const LoreEvent, u64)>,
}

struct CallbackState {
    status: AtomicI32,
    ended: AtomicBool,
}

extern "C" fn on_event(event: *const LoreEvent, user_context: u64) {
    if event.is_null() || user_context == 0 {
        return;
    }
    // SAFETY: user_context points at a CallbackState that outlives the call.
    let state = unsafe { &*(user_context as *const CallbackState) };
    let event = unsafe { &*event };
    if event.tag == 2 {
        state.status.store(event.complete.status, Ordering::SeqCst);
    }
    if event.tag == 5 {
        state.ended.store(true, Ordering::SeqCst);
    }
}

type RepositoryCreateFn = unsafe extern "C" fn(
    *const LoreGlobalArgs,
    *const LoreRepositoryCreateArgs,
    LoreEventCallbackConfig,
) -> i32;
type ShutdownFn = unsafe extern "C" fn() -> i32;

pub struct CapiLore {
    lib: libloading::Library,
    create_repository: RepositoryCreateFn,
    shutdown: ShutdownFn,
}

// The library owns thread-safe mutable globals; calls through it are serialized
// only by the C API's own locking.
unsafe impl Send for CapiLore {}
unsafe impl Sync for CapiLore {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CapiError(pub String);

impl std::fmt::Display for CapiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for CapiError {}

impl CapiLore {
    pub fn load_default() -> Result<Self, CapiError> {
        let path = std::env::var("LO_LORE_CAPI_LIB").unwrap_or_else(|_| CAPI_DEFAULT_LIB.to_string());
        Self::load(Path::new(&path))
    }

    pub fn load(path: &Path) -> Result<Self, CapiError> {
        if !path.exists() {
            return Err(CapiError(format!("Lore CAPI library not found: {}", path.display())));
        }
        // SAFETY: loading a caller-selected dynamic library is inherently
        // unsafe; the path comes from deployment configuration.
        let lib = unsafe { libloading::Library::new(path) }
            .map_err(|e| CapiError(format!("load {}: {e}", path.display())))?;
        let create_repository = unsafe {
            *lib.get::<RepositoryCreateFn>(b"lore_repository_create\0")
                .map_err(|e| CapiError(format!("symbol lore_repository_create: {e}")))?
        };
        let shutdown = unsafe {
            *lib.get::<ShutdownFn>(b"lore_shutdown\0")
                .map_err(|e| CapiError(format!("symbol lore_shutdown: {e}")))?
        };
        Ok(Self { lib, create_repository, shutdown })
    }

    /// Create an offline repository at `repository_path` using the public API.
    pub fn create_repository(&self, repository_path: &Path, name: &str) -> Result<(), CapiError> {
        let path = repository_path
            .to_str()
            .ok_or_else(|| CapiError("repository path is not UTF-8".into()))?;
        let path = LoreString::from_bytes(path);
        let name = LoreString::from_bytes(name);
        // SAFETY: zero-initialized C structs; only documented fields are set.
        let globals = unsafe {
            let mut g: LoreGlobalArgs = std::mem::zeroed();
            g.repository_path = path;
            g.offline = 1;
            g.local = 1;
            g
        };
        let args = LoreRepositoryCreateArgs {
            repository_url: name,
            description: LoreString { ptr: ptr::null(), len: 0 },
            id: LoreString { ptr: ptr::null(), len: 0 },
            vfs: 0,
            use_shared_store: 0,
            shared_store_path: LoreString { ptr: ptr::null(), len: 0 },
        };
        let state = CallbackState { status: AtomicI32::new(0), ended: AtomicBool::new(false) };
        let callback = LoreEventCallbackConfig {
            user_context: &state as *const CallbackState as u64,
            func: Some(on_event),
        };
        let rc = unsafe { (self.create_repository)(&globals, &args, callback) };
        if rc != 0 {
            return Err(CapiError(format!("lore_repository_create returned {rc}")));
        }
        let status = state.status.load(Ordering::SeqCst);
        if status != 0 {
            return Err(CapiError(format!("lore_repository_create status {status}")));
        }
        if !state.ended.load(Ordering::SeqCst) {
            return Err(CapiError("lore_repository_create callback did not deliver END".into()));
        }
        Ok(())
    }
}

impl Drop for CapiLore {
    fn drop(&mut self) {
        // SAFETY: all synchronous calls have completed before drop; shutdown
        // returns with no remaining work for this library instance.
        let _ = unsafe { (self.shutdown)() };
        let _ = &self.lib;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn creates_repository_through_public_c_api() {
        let path = CAPI_DEFAULT_LIB;
        if !Path::new(path).exists() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("lo-capi-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let lore = CapiLore::load(Path::new(path)).unwrap();
        lore.create_repository(&dir, "lo-capi-test").unwrap();
        let out = std::process::Command::new("/tmp/lore-target/release/lore")
            .arg("status")
            .arg("--json")
            .current_dir(&dir)
            .output()
            .unwrap();
        assert!(out.status.success(), "status stderr: {}", String::from_utf8_lossy(&out.stderr));
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(text.contains("branch") || text.contains("revision"), "status output: {text}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
