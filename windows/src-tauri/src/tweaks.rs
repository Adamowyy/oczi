// The Windows settings that are not a package: one table row each, with undo

use std::os::windows::process::CommandExt;
use std::process::Command;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_SET_VALUE};
use windows::Win32::System::Threading::CREATE_NO_WINDOW;

use crate::elevate;
use crate::log;
use crate::registry;

// ── Where these live ──────────────────────────────────────────────────────────

const ADVANCED: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Advanced";
const CONTENT_DELIVERY: &str =
    "Software\\Microsoft\\Windows\\CurrentVersion\\ContentDeliveryManager";
const SEARCH: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Search";
const BING_POLICY: &str = "Software\\Policies\\Microsoft\\Windows\\Explorer";
const COPILOT_POLICY: &str = "Software\\Policies\\Microsoft\\Windows\\WindowsCopilot";
const TELEMETRY_POLICY: &str = "SOFTWARE\\Policies\\Microsoft\\Windows\\DataCollection";
/// Old context menu: user CLSID for up to 23H2, machine block for 24H2 and later
const CLASSIC_MENU_CLSID: &str =
    "Software\\Classes\\CLSID\\{86ca1aa0-34aa-4e8b-a509-50c905bae2a2}\\InprocServer32";
/// Second override the November 2026 update reads; the old CLSID alone stopped working
const CLASSIC_MENU_CLSID_2: &str =
    "Software\\Classes\\CLSID\\{51668040-5e31-4023-bbe3-149163bd80f1}\\InprocServer32";
const CLASSIC_MENU_BLOCKED: &str =
    "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Shell Extensions\\Blocked";
/// The new menu shell extension, blocked to get the old menu back
const NEW_MENU_CLSID: &str = "{e2bf9676-5f8f-435c-97eb-11607a5bedf7}";

/// Copy because the table is const and every reader takes the value
#[derive(Clone, Copy)]
enum Kind {
    /// A DWORD switch, with the number each state wants.
    Dword { on: u32, off: u32 },
    /// An empty marker value: present or absent. The classic menu is one
    Marker,
    /// Three or more states; taskbar search is hidden, icon or box
    Choice { values: &'static [u32] },
}

/// One setting the window can offer.
struct Tweak {
    id: &'static str,
    group: &'static str,
    /// Machine hive: writing it needs an administrator, and the window says so.
    machine: bool,
    path: &'static str,
    name: &'static str,
    kind: Kind,
    /// Explorer has to restart before Windows reads the new value.
    restart: bool,
}

/// The catalogue, in the order the window draws it. Only what is in here is ever offered.
const TWEAKS: &[Tweak] = &[
    // ── Explorer ─────────────────────────────────────────────────────────────
    Tweak {
        id: "explorer.classicmenu",
        group: "explorer",
        // The November 2026 update's menu only listens to its own class, so both overrides are
        // written by this one switch; the machine block is the third, older mechanism and it costs
        // nothing to keep writing.
        machine: true,
        path: CLASSIC_MENU_BLOCKED,
        name: NEW_MENU_CLSID,
        kind: Kind::Marker,
        restart: true,
    },
    Tweak {
        id: "explorer.recent",
        group: "explorer",
        machine: false,
        path: ADVANCED,
        name: "ShowRecent",
        kind: Kind::Dword { on: 0, off: 1 },
        restart: true,
    },
    Tweak {
        id: "explorer.frequent",
        group: "explorer",
        machine: false,
        path: ADVANCED,
        name: "ShowFrequent",
        kind: Kind::Dword { on: 0, off: 1 },
        restart: true,
    },
    Tweak {
        id: "explorer.ads",
        group: "explorer",
        machine: false,
        path: ADVANCED,
        name: "ShowSyncProviderNotifications",
        kind: Kind::Dword { on: 0, off: 1 },
        restart: false,
    },
    // ── Taskbar ──────────────────────────────────────────────────────────────
    Tweak {
        id: "taskbar.widgets",
        group: "taskbar",
        machine: false,
        path: ADVANCED,
        name: "TaskbarDa",
        kind: Kind::Dword { on: 0, off: 1 },
        restart: true,
    },
    Tweak {
        id: "taskbar.copilot",
        group: "taskbar",
        machine: false,
        path: ADVANCED,
        name: "ShowCopilotButton",
        kind: Kind::Dword { on: 0, off: 1 },
        restart: true,
    },
    Tweak {
        id: "taskbar.search",
        group: "taskbar",
        machine: false,
        // The one Windows 11 actually reads; the Explorer\Advanced value is ignored
        path: SEARCH,
        // 0 hidden, 1 icon, 2 box.
        name: "SearchboxTaskbarMode",
        kind: Kind::Choice {
            values: &[1, 0, 2],
        },
        restart: true,
    },
    // ── Privacy ──────────────────────────────────────────────────────────────
    Tweak {
        id: "privacy.bing",
        group: "privacy",
        machine: false,
        // 24H2 ignores Search\BingSearchEnabled; this user-hive policy still works
        path: BING_POLICY,
        name: "DisableSearchBoxSuggestions",
        kind: Kind::Dword { on: 1, off: 0 },
        restart: true,
    },
    Tweak {
        id: "privacy.copilot",
        group: "privacy",
        machine: false,
        path: COPILOT_POLICY,
        name: "TurnOffWindowsCopilot",
        kind: Kind::Dword { on: 1, off: 0 },
        restart: true,
    },
    Tweak {
        id: "privacy.silentapps",
        group: "privacy",
        machine: false,
        path: CONTENT_DELIVERY,
        name: "SilentInstalledAppsEnabled",
        kind: Kind::Dword { on: 0, off: 1 },
        restart: false,
    },
    Tweak {
        id: "privacy.suggestions",
        group: "privacy",
        machine: false,
        path: CONTENT_DELIVERY,
        name: "SubscribedContent-338393Enabled",
        kind: Kind::Dword { on: 0, off: 1 },
        restart: false,
    },
    Tweak {
        id: "privacy.softlanding",
        group: "privacy",
        machine: false,
        path: CONTENT_DELIVERY,
        name: "SoftLandingEnabled",
        kind: Kind::Dword { on: 0, off: 1 },
        restart: false,
    },
];

// ── What the window shows ─────────────────────────────────────────────────────

/// One row as Windows has it right now.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TweakState {
    pub id: String,
    pub group: String,
    pub on: bool,
    pub admin: bool,
    /// The last attempt needed an administrator and did not get it
    pub needs_admin: bool,
    pub restart: bool,
    /// Empty for a switch; otherwise the segmented control values, in window order
    pub choices: Vec<u32>,
    /// The number Windows holds now, for a choice row
    pub value: Option<i64>,
}

