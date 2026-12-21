use lo_host::{
    base_capabilities, AdapterStatus, Capability, CapabilityLevel, Host, HostCapabilities,
    HostError, ResourceHandle, UriHandle,
};

pub struct NativeHost {
    caps: HostCapabilities,
}

impl NativeHost {
    pub fn new() -> Self {
        let caps = base_capabilities()
            .with(Capability::Uri, CapabilityLevel::Partial)
            .with(Capability::Fd, CapabilityLevel::Stable)
            .with(Capability::Credential, CapabilityLevel::Partial);
        Self { caps }
    }
}

impl Default for NativeHost {
    fn default() -> Self {
        Self::new()
    }
}

impl Host for NativeHost {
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
        platform: "native",
        release_level: "Experimental",
        stable_gate: "NOT_RUN",
        capabilities: NativeHost::new().caps,
    }
}
