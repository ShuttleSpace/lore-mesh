pub use lo_host::LocalHost as NativeHost;
use lo_host::{AdapterStatus, Capability, CapabilityLevel, HostCapabilities};

fn native_caps() -> HostCapabilities {
    let caps = NativeHost::new().caps;
    caps.with(Capability::Credential, CapabilityLevel::Partial)
}

pub fn status() -> AdapterStatus {
    AdapterStatus {
        platform: "native",
        release_level: "Experimental",
        stable_gate: "NOT_RUN",
        capabilities: native_caps(),
    }
}
