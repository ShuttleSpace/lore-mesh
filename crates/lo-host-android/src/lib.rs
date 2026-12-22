pub use lo_host::LocalHost as AndroidHost;
use lo_host::{AdapterStatus, Capability, CapabilityLevel, HostCapabilities};

fn android_caps() -> HostCapabilities {
    AndroidHost::new()
        .caps
        .with(Capability::File, CapabilityLevel::Stable)
        .with(Capability::Uri, CapabilityLevel::Partial)
        .with(Capability::Credential, CapabilityLevel::Partial)
}

pub fn status() -> AdapterStatus {
    AdapterStatus {
        platform: "android-arm64",
        release_level: "Experimental",
        stable_gate: "NOT_RUN",
        capabilities: android_caps(),
    }
}
