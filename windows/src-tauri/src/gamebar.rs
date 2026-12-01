// Game Bar and Game DVR, four registry values per switch, two of them machine-wide

use std::ffi::OsString;
use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::Command;

use serde::{Deserialize, Serialize};
use windows::Win32::System::Registry::{HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE};
use windows::Win32::System::Threading::CREATE_NO_WINDOW;

use crate::debloat::powershell;
use crate::elevate;
use crate::log;
use crate::registry;

/// The Appx package behind the Win+G overlay
pub const PACKAGE: &str = "Microsoft.XboxGamingOverlay";

/// The Store id `winget` installs it with, the way back after a removal
const STORE_ID: &str = "9NZKPSTSNW4P";

/// How long the elevated write may take, a UAC prompt comes first
const ELEVATED_WAIT_MS: u64 = 30_000;
const ELEVATED_STEP_MS: u64 = 500;

/// One registry value behind capture, `machine` marks the two that need an administrator
struct Switch {
    machine: bool,
    root: HKEY,
    path: &'static str,
    name: &'static str,
}

const GAME_DVR: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\GameDVR";
const GAME_CONFIG: &str = "System\\GameConfigStore";
const POLICY_MANAGER: &str =
    "SOFTWARE\\Microsoft\\PolicyManager\\default\\ApplicationManagement\\AllowGameDVR";
const POLICY_DVR: &str = "SOFTWARE\\Policies\\Microsoft\\Windows\\GameDVR";

/// The four values behind one toggle, in the .reg order
const SWITCHES: &[Switch] = &[
    Switch {
        machine: false,
        root: HKEY_CURRENT_USER,
        path: GAME_DVR,
        name: "AppCaptureEnabled",
    },
    Switch {
        machine: false,
        root: HKEY_CURRENT_USER,
        path: GAME_CONFIG,
        name: "GameDVR_Enabled",
    },
    Switch {
        machine: true,
        root: HKEY_LOCAL_MACHINE,
        path: POLICY_MANAGER,
        name: "value",
    },
    Switch {
        machine: true,
        root: HKEY_LOCAL_MACHINE,
        path: POLICY_DVR,
        name: "AllowGameDVR",
    },
];

/// Game Bar and the capture switches, as Windows has them right now
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GameBar {
    /// Whether the overlay package is registered for this user
    pub installed: bool,
    /// The version Windows reports, when there is one
    pub version: Option<String>,
    /// The user's own switches, `true` when Windows would record
    pub capture: bool,
    /// The machine policy, `false` when it forbids capture, `None` when never set
    pub policy: Option<bool>,
    /// Set when the machine level needed an administrator
    pub needs_admin: bool,
}


/// A DWORD, `None` when the key or value is missing, which is not an error
fn read(root: HKEY, path: &str, name: &str, machine: bool) -> Option<u32> {
    registry::read_dword(root, path, name, machine)
}

/// Writes a DWORD, `false` means the write did not land
fn write(switch: &Switch, value: u32) -> bool {
    registry::write_dword(switch.root, switch.path, switch.name, switch.machine, value)
}


/// Capture from the user's two switches, absent means Windows' default, which is on
fn capture() -> bool {
    SWITCHES
        .iter()
        .filter(|switch| !switch.machine)
        .all(|switch| read(switch.root, switch.path, switch.name, false).unwrap_or(1) != 0)
}

/// The policy when one is set, else the PolicyManager default, else nothing
fn policy() -> Option<bool> {
    let dvr = read(HKEY_LOCAL_MACHINE, POLICY_DVR, "AllowGameDVR", true);
    let manager = read(HKEY_LOCAL_MACHINE, POLICY_MANAGER, "value", true);
    dvr.or(manager).map(|value| value != 0)
}

/// The package and version in one PowerShell call, `2>$null` silences the missing note
fn package() -> Result<Option<String>, String> {
    let script = format!(
        "$p = Get-AppxPackage -User $env:USERNAME -Name '{PACKAGE}' 2>$null | Select-Object -First 1; \
         if ($p) {{ $p.Version }}"
    );
    let out = powershell(&script)?;
    Ok(out
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(str::to_string))
}