/// One change this app made, with the value it replaced (None when absent)
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Change {
    pub id: String,
    pub at: i64,
    pub was: Option<i64>,
    pub on: bool,
}

fn find(id: &str) -> Result<&'static Tweak, String> {
    TWEAKS.iter().find(|tweak| tweak.id == id).ok_or_else(|| {
        // i18n-ok: shown as it is in the Debloat window.
        format!("Nie znam ustawienia {id}.")
    })
}

fn root_of(tweak: &Tweak) -> windows::Win32::System::Registry::HKEY {
    if tweak.machine {
        HKEY_LOCAL_MACHINE
    } else {
        HKEY_CURRENT_USER
    }
}

fn is_classic_menu(tweak: &Tweak) -> bool {
    tweak.id == "explorer.classicmenu"
}

/// Either override counts as "the old menu is on", and so does the machine block: which of them the
/// running build reads depends on how recent the November 2026 update made it.
fn classic_menu_on() -> bool {
    classic_menu_blocked()
        || registry::value_exists(HKEY_CURRENT_USER, CLASSIC_MENU_CLSID, "", false)
        || registry::value_exists(HKEY_CURRENT_USER, CLASSIC_MENU_CLSID_2, "", false)
}

fn classic_menu_blocked() -> bool {
    registry::value_exists(
        HKEY_LOCAL_MACHINE,
        CLASSIC_MENU_BLOCKED,
        NEW_MENU_CLSID,
        true,
    )
}

/// Both mechanisms in one click; the machine half only lands when the process is elevated, which is
/// why the window offers the prompt for this row.
fn write_classic_menu(on: bool) -> bool {
    let user = write_user_clsid(on);
    if on {
        let machine = registry::write_empty_string(
            HKEY_LOCAL_MACHINE,
            CLASSIC_MENU_BLOCKED,
            NEW_MENU_CLSID,
            true,
        );
        user || machine
    } else {
        let machine = registry::delete_value(
            HKEY_LOCAL_MACHINE,
            CLASSIC_MENU_BLOCKED,
            NEW_MENU_CLSID,
            true,
        );
        user || machine
    }
}

