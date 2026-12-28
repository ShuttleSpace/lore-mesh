//! Dynamic binding to the public Lore C API (`lore.h`). The library is loaded
//! at runtime so builds without a Lore artifact still work; the CLI adapter
//! remains the fallback until this backend covers every operation.

use std::path::Path;
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::Mutex;

pub const CAPI_DEFAULT_LIB: &str = "/tmp/lore-target-capi/release/liblore.dylib";

#[repr(C)]
#[derive(Clone, Copy)]
struct LoreString {
    ptr: *const u8,
    len: usize,
}

impl LoreString {
    fn from_bytes(bytes: &str) -> Self {
        Self {
            ptr: bytes.as_ptr(),
            len: bytes.len(),
        }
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
    cancel_token: u32,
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
#[derive(Clone, Copy)]
struct LoreStringArray {
    ptr: *const LoreString,
    count: usize,
}

#[repr(C)]
struct LoreFileStageArgs {
    paths: LoreStringArray,
    case_change: u32,
    scan: u8,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct LoreMetadataTypeArray {
    ptr: *const u32,
    count: usize,
}

#[repr(C)]
struct LoreRevisionCommitArgs {
    message: LoreString,
    link: LoreString,
    link_paths: LoreStringArray,
    link_messages: LoreStringArray,
    layer: LoreString,
    layer_paths: LoreStringArray,
    layer_messages: LoreStringArray,
    metadata_keys: LoreStringArray,
    metadata_values: LoreStringArray,
    metadata_formats: LoreMetadataTypeArray,
}

#[repr(C)]
struct LoreBranchPushArgs {
    branch: LoreString,
    fast_forward_merge: u8,
}

#[repr(C)]
struct LoreRevisionSyncArgs {
    revision: LoreString,
    forward_changes: u8,
    reset: u8,
    root_files: LoreStringArray,
    dependency_tags: LoreStringArray,
    dependency_recursive: u8,
    dependency_depth_limit: u32,
    view: LoreString,
}

#[repr(C)]
struct LoreRepositoryStatusArgs {
    staged: u8,
    scan: u8,
    check_dirty: u8,
    reset: u8,
    sync_point: u8,
    revision_only: u8,
    count: u8,
    paths: LoreStringArray,
}

#[repr(C)]
struct LoreBranchListArgs {
    archived: u8,
}

#[repr(C)]
struct LoreRevisionHistoryArgs {
    revision: LoreString,
    branch: LoreString,
    date: u64,
    length: u32,
    only_branch: u8,
}

#[repr(C)]
struct LoreRepositoryCloneArgs {
    repository_url: LoreString,
    revision: LoreString,
    view: LoreString,
    bare: u8,
    direct_file_write: u8,
    vfs: u32,
    layer: LoreString,
    layer_metadata: LoreString,
    prefetch: LoreString,
    use_shared_store: u32,
    shared_store_path: LoreString,
    no_tracking: u8,
    root_files: LoreStringArray,
    dependency_tags: LoreStringArray,
    dependency_recursive: u8,
    dependency_depth_limit: u32,
    max_capacity: u64,
    max_size: u64,
}

#[repr(C)]
struct LoreRepositoryVerifyStateArgs {
    path: LoreString,
    heal: u8,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct LoreHistoryEntryData {
    revision: [u8; 32],
    revision_number: u64,
    parent: [[u8; 32]; 2],
}

#[repr(C)]
struct LoreStatusRevisionData {
    repository: [u8; 16],
    branch: [u8; 16],
    branch_name: LoreString,
    revision: [u8; 32],
    revision_number: u64,
}

#[repr(C)]
struct LoreBranchCreateArgs {
    branch: LoreString,
    category: LoreString,
    id: LoreString,
    scope: LoreString,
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

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusReport {
    pub branch_name: String,
    pub revision: String,
    pub revision_number: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BranchEntry {
    pub name: String,
    pub latest: String,
    pub is_current: bool,
    pub archived: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryEntry {
    pub revision: String,
    pub revision_number: u64,
    pub parents: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloneReport {
    pub branch: String,
    pub revision: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifyReport {
    pub healed_staged_state: Option<String>,
    pub fragments_checked: usize,
    pub errors: Vec<String>,
}

struct CallbackState {
    status: AtomicI32,
    ended: AtomicBool,
    revision: Mutex<Option<StatusReport>>,
    branches: Mutex<Vec<BranchEntry>>,
    history: Mutex<Vec<HistoryEntry>>,
    verify: Mutex<VerifyReport>,
}

impl CallbackState {
    fn new() -> Self {
        Self {
            status: AtomicI32::new(0),
            ended: AtomicBool::new(false),
            revision: Mutex::new(None),
            branches: Mutex::new(Vec::new()),
            history: Mutex::new(Vec::new()),
            verify: Mutex::new(VerifyReport {
                healed_staged_state: None,
                fragments_checked: 0,
                errors: Vec::new(),
            }),
        }
    }
}

fn read_lore_string(value: LoreString) -> String {
    if value.ptr.is_null() || value.len == 0 {
        return String::new();
    }
    let bytes = unsafe { std::slice::from_raw_parts(value.ptr, value.len) };
    String::from_utf8_lossy(bytes).into_owned()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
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
    let payload = unsafe { (event as *const LoreEvent as *const u8).add(8) };
    match event.tag {
        153 => {
            // SAFETY: tag 153 carries a status-revision event at the union offset.
            let data = unsafe { &*(payload as *const LoreStatusRevisionData) };
            let revision = hex(&data.revision);
            *state.revision.lock().unwrap_or_else(|e| e.into_inner()) = Some(StatusReport {
                branch_name: read_lore_string(data.branch_name),
                revision,
                revision_number: data.revision_number,
            });
        }
        15 => {
            // SAFETY: branch list entry layout is pinned in lore.h; offsets
            // were verified with a C offsetof probe.
            let data = unsafe { &*(payload as *const BranchEntryRaw) };
            let entry = BranchEntry {
                name: read_lore_string(data.name),
                latest: hex(&data.latest),
                is_current: data.is_current != 0,
                archived: data.archived != 0,
            };
            state
                .branches
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(entry);
        }
        167 => {
            let data = unsafe { &*(payload as *const LoreHistoryEntryData) };
            let mut parents = Vec::new();
            for parent in &data.parent {
                if parent.iter().any(|b| *b != 0) {
                    parents.push(hex(parent));
                }
            }
            state
                .history
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(HistoryEntry {
                    revision: hex(&data.revision),
                    revision_number: data.revision_number,
                    parents,
                });
        }
        147 => {
            let healed = unsafe { std::slice::from_raw_parts(payload, 32) };
            let healed = if healed.iter().any(|b| *b != 0) {
                Some(hex(healed))
            } else {
                None
            };
            state
                .verify
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .healed_staged_state = healed;
        }
        148 => unsafe {
            let error = *(payload.add(88) as *const LoreString);
            let error = read_lore_string(error);
            let mut verify = state.verify.lock().unwrap_or_else(|e| e.into_inner());
            verify.fragments_checked += 1;
            if !error.is_empty() {
                verify.errors.push(error);
            }
        },
        _ => {}
    }
}

#[repr(C)]
struct BranchEntryRaw {
    /// `lore_branch_location_t` (4 bytes), then `lore_branch_id_t` (16 bytes).
    location: u32,
    id: [u8; 16],
    _pad: u32,
    name: LoreString,
    category: LoreString,
    latest: [u8; 32],
    stack: LoreStringArray,
    creator: LoreString,
    created: u64,
    is_current: u8,
    archived: u8,
}

type RepositoryCreateFn = unsafe extern "C" fn(
    *const LoreGlobalArgs,
    *const LoreRepositoryCreateArgs,
    LoreEventCallbackConfig,
) -> i32;
type FileStageFn = unsafe extern "C" fn(
    *const LoreGlobalArgs,
    *const LoreFileStageArgs,
    LoreEventCallbackConfig,
) -> i32;
type RevisionCommitFn = unsafe extern "C" fn(
    *const LoreGlobalArgs,
    *const LoreRevisionCommitArgs,
    LoreEventCallbackConfig,
) -> i32;
type BranchPushFn = unsafe extern "C" fn(
    *const LoreGlobalArgs,
    *const LoreBranchPushArgs,
    LoreEventCallbackConfig,
) -> i32;
type RevisionSyncFn = unsafe extern "C" fn(
    *const LoreGlobalArgs,
    *const LoreRevisionSyncArgs,
    LoreEventCallbackConfig,
) -> i32;
type RepositoryStatusFn = unsafe extern "C" fn(
    *const LoreGlobalArgs,
    *const LoreRepositoryStatusArgs,
    LoreEventCallbackConfig,
) -> i32;
type BranchCreateFn = unsafe extern "C" fn(
    *const LoreGlobalArgs,
    *const LoreBranchCreateArgs,
    LoreEventCallbackConfig,
) -> i32;
type BranchListFn = unsafe extern "C" fn(
    *const LoreGlobalArgs,
    *const LoreBranchListArgs,
    LoreEventCallbackConfig,
) -> i32;
type RevisionHistoryFn = unsafe extern "C" fn(
    *const LoreGlobalArgs,
    *const LoreRevisionHistoryArgs,
    LoreEventCallbackConfig,
) -> i32;
type RepositoryCloneFn = unsafe extern "C" fn(
    *const LoreGlobalArgs,
    *const LoreRepositoryCloneArgs,
    LoreEventCallbackConfig,
) -> i32;
type RepositoryVerifyFn = unsafe extern "C" fn(
    *const LoreGlobalArgs,
    *const LoreRepositoryVerifyStateArgs,
    LoreEventCallbackConfig,
) -> i32;
type ShutdownFn = unsafe extern "C" fn() -> i32;

pub struct CapiLore {
    _lib: libloading::Library,
    create_repository: RepositoryCreateFn,
    file_stage: FileStageFn,
    revision_commit: RevisionCommitFn,
    branch_push: BranchPushFn,
    revision_sync: RevisionSyncFn,
    repository_status: RepositoryStatusFn,
    branch_create: BranchCreateFn,
    branch_list: BranchListFn,
    revision_history: RevisionHistoryFn,
    repository_clone: RepositoryCloneFn,
    repository_verify: RepositoryVerifyFn,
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
        let path =
            std::env::var("LO_LORE_CAPI_LIB").unwrap_or_else(|_| CAPI_DEFAULT_LIB.to_string());
        Self::load(Path::new(&path))
    }

    pub fn load(path: &Path) -> Result<Self, CapiError> {
        if !path.exists() {
            return Err(CapiError(format!(
                "Lore CAPI library not found: {}",
                path.display()
            )));
        }
        // SAFETY: loading a caller-selected dynamic library is inherently
        // unsafe; the path comes from deployment configuration.
        let lib = unsafe { libloading::Library::new(path) }
            .map_err(|e| CapiError(format!("load {}: {e}", path.display())))?;
        let create_repository = unsafe {
            *lib.get::<RepositoryCreateFn>(b"lore_repository_create\0")
                .map_err(|e| CapiError(format!("symbol lore_repository_create: {e}")))?
        };
        let file_stage = unsafe {
            *lib.get::<FileStageFn>(b"lore_file_stage\0")
                .map_err(|e| CapiError(format!("symbol lore_file_stage: {e}")))?
        };
        let revision_commit = unsafe {
            *lib.get::<RevisionCommitFn>(b"lore_revision_commit\0")
                .map_err(|e| CapiError(format!("symbol lore_revision_commit: {e}")))?
        };
        let branch_push = unsafe {
            *lib.get::<BranchPushFn>(b"lore_branch_push\0")
                .map_err(|e| CapiError(format!("symbol lore_branch_push: {e}")))?
        };
        let revision_sync = unsafe {
            *lib.get::<RevisionSyncFn>(b"lore_revision_sync\0")
                .map_err(|e| CapiError(format!("symbol lore_revision_sync: {e}")))?
        };
        let repository_status = unsafe {
            *lib.get::<RepositoryStatusFn>(b"lore_repository_status\0")
                .map_err(|e| CapiError(format!("symbol lore_repository_status: {e}")))?
        };
        let branch_create = unsafe {
            *lib.get::<BranchCreateFn>(b"lore_branch_create\0")
                .map_err(|e| CapiError(format!("symbol lore_branch_create: {e}")))?
        };
        let branch_list = unsafe {
            *lib.get::<BranchListFn>(b"lore_branch_list\0")
                .map_err(|e| CapiError(format!("symbol lore_branch_list: {e}")))?
        };
        let revision_history = unsafe {
            *lib.get::<RevisionHistoryFn>(b"lore_revision_history\0")
                .map_err(|e| CapiError(format!("symbol lore_revision_history: {e}")))?
        };
        let repository_clone = unsafe {
            *lib.get::<RepositoryCloneFn>(b"lore_repository_clone\0")
                .map_err(|e| CapiError(format!("symbol lore_repository_clone: {e}")))?
        };
        let repository_verify = unsafe {
            *lib.get::<RepositoryVerifyFn>(b"lore_repository_verify_state\0")
                .map_err(|e| CapiError(format!("symbol lore_repository_verify_state: {e}")))?
        };
        let shutdown = unsafe {
            *lib.get::<ShutdownFn>(b"lore_shutdown\0")
                .map_err(|e| CapiError(format!("symbol lore_shutdown: {e}")))?
        };
        Ok(Self {
            _lib: lib,
            create_repository,
            file_stage,
            revision_commit,
            branch_push,
            revision_sync,
            repository_status,
            branch_create,
            branch_list,
            revision_history,
            repository_clone,
            repository_verify,
            shutdown,
        })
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
        let state = CallbackState::new();
        let args = LoreRepositoryCreateArgs {
            repository_url: name,
            description: LoreString {
                ptr: ptr::null(),
                len: 0,
            },
            id: LoreString {
                ptr: ptr::null(),
                len: 0,
            },
            vfs: 0,
            use_shared_store: 0,
            shared_store_path: LoreString {
                ptr: ptr::null(),
                len: 0,
            },
        };
        let rc = unsafe { (self.create_repository)(&globals, &args, callback_config(&state)) };
        check_call("lore_repository_create", rc, &state)
    }

    /// Create a repository connected to a remote URL.
    pub fn create_remote_repository(
        &self,
        repository_path: &Path,
        url: &str,
    ) -> Result<(), CapiError> {
        let path = repository_path
            .to_str()
            .ok_or_else(|| CapiError("repository path is not UTF-8".into()))?;
        let globals = unsafe {
            let mut g: LoreGlobalArgs = std::mem::zeroed();
            g.repository_path = LoreString::from_bytes(path);
            g.working_directory = LoreString::from_bytes(path);
            g
        };
        let args = LoreRepositoryCreateArgs {
            repository_url: LoreString::from_bytes(url),
            description: LoreString {
                ptr: ptr::null(),
                len: 0,
            },
            id: LoreString {
                ptr: ptr::null(),
                len: 0,
            },
            vfs: 0,
            use_shared_store: 0,
            shared_store_path: LoreString {
                ptr: ptr::null(),
                len: 0,
            },
        };
        let state = CallbackState::new();
        let rc = unsafe { (self.create_repository)(&globals, &args, callback_config(&state)) };
        check_call("lore_repository_create", rc, &state)
    }

    /// Push the current (or named) branch to the remote through the public C API.
    pub fn push_branch(
        &self,
        repository_path: &Path,
        branch: &str,
        fast_forward_merge: bool,
    ) -> Result<(), CapiError> {
        let path = repository_path
            .to_str()
            .ok_or_else(|| CapiError("repository path is not UTF-8".into()))?;
        let globals = unsafe {
            let mut g: LoreGlobalArgs = std::mem::zeroed();
            g.repository_path = LoreString::from_bytes(path);
            g.working_directory = LoreString::from_bytes(path);
            g
        };
        let args = LoreBranchPushArgs {
            branch: LoreString::from_bytes(branch),
            fast_forward_merge: u8::from(fast_forward_merge),
        };
        let state = CallbackState::new();
        let rc = unsafe { (self.branch_push)(&globals, &args, callback_config(&state)) };
        check_call("lore_branch_push", rc, &state)
    }

    /// Sync the working tree to a revision (empty = branch tip) through the public C API.
    pub fn sync_revision(
        &self,
        repository_path: &Path,
        revision: &str,
        reset: bool,
    ) -> Result<(), CapiError> {
        let path = repository_path
            .to_str()
            .ok_or_else(|| CapiError("repository path is not UTF-8".into()))?;
        let globals = unsafe {
            let mut g: LoreGlobalArgs = std::mem::zeroed();
            g.repository_path = LoreString::from_bytes(path);
            g.working_directory = LoreString::from_bytes(path);
            g
        };
        let empty_array = LoreStringArray {
            ptr: ptr::null(),
            count: 0,
        };
        let args = LoreRevisionSyncArgs {
            revision: LoreString::from_bytes(revision),
            forward_changes: 0,
            reset: u8::from(reset),
            root_files: empty_array,
            dependency_tags: empty_array,
            dependency_recursive: 0,
            dependency_depth_limit: 0,
            view: LoreString {
                ptr: ptr::null(),
                len: 0,
            },
        };
        let state = CallbackState::new();
        let rc = unsafe { (self.revision_sync)(&globals, &args, callback_config(&state)) };
        check_call("lore_revision_sync", rc, &state)
    }

    /// Stage paths in an existing repository through the public C API.
    pub fn stage_files(&self, repository_path: &Path, paths: &[&str]) -> Result<(), CapiError> {
        let path = repository_path
            .to_str()
            .ok_or_else(|| CapiError("repository path is not UTF-8".into()))?;
        let globals = unsafe {
            let mut g: LoreGlobalArgs = std::mem::zeroed();
            g.repository_path = LoreString::from_bytes(path);
            g.working_directory = LoreString::from_bytes(path);
            g.offline = 1;
            g.local = 1;
            g
        };
        let strings: Vec<LoreString> = paths.iter().map(|p| LoreString::from_bytes(p)).collect();
        let args = LoreFileStageArgs {
            paths: LoreStringArray {
                ptr: strings.as_ptr(),
                count: strings.len(),
            },
            case_change: 0,
            scan: 0,
        };
        let state = CallbackState::new();
        let rc = unsafe { (self.file_stage)(&globals, &args, callback_config(&state)) };
        check_call("lore_file_stage", rc, &state)
    }

    /// Read branch/revision status through the public C API.
    pub fn status(&self, repository_path: &Path) -> Result<StatusReport, CapiError> {
        let path = repository_path
            .to_str()
            .ok_or_else(|| CapiError("repository path is not UTF-8".into()))?;
        let globals = unsafe {
            let mut g: LoreGlobalArgs = std::mem::zeroed();
            g.repository_path = LoreString::from_bytes(path);
            g.working_directory = LoreString::from_bytes(path);
            g.offline = 1;
            g.local = 1;
            g
        };
        let args = LoreRepositoryStatusArgs {
            staged: 1,
            scan: 1,
            check_dirty: 0,
            reset: 0,
            sync_point: 0,
            revision_only: 1,
            count: 0,
            paths: LoreStringArray {
                ptr: ptr::null(),
                count: 0,
            },
        };
        let state = CallbackState::new();
        let rc = unsafe { (self.repository_status)(&globals, &args, callback_config(&state)) };
        check_call("lore_repository_status", rc, &state)?;
        state
            .revision
            .into_inner()
            .unwrap_or_else(|e| e.into_inner())
            .ok_or_else(|| CapiError("lore_repository_status returned no revision event".into()))
    }

    /// Commit staged changes through the public C API.
    pub fn commit(&self, repository_path: &Path, message: &str) -> Result<(), CapiError> {
        let path = repository_path
            .to_str()
            .ok_or_else(|| CapiError("repository path is not UTF-8".into()))?;
        let globals = unsafe {
            let mut g: LoreGlobalArgs = std::mem::zeroed();
            g.repository_path = LoreString::from_bytes(path);
            g.working_directory = LoreString::from_bytes(path);
            g.offline = 1;
            g.local = 1;
            g
        };
        let empty = LoreString {
            ptr: ptr::null(),
            len: 0,
        };
        let empty_array = LoreStringArray {
            ptr: ptr::null(),
            count: 0,
        };
        let args = LoreRevisionCommitArgs {
            message: LoreString::from_bytes(message),
            link: empty,
            link_paths: empty_array,
            link_messages: empty_array,
            layer: empty,
            layer_paths: empty_array,
            layer_messages: empty_array,
            metadata_keys: empty_array,
            metadata_values: empty_array,
            metadata_formats: LoreMetadataTypeArray {
                ptr: ptr::null(),
                count: 0,
            },
        };
        let state = CallbackState::new();
        let rc = unsafe { (self.revision_commit)(&globals, &args, callback_config(&state)) };
        check_call("lore_revision_commit", rc, &state)
    }

    /// Create a branch in an existing repository through the public C API.
    pub fn branch_create(&self, repository_path: &Path, branch: &str) -> Result<(), CapiError> {
        let path = repository_path
            .to_str()
            .ok_or_else(|| CapiError("repository path is not UTF-8".into()))?;
        let globals = unsafe {
            let mut g: LoreGlobalArgs = std::mem::zeroed();
            g.repository_path = LoreString::from_bytes(path);
            g.working_directory = LoreString::from_bytes(path);
            g.offline = 1;
            g.local = 1;
            g
        };
        let state = CallbackState::new();
        let args = LoreBranchCreateArgs {
            branch: LoreString::from_bytes(branch),
            category: LoreString {
                ptr: ptr::null(),
                len: 0,
            },
            id: LoreString {
                ptr: ptr::null(),
                len: 0,
            },
            scope: LoreString {
                ptr: ptr::null(),
                len: 0,
            },
        };
        let rc = unsafe { (self.branch_create)(&globals, &args, callback_config(&state)) };
        check_call("lore_branch_create", rc, &state)
    }

    fn offline_globals(&self, path: &Path) -> Result<LoreGlobalArgs, CapiError> {
        let path = path
            .to_str()
            .ok_or_else(|| CapiError("repository path is not UTF-8".into()))?;
        // SAFETY: zero-initialized C struct; only documented fields are set.
        Ok(unsafe {
            let mut g: LoreGlobalArgs = std::mem::zeroed();
            g.repository_path = LoreString::from_bytes(path);
            g.working_directory = LoreString::from_bytes(path);
            g.offline = 1;
            g.local = 1;
            g
        })
    }

    pub fn branch_list(
        &self,
        repository_path: &Path,
        archived: bool,
    ) -> Result<Vec<BranchEntry>, CapiError> {
        let globals = self.offline_globals(repository_path)?;
        let args = LoreBranchListArgs {
            archived: u8::from(archived),
        };
        let state = CallbackState::new();
        let rc = unsafe { (self.branch_list)(&globals, &args, callback_config(&state)) };
        check_call("lore_branch_list", rc, &state)?;
        Ok(state
            .branches
            .into_inner()
            .unwrap_or_else(|e| e.into_inner()))
    }

    pub fn history(
        &self,
        repository_path: &Path,
        revision: &str,
        branch: &str,
        length: u32,
    ) -> Result<Vec<HistoryEntry>, CapiError> {
        let globals = self.offline_globals(repository_path)?;
        let args = LoreRevisionHistoryArgs {
            revision: LoreString::from_bytes(revision),
            branch: LoreString::from_bytes(branch),
            date: 0,
            length,
            only_branch: 0,
        };
        let state = CallbackState::new();
        let rc = unsafe { (self.revision_history)(&globals, &args, callback_config(&state)) };
        check_call("lore_revision_history", rc, &state)?;
        Ok(state
            .history
            .into_inner()
            .unwrap_or_else(|e| e.into_inner()))
    }

    pub fn verify_repository(&self, repository_path: &Path) -> Result<VerifyReport, CapiError> {
        let globals = self.offline_globals(repository_path)?;
        let args = LoreRepositoryVerifyStateArgs {
            path: LoreString {
                ptr: ptr::null(),
                len: 0,
            },
            heal: 0,
        };
        let state = CallbackState::new();
        let rc = unsafe { (self.repository_verify)(&globals, &args, callback_config(&state)) };
        check_call("lore_repository_verify_state", rc, &state)?;
        Ok(state.verify.into_inner().unwrap_or_else(|e| e.into_inner()))
    }

    pub fn clone_repository(
        &self,
        repository_url: &str,
        repository_path: &Path,
        branch: Option<&str>,
    ) -> Result<CloneReport, CapiError> {
        let path = repository_path
            .to_str()
            .ok_or_else(|| CapiError("repository path is not UTF-8".into()))?;
        if let Some(parent) = repository_path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| CapiError(format!("create clone parent: {e}")))?;
            }
        }
        let globals = unsafe {
            let mut g: LoreGlobalArgs = std::mem::zeroed();
            g.repository_path = LoreString::from_bytes(path);
            g
        };
        let empty = LoreString {
            ptr: ptr::null(),
            len: 0,
        };
        let empty_array = LoreStringArray {
            ptr: ptr::null(),
            count: 0,
        };
        let args = LoreRepositoryCloneArgs {
            repository_url: LoreString::from_bytes(repository_url),
            revision: LoreString::from_bytes(branch.unwrap_or("")),
            view: empty,
            bare: 0,
            direct_file_write: 0,
            vfs: 0,
            layer: empty,
            layer_metadata: empty,
            prefetch: empty,
            use_shared_store: 0,
            shared_store_path: empty,
            no_tracking: 0,
            root_files: empty_array,
            dependency_tags: empty_array,
            dependency_recursive: 0,
            dependency_depth_limit: 0,
            max_capacity: 0,
            max_size: 0,
        };
        let state = CallbackState::new();
        let rc = unsafe { (self.repository_clone)(&globals, &args, callback_config(&state)) };
        check_call("lore_repository_clone", rc, &state)?;
        let report = self.status(repository_path)?;
        Ok(CloneReport {
            branch: report.branch_name,
            revision: report.revision,
        })
    }
}

fn callback_config(state: &CallbackState) -> LoreEventCallbackConfig {
    // CallbackState lives on the caller's stack; synchronous calls deliver all
    // events before returning.
    LoreEventCallbackConfig {
        user_context: state as *const CallbackState as u64,
        func: Some(on_event),
    }
}

fn check_call(name: &str, rc: i32, state: &CallbackState) -> Result<(), CapiError> {
    if rc != 0 {
        return Err(CapiError(format!("{name} returned {rc}")));
    }
    let status = state.status.load(Ordering::SeqCst);
    if status != 0 {
        return Err(CapiError(format!("{name} status {status}")));
    }
    if !state.ended.load(Ordering::SeqCst) {
        return Err(CapiError(format!("{name} callback did not deliver END")));
    }
    Ok(())
}

impl CapiLore {
    /// Shut down the process-wide Lore C library. Only call after all calls on
    /// every CapiLore instance in this process have completed.
    pub fn shutdown(&self) -> i32 {
        // SAFETY: caller guarantees no in-flight calls in this process.
        unsafe { (self.shutdown)() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pushes_commit_to_real_loreserver_and_clone_sees_it() {
        const LORE: &str = "/tmp/lore-target/release/lore";
        const SERVER: &str = "/tmp/lore-target/release/loreserver";
        if !Path::new(CAPI_DEFAULT_LIB).exists()
            || !Path::new(LORE).exists()
            || !Path::new(SERVER).exists()
        {
            return;
        }
        let root = std::env::temp_dir().join(format!("lo-capi-push-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let home = root.join("home");
        let tmp = root.join("tmp");
        let repo = root.join("repo");
        let clone = root.join("clone");
        std::fs::create_dir_all(&home).unwrap();
        std::fs::create_dir_all(&tmp).unwrap();
        std::fs::create_dir_all(&repo).unwrap();
        let port = {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            l.local_addr().unwrap().port()
        };
        let http_port = {
            let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            l.local_addr().unwrap().port()
        };
        let mut server = std::process::Command::new(SERVER)
            .env("HOME", &home)
            .env("TMPDIR", &tmp)
            .env("LORE__SERVER__GRPC__PORT", port.to_string())
            .env("LORE__SERVER__QUIC__PORT", port.to_string())
            .env("LORE__SERVER__HTTP__PORT", http_port.to_string())
            .env("RUST_LOG", "warn")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while std::net::TcpStream::connect(("127.0.0.1", http_port)).is_err() {
            assert!(
                std::time::Instant::now() < deadline,
                "loreserver did not listen"
            );
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
        let url = format!("lore://127.0.0.1:{port}/capi-push");
        let lore = CapiLore::load(Path::new(CAPI_DEFAULT_LIB)).unwrap();
        lore.create_remote_repository(&repo, &url).unwrap();
        std::fs::write(repo.join("remote.txt"), "from capi\n").unwrap();
        lore.stage_files(&repo, &["remote.txt"]).unwrap();
        lore.commit(&repo, "capi remote commit").unwrap();
        lore.push_branch(&repo, "main", false).unwrap();
        let c_repo = root.join("capi-clone");
        let report = lore.clone_repository(&url, &c_repo, None).unwrap();
        assert_eq!(report.branch, "main");
        assert_eq!(
            std::fs::read_to_string(c_repo.join("remote.txt")).unwrap(),
            "from capi\n"
        );
        let out = std::process::Command::new(LORE)
            .args(["clone", &url])
            .arg(&clone)
            .env("HOME", &home)
            .env("TMPDIR", &tmp)
            .output()
            .unwrap();
        let _ = server.kill();
        let _ = server.wait();
        assert!(
            out.status.success(),
            "clone stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(
            std::fs::read_to_string(clone.join("remote.txt")).unwrap(),
            "from capi\n"
        );
        let _ = std::fs::remove_dir_all(&root);
    }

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
        assert!(
            out.status.success(),
            "status stderr: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(
            text.contains("branch") || text.contains("revision"),
            "status output: {text}"
        );
        std::fs::write(dir.join("seed.txt"), "hello\n").unwrap();
        lore.stage_files(&dir, &["seed.txt"]).unwrap();
        lore.commit(&dir, "initial commit").unwrap();
        let status = lore.status(&dir).unwrap();
        assert_eq!(status.branch_name, "main");
        assert_eq!(status.revision_number, 1);
        assert_eq!(status.revision.len(), 64);
        lore.branch_create(&dir, "feature-capi").unwrap();
        let branches = std::process::Command::new("/tmp/lore-target/release/lore")
            .args(["branch", "list", "--json"])
            .current_dir(&dir)
            .output()
            .unwrap();
        assert!(
            branches.status.success(),
            "branch list stderr: {}",
            String::from_utf8_lossy(&branches.stderr)
        );
        let listed = String::from_utf8_lossy(&branches.stdout);
        assert!(
            listed.contains("feature-capi"),
            "branch list output: {listed}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
