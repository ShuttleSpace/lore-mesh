use lo_host::{
    AdapterStatus, Capability, CapabilityLevel, Host, HostCapabilities, HostError, ResourceHandle,
    UriHandle,
};
pub use lo_host::FileHandle;

pub struct WebHost {
    caps: HostCapabilities,
}

impl WebHost {
    pub fn new() -> Self {
        let caps = HostCapabilities::new()
            .with(Capability::Storage, CapabilityLevel::Stable)
            .with(Capability::File, CapabilityLevel::Unavailable)
            .with(Capability::Uri, CapabilityLevel::Partial)
            .with(Capability::Fd, CapabilityLevel::Unavailable)
            .with(Capability::Bookmark, CapabilityLevel::Unavailable)
            .with(Capability::Opfs, CapabilityLevel::Partial)
            .with(Capability::Credential, CapabilityLevel::Unavailable)
            .with(Capability::Network, CapabilityLevel::Stable)
            .with(Capability::Task, CapabilityLevel::Partial)
            .with(Capability::Runtime, CapabilityLevel::Partial);
        Self { caps }
    }

    pub fn open_opfs(&self, name: &str) -> Result<ResourceHandle, HostError> {
        let _ = name;
        // The synchronous Host trait cannot await the browser OPFS promise;
        // use `wasm_bridge::WebAsyncHost::open_opfs` from WASM callers.
        Err(HostError::new(
            "CAPABILITY_UNAVAILABLE",
            "OPFS handles are async; use WebAsyncHost::open_opfs from the WASM bridge",
        ))
    }
}

impl Default for WebHost {
    fn default() -> Self {
        Self::new()
    }
}

impl Host for WebHost {
    fn capabilities(&self) -> &HostCapabilities {
        &self.caps
    }

    fn open_uri(&self, uri: &str) -> Result<ResourceHandle, HostError> {
        self.caps.require(Capability::Uri)?;
        Ok(ResourceHandle::Uri(UriHandle {
            uri: uri.to_string(),
        }))
    }
}

pub fn status() -> AdapterStatus {
    AdapterStatus {
        platform: "browser-wasm",
        release_level: "Spike",
        stable_gate: "NOT_RUN",
        capabilities: WebHost::new().caps,
    }
}

#[cfg(target_arch = "wasm32")]
pub mod wasm_bridge {
    use js_sys::{Array, Promise, Reflect, Uint8Array};
    use lo_host::{FileHandle, HostError, ResourceHandle};
    use wasm_bindgen::prelude::*;
    use wasm_bindgen_futures::JsFuture;

    #[wasm_bindgen]
    extern "C" {
        #[wasm_bindgen(catch, js_name = loHostCall)]
        fn lo_host_call(method: &str, args: JsValue) -> Result<Promise, JsValue>;
    }

    fn js_error(value: JsValue) -> HostError {
        let message = value
            .as_string()
            .or_else(|| {
                Reflect::get(&value, &JsValue::from_str("message"))
                    .ok()
                    .and_then(|v| v.as_string())
            })
            .unwrap_or_else(|| "browser host bridge failure".to_string());
        HostError::new("BRIDGE_ERROR", message)
    }

    fn prop(value: &JsValue, name: &str) -> Result<JsValue, HostError> {
        Reflect::get(value, &JsValue::from_str(name)).map_err(|_| {
            HostError::new(
                "INVALID_RESPONSE",
                format!("bridge response missing {name}"),
            )
        })
    }

    pub async fn host_call_raw(method: &str, args: JsValue) -> Result<JsValue, JsValue> {
        let promise = lo_host_call(method, args)?;
        JsFuture::from(promise).await
    }

    async fn call(method: &str, args: Array) -> Result<JsValue, HostError> {
        let promise = lo_host_call(method, args.into()).map_err(js_error)?;
        JsFuture::from(promise).await.map_err(js_error)
    }

    pub struct WebAsyncHost {
        caps: crate::WebHost,
    }

    impl WebAsyncHost {
        pub fn new() -> Self {
            Self {
                caps: crate::WebHost::new(),
            }
        }

        pub fn capabilities(&self) -> &lo_host::HostCapabilities {
            use lo_host::Host;
            self.caps.capabilities()
        }