/// The user's own overrides, the half that needs no administrator: both classes, because the
/// November 2026 update's menu only listens to its own.
fn write_user_clsid(on: bool) -> bool {
    let first = if on {
        registry::write_empty_string(HKEY_CURRENT_USER, CLASSIC_MENU_CLSID, "", false)
    } else {
        clear_clsid(CLASSIC_MENU_CLSID)
    };
    let second = if on {
        registry::write_empty_string(HKEY_CURRENT_USER, CLASSIC_MENU_CLSID_2, "", false)
    } else {
        clear_clsid(CLASSIC_MENU_CLSID_2)
    };
    first || second
}

/// Removes the value, its key and the CLSID: an empty key still resolves
fn clear_clsid(path: &str) -> bool {
    let gone = registry::delete_value(HKEY_CURRENT_USER, path, "", false);
    registry::delete_key(HKEY_CURRENT_USER, path, false);
    if let Some(cut) = path.rfind('\\') {
        registry::delete_key(HKEY_CURRENT_USER, &path[..cut], false);
    }
    gone
}

/// The raw value for history and undo: DWORD as is, marker as 1 or nothing
fn current(tweak: &Tweak) -> Option<i64> {
    if is_classic_menu(tweak) {
        return classic_menu_on().then_some(1);
    }
    match tweak.kind {
        Kind::Dword { .. } => {
            registry::read_dword(root_of(tweak), tweak.path, tweak.name, tweak.machine)
                .map(|value| value as i64)
        }
        Kind::Marker => {
            registry::value_exists(root_of(tweak), tweak.path, tweak.name, tweak.machine)
                .then_some(1)
        }
        Kind::Choice { .. } => {
            registry::read_dword(root_of(tweak), tweak.path, tweak.name, tweak.machine)
                .map(|value| value as i64)
        }
    }
}

/// An absent value is the Windows default, which for every row here is off
fn is_on(tweak: &Tweak) -> bool {
    if is_classic_menu(tweak) {
        return classic_menu_on();
    }
    match tweak.kind {
        Kind::Dword { on, .. } => current(tweak) == Some(on as i64),
        Kind::Marker => current(tweak).is_some(),
        // A choice is never off: on means the first entry, the quiet one
        Kind::Choice { values } => current(tweak) == Some(values[0] as i64),
    }
}

fn write(tweak: &Tweak, on: bool) -> bool {
    if is_classic_menu(tweak) {
        return write_classic_menu(on);
    }
    match tweak.kind {
        Kind::Dword { on: on_value, off } => {
            let value = if on { on_value } else { off };
            registry::write_dword(root_of(tweak), tweak.path, tweak.name, tweak.machine, value)
        }
        Kind::Marker => {
            if on {
                registry::write_empty_string(root_of(tweak), tweak.path, tweak.name, tweak.machine)
            } else {
                registry::delete_value(root_of(tweak), tweak.path, tweak.name, tweak.machine)
            }
        }
        // A switch writes the first entry on a choice row; the control picks the others
        Kind::Choice { values } => registry::write_dword(
            root_of(tweak),
            tweak.path,
            tweak.name,
            tweak.machine,
            if on { values[0] } else { values[1] },
        ),
    }
}

/// Puts a marker back off and, for the classic menu, removes the key it lives in
fn reset_row(tweak: &Tweak) {
    if matches!(tweak.kind, Kind::Marker) {
        write(tweak, false);
        return;
    }
    registry::delete_value(root_of(tweak), tweak.path, tweak.name, tweak.machine);
}

pub fn list() -> Vec<TweakState> {
    // Machine rows always offered, a user row this account cannot write is left out
    TWEAKS
        .iter()
        .filter(|tweak| tweak.machine || registry::can_write(root_of(tweak), tweak.path, tweak.machine))
        .map(|tweak| TweakState {
            id: tweak.id.to_string(),
            group: tweak.group.to_string(),
            on: is_on(tweak),
            admin: tweak.machine,
            needs_admin: false,
            restart: tweak.restart,
            choices: match tweak.kind {
                Kind::Choice { values } => values.to_vec(),
                _ => Vec::new(),
            },
            value: current(tweak),
        })
        .collect()
}

