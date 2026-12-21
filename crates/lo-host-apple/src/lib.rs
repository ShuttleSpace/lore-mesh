use lo_host::{
    base_capabilities, AdapterStatus, Capability, CapabilityLevel, Host, HostCapabilities,
    HostError, ResourceHandle, UriHandle,
};

pub struct AppleHost {
    caps: HostCapabilities,
}

impl AppleHost {
    pub fn new() -> Self {
        let caps = base_capabilities()
            .with(Capability::Bookmark, CapabilityLevel::Stable)
            .with(Capability::Credential, CapabilityLevel::Stable)
            .with(Capability::Fd, CapabilityLevel::Partial);
        Self { caps }
    }
}

impl Default for AppleHost {
    fn default() -> Self {
        Self::new()
    }
}

impl Host for AppleHost {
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
        platform: "apple-ios",
        release_level: "Experimental",
        stable_gate: "NOT_RUN",
        capabilities: AppleHost::new().caps,
    }
}