        pub async fn open(
            &self,
            uri: &str,
            read: bool,
            write: bool,
        ) -> Result<ResourceHandle, HostError> {
            // OPFS is declared Partial (experimental) rather than Stable, so the
            // async bridge accepts Partial while still refusing Unavailable/Unknown.
            match self.capabilities().level(lo_host::Capability::Opfs) {
                lo_host::CapabilityLevel::Stable | lo_host::CapabilityLevel::Partial => {}
                level => {
                    return Err(HostError::new(
                        "CAPABILITY_UNAVAILABLE",
                        format!("opfs is {}", level.as_str()),
                    ))
                }
            }
            let args = Array::new();
            args.push(&JsValue::from_str(uri));
            args.push(&JsValue::from_bool(read));
            args.push(&JsValue::from_bool(write));
            let out = call("open", args).await?;
            let id = prop(&out, "opaque_id")?
                .as_string()
                .ok_or_else(|| HostError::new("INVALID_RESPONSE", "missing opaque_id"))?;
            Ok(ResourceHandle::File(FileHandle { opaque_id: id }))
        }

        pub async fn open_opfs(&self, name: &str) -> Result<ResourceHandle, HostError> {
            let uri = format!("opfs://{name}");
            self.open(&uri, true, true).await
        }

        pub async fn open_opfs_id(&self, name: &str) -> Result<String, HostError> {
            match self.open_opfs(name).await? {
                ResourceHandle::File(handle) => Ok(handle.opaque_id),
                _ => Err(HostError::new("INVALID_RESPONSE", "unexpected handle kind")),
            }
        }

        pub async fn read(
            &self,
            handle: &FileHandle,
            offset: u64,
            len: u64,
        ) -> Result<Vec<u8>, HostError> {
            let args = Array::new();
            args.push(&JsValue::from_str(&handle.opaque_id));
            args.push(&JsValue::from_f64(offset as f64));
            args.push(&JsValue::from_f64(len as f64));
            let out = call("read", args).await?;
            let bytes = Uint8Array::new(&out);
            Ok(bytes.to_vec())
        }

        pub async fn write(
            &self,
            handle: &FileHandle,
            offset: u64,
            data: &[u8],
        ) -> Result<u64, HostError> {
            let args = Array::new();
            args.push(&JsValue::from_str(&handle.opaque_id));
            args.push(&JsValue::from_f64(offset as f64));
            args.push(&Uint8Array::from(data).into());
            let out = call("write", args).await?;
            out.as_f64()
                .map(|v| v as u64)
                .ok_or_else(|| HostError::new("INVALID_RESPONSE", "write returned no byte count"))
        }

        pub async fn seek(
            &self,
            handle: &FileHandle,
            offset: i64,
            whence: &str,
        ) -> Result<u64, HostError> {
            let args = Array::new();
            args.push(&JsValue::from_str(&handle.opaque_id));
            args.push(&JsValue::from_f64(offset as f64));
            args.push(&JsValue::from_str(whence));
            let out = call("seek", args).await?;
            out.as_f64()
                .map(|v| v as u64)
                .ok_or_else(|| HostError::new("INVALID_RESPONSE", "seek returned no position"))
        }

        pub async fn size(&self, handle: &FileHandle) -> Result<u64, HostError> {
            let args = Array::new();
            args.push(&JsValue::from_str(&handle.opaque_id));
            let out = call("size", args).await?;
            out.as_f64()
                .map(|v| v as u64)
                .ok_or_else(|| HostError::new("INVALID_RESPONSE", "size returned no length"))
        }

        pub async fn fsync(&self, handle: &FileHandle) -> Result<(), HostError> {
            let args = Array::new();
            args.push(&JsValue::from_str(&handle.opaque_id));
            call("fsync", args).await.map(|_| ())
        }

        pub async fn lock(&self, handle: &FileHandle, exclusive: bool) -> Result<(), HostError> {
            let args = Array::new();
            args.push(&JsValue::from_str(&handle.opaque_id));
            args.push(&JsValue::from_bool(exclusive));
            call("lock", args).await.map(|_| ())
        }

        pub async fn unlock(&self, handle: &FileHandle) -> Result<(), HostError> {
            let args = Array::new();
            args.push(&JsValue::from_str(&handle.opaque_id));
            call("unlock", args).await.map(|_| ())
        }

        pub async fn atomic_replace(&self, uri: &str, data: &[u8]) -> Result<(), HostError> {
            let args = Array::new();
            args.push(&JsValue::from_str(uri));
            args.push(&Uint8Array::from(data).into());
            call("atomicReplace", args).await.map(|_| ())
        }

        pub async fn close(&self, handle: &FileHandle) -> Result<(), HostError> {
            let args = Array::new();
            args.push(&JsValue::from_str(&handle.opaque_id));
            call("close", args).await.map(|_| ())
        }
    }

    impl Default for WebAsyncHost {
        fn default() -> Self {
            Self::new()
        }
    }
}
