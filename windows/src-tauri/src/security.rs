// Memory integrity and hardware virtualization, read only

use serde::{Deserialize, Serialize};
use windows::Win32::System::Registry::HKEY_LOCAL_MACHINE;
use windows::Win32::System::Threading::{IsProcessorFeaturePresent, PF_VIRT_FIRMWARE_ENABLED};

use crate::registry;

const HVCI: &str =
    "SYSTEM\\CurrentControlSet\\Control\\DeviceGuard\\Scenarios\\HypervisorEnforcedCodeIntegrity";

/// Both flags as Windows holds them right now
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Security {
    pub integrity: bool,
    pub virtualization: bool,
}

pub fn status() -> Security {
    Security {
        integrity: integrity_on(registry::read_dword(
            HKEY_LOCAL_MACHINE,
            HVCI,
            "Enabled",
            true,
        )),
        virtualization: virtualization_on(firmware_virtualization(), hypervisor_present()),
    }
}

fn integrity_on(enabled: Option<u32>) -> bool {
    enabled.unwrap_or(0) != 0
}

fn virtualization_on(firmware: bool, hypervisor: bool) -> bool {
    firmware || hypervisor
}

fn firmware_virtualization() -> bool {
    unsafe { IsProcessorFeaturePresent(PF_VIRT_FIRMWARE_ENABLED).as_bool() }
}

/// CPUID hypervisor-present bit: a running hypervisor already implies virtualization
fn hypervisor_present() -> bool {
    #[cfg(target_arch = "x86_64")]
    {
        core::arch::x86_64::__cpuid(1).ecx & (1 << 31) != 0
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        false
    }
}

/// The state as text, for `oczi.exe --security`
pub fn describe(state: &Security) -> String {
    let word = |on: bool| if on { "on" } else { "off" };
    format!(
        "Memory integrity: {}\nVirtualization: {}",
        word(state.integrity),
        word(state.virtualization)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_value_is_off() {
        assert!(!integrity_on(None));
        assert!(!integrity_on(Some(0)));
        assert!(integrity_on(Some(1)));
    }

    #[test]
    fn either_signal_means_virtualization() {
        assert!(!virtualization_on(false, false));
        assert!(virtualization_on(true, false));
        assert!(virtualization_on(false, true));
    }
}
