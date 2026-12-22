use lo_host::{
    AdapterStatus, Capability, CapabilityLevel, Host, HostCapabilities, HostError, ResourceHandle, UriHandle,
};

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
        self.caps.require(Capability::Opfs)?;
        let _ = name;
        // shortcut: OPFS is implemented in the JS/WASM layer, not via this Rust Host bridge yet; upgrade when the browser host bridge exposes handles.
        Err(HostError::new(
            "CAPABILITY_UNAVAILABLE",
            "OPFS handle bridge is not implemented in the Rust WebHost",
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