/// Turns one row on or off and returns the whole table re-read
pub fn set(id: &str, on: bool) -> Result<Vec<TweakState>, String> {
    let tweak = find(id)?;
    let was = current(tweak);
    let written = write(tweak, on);
    if written {
        record(tweak.id, was, on);
        log::line(format!("tweak {}: {} (was {:?})", tweak.id, on, was));
    } else if !tweak.machine {
        // i18n-ok: shown as it is in the Debloat window
        return Err(format!("Nie udało się zapisać {}.", tweak.id));
    }
    // Reported, not retried: the reading decides whether a machine value took
    let landed = is_on(tweak);
    let mut states = list();
    if let Some(state) = states.iter_mut().find(|state| state.id == tweak.id) {
        state.needs_admin = tweak.machine && landed != on;
        // From 24H2 the user half alone does nothing, so the machine half decides success
        if is_classic_menu(tweak) && on && !classic_menu_blocked() {
            state.needs_admin = true;
        }
        if state.needs_admin {
            log::line(format!("tweak {}: needs an administrator", tweak.id));
        }
    }
    Ok(states)
}

pub fn describe(states: &[TweakState]) -> String {
    states
        .iter()
        .map(|state| {
            let what = if state.choices.is_empty() {
                (if state.on { "on" } else { "off" }).to_string()
            } else {
                format!("{:?}", state.value)
            };
            format!("{:14} {what}", state.id)
        })
        .collect::<Vec<_>>()
        .join("
")
}

/// Picks one of a choice row values; only numbers the table lists are written
pub fn set_value(id: &str, value: u32) -> Result<Vec<TweakState>, String> {
    let tweak = find(id)?;
    let Kind::Choice { values } = tweak.kind else {
        // i18n-ok: shown as it is in the Debloat window.
        return Err(format!("{} nie ma wyboru, tylko przełącznik.", tweak.id));
    };
    if !values.contains(&value) {
        // i18n-ok: shown as it is in the Debloat window.
        return Err(format!("{} nie ma wartości {}.", tweak.id, value));
    }
    let was = current(tweak);
    let written = registry::write_dword(root_of(tweak), tweak.path, tweak.name, tweak.machine, value);
    if written {
        record(tweak.id, was, value == values[0]);
        log::line(format!("tweak {}: choice {} (was {:?})", tweak.id, value, was));
    } else if !tweak.machine {
        // i18n-ok: shown as it is in the Debloat window.
        return Err(format!("Nie udało się zapisać {}.", tweak.id));
    }
    let mut states = list();
    if let Some(state) = states.iter_mut().find(|state| state.id == tweak.id) {
        state.needs_admin = tweak.machine && current(tweak) != Some(value as i64);
        if state.needs_admin {
            log::line(format!("tweak {}: needs an administrator", tweak.id));
        }
    }
    Ok(states)
}

/// Back to the Windows default: the value is deleted, not set to a guess
pub fn reset(id: &str) -> Result<Vec<TweakState>, String> {
    let tweak = find(id)?;
    let was = current(tweak);
    reset_row(tweak);
    record(tweak.id, was, false);
    log::line(format!("tweak {}: reset (was {:?})", tweak.id, was));
    Ok(list())
}

/// The same write through one administrator prompt; machine-level rows only
pub fn set_elevated(id: &str, on: bool) -> Result<Vec<TweakState>, String> {
    let tweak = find(id)?;
    if !tweak.machine {
        return Err({
            // i18n-ok: shown as it is in the Debloat window.
            format!("{} nie potrzebuje administratora.", tweak.id)
        });
    }
    let was = current(tweak);
    // User half written here directly; the script only touches the machine hive
    if is_classic_menu(tweak) {
        let user = write_user_clsid(on);
        log::line(format!(
            "tweak {}: user override {} ({user})",
            tweak.id,
            if on { "on" } else { "off" }
        ));
    }
    elevate::run_elevated(&elevated_script(tweak, on))?;
    // Wait for the registry to show the elevated write instead of claiming it
    let landed = |tweak: &Tweak| {
        if is_classic_menu(tweak) {
            // The machine block decides whether the click worked; the user half is written
            classic_menu_blocked() == on
        } else {
            is_on(tweak) == on
        }
    };
    let mut waited = 0u64;
    while waited < 30_000 {
        std::thread::sleep(Duration::from_millis(500));
        waited += 500;
        if landed(tweak) {
            break;
        }
    }
    if landed(tweak) {
        record(tweak.id, was, on);
        log::line(format!("tweak {}: {} with an administrator", tweak.id, on));
        return Ok(list());
    }
    Err({
        // i18n-ok: shown as it is in the Debloat window.
        "Poziom maszyny nie zmienił się — sprawdź zgodę administratora.".to_string()
    })
}

/// The script one administrator runs: one value, plus the classic menu machine half
fn elevated_script(tweak: &Tweak, on: bool) -> String {
    let path = format!("Registry::HKEY_LOCAL_MACHINE\\{}", tweak.path);
    let base = match tweak.kind {
        Kind::Dword { on: on_value, off } => {
            let value = if on { on_value } else { off };
            format!(
                "$ErrorActionPreference='Stop'; New-Item -Path '{path}' -Force | Out-Null; \
                 Set-ItemProperty -Path '{path}' -Name '{}' -Value {value} -Type DWord",
                tweak.name
            )
        }
        Kind::Marker => {
            if on {
                format!(
                    "$ErrorActionPreference='Stop'; New-Item -Path '{path}' -Force | Out-Null; \
                     Set-ItemProperty -Path '{path}' -Name '{}' -Value '' -Type String",
                    tweak.name
                )
            } else {
                format!(
                    "$ErrorActionPreference='Stop'; Remove-ItemProperty -Path '{path}' -Name '{}' -ErrorAction SilentlyContinue",
                    tweak.name
                )
            }
        }
        Kind::Choice { values } => {
            let value = if on { values[0] } else { values[1] };
            format!(
                "$ErrorActionPreference='Stop'; New-Item -Path '{path}' -Force | Out-Null; \
                 Set-ItemProperty -Path '{path}' -Name '{}' -Value {value} -Type DWord",
                tweak.name
            )
        }
    };
    // User half written by the app; PowerShell refuses an empty value name
    base
}

// ── The history ───────────────────────────────────────────────────────────────

fn history_path() -> std::path::PathBuf {
    crate::settings::config_dir().join("tweaks.json")
}

fn history() -> Vec<Change> {
    match std::fs::read(history_path()) {
        Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|e| {
            log::line(format!("tweak history unreadable ({e}), starting empty"));
            Vec::new()
        }),
        Err(_) => Vec::new(),
    }
}

