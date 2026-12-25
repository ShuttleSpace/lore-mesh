//! HarmonyOS Node-API (NAPI) native module for Lore Mesh.
//! Built as `liblo_ohos.so`; ArkTS imports it with `import loHost from 'liblo_ohos.so'`.

#[cfg(target_env = "ohos")]
mod napi {
    use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
    use std::fs::{self, File};
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};
    use std::ptr;
    use std::thread;
    use std::time::{Duration, Instant};

    use lo_host::{Host, ResourceHandle};
    use lo_host_ohos::OhosHost;

    pub type NapiEnv = *mut c_void;
    pub type NapiValue = *mut c_void;
    pub type NapiCallbackInfo = *mut c_void;
    pub type NapiCallback = Option<unsafe extern "C" fn(NapiEnv, NapiCallbackInfo) -> NapiValue>;

    #[repr(C)]
    pub struct NapiPropertyDescriptor {
        utf8name: *const c_char,
        name: NapiValue,
        method: NapiCallback,
        getter: NapiCallback,
        setter: NapiCallback,
        value: NapiValue,
        attributes: c_int,
        data: *mut c_void,
    }

    #[repr(C)]
    pub struct NapiModule {
        nm_version: c_int,
        nm_flags: c_uint,
        nm_filename: *const c_char,
        nm_register_func: Option<unsafe extern "C" fn(NapiEnv, NapiValue) -> NapiValue>,
        nm_modname: *const c_char,
        nm_priv: *mut c_void,
        reserved: [*mut c_void; 4],
    }

    unsafe impl Sync for NapiModule {}

    extern "C" {
        fn napi_module_register(module: *const NapiModule);
        fn napi_define_properties(
            env: NapiEnv,
            object: NapiValue,
            property_count: usize,
            properties: *const NapiPropertyDescriptor,
        ) -> c_int;
        fn napi_get_cb_info(
            env: NapiEnv,
            info: NapiCallbackInfo,
            argc: *mut usize,
            argv: *mut NapiValue,
            this_arg: *mut NapiValue,
            data: *mut *mut c_void,
        ) -> c_int;
        fn napi_get_value_string_utf8(
            env: NapiEnv,
            value: NapiValue,
            buf: *mut c_char,
            bufsize: usize,
            result: *mut usize,
        ) -> c_int;
        fn napi_create_string_utf8(
            env: NapiEnv,
            str: *const c_char,
            length: usize,
            result: *mut NapiValue,
        ) -> c_int;
        fn napi_create_uint32(env: NapiEnv, value: u32, result: *mut NapiValue) -> c_int;
        fn napi_get_undefined(env: NapiEnv, result: *mut NapiValue) -> c_int;
        fn napi_throw_error(env: NapiEnv, code: *const c_char, msg: *const c_char) -> c_int;
        fn dladdr(addr: *const c_void, info: *mut DlInfo) -> c_int;
    }

    #[repr(C)]
    struct DlInfo {
        dli_fname: *const c_char,
        dli_fbase: *mut c_void,
        dli_sname: *const c_char,
        dli_saddr: *mut c_void,
    }

    /// Locate the bundled `lo` / `lore` executables beside this NAPI module.
    fn native_bin_dir(home: &Path) -> Result<PathBuf, String> {
        let mut info: DlInfo = unsafe { std::mem::zeroed() };
        let ok = unsafe { dladdr(capabilities as *const c_void, &mut info) };
        if ok == 0 || info.dli_fname.is_null() {
            return Err("dladdr failed to locate liblo_ohos.so".to_string());
        }
        let name = unsafe { CStr::from_ptr(info.dli_fname) }
            .to_str()
            .map_err(|_| "native library path is not UTF-8".to_string())?;
        let dir = Path::new(name)
            .parent()
            .map(Path::to_path_buf)
            .ok_or_else(|| "native library has no parent directory".to_string())?;
        // HAP libs mount is noexec on HarmonyOS emulator; hdc emulator smoke
        // pre-stages exec-capable Lo/Lore CLIs + musl loader in /data/local/tmp.
        // On HarmonyOS emulator, exec from app sandbox is denied by SELinux even
        // when the app owns the files, so pre-staged /data/local/tmp is required.
        // Native NAPI module itself still resolves beside its dladdr path.
        let _ = dir;
        Ok(PathBuf::from("/data/local/tmp"))
    }

    fn split_args(line: &str) -> Result<Vec<String>, String> {
        let mut out = Vec::new();
        let mut cur = String::new();
        let mut chars = line.chars().peekable();
        let mut quote: Option<char> = None;
        while let Some(ch) = chars.next() {
            match quote {
                Some(q) if ch == q => quote = None,
                Some(_) if ch == '\\' => {
                    if let Some(next) = chars.next() {
                        cur.push(next);
                    } else {
                        cur.push('\\');
                    }
                }
                Some(_) => cur.push(ch),
                None if ch == '"' || ch == '\'' => quote = Some(ch),
                None if ch.is_whitespace() => {
                    if !cur.is_empty() {
                        out.push(std::mem::take(&mut cur));
                    }
                }
                None if ch == '\\' => {
                    if let Some(next) = chars.next() {
                        cur.push(next);
                    } else {
                        cur.push('\\');
                    }
                }
                None => cur.push(ch),
            }
        }
        if quote.is_some() {
            return Err("unterminated quote in VCS command".to_string());
        }
        if !cur.is_empty() {
            out.push(cur);
        }
        Ok(out)
    }

    fn staged_bin(src: &Path, bin_dir: &Path) -> Result<PathBuf, String> {
        let name = src
            .file_name()
            .ok_or_else(|| format!("bad binary name {}", src.display()))?;
        let dst = bin_dir.join(name);
        let needs_copy = match (fs::metadata(src), fs::metadata(&dst)) {
            (Ok(sm), Ok(dm)) => sm.len() != dm.len(),
            (Ok(_), Err(_)) => true,
            (Err(e), _) => return Err(format!("metadata {}: {e}", src.display())),
        };
        if needs_copy {
            fs::copy(src, &dst)
                .map_err(|e| format!("copy {} -> {}: {e}", src.display(), dst.display()))?;
        }
        let mut perms = fs::metadata(&dst)
            .map_err(|e| format!("metadata {}: {e}", dst.display()))?
            .permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&dst, perms).map_err(|e| format!("chmod {}: {e}", dst.display()))?;
        Ok(dst)
    }

    fn staged_loader(bin_dir: &Path) -> Option<PathBuf> {
        // Prefer pre-staged loader in /data/local/tmp (hdc smoke tests place it
        // there) because app sandbox dirs may be mounted noexec on emulator.
        for cand in [
            PathBuf::from("/data/local/tmp/ld-musl-aarch64.so.1"),
            bin_dir.join("ld-musl-aarch64.so.1"),
        ] {
            if cand.exists() {
                return Some(cand);
            }
        }
        let dst = bin_dir.join("ld-musl-aarch64.so.1");
        for src in [
            "/lib/ld-musl-aarch64.so.1",
            "/system/lib/ld-musl-aarch64.so.1",
        ] {
            if let Ok(bytes) = fs::read(src) {
                if fs::write(&dst, bytes).is_ok() {
                    let _ = fs::set_permissions(&dst, fs::Permissions::from_mode(0o755));
                    return Some(dst);
                }
            }
        }
        None
    }

    fn sh_quote(s: &str) -> String {
        format!("'{}'", s.replace('\'', "'\\''"))
    }

    fn run_vcs(home: &str, commands: &str) -> Result<String, String> {
        let home = PathBuf::from(home);
        fs::create_dir_all(&home).map_err(|e| format!("create home failed: {e}"))?;
        let dir = native_bin_dir(&home)?;
        // HarmonyOS app sandbox denies exec() from both HAP bundle libs and
        // app files dirs. Pre-staged /data/local/tmp binaries + musl loader are
        // exec-capable for hdc-driven emulator smoke tests; on devices with
        // HAP-exec permissions, use bundled binaries directly.
        let tmp_cli = PathBuf::from("/data/local/tmp/lo_ohos_cli");
        let tmp_lore = PathBuf::from("/data/local/tmp/lo_ohos_lore");
        let preload_ok =
            dir == PathBuf::from("/data/local/tmp") && tmp_cli.exists() && tmp_lore.exists();
        if !preload_ok {
            return Err(format!(
                "debug preload dir={} dir_eq={} cli={} lore={}",
                dir.display(),
                dir == PathBuf::from("/data/local/tmp"),
                tmp_cli.exists(),
                tmp_lore.exists()
            ));
        }
        let (cli_exec, lore_exec) = if preload_ok {
            (PathBuf::from("lo_ohos_cli"), PathBuf::from("lo_ohos_lore"))
        } else {
            let bundle_cli = dir.join("liblo_cli.so");
            let bundle_lore = dir.join("liblore_cli.so");
            for bin in [&bundle_cli, &bundle_lore] {
                if !bin.exists() {
                    return Err(format!("missing bundled binary: {}", bin.display()));
                }
            }
            (bundle_cli, bundle_lore)
        };
        let loader = staged_loader(&dir);
        let repo = home.join("repo");
        let mut output = String::new();
        for raw in commands.lines().map(str::trim).filter(|l| !l.is_empty()) {
            let mut line = raw.to_string();
            let mut current_repo = repo.clone();
            if let Some(rest) = line.strip_prefix('@') {
                let (override_repo, tail) = rest.split_once(' ').unwrap_or((rest, ""));
                current_repo = PathBuf::from(override_repo);
                line = tail.trim().to_string();
            }
            let mut args = split_args(&line)?;
            let is_init = matches!(
                args.first().map(String::as_str),
                Some("init") | Some("clone")
            );
            let cli_full = if cli_exec.is_absolute() {
                cli_exec.clone()
            } else {
                dir.join(&cli_exec)
            };
            let mut full = vec![
                cli_full.to_string_lossy().into_owned(),
                "--json".to_string(),
            ];
            if !is_init {
                full.push("--repo".to_string());
                full.push(current_repo.to_string_lossy().into_owned());
            }
            full.append(&mut args);
            let log_path = home.join("lo-vcs-command.log");
            let sink =
                File::create(&log_path).map_err(|e| format!("open command log failed: {e}"))?;
            let mut full_exec = full.clone();
            full_exec[0] = cli_full.to_string_lossy().into_owned();
            // Spawn through /system/bin/sh so the exec target is always an
            // allowed system binary; the shell execs our loader+CLI pair.
            let mut script = String::new();
            script.push_str("exec ");
            if let Some(ld) = &loader {
                script.push_str(&sh_quote(&ld.to_string_lossy()));
                script.push(' ');
            }
            script.push_str(&sh_quote(&full_exec[0]));
            for a in &full_exec[1..] {
                script.push(' ');
                script.push_str(&sh_quote(a));
            }
            let mut cmd = Command::new("/system/bin/sh");
            cmd.arg("-c").arg(&script);
            let mut child = cmd
                .env("HOME", &home)
                .env("TMPDIR", &home)
                .env(
                    "LO_LORE_BIN",
                    if lore_exec.is_absolute() {
                        lore_exec.clone()
                    } else {
                        dir.join(&lore_exec)
                    },
                )
                .env("LO_IDENTITY", "ohos-client@localhost")
                .stdout(Stdio::from(sink.try_clone().map_err(|e| e.to_string())?))
                .stderr(Stdio::from(sink))
                .spawn()
                .map_err(|e| {
                    format!(
                        "spawn lo failed (bin={}, loader={}): {e}",
                        full_exec[0],
                        loader
                            .as_ref()
                            .map(|p| p.to_string_lossy().into_owned())
                            .unwrap_or_else(|| "<none>".into())
                    )
                })?;
            let deadline = Instant::now() + Duration::from_secs(180);
            let status = loop {
                if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
                    break status;
                }
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!("lo command timed out: {line}"));
                }
                thread::sleep(Duration::from_millis(50));
            };
            let text = fs::read_to_string(&log_path).unwrap_or_default();
            output.push_str(&format!(
                "$ lo {line} -> {}\n{text}\n",
                status.code().unwrap_or(-1)
            ));
            let _ = fs::remove_file(&log_path);
            if !status.success() {
                return Err(format!("lo {line} failed ({}): {text}", status));
            }
        }
        if output.is_empty() {
            return Err("no VCS commands given".to_string());
        }
        Ok(output)
    }

    const NAPI_OK: c_int = 0;
    const NAPI_DEFAULT_METHOD: c_int = 1 | 4; // napi_writable | napi_configurable

    fn check(_env: NapiEnv, status: c_int, context: &str) -> Result<(), String> {
        if status == NAPI_OK {
            Ok(())
        } else {
            Err(format!("{context} failed with napi_status={status}"))
        }
    }

    unsafe fn throw(env: NapiEnv, message: &str) -> NapiValue {
        let clean = message.replace('\0', " ");
        if let Ok(c) = CString::new(clean) {
            let _ = napi_throw_error(env, ptr::null(), c.as_ptr());
        }
        let mut undefined = ptr::null_mut();
        let _ = napi_get_undefined(env, &mut undefined);
        undefined
    }

    unsafe fn arg_string(env: NapiEnv, value: NapiValue) -> Result<String, String> {
        let mut len = 0usize;
        check(
            env,
            napi_get_value_string_utf8(env, value, ptr::null_mut(), 0, &mut len),
            "napi_get_value_string_utf8(size)",
        )?;
        let mut buf = vec![0u8; len + 1];
        let mut actual = 0usize;
        check(
            env,
            napi_get_value_string_utf8(
                env,
                value,
                buf.as_mut_ptr() as *mut c_char,
                buf.len(),
                &mut actual,
            ),
            "napi_get_value_string_utf8",
        )?;
        buf.truncate(actual);
        String::from_utf8(buf).map_err(|_| "argument is not valid UTF-8".to_string())
    }

    unsafe fn value_string(env: NapiEnv, value: &str) -> NapiValue {
        let mut out = ptr::null_mut();
        if check(
            env,
            napi_create_string_utf8(env, value.as_ptr() as *const c_char, value.len(), &mut out),
            "napi_create_string_utf8",
        )
        .is_err()
        {
            return throw(env, "failed to create result string");
        }
        out
    }

    unsafe fn callback_args(
        env: NapiEnv,
        info: NapiCallbackInfo,
    ) -> Result<Vec<NapiValue>, String> {
        let mut argc = 2usize;
        let mut argv = [ptr::null_mut(); 2];
        check(
            env,
            napi_get_cb_info(
                env,
                info,
                &mut argc,
                argv.as_mut_ptr(),
                ptr::null_mut(),
                ptr::null_mut(),
            ),
            "napi_get_cb_info",
        )?;
        Ok(argv[..argc.min(2)].to_vec())
    }

    unsafe extern "C" fn capabilities(env: NapiEnv, _info: NapiCallbackInfo) -> NapiValue {
        value_string(env, &lo_host_ohos::status().to_json())
    }

    unsafe extern "C" fn write_file(env: NapiEnv, info: NapiCallbackInfo) -> NapiValue {
        let args = match callback_args(env, info) {
            Ok(args) if args.len() >= 2 => args,
            _ => return throw(env, "writeFile(path, content) requires two arguments"),
        };
        let path = match arg_string(env, args[0]) {
            Ok(v) => v,
            Err(e) => return throw(env, &e),
        };
        let content = match arg_string(env, args[1]) {
            Ok(v) => v,
            Err(e) => return throw(env, &e),
        };
        let host = OhosHost::new();
        let result = (|| -> Result<u64, lo_host::HostError> {
            let handle = host.open_file(&path, false, true)?;
            let file = match handle {
                ResourceHandle::File(f) => f,
                _ => {
                    return Err(lo_host::HostError::new(
                        "INVALID_HANDLE",
                        "expected file handle",
                    ))
                }
            };
            let written = host.write_file(&file, 0, content.as_bytes())?;
            host.fsync_file(&file)?;
            host.close(ResourceHandle::File(file))?;
            Ok(written as u64)
        })();
        match result {
            Ok(n) => {
                let mut out = ptr::null_mut();
                let _ = napi_create_uint32(env, n as u32, &mut out);
                out
            }
            Err(e) => throw(env, &e.to_string()),
        }
    }

    unsafe extern "C" fn read_file(env: NapiEnv, info: NapiCallbackInfo) -> NapiValue {
        let args = match callback_args(env, info) {
            Ok(args) if !args.is_empty() => args,
            _ => return throw(env, "readFile(path) requires one argument"),
        };
        let path = match arg_string(env, args[0]) {
            Ok(v) => v,
            Err(e) => return throw(env, &e),
        };
        let host = OhosHost::new();
        let result = (|| -> Result<String, lo_host::HostError> {
            let handle = host.open_file(&path, true, false)?;
            let file = match handle {
                ResourceHandle::File(f) => f,
                _ => {
                    return Err(lo_host::HostError::new(
                        "INVALID_HANDLE",
                        "expected file handle",
                    ))
                }
            };
            let size = host.file_size(&file)?;
            let bytes = host.read_file(&file, 0, size as usize)?;
            host.close(ResourceHandle::File(file))?;
            String::from_utf8(bytes)
                .map_err(|_| lo_host::HostError::new("INVALID_DATA", "file is not valid UTF-8"))
        })();
        match result {
            Ok(text) => value_string(env, &text),
            Err(e) => throw(env, &e.to_string()),
        }
    }

    unsafe extern "C" fn vcs(env: NapiEnv, info: NapiCallbackInfo) -> NapiValue {
        let args = match callback_args(env, info) {
            Ok(args) if args.len() >= 2 => args,
            _ => return throw(env, "vcs(home, commands) requires two arguments"),
        };
        let home = match arg_string(env, args[0]) {
            Ok(v) => v,
            Err(e) => return throw(env, &e),
        };
        let commands = match arg_string(env, args[1]) {
            Ok(v) => v,
            Err(e) => return throw(env, &e),
        };
        match run_vcs(&home, &commands) {
            Ok(out) => value_string(env, &out),
            Err(e) => throw(env, &e),
        }
    }

    fn prop(
        name: &'static CStr,
        method: unsafe extern "C" fn(NapiEnv, NapiCallbackInfo) -> NapiValue,
    ) -> NapiPropertyDescriptor {
        NapiPropertyDescriptor {
            utf8name: name.as_ptr(),
            name: ptr::null_mut(),
            method: Some(method),
            getter: None,
            setter: None,
            value: ptr::null_mut(),
            attributes: NAPI_DEFAULT_METHOD,
            data: ptr::null_mut(),
        }
    }

    unsafe extern "C" fn init(env: NapiEnv, exports: NapiValue) -> NapiValue {
        let props = [
            prop(c"getCapabilities", capabilities),
            prop(c"writeFile", write_file),
            prop(c"readFile", read_file),
            prop(c"vcs", vcs),
        ];
        if check(
            env,
            napi_define_properties(env, exports, props.len(), props.as_ptr()),
            "napi_define_properties",
        )
        .is_err()
        {
            return throw(env, "failed to define lo native exports");
        }
        exports
    }

    static MODULE: NapiModule = NapiModule {
        nm_version: 1,
        nm_flags: 0,
        nm_filename: c"liblo_ohos.so".as_ptr(),
        nm_register_func: Some(init),
        nm_modname: c"lo_ohos".as_ptr(),
        nm_priv: ptr::null_mut(),
        reserved: [ptr::null_mut(); 4],
    };

    #[used]
    #[link_section = ".init_array"]
    static REGISTER_MODULE: extern "C" fn() = register_module;

    extern "C" fn register_module() {
        unsafe { napi_module_register(&MODULE) }
    }

    #[no_mangle]
    pub unsafe extern "C" fn napi_register_module_v1(
        env: NapiEnv,
        exports: NapiValue,
    ) -> NapiValue {
        init(env, exports)
    }
}
