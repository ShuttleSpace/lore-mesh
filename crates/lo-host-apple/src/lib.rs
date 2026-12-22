pub use lo_host::LocalHost as AppleHost;
use lo_host::{AdapterStatus, Capability, CapabilityLevel, HostCapabilities};

fn apple_caps() -> HostCapabilities {
    AppleHost::new()
        .caps
        .with(Capability::Credential, CapabilityLevel::Partial)
        .with(Capability::Bookmark, CapabilityLevel::Partial)
}

pub fn status() -> AdapterStatus {
    AdapterStatus {
        platform: "apple-ios",
        release_level: "Experimental",
        stable_gate: "NOT_RUN",
        capabilities: apple_caps(),
    }
}