fn save(list: &[Change]) {
    let dir = crate::settings::config_dir();
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    if let Ok(json) = serde_json::to_vec_pretty(list) {
        if let Err(e) = std::fs::write(history_path(), json) {
            log::line(format!("tweak history not saved: {e}"));
        }
    }
}

fn record(id: &str, was: Option<i64>, on: bool) {
    let mut list = history();
    list.push(Change {
        id: id.to_string(),
        at: crate::reminders::now_local(),
        was,
        on,
    });
    // Cap at 200: a list nobody scrolls is not a history
    if list.len() > 200 {
        let drop = list.len() - 200;
        list.drain(..drop);
    }
    save(&list);
}

/// Everything this app changed, newest first.
pub fn changes() -> Vec<Change> {
    let mut list = history();
    list.sort_by(|a, b| b.at.cmp(&a.at));
    list
}

/// Puts back the value a change replaced and forgets it; absent means delete
pub fn undo(id: &str) -> Result<Vec<TweakState>, String> {
    let tweak = find(id)?;
    let mut changes = history();
    let Some(index) = changes.iter().rposition(|change| change.id == id) else {
        return Err({
            // i18n-ok: shown as it is in the Debloat window.
            format!("Nie ma czego cofnąć dla {id}.")
        });
    };
    let was = changes.remove(index).was;
    let restored = match (tweak.kind, was) {
        (Kind::Marker, Some(_)) => {
            registry::write_empty_string(root_of(tweak), tweak.path, tweak.name, tweak.machine)
        }
        (Kind::Marker, None) => write(tweak, false),
        (Kind::Dword { .. } | Kind::Choice { .. }, Some(value)) => registry::write_dword(
            root_of(tweak),
            tweak.path,
            tweak.name,
            tweak.machine,
            value as u32,
        ),
        (Kind::Dword { .. } | Kind::Choice { .. }, None) => {
            registry::delete_value(root_of(tweak), tweak.path, tweak.name, tweak.machine)
        }
    };
    if !restored {
        // i18n-ok: shown as it is in the Debloat window.
        return Err(format!("Nie udało się przywrócić {id}."));
    }
    save(&changes);
    log::line(format!("tweak {id}: undone"));
    Ok(list())
}

// ── The one thing a restart is for ────────────────────────────────────────────

