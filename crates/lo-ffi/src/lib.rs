//! Stable C ABI over Lo handles. Only opaque tokens and fixed-width values cross
//! the boundary; all Rust panics are caught before returning to foreign code.

use std::collections::HashMap;
use std::ffi::{c_char, c_void, CString};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::thread;

use lo_api::{escape, ApiError, ErrorCategory, Executor, TaskHandle, Value};
use lo_domain::{TaskId, TaskState};

pub const ABI_VERSION: u32 = 1;
pub const CONTRACT_VERSION: &str = "1.0.0";
const BASE_HANDLE: usize = 0x10000;

#[repr(C)]
pub struct LoSlice {
    pub ptr: *const u8,
    pub len: usize,
}

#[repr(C)]
pub struct LoString {
    pub ptr: *mut c_char,
    pub len: usize,
}

pub type TaskCallback = Option<unsafe extern "C" fn(*mut LoTask, u32, *mut c_void)>;

pub type Status = u32;
const OK: Status = 0;
const INVALID_ARGUMENT: Status = 1;
const CONFLICT: Status = 2;
const INTERNAL: Status = 5;
const NOT_FOUND: Status = 6;

struct ContextData {
    instance_id: String,
}

struct TaskData {
    handle: TaskHandle,
}

struct SyncExecutor;

impl Executor for SyncExecutor {
    fn execute(
        &self,
        _task_id: &str,
        job: Box<dyn FnOnce() + Send + 'static>,
    ) -> Result<(), ApiError> {
        job();
        Ok(())
    }
}

struct JoinThreadExecutor;

impl Executor for JoinThreadExecutor {
    fn execute(
        &self,
        task_id: &str,
        job: Box<dyn FnOnce() + Send + 'static>,
    ) -> Result<(), ApiError> {
        let handle = thread::Builder::new()
            .name(format!("lo-ffi-{task_id}"))
            .spawn(job)
            .map_err(|e| {
                ApiError::new(
                    "TASK_SPAWN_FAILED",
                    ErrorCategory::Unavailable,
                    format!("spawn task worker: {e}"),
                )
            })?;
        handle.join().map_err(|_| {
            ApiError::new(
                "TASK_WORKER_PANICKED",
                ErrorCategory::OutcomeUnknown,
                "task worker panicked",
            )
        })
    }
}

static NEXT_ID: AtomicU64 = AtomicU64::new(1);
static CONTEXTS: LazyLock<Mutex<HashMap<usize, Arc<ContextData>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static TASKS: LazyLock<Mutex<HashMap<usize, Arc<Mutex<TaskData>>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

thread_local! {
    static LAST_ERROR: std::cell::RefCell<CString> = std::cell::RefCell::new(CString::new("").unwrap());
}

fn set_last_error(message: impl AsRef<str>) {
    let clean = message.as_ref().replace('\0', " ");
    LAST_ERROR.with(|slot| {
        *slot.borrow_mut() = CString::new(clean).unwrap_or_else(|_| CString::new("error").unwrap());
    });
}

fn alloc_id() -> usize {
    BASE_HANDLE + NEXT_ID.fetch_add(1, Ordering::Relaxed) as usize
}

fn state_code(state: TaskState) -> u8 {
    match state {
        TaskState::Created => 0,
        TaskState::Validating => 1,
        TaskState::Planned => 2,
        TaskState::Running => 3,
        TaskState::PauseRequested => 4,
        TaskState::Paused => 5,
        TaskState::CancelRequested => 6,
        TaskState::Cancelled => 7,
        TaskState::FailedRetryable => 8,
        TaskState::FailedPermanent => 9,
        TaskState::PartialSuccess => 10,
        TaskState::OutcomeUnknown => 11,
        TaskState::Completed => 12,
        TaskState::Rejected => 13,
        TaskState::Expired => 14,
    }
}

fn guard<F: FnOnce() -> Status>(f: F) -> Status {
    match catch_unwind(AssertUnwindSafe(f)) {
        Ok(status) => status,
        Err(_) => {
            set_last_error("panic caught at FFI boundary");
            INTERNAL
        }
    }
}

fn context_arc(ctx: *const LoContext) -> Option<Arc<ContextData>> {
    if ctx.is_null() {
        return None;
    }
    CONTEXTS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&(ctx as usize))
        .cloned()
}

fn task_arc(task: *const LoTask) -> Option<Arc<Mutex<TaskData>>> {
    if task.is_null() {
        return None;
    }
    TASKS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&(task as usize))
        .cloned()
}

