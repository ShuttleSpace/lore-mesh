// Minimal ARM64 Android JNI host probe: real sandbox file I/O with fsync+rename+recovery.
use std::{ffi::c_void, fs, io::Write, path::PathBuf};

fn package() -> String {
    let cmd = fs::read("/proc/self/cmdline").unwrap_or_default();
    let s = String::from_utf8_lossy(&cmd);
    s.trim_end_matches('\0').split(':').next().unwrap_or("com.loremesh.lospike").to_string()
}

fn dir() -> PathBuf {
    PathBuf::from(format!("/data/user/0/{}/files/lospike", package()))
}

#[no_mangle]
pub extern "system" fn Java_com_loremesh_lospike_MainActivity_nativeProbe(_env: *mut c_void, _this: *mut c_void) -> i32 {
    let d = dir();
    if fs::create_dir_all(&d).is_err() { return -1; }
    let tmp = d.join("state.tmp");
    let path = d.join("state.txt");
    let payload = b"android-jni-v1";
    let Ok(mut f) = fs::File::create(&tmp) else { return -2; };
    if f.write_all(payload).is_err() || f.sync_all().is_err() { return -3; }
    drop(f);
    if fs::rename(&tmp, &path).is_err() { return -4; }
    if fs::read(&path).map(|b| b == payload).unwrap_or(false) { 1 } else { -5 }
}

#[no_mangle]
pub extern "system" fn Java_com_loremesh_lospike_MainActivity_nativeStageKill(_env: *mut c_void, _this: *mut c_void) -> i32 {
    let d = dir();
    if fs::create_dir_all(&d).is_err() { return -1; }
    if fs::write(d.join("kill.lock"), b"in_progress").is_err() { return -2; }
    let Ok(mut f) = fs::File::create(d.join("state.txt")) else { return -3; };
    if f.write_all(b"pending-kill").is_err() || f.sync_all().is_err() { return -4; }
    1
}

#[no_mangle]
pub extern "system" fn Java_com_loremesh_lospike_MainActivity_nativeRecover(_env: *mut c_void, _this: *mut c_void) -> i32 {
    let d = dir();
    let lock = d.join("kill.lock").exists();
    let state = fs::read_to_string(d.join("state.txt")).unwrap_or_default();
    if lock && state == "pending-kill" { 1 } else { -1 }
}

#[no_mangle]
pub extern "system" fn Java_com_loremesh_lospike_MainActivity_nativeReadState(_env: *mut c_void, _this: *mut c_void) -> i32 {
    let d = dir();
    let state = fs::read_to_string(d.join("state.txt")).unwrap_or_default();
    if state == "android-jni-v1" { 2 } else if state == "pending-kill" { 1 } else { 0 }
}
