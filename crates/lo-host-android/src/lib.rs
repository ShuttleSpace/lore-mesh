use lo_host::{
    base_capabilities, AdapterStatus, Capability, CapabilityLevel, Host, HostCapabilities,
    HostError, ResourceHandle, UriHandle,
};

pub struct AndroidHost {
    caps: HostCapabilities,
}

impl AndroidHost {
    pub fn new() -> Self {
        let caps = base_capabilities()
            .with(Capability::File, CapabilityLevel::Partial)
            .with(Capability::Uri, CapabilityLevel::Stable)
            .with(Capability::Fd, CapabilityLevel::Stable)
            .with(Capability::Credential, CapabilityLevel::Stable);
        Self { caps }
    }
}

impl Default for AndroidHost {
    fn default() -> Self {
        Self::new()
    }
}

impl Host for AndroidHost {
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
        platform: "android-arm64",
        release_level: "Experimental",
        stable_gate: "NOT_RUN",
        capabilities: AndroidHost::new().caps,
    }
}
