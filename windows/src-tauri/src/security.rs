// Memory integrity and hardware virtualization, read only

use serde::{Deserialize, Serialize};
use windows::Wdk::System::SystemInformation::{NtQuerySystemInformation, SystemCodeIntegrityInformation};
use windows::Win32::System::Threading::{IsProcessorFeaturePresent, PF_VIRT_FIRMWARE_ENABLED};
use windows::Win32::System::WindowsProgramming::{
    CODEINTEGRITY_OPTION_HVCI_KMCI_ENABLED, SYSTEM_CODEINTEGRITY_INFORMATION,
};

/// Both flags as Windows enforces them right now
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Security {
    pub integrity: bool,
    pub virtualization: bool,
}

pub fn status() -> Security {
    Security {
        integrity: hvci_running().unwrap_or(false),
        virtualization: virtualization_on(firmware_virtualization(), hypervisor_present()),
    }
}

fn virtualization_on(firmware: bool, hypervisor: bool) -> bool {
    firmware || hypervisor
}

fn hvci_from(options: u32) -> bool {
    options & CODEINTEGRITY_OPTION_HVCI_KMCI_ENABLED != 0
}

/// Live Code Integrity options: HVCI set means it is actually running, not merely configured
fn hvci_running() -> Option<bool> {
    let mut info = SYSTEM_CODEINTEGRITY_INFORMATION {
        Length: std::mem::size_of::<SYSTEM_CODEINTEGRITY_INFORMATION>() as u32,
        CodeIntegrityOptions: 0,
    };
    let status = unsafe {
        NtQuerySystemInformation(
            SystemCodeIntegrityInformation,
            &mut info as *mut _ as *mut core::ffi::c_void,
            std::mem::size_of::<SYSTEM_CODEINTEGRITY_INFORMATION>() as u32,
            std::ptr::null_mut(),
        )
    };
    (status.0 >= 0).then(|| hvci_from(info.CodeIntegrityOptions))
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
    fn hvci_needs_the_running_bit_not_just_the_setting() {
        assert!(!hvci_from(0));
        assert!(!hvci_from(0x1), "plain kernel CI is not memory integrity");
        assert!(!hvci_from(0x800), "audit mode does not enforce");
        assert!(hvci_from(0x1 | 0x400));
        assert!(hvci_from(0x400 | 0x1000));
    }

    #[test]
    fn either_signal_means_virtualization() {
        assert!(!virtualization_on(false, false));
        assert!(virtualization_on(true, false));
        assert!(virtualization_on(false, true));
    }
}