#[repr(C)]
pub struct LoContext {
    _private: u8,
}

#[repr(C)]
pub struct LoTask {
    _private: u8,
}

#[no_mangle]
pub extern "C" fn lo_abi_version() -> u32 {
    ABI_VERSION
}

#[no_mangle]
pub extern "C" fn lo_contract_version() -> *const c_char {
    static VERSION: LazyLock<CString> = LazyLock::new(|| CString::new(CONTRACT_VERSION).unwrap());
    VERSION.as_ptr()
}

#[no_mangle]
pub extern "C" fn lo_last_error_message() -> *const c_char {
    LAST_ERROR.with(|slot| slot.borrow().as_ptr())
}

#[no_mangle]
pub extern "C" fn lo_context_create(out: *mut *mut LoContext) -> Status {
    guard(|| {
        if out.is_null() {
            set_last_error("out pointer is null");
            return INVALID_ARGUMENT;
        }
        let handle = alloc_id();
        let mut map = CONTEXTS.lock().unwrap_or_else(|e| e.into_inner());
        let data = Arc::new(ContextData {
            instance_id: format!("lo-ffi-{handle:x}"),
        });
        map.insert(handle, data);
        unsafe {
            *out = handle as *mut LoContext;
        }
        OK
    })
}

#[no_mangle]
pub extern "C" fn lo_context_destroy(ctx: *mut LoContext) {
    let _ = guard(|| {
        if ctx.is_null() {
            return OK;
        }
        CONTEXTS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&(ctx as usize));
        OK
    });
}

#[no_mangle]
pub extern "C" fn lo_context_capabilities(
    ctx: *const LoContext,
    out_json: *mut LoString,
) -> Status {
    guard(|| {
        if out_json.is_null() {
            set_last_error("out pointer is null");
            return INVALID_ARGUMENT;
        }
        let Some(data) = context_arc(ctx) else {
            set_last_error("context handle is not valid or was closed");
            return NOT_FOUND;
        };
        let json = format!(
            "{{\"abi_version\":{},\"contract_version\":\"{}\",\"instance_id\":\"{}\",\"capabilities\":{{\"storage\":\"partial\",\"file\":\"partial\",\"uri\":\"none\",\"task\":\"stable\",\"runtime\":\"stable\"}}}}",
            ABI_VERSION, escape(CONTRACT_VERSION), escape(&data.instance_id)
        );
        let len = json.len();
        let ptr = CString::new(json).unwrap().into_raw();
        unsafe {
            *out_json = LoString { ptr, len };
        }
        OK
    })
}

#[no_mangle]
pub extern "C" fn lo_string_free(value: *mut LoString) {
    let _ = guard(|| {
        if value.is_null() {
            return OK;
        }
        unsafe {
            let value = &mut *value;
            if !value.ptr.is_null() {
                drop(CString::from_raw(value.ptr));
                value.ptr = std::ptr::null_mut();
                value.len = 0;
            }
        }
        OK
    });
}

#[no_mangle]
pub extern "C" fn lo_task_create(ctx: *mut LoContext, out: *mut *mut LoTask) -> Status {
    guard(|| {
        if out.is_null() {
            set_last_error("out pointer is null");
            return INVALID_ARGUMENT;
        }
        if context_arc(ctx).is_none() {
            set_last_error("context handle is not valid or was closed");
            return NOT_FOUND;
        }
        let handle = alloc_id();
        let id = format!("task-{handle:x}");
        let task_id = TaskId::parse(id).expect("generated task id is valid");
        let task_handle = if let Some(state_dir) = std::env::var_os("LO_STATE_DIR") {
            match TaskHandle::open_at(task_id, &PathBuf::from(state_dir)) {
                Ok(h) => h,
                Err(e) => {
                    set_last_error(e.message);
                    return INTERNAL;
                }
            }
        } else {
            TaskHandle::new(task_id)
        };
        let task = Arc::new(Mutex::new(TaskData {
            handle: task_handle,
        }));
        TASKS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(handle, task);
        unsafe {
            *out = handle as *mut LoTask;
        }
        OK
    })
}

#[no_mangle]
pub extern "C" fn lo_task_begin(task: *mut LoTask) -> Status {
    guard(|| {
        let Some(data) = task_arc(task) else {
            set_last_error("task handle is invalid");
            return NOT_FOUND;
        };
        let guard = data.lock().unwrap_or_else(|e| e.into_inner());
        let mut result = guard.handle.transition(TaskState::Validating);
        if result.is_ok() {
            result = guard.handle.transition(TaskState::Planned);
        }
        if result.is_ok() {
            result = guard.handle.transition(TaskState::Running);
        }
        match result {
            Ok(_) => OK,
            Err(e) => {
                set_last_error(e.message);
                CONFLICT
            }
        }
    })
}

