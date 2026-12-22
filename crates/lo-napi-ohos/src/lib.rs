//! HarmonyOS Node-API (NAPI) native module for Lore Mesh.
//! Built as `liblo_ohos.so`; ArkTS imports it with `import loHost from 'liblo_ohos.so'`.

#[cfg(target_env = "ohos")]
mod napi {
    use std::ffi::{c_char, c_int, c_uint, c_void, CStr, CString};
    use std::ptr;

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

    unsafe fn callback_args(env: NapiEnv, info: NapiCallbackInfo) -> Result<Vec<NapiValue>, String> {
        let mut argc = 2usize;
        let mut argv = [ptr::null_mut(); 2];
        check(
            env,
            napi_get_cb_info(env, info, &mut argc, argv.as_mut_ptr(), ptr::null_mut(), ptr::null_mut()),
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
                _ => return Err(lo_host::HostError::new("INVALID_HANDLE", "expected file handle")),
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
                _ => return Err(lo_host::HostError::new("INVALID_HANDLE", "expected file handle")),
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

    fn prop(name: &'static CStr, method: unsafe extern "C" fn(NapiEnv, NapiCallbackInfo) -> NapiValue) -> NapiPropertyDescriptor {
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
    pub unsafe extern "C" fn napi_register_module_v1(env: NapiEnv, exports: NapiValue) -> NapiValue {
        init(env, exports)
    }
}