/// Everything the window shows, read from Windows
pub fn status() -> Result<GameBar, String> {
    let version = package()?;
    Ok(GameBar {
        installed: version.is_some(),
        version,
        capture: capture(),
        policy: policy(),
        needs_admin: false,
    })
}


/// Writes both levels, the user's two must land, the machine pair is attempted
pub fn set_capture(on: bool) -> Result<GameBar, String> {
    let value = u32::from(on);
    let mut user_written = 0;
    let mut machine_written = 0;
    for switch in SWITCHES {
        if write(switch, value) {
            if switch.machine {
                machine_written += 1;
            } else {
                user_written += 1;
            }
        }
    }
    let machine_total = SWITCHES.iter().filter(|switch| switch.machine).count();
    if user_written == 0 {
        // i18n-ok: shown as it is in the Debloat window
        return Err("Nie udało się zapisać przełącznika nagrywania w rejestrze.".to_string());
    }
    log::line(format!(
        "gamebar capture={on}: {user_written} user, {machine_written}/{machine_total} machine values written"
    ));
    let mut state = status()?;
    state.needs_admin = machine_written < machine_total;
    Ok(state)
}

/// The elevated script as text, so it can be read and tested
fn policy_script(on: bool) -> String {
    let value = u32::from(on);
    let mut out = String::from("$ErrorActionPreference='Stop';");
    for switch in SWITCHES.iter().filter(|switch| switch.machine) {
        out.push_str(&format!(
            "New-Item -Path 'Registry::HKEY_LOCAL_MACHINE\\{}' -Force | Out-Null; \
             Set-ItemProperty -Path 'Registry::HKEY_LOCAL_MACHINE\\{}' -Name '{}' -Value {value} -Type DWord;",
            switch.path, switch.path, switch.name
        ));
    }
    out
}

/// Asks Windows for the administrator once and waits for the registry to agree
pub fn policy_elevated(on: bool) -> Result<GameBar, String> {
    elevate::run_elevated(&policy_script(on))?;
    let mut waited = 0;
    while waited < ELEVATED_WAIT_MS {
        std::thread::sleep(std::time::Duration::from_millis(ELEVATED_STEP_MS));
        waited += ELEVATED_STEP_MS;
        if policy() == Some(on) {
            break;
        }
    }
    let mut state = status()?;
    if state.policy != Some(on) {
        // i18n-ok: shown as it is in the Debloat window
        return Err("Poziom maszyny nie zmienił się — sprawdź zgodę administratora.".to_string());
    }
    state.needs_admin = false;
    log::line(format!("gamebar policy={on}: set with an administrator"));
    Ok(state)
}


/// `winget.exe` from the app alias, else the real file under `WindowsApps`
fn winget_exe() -> Vec<OsString> {
    let mut out = vec![OsString::from("winget.exe")];
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        let alias: PathBuf = [&local, "Microsoft\\WindowsApps\\winget.exe"]
            .iter()
            .collect();
        out.push(alias.into_os_string());
    }
    out
}

fn winget(args: &[&str]) -> Result<String, String> {
    let mut last = String::new();
    for exe in winget_exe() {
        match Command::new(&exe)
            .args(args)
            .creation_flags(CREATE_NO_WINDOW.0)
            .output()
        {
            Ok(output) => {
                if output.status.success() {
                    return Ok(String::from_utf8_lossy(&output.stdout).to_string());
                }
                let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
                return Err(if err.is_empty() {
                    format!("winget exit {:?}", output.status.code())
                } else {
                    err
                });
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                last = format!("winget: {e}");
            }
            Err(e) => return Err(format!("winget: {e}")),
        }
    }
    Err(last)
}