#[no_mangle]
pub extern "C" fn lo_task_complete(task: *mut LoTask) -> Status {
    guard(|| {
        let Some(data) = task_arc(task) else {
            set_last_error("task handle is invalid");
            return NOT_FOUND;
        };
        let guard = data.lock().unwrap_or_else(|e| e.into_inner());
        match guard.handle.transition(TaskState::Completed) {
            Ok(_) => OK,
            Err(e) => {
                set_last_error(e.message);
                CONFLICT
            }
        }
    })
}

#[no_mangle]
pub extern "C" fn lo_task_cancel(task: *mut LoTask) -> Status {
    guard(|| {
        let Some(data) = task_arc(task) else {
            set_last_error("task handle is invalid");
            return NOT_FOUND;
        };
        let guard = data.lock().unwrap_or_else(|e| e.into_inner());
        match guard.handle.request_cancel() {
            Ok(_) => OK,
            Err(e) => {
                set_last_error(e.message);
                CONFLICT
            }
        }
    })
}

#[no_mangle]
pub extern "C" fn lo_task_query(task: *const LoTask, out_state: *mut u8, out_len: usize) -> Status {
    guard(|| {
        if out_state.is_null() || out_len < 1 {
            set_last_error("output buffer must hold at least one byte");
            return INVALID_ARGUMENT;
        }
        let Some(data) = task_arc(task) else {
            set_last_error("task handle is invalid");
            return NOT_FOUND;
        };
        let state = data
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .handle
            .state();
        unsafe {
            *out_state = state_code(state);
        }
        OK
    })
}

#[no_mangle]
pub extern "C" fn lo_task_retain(task: *mut LoTask) -> Status {
    guard(|| {
        if task_arc(task).is_some() {
            OK
        } else {
            set_last_error("task handle is invalid");
            NOT_FOUND
        }
    })
}

#[no_mangle]
pub extern "C" fn lo_task_release(task: *mut LoTask) -> Status {
    guard(|| {
        if task.is_null() {
            set_last_error("task handle is null");
            return INVALID_ARGUMENT;
        }
        // Idempotent for an already released handle: repeated release is not an error.
        TASKS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&(task as usize));
        OK
    })
}

unsafe extern "C" fn noop_callback(_task: *mut LoTask, _status: u32, _user_data: *mut c_void) {}

