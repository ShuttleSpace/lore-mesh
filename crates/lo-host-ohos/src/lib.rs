use lo_host::{
    AdapterStatus, Capability, CapabilityLevel, Host, HostCapabilities, HostError, ResourceHandle,
    UriHandle,
};

pub struct OhosHost {
    caps: HostCapabilities,
}

impl OhosHost {
    pub fn new() -> Self {
        let caps = HostCapabilities::new()
            .with(Capability::Storage, CapabilityLevel::Stable)
            .with(Capability::File, CapabilityLevel::Partial)
            .with(Capability::Uri, CapabilityLevel::Partial)
            .with(Capability::Fd, CapabilityLevel::Partial)
            .with(Capability::Bookmark, CapabilityLevel::Unknown)
            .with(Capability::Opfs, CapabilityLevel::Unavailable)
            .with(Capability::Credential, CapabilityLevel::Partial)
            .with(Capability::Network, CapabilityLevel::Stable)
            .with(Capability::Task, CapabilityLevel::Partial)
            .with(Capability::Runtime, CapabilityLevel::Partial);
        Self { caps }
    }
}

impl Default for OhosHost {
    fn default() -> Self {
        Self::new()
    }
}

impl Host for OhosHost {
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
        platform: "ohos-arm64",
        release_level: "Spike",
        stable_gate: "NOT_RUN",
        capabilities: OhosHost::new().caps,
    }
}