/// Restarts Explorer; only the user asks for it, nothing calls it on its own
pub fn restart_explorer() -> Result<(), String> {
    let _ = Command::new("taskkill")
        .args(["/F", "/IM", "explorer.exe"])
        .creation_flags(CREATE_NO_WINDOW.0)
        .output();
    std::thread::sleep(Duration::from_millis(800));
    Command::new("explorer.exe")
        .creation_flags(CREATE_NO_WINDOW.0)
        .spawn()
        .map_err(|e| format!("explorer: {e}"))?;
    log::line("explorer restarted from the tweaks tab".to_string());
    Ok(())
}

/// Whether this process can write the machine hive; opens the key and writes nothing
pub fn is_elevated() -> bool {
    registry::open(HKEY_LOCAL_MACHINE, TELEMETRY_POLICY, true, KEY_SET_VALUE).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_row_has_a_unique_id_and_a_known_group() {
        let mut ids: Vec<&str> = TWEAKS.iter().map(|tweak| tweak.id).collect();
        ids.sort_unstable();
        let before = ids.len();
        ids.dedup();
        assert_eq!(before, ids.len(), "an id is written twice");
        for tweak in TWEAKS {
            assert!(
                matches!(tweak.group, "explorer" | "taskbar" | "privacy"),
                "{} has group {}",
                tweak.id,
                tweak.group
            );
            assert!(!tweak.name.is_empty() || matches!(tweak.kind, Kind::Marker));
        }
    }

    #[test]
    fn on_and_off_are_never_the_same_number() {
        for tweak in TWEAKS {
            if let Kind::Dword { on, off } = tweak.kind {
                assert_ne!(on, off, "{} would write the same value both ways", tweak.id);
            }
        }
    }

    #[test]
    fn the_polarity_is_what_the_window_would_expect() {
        // The row carries the number; the window only ever says on
        let bing = TWEAKS.iter().find(|t| t.id == "privacy.bing").unwrap();
        let copilot = TWEAKS.iter().find(|t| t.id == "privacy.copilot").unwrap();
        let silent = TWEAKS.iter().find(|t| t.id == "privacy.silentapps").unwrap();
        assert_eq!(bing.kind_on(), 1);
        assert_eq!(copilot.kind_on(), 1);
        assert_eq!(silent.kind_on(), 0);
    }

    #[test]
    fn an_unknown_id_is_refused_rather_than_guessed() {
        assert!(find("privacy.something.else").is_err());
        assert!(find("").is_err());
        assert!(find("privacy.bing").is_ok());
    }

    #[test]
    fn the_classic_menu_is_a_marker_on_both_mechanisms() {
        // The machine block is what 24H2 reads; the same switch writes the user override
        let row = find("explorer.classicmenu").expect("the classic menu row");
        assert!(matches!(row.kind, Kind::Marker));
        assert_eq!(row.name, NEW_MENU_CLSID);
        assert_eq!(row.path, CLASSIC_MENU_BLOCKED);
        assert!(row.machine, "the block lives in the machine hive");
        let script = elevated_script(row, true);
        assert!(script.contains("{e2bf9676-5f8f-435c-97eb-11607a5bedf7}"));
        assert!(script.contains("HKEY_LOCAL_MACHINE"));
        // The user half is written by the app: PowerShell refused an empty value name
        assert!(!script.contains("HKEY_CURRENT_USER"));
    }

    #[test]
    fn the_elevated_script_names_only_the_row_it_was_given() {
        // No row needs admin today, so the script is tested against a machine row shape
        let row = Tweak {
            id: "probe.machine",
            group: "privacy",
            machine: true,
            path: TELEMETRY_POLICY,
            name: "AllowTelemetry",
            kind: Kind::Dword { on: 0, off: 1 },
            restart: false,
        };
        let on = elevated_script(&row, true);
        let off = elevated_script(&row, false);
        assert!(on.contains("AllowTelemetry"));
        assert!(on.contains("-Value 0 "));
        assert!(off.contains("-Value 1 "));
        assert!(on.contains("HKEY_LOCAL_MACHINE"));
        // A user-level row has no business in an administrator script
        assert!(!on.contains("ShowRecent"));
    }

    impl Tweak {
        /// The number the row writes when the switch goes on
        fn kind_on(&self) -> u32 {
            match self.kind {
                Kind::Dword { on, .. } => on,
                Kind::Marker => 1,
                // The first value is the on state, the same one is_on reads
                Kind::Choice { values } => values[0],
            }
        }
    }
}