#[no_mangle]
pub extern "C" fn lo_task_run(
    task: *mut LoTask,
    callback: TaskCallback,
    user_data: *mut c_void,
    background: u8,
) -> Status {
    guard(|| {
        let Some(data) = task_arc(task) else {
            set_last_error("task handle is invalid");
            return NOT_FOUND;
        };
        let handle = data
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .handle
            .clone();
        let callback = callback.unwrap_or(noop_callback);
        let task_addr = task as usize;
        let user_addr = user_data as usize;
        let panicked = Arc::new(AtomicBool::new(false));
        let panicked_in_job = panicked.clone();
        let job = move || {
            let result = catch_unwind(AssertUnwindSafe(|| unsafe {
                callback(task_addr as *mut LoTask, OK, user_addr as *mut c_void)
            }));
            match result {
                Ok(()) => Ok(Value::Null),
                Err(_) => {
                    panicked_in_job.store(true, Ordering::SeqCst);
                    set_last_error("task callback panicked");
                    Err(ApiError::new(
                        "TASK_CALLBACK_PANICKED",
                        ErrorCategory::OutcomeUnknown,
                        "task callback panicked",
                    ))
                }
            }
        };
        let run = if background != 0 {
            // The C ABI runs to completion before returning, so wait for the
            // worker while still persisting transitions through TaskHandle.
            handle.run_in_background(&JoinThreadExecutor, job)
        } else {
            handle.run_in_background(&SyncExecutor, job)
        };
        match run {
            Ok(()) if panicked.load(Ordering::SeqCst) => INTERNAL,
            Ok(()) => OK,
            Err(_) if panicked.load(Ordering::SeqCst) => INTERNAL,
            Err(err) => {
                set_last_error(err.message);
                match err.category {
                    ErrorCategory::Validation => INVALID_ARGUMENT,
                    ErrorCategory::Conflict => CONFLICT,
                    ErrorCategory::NotFound => NOT_FOUND,
                    _ => INTERNAL,
                }
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lifecycle_and_double_destroy_are_safe() {
        let mut ctx = std::ptr::null_mut();
        assert_eq!(lo_context_create(&mut ctx), OK);
        let mut task = std::ptr::null_mut();
        assert_eq!(lo_task_create(ctx, &mut task), OK);
        let mut state = 255u8;
        assert_eq!(lo_task_query(task, &mut state, 1), OK);
        assert_eq!(state, 0);
        assert_eq!(lo_task_cancel(task), OK);
        assert_eq!(lo_task_query(task, &mut state, 1), OK);
        assert_eq!(state, 7);
        assert_eq!(lo_task_release(task), OK);
        assert_eq!(lo_task_release(task), OK);
        assert_eq!(lo_task_cancel(task), NOT_FOUND);
        lo_context_destroy(ctx);
        lo_context_destroy(ctx);
        assert_eq!(lo_task_create(ctx, &mut task), NOT_FOUND);
    }

    #[test]
    fn rust_panic_is_caught_at_ffi_boundary() {
        assert_eq!(guard(|| panic!("simulated internal failure")), INTERNAL);
    }

    #[test]
    fn async_callback_runs_on_worker_and_completes() {
        use std::sync::atomic::{AtomicBool, Ordering};
        static CALLBACK_RAN: AtomicBool = AtomicBool::new(false);
        static CALLER_THREAD: AtomicU64 = AtomicU64::new(0);
        static CALLBACK_THREAD: AtomicU64 = AtomicU64::new(0);
        unsafe extern "C" fn callback(_: *mut LoTask, status: u32, _: *mut c_void) {
            CALLBACK_RAN.store(status == OK, Ordering::SeqCst);
            CALLBACK_THREAD.store(thread_id(), Ordering::SeqCst);
        }
        fn thread_id() -> u64 {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            thread::current().id().hash(&mut h);
            h.finish()
        }
        CALLER_THREAD.store(thread_id(), Ordering::SeqCst);
        let mut ctx = std::ptr::null_mut();
        assert_eq!(lo_context_create(&mut ctx), OK);
        let mut task = std::ptr::null_mut();
        assert_eq!(lo_task_create(ctx, &mut task), OK);
        assert_eq!(
            lo_task_run(task, Some(callback), std::ptr::null_mut(), 1),
            OK
        );
        assert!(CALLBACK_RAN.load(Ordering::SeqCst));
        assert_ne!(
            CALLBACK_THREAD.load(Ordering::SeqCst),
            CALLER_THREAD.load(Ordering::SeqCst)
        );
        let mut state = 0u8;
        assert_eq!(lo_task_query(task, &mut state, 1), OK);
        assert_eq!(state, 12);
        assert_eq!(lo_task_release(task), OK);
        lo_context_destroy(ctx);
    }

    #[test]
    fn run_rejects_non_runnable_task_and_preserves_state() {
        let mut ctx = std::ptr::null_mut();
        assert_eq!(lo_context_create(&mut ctx), OK);
        let mut task = std::ptr::null_mut();
        assert_eq!(lo_task_create(ctx, &mut task), OK);
        assert_eq!(lo_task_run(task, None, std::ptr::null_mut(), 0), OK);
        assert_eq!(lo_task_run(task, None, std::ptr::null_mut(), 1), CONFLICT);
        let mut state = 0u8;
        assert_eq!(lo_task_query(task, &mut state, 1), OK);
        assert_eq!(state, 12);
        assert_eq!(lo_task_release(task), OK);
        lo_context_destroy(ctx);
    }

    #[test]
    fn invalid_arguments_are_rejected_and_version_query_works() {
        assert_eq!(lo_abi_version(), ABI_VERSION);
        let version = unsafe { std::ffi::CStr::from_ptr(lo_contract_version()) }
            .to_str()
            .unwrap();
        assert_eq!(version, CONTRACT_VERSION);
        assert_eq!(lo_context_create(std::ptr::null_mut()), INVALID_ARGUMENT);
        let mut state = 0u8;
        assert_eq!(lo_task_query(std::ptr::null(), &mut state, 1), NOT_FOUND);
        let mut out = LoString {
            ptr: std::ptr::null_mut(),
            len: 0,
        };
        let mut ctx = std::ptr::null_mut();
        assert_eq!(lo_context_create(&mut ctx), OK);
        assert_eq!(lo_context_capabilities(ctx, &mut out), OK);
        assert!(out.len > 0);
        lo_string_free(&mut out);
        assert!(out.ptr.is_null());
        lo_string_free(&mut out);
        lo_context_destroy(ctx);
    }
}
