// Minimal iOS staticlib host probe: sandbox file I/O, fsync+rename, abrupt restart recovery.
use std::{ffi::{c_char, CStr}, fs, io::Write, path::PathBuf};

unsafe fn path(p: *const c_char) -> PathBuf { PathBuf::from(CStr::from_ptr(p).to_str().unwrap_or("/tmp")) }

#[no_mangle] pub extern "C" fn lo_ios_roundtrip(dir: *const c_char) -> i32 {
    let d = unsafe { path(dir) };
    if fs::create_dir_all(&d).is_err() { return -1; }
    let tmp = d.join("state.tmp"); let dst = d.join("state.txt");
    let Ok(mut f) = fs::File::create(&tmp) else { return -2; };
    if f.write_all(b"ios-host-v1").is_err() || f.sync_all().is_err() { return -3; }
    drop(f);
    if fs::rename(&tmp, &dst).is_err() { return -4; }
    if fs::read(&dst).map(|b| b == b"ios-host-v1").unwrap_or(false) { 1 } else { -5 }
}
#[no_mangle] pub extern "C" fn lo_ios_stage_kill(dir: *const c_char) -> i32 {
    let d = unsafe { path(dir) };
    if fs::create_dir_all(&d).is_err() { return -1; }
    let _ = fs::write(d.join("kill.lock"), b"in_progress");
    let Ok(mut f) = fs::File::create(d.join("state.txt")) else { return -2; };
    if f.write_all(b"pending-kill").is_err() || f.sync_all().is_err() { return -3; }
    1
}
#[no_mangle] pub extern "C" fn lo_ios_recover(dir: *const c_char) -> i32 {
    let d = unsafe { path(dir) };
    if d.join("kill.lock").exists() && fs::read_to_string(d.join("state.txt")).unwrap_or_default() == "pending-kill" { 1 } else { -1 }
}