/// Puts Game Bar back from the Store, then reads what Windows registered
pub fn install() -> Result<GameBar, String> {
    let started = std::time::Instant::now();
    let failure = winget(&[
        "install",
        STORE_ID,
        "--source",
        "msstore",
        "--accept-source-agreements",
        "--accept-package-agreements",
        "--disable-interactivity",
    ])
    .err();
    let state = status()?;
    log::line(format!(
        "gamebar install: installed={} in {}s",
        state.installed,
        started.elapsed().as_secs()
    ));
    if state.installed {
        return Ok(state);
    }
    Err(failure.unwrap_or_else(|| {
        // i18n-ok: shown as it is in the Debloat window
        "Sklep nie zainstalował Game Bar.".to_string()
    }))
}

/// Recording off, then the package, then a reading
pub fn uninstall() -> Result<GameBar, String> {
    let started = std::time::Instant::now();
    set_capture(false)?;
    if let Err(e) = powershell(&remove_script()) {
        log::line(format!("gamebar uninstall reported: {e}"));
    }
    let state = status()?;
    log::line(format!(
        "gamebar uninstall: installed={} capture={} in {}s",
        state.installed,
        state.capture,
        started.elapsed().as_secs()
    ));
    if state.installed {
        // i18n-ok: shown as it is in the Debloat window
        return Err("Windows nie usunął Game Bar — paczka jest dalej zainstalowana.".to_string());
    }
    crate::debloat::record_removed(&[PACKAGE.to_string()]);
    Ok(state)
}

/// The removal script as text, so it can be read and tested
fn remove_script() -> String {
    format!("$ErrorActionPreference='SilentlyContinue'; Get-AppxPackage -User $env:USERNAME -Name '{PACKAGE}' | Remove-AppxPackage")
}

/// The state as text, for `oczi.exe --gamebar`
pub fn describe(state: &GameBar) -> String {
    let mut out = match &state.version {
        Some(version) => format!("Game Bar: installed ({version})"),
        None => "Game Bar: not installed".to_string(),
    };
    out.push_str(if state.capture {
        "\nCapture: on"
    } else {
        "\nCapture: off"
    });
    out.push_str(match state.policy {
        Some(true) => "\nMachine policy: allowed",
        Some(false) => "\nMachine policy: blocked",
        None => "\nMachine policy: not set",
    });
    if state.needs_admin {
        out.push_str("\nMachine policy needs an administrator");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_toggle_covers_all_four_values() {
        let user = SWITCHES.iter().filter(|switch| !switch.machine).count();
        let machine = SWITCHES.iter().filter(|switch| switch.machine).count();
        assert_eq!(user, 2, "AppCaptureEnabled and GameDVR_Enabled");
        assert_eq!(machine, 2, "the policy pair");
    }

    #[test]
    fn the_elevated_script_names_only_the_machine_values() {
        let off = policy_script(false);
        assert!(off.contains("AllowGameDVR"));
        assert!(off.contains(POLICY_MANAGER));
        assert!(off.contains(" -Value 0 "));
        // the user's own switches are written unelevated
        assert!(!off.contains("AppCaptureEnabled"));
        assert!(!off.contains("GameDVR_Enabled"));
        assert!(policy_script(true).contains(" -Value 1 "));
        // nothing an administrator runs may be built from anything but these two keys
        assert_eq!(off.matches("HKEY_LOCAL_MACHINE").count(), 4);
    }

    #[test]
    fn the_removal_script_names_one_package_and_nothing_else() {
        let script = remove_script();
        assert!(script.contains(PACKAGE));
        assert!(script.contains("Remove-AppxPackage"));
        // one package, for this user, no wildcard and no -AllUsers
        assert!(!script.contains("*"));
        assert!(!script.contains("-AllUsers"));
        assert_eq!(script.matches("Remove-AppxPackage").count(), 1);
        assert_eq!(script.matches("Get-AppxPackage").count(), 1);
    }

    #[test]
    fn a_missing_value_reads_as_none_rather_than_an_error() {
        // a key nobody wrote is not a failure, `capture` falls back to Windows' default
        assert_eq!(
            read(
                HKEY_CURRENT_USER,
                "Software\\Oczi\\NoSuchKey",
                "NoSuchValue",
                false
            ),
            None
        );
    }
}
