// what this PC really starts with Windows, read from Windows itself

use std::collections::HashMap;
use std::path::Path;

use serde::{Deserialize, Serialize};
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{ERROR_MORE_DATA, ERROR_SUCCESS};
use windows::Win32::System::Environment::ExpandEnvironmentStringsW;
use windows::Win32::System::Registry::{
    RegCloseKey, RegEnumKeyExW, RegEnumValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_QUERY_VALUE, KEY_READ, KEY_SET_VALUE, KEY_WOW64_64KEY,
    REG_BINARY, REG_DWORD, REG_EXPAND_SZ, REG_SAM_FLAGS, REG_SZ, REG_VALUE_TYPE,
};

/// The three Run keys, with the view each has to be read in
const RUN_KEYS: &[(HKEY, &str, &str, u32)] = &[
    (
        HKEY_CURRENT_USER,
        "Software\\Microsoft\\Windows\\CurrentVersion\\Run",
        "user",
        0,
    ),
    (
        HKEY_LOCAL_MACHINE,
        "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Run",
        "machine",
        KEY_WOW64_64KEY.0,
    ),
    (
        HKEY_LOCAL_MACHINE,
        "SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Run",
        "machine, 32-bit",
        KEY_WOW64_64KEY.0,
    ),
];

/// Task Manager's switch per entry, first byte 2 or 6 on, 3 or 7 off
const SWITCH_KEYS: &[(HKEY, &str, u32)] = &[
    (
        HKEY_CURRENT_USER,
        "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run",
        0,
    ),
    (
        HKEY_CURRENT_USER,
        "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run32",
        0,
    ),
    (
        HKEY_CURRENT_USER,
        "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\StartupFolder",
        0,
    ),
    (
        HKEY_LOCAL_MACHINE,
        "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run",
        KEY_WOW64_64KEY.0,
    ),
    (
        HKEY_LOCAL_MACHINE,
        "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\StartupFolder",
        KEY_WOW64_64KEY.0,
    ),
];

/// A key that closes itself, an early return cannot leak it
struct Key(HKEY);

impl Drop for Key {
    fn drop(&mut self) {
        let _ = unsafe { RegCloseKey(self.0) };
    }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn open(root: HKEY, sub: &str, view: u32) -> Option<Key> {
    let path = wide(sub);
    let mut out = HKEY::default();
    let flags = REG_SAM_FLAGS(KEY_READ.0 | view);
    if unsafe { RegOpenKeyExW(root, PCWSTR(path.as_ptr()), None, flags, &mut out) } != ERROR_SUCCESS
    {
        return None;
    }
    Some(Key(out))
}

/// Value names in a key, reading their data is left to `read`
fn names(key: &Key) -> Vec<String> {
    let mut out = Vec::new();
    let mut index = 0u32;
    loop {
        let mut buffer = [0u16; 512];
        let mut len = buffer.len() as u32;
        let status = unsafe {
            RegEnumValueW(
                key.0,
                index,
                Some(PWSTR(buffer.as_mut_ptr())),
                &mut len,
                None,
                None,
                None,
                None,
            )
        };
        if status != ERROR_SUCCESS {
            break;
        }
        out.push(String::from_utf16_lossy(&buffer[..len as usize]));
        index += 1;
    }
    out
}

/// Subkey names, the services key is a folder of them
fn subkeys(key: &Key) -> Vec<String> {
    let mut out = Vec::new();
    let mut index = 0u32;
    loop {
        let mut buffer = [0u16; 512];
        let mut len = buffer.len() as u32;
        let status = unsafe {
            RegEnumKeyExW(
                key.0,
                index,
                Some(windows::core::PWSTR(buffer.as_mut_ptr())),
                &mut len,
                None,
                None,
                None,
                None,
            )
        };
        if status != ERROR_SUCCESS {
            break;
        }
        out.push(String::from_utf16_lossy(&buffer[..len as usize]));
        index += 1;
    }
    out
}

/// One value as raw bytes, the size is asked for first so nothing is cut
fn read(key: &Key, name: &str) -> Option<(REG_VALUE_TYPE, Vec<u8>)> {
    let path = wide(name);
    let mut kind = REG_VALUE_TYPE(0);
    let mut len = 0u32;
    let status = unsafe {
        RegQueryValueExW(
            key.0,
            PCWSTR(path.as_ptr()),
            None,
            Some(&mut kind),
            None,
            Some(&mut len),
        )
    };
    if status != ERROR_SUCCESS && status != ERROR_MORE_DATA {
        return None;
    }
    let mut data = vec![0u8; len as usize];
    let status = unsafe {
        RegQueryValueExW(
            key.0,
            PCWSTR(path.as_ptr()),
            None,
            Some(&mut kind),
            Some(data.as_mut_ptr()),
            Some(&mut len),
        )
    };
    if status != ERROR_SUCCESS {
        return None;
    }
    data.truncate(len as usize);
    Some((kind, data))
}

/// `%ProgramFiles%\x` in the registry is `C:\Program Files\x` on disk
fn expand(text: &str) -> String {
    let source = wide(text);
    let needed = unsafe { ExpandEnvironmentStringsW(PCWSTR(source.as_ptr()), None) };
    if needed == 0 {
        return text.to_string();
    }
    let mut out = vec![0u16; needed as usize];
    let written = unsafe { ExpandEnvironmentStringsW(PCWSTR(source.as_ptr()), Some(&mut out)) };
    if written == 0 {
        return text.to_string();
    }
    let end = out.iter().position(|c| *c == 0).unwrap_or(out.len());
    String::from_utf16_lossy(&out[..end])
}

fn text_of(kind: REG_VALUE_TYPE, data: &[u8]) -> Option<String> {
    if kind != REG_SZ && kind != REG_EXPAND_SZ {
        return None;
    }
    let mut utf16: Vec<u16> = data
        .chunks_exact(2)
        .map(|pair| u16::from_le_bytes([pair[0], pair[1]]))
        .collect();
    while utf16.last() == Some(&0) {
        utf16.pop();
    }
    let raw = String::from_utf16_lossy(&utf16);
    // expanded either way, a plain path with no `%` comes back unchanged
    Some(expand(&raw))
}

fn dword_of(kind: REG_VALUE_TYPE, data: &[u8]) -> Option<u32> {
    if kind != REG_DWORD || data.len() < 4 {
        return None;
    }
    Some(u32::from_le_bytes([data[0], data[1], data[2], data[3]]))
}

/// Task Manager's switch, 2 and 6 on, 3 and 7 off, anything else stays out
fn switch_state(byte: u8) -> Option<bool> {
    match byte {
        2 | 6 => Some(true),
        3 | 7 => Some(false),
        _ => None,
    }
}

/// The switch per name, keyed in lower case since Windows ignores case
fn switches() -> HashMap<String, bool> {
    let mut out: HashMap<String, bool> = HashMap::new();
    for (root, path, view) in SWITCH_KEYS {
        let Some(key) = open(*root, path, *view) else {
            continue;
        };
        for name in names(&key) {
            if name.is_empty() {
                continue;
            }
            let Some((kind, data)) = read(&key, &name) else {
                continue;
            };
            if kind != REG_BINARY || data.is_empty() {
                continue;
            }
            if let Some(on) = switch_state(data[0]) {
                out.entry(name.to_lowercase()).or_insert(on);
            }
        }
    }
    out
}

/// The executable a command line starts, only when it is an absolute path
fn program_of(command: &str) -> Option<String> {
    let trimmed = command.trim();
    let raw = if let Some(rest) = trimmed.strip_prefix('"') {
        rest.split('"').next()?
    } else {
        trimmed.split_whitespace().next()?
    };
    let path = expand(raw);
    let looks_absolute = path.len() > 3 && (path.as_bytes()[1] == b':' || path.starts_with("\\\\"));
    looks_absolute.then_some(path)
}

/// How the program behind an entry looks on disk
fn file_state(program: Option<&str>) -> &'static str {
    match program {
        Some(path) if Path::new(path).exists() => "file present",
        Some(_) => "file MISSING",
        None => "file unknown",
    }
}

fn run_entries() -> Vec<String> {
    let switch = switches();
    let mut out = Vec::new();
    for (root, path, label, view) in RUN_KEYS {
        let Some(key) = open(*root, path, *view) else {
            continue;
        };
        for name in names(&key) {
            if name.is_empty() {
                continue;
            }
            let command = read(&key, &name)
                .and_then(|(kind, data)| text_of(kind, &data))
                .unwrap_or_default();
            // No switch recorded means Windows has it on: the switch only appears
            // once something has been flipped in Task Manager.
            let on = switch.get(&name.to_lowercase()).copied().unwrap_or(true);
            let program = program_of(&command);
            out.push(format!(
                "- {name} ({label}) {}, {} — {}",
                if on { "on" } else { "off" },
                file_state(program.as_deref()),
                command.trim()
            ));
        }
    }
    out
}

/// The Startup folders: shortcuts, whose target is not read here, .lnk resolution
/// is a COM job, and the name is what the Task Manager list shows anyway.
fn folder_entries() -> Vec<String> {
    let switch = switches();
    let mut out = Vec::new();
    for (dir, label) in [
        (
            "%APPDATA%\\Microsoft\\Windows\\Start Menu\\Programs\\Startup",
            "user",
        ),
        (
            "%ProgramData%\\Microsoft\\Windows\\Start Menu\\Programs\\Startup",
            "machine",
        ),
    ] {
        let full = expand(dir);
        let Ok(entries) = std::fs::read_dir(&full) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with('.') || name.to_lowercase() == "desktop.ini" {
                continue;
            }
            let on = switch.get(&name.to_lowercase()).copied().unwrap_or(true);
            out.push(format!(
                "- {name} ({label}) {}",
                if on { "on" } else { "off" }
            ));
        }
    }
    out
}

/// Services set to start on their own, Microsoft's own left out: their paths say
/// Services set to start on their own, Microsoft's left out
fn service_entries() -> Vec<String> {
    let mut out = Vec::new();
    let Some(root) = open(
        HKEY_LOCAL_MACHINE,
        "SYSTEM\\CurrentControlSet\\Services",
        KEY_WOW64_64KEY.0,
    ) else {
        return out;
    };
    for name in subkeys(&root) {
        let Some(key) = open(
            HKEY_LOCAL_MACHINE,
            &format!("SYSTEM\\CurrentControlSet\\Services\\{name}"),
            KEY_WOW64_64KEY.0,
        ) else {
            continue;
        };
        let start = read(&key, "Start").and_then(|(kind, data)| dword_of(kind, &data));
        // 0 boot, 1 system, 2 auto, anything else waits to be asked
        if !matches!(start, Some(0..=2)) {
            continue;
        }
        let Some(command) = read(&key, "ImagePath").and_then(|(kind, data)| text_of(kind, &data))
        else {
            continue;
        };
        let low = command.to_lowercase();
        // Windows' own plumbing and Defender, forty services nobody can act on
        let windows_own = low.contains("\\windows\\")
            || low.contains("\\system32")
            || low.starts_with("\\systemroot")
            || low.contains("system32\\")
            || low.contains("microsoft")
            || low.starts_with('\\');
        if windows_own {
            continue;
        }
        let program = program_of(&command);
        let boots = match start {
            Some(0) => "boot",
            Some(1) => "system",
            _ => "auto",
        };
        out.push(format!(
            "- {name} [{boots}] {} — {}",
            file_state(program.as_deref()),
            command.trim()
        ));
    }
    out
}

/// One entry the Autostart tab can switch. The text below is what the model reads; this is what a
/// list with buttons needs, built from the same two sources and the same switch map.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub name: String,
    /// `user` or `machine`, where the entry lives and who it belongs to.
    pub source: String,
    /// The command as Windows has it, or the shortcut's path for a Startup folder entry.
    pub command: String,
    /// Task Manager's own switch, `false` when the entry is off
    pub on: bool,
    /// The program is no longer on disk, so this entry starts nothing
    pub missing: bool,
    /// i18n key explaining this entry, empty for most
    pub hint: String,
    /// The task path `schtasks` needs, a bare name only finds tasks in the root
    pub id: String,
}

/// A one-line description for the entries whose names say nothing
fn hint_for(name: &str) -> &'static str {
    let lower = name.to_lowercase();
    if lower.starts_with("startcn") || lower.starts_with("startdvr") || lower.contains("amd") {
        "startup.hint.amd"
    } else if lower.starts_with("cua-driver") || lower.starts_with("hermes") {
        "startup.hint.hermes"
    } else if lower.starts_with("googleupdate") {
        "startup.hint.google"
    } else if lower.starts_with("ghelper") || lower.contains("_fix") || lower.contains("asus") {
        "startup.hint.asus"
    } else if lower.starts_with("rtkaud") || lower.starts_with("realtek") {
        "startup.hint.realtek"
    } else {
        ""
    }
}

/// Windows' own components live in the Windows folder, and switching one off is how a machine
/// ends up without its security tray or its audio. They are not offered at all.
fn windows_owned(program: &str) -> bool {
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".to_string());
    program
        .to_lowercase()
        .starts_with(&format!("{}\\", windir.to_lowercase()))
}

/// Scheduled tasks Windows starts at logon, minus Microsoft's own
fn task_entries() -> Vec<Entry> {
    // only tasks this user owns, a group or SYSTEM task refuses `schtasks /Change`
    let script = "$ErrorActionPreference='SilentlyContinue'; $me=[Security.Principal.WindowsIdentity]::GetCurrent(); \
        Get-ScheduledTask | Where-Object { \
          $_.TaskPath -notlike '\\Microsoft\\*' -and \
          -not $_.Principal.GroupId -and \
          ($_.Principal.UserId -in @($me.Name, $me.Name.Split('\\')[-1], $me.User.Value)) -and \
          ($_.Triggers | Where-Object { $_.CimClass.CimClassName -eq 'MSFT_TaskLogonTrigger' -or $_.CimClass.CimClassName -eq 'MSFT_TaskBootTrigger' }) \
        } | ForEach-Object { \"{0}`t{1}`t{2}\" -f $_.TaskName, $_.TaskPath, $_.State }";
    let Ok(out) = crate::debloat::powershell(script) else {
        return Vec::new();
    };
    out.lines()
        .filter_map(|line| {
            let mut parts = line.split('\t');
            let name = parts.next()?.trim();
            if name.is_empty() {
                return None;
            }
            let path = parts.next().unwrap_or("\\").trim();
            // `Ready` and `Running` are on, `Disabled` is off
            let state = parts.next().unwrap_or_default().trim();
            Some(Entry {
                name: name.to_string(),
                source: "task".to_string(),
                hint: hint_for(name).to_string(),
                id: format!("{path}{name}"),
                command: String::new(),
                on: !state.eq_ignore_ascii_case("Disabled"),
                missing: false,
            })
        })
        .collect()
}

/// Everything Windows would start at logon, in one list the window draws
pub fn list() -> Vec<Entry> {
    let switch = switches();
    let mut out = Vec::new();
    for (root, path, label, view) in RUN_KEYS {
        let Some(key) = open(*root, path, *view) else {
            continue;
        };
        for name in names(&key) {
            if name.is_empty() {
                continue;
            }
            let command = read(&key, &name)
                .and_then(|(kind, data)| text_of(kind, &data))
                .unwrap_or_default();
            let program = program_of(&command);
            if program.as_deref().map(windows_owned).unwrap_or(false) {
                continue;
            }
            out.push(Entry {
                on: switch.get(&name.to_lowercase()).copied().unwrap_or(true),
                missing: matches!(file_state(program.as_deref()), "file MISSING"),
                hint: hint_for(&name).to_string(),
                id: String::new(),
                name,
                source: label.to_string(),
                command: command.trim().to_string(),
            });
        }
    }
    for (dir, label) in FOLDER_KEYS {
        let full = expand(dir);
        let Ok(entries) = std::fs::read_dir(&full) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with('.') || name.to_lowercase() == "desktop.ini" {
                continue;
            }
            out.push(Entry {
                on: switch.get(&name.to_lowercase()).copied().unwrap_or(true),
                missing: false,
                hint: hint_for(&name).to_string(),
                id: String::new(),
                command: entry.path().to_string_lossy().to_string(),
                name,
                source: label.to_string(),
            });
        }
    }
    out.extend(task_entries());
    // named like the windows are read, user entries then the machine's
    out.sort_by(|a, b| {
        let rank = |source: &str| if source.starts_with("user") { 0 } else { 1 };
        rank(&a.source)
            .cmp(&rank(&b.source))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    out
}

/// Turns one entry on or off the way Task Manager does
pub fn set(id: &str, name: &str, on: bool) -> Result<(), String> {
    // a task has its own switch in Task Scheduler, the approval byte means nothing
    // the path is what `schtasks` needs, a task in a subfolder is invisible by name
    if !id.is_empty() {
        return set_task(id, on);
    }
    if is_task(name) {
        return set_task(name, on);
    }
    switch(name, on)
}

/// True when Windows has a task by that name, `schtasks` beats a PowerShell round trip
fn is_task(name: &str) -> bool {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    std::process::Command::new("schtasks.exe")
        .args(["/Query", "/TN", name])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map(|out| out.status.success())
        .unwrap_or(false)
}

fn set_task(name: &str, on: bool) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let verb = if on { "/ENABLE" } else { "/DISABLE" };
    let output = std::process::Command::new("schtasks.exe")
        .args(["/Change", "/TN", name, verb])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .map_err(|e| format!("schtasks: {e}"))?;
    if output.status.success() {
        crate::log::line(format!("startup task {}: {name}", if on { "on" } else { "off" }));
        Ok(())
    } else {
        let err = String::from_utf8_lossy(&output.stderr).trim().to_string();
        Err(if err.is_empty() {
            format!("schtasks exit {:?}", output.status.code())
        } else {
            err
        })
    }
}

/// The two Startup folders, shared by the readers and the switch
const FOLDER_KEYS: &[(&str, &str)] = &[
    (
        "%APPDATA%\\Microsoft\\Windows\\Start Menu\\Programs\\Startup",
        "user",
    ),
    (
        "%ProgramData%\\Microsoft\\Windows\\Start Menu\\Programs\\Startup",
        "machine",
    ),
];

/// Opens a key for writing, only the StartupApproved keys are ever written
fn open_write(root: HKEY, sub: &str) -> Option<Key> {
    let path = wide(sub);
    let mut out = HKEY::default();
    if unsafe { RegOpenKeyExW(root, PCWSTR(path.as_ptr()), None, KEY_SET_VALUE, &mut out) }
        != ERROR_SUCCESS
    {
        return None;
    }
    Some(Key(out))
}

/// Opens a key read-write, only to put one entry's switch back
fn open_read_write(root: HKEY, sub: &str) -> Option<Key> {
    let path = wide(sub);
    let mut out = HKEY::default();
    if unsafe {
        RegOpenKeyExW(
            root,
            PCWSTR(path.as_ptr()),
            None,
            KEY_QUERY_VALUE | KEY_SET_VALUE,
            &mut out,
        )
    } != ERROR_SUCCESS
    {
        return None;
    }
    Some(Key(out))
}

/// Our own Run command, when there is one, so an older exe is not counted as running
pub(crate) fn own_run_command(name: &str) -> Option<String> {
    const RUN: &str = "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Run";
    let key = open_read_write(HKEY_CURRENT_USER, RUN)?;
    let (_, data) = read(&key, name)?;
    let text = String::from_utf16_lossy(
        &data
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect::<Vec<u16>>(),
    );
    Some(text.trim_end_matches('\0').to_string())
}

/// Puts Task Manager's switch back on, only when it is off
pub(crate) fn switch_on_if_off(name: &str) -> bool {
    const APPROVED: &str =
        "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run";
    let Some(key) = open_read_write(HKEY_CURRENT_USER, APPROVED) else {
        return false;
    };
    let off = read(&key, name)
        .map(|(_, data)| data.first() == Some(&3))
        .unwrap_or(false);
    if !off {
        return false;
    }
    switch(name, true).is_ok()
}

/// Switches an entry off the way Task Manager does, first byte 3, the Run value untouched
pub(crate) fn disable(name: &str) -> Result<(), String> {
    switch(name, false)
}

/// Writes the switch, `2` on and `3` off
fn switch(name: &str, on: bool) -> Result<(), String> {
    let name = name.trim();
    if name.is_empty() {
        // i18n-ok: model-facing error, translated where it is shown
        return Err("Puste.".to_string());
    }
    let mut data = [0u8; 12];
    data[0] = if on { 2 } else { 3 };
    let mut written = false;
    for (root, path) in [
        (
            HKEY_CURRENT_USER,
            "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run",
        ),
        (
            HKEY_CURRENT_USER,
            "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\StartupFolder",
        ),
        (
            HKEY_LOCAL_MACHINE,
            "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run",
        ),
    ] {
        let Some(key) = open_write(root, path) else {
            continue;
        };
        let wide_name = wide(name);
        let result = unsafe {
            RegSetValueExW(
                key.0,
                PCWSTR(wide_name.as_ptr()),
                None,
                REG_BINARY,
                Some(&data),
            )
        };
        if result == ERROR_SUCCESS {
            written = true;
        }
    }
    // the Startup folders are switched by file name, the same string
    if written {
        crate::log::line(format!(
            "startup switched {}: {name}",
            if on { "on" } else { "off" }
        ));
        Ok(())
    } else {
        Err(format!(
            // i18n-ok: model-facing error, translated where it is shown
            "Nie udało się {} wpisu {name}.",
            // i18n-ok: the verb follows the switch direction asked for
            if on { "włączyć" } else { "wyłączyć" }
        ))
    }
}

/// The two facts a health scan wants, read from the same lists `text()` prints
pub(crate) fn health_facts() -> (usize, Vec<String>) {
    let mut enabled = 0usize;
    let mut leftovers = Vec::new();
    for line in run_entries().into_iter().chain(folder_entries()) {
        let mut parts = line.splitn(2, ", ");
        let head = parts.next().unwrap_or_default();
        let tail = parts.next().unwrap_or_default();
        if !head.ends_with(" on") {
            continue;
        }
        enabled += 1;
        if tail.starts_with("file MISSING") {
            // `- Name (user) on` → `Name`
            let name = head
                .trim_start_matches("- ")
                .split(" (")
                .next()
                .unwrap_or_default()
                .trim();
            if !name.is_empty() {
                leftovers.push(name.to_string());
            }
        }
    }
    (enabled, leftovers)
}

/// Whether a registry key exists, any view
pub(crate) fn key_exists(path: &str) -> bool {
    open(HKEY_LOCAL_MACHINE, path, KEY_WOW64_64KEY.0).is_some()
}

/// The whole picture as text, for the model and for `oczi.exe --startup`
pub fn text() -> String {
    let mut out = String::new();
    out.push_str("What starts with this PC (read from Windows just now).\n\n");

    out.push_str(
        "Registry Run entries. \"on\"/\"off\" is the Task Manager switch; \"file MISSING\" \
         means the program is not on the disk any more, so the entry starts nothing:\n",
    );
    let runs = run_entries();
    if runs.is_empty() {
        out.push_str("- (none)\n");
    } else {
        for line in runs {
            out.push_str(&line);
            out.push('\n');
        }
    }

    out.push_str("\nStartup folders:\n");
    let folders = folder_entries();
    if folders.is_empty() {
        out.push_str("- (nothing)\n");
    } else {
        for line in folders {
            out.push_str(&line);
            out.push('\n');
        }
    }

    // the window's own view, Windows components left out
    out.push_str("\nAutostart tab (Windows' own components left out):\n");
    let listed = list();
    if listed.is_empty() {
        out.push_str("- (nothing)\n");
    } else {
        for entry in listed {
            out.push_str(&format!(
                "- {} ({}){}{}\n",
                entry.name,
                entry.source,
                if entry.on { "" } else { ", off" },
                if entry.hint.is_empty() {
                    String::new()
                } else {
                    format!(" — {}", entry.hint)
                }
            ));
        }
    }

    out.push_str("\nServices that start on their own (Microsoft's own left out):\n");
    let services = service_entries();
    if services.is_empty() {
        out.push_str("- (none)\n");
    } else {
        for line in services {
            out.push_str(&line);
            out.push('\n');
        }
    }

    out.push_str(
        "\nOnly an entry that is on and whose file is present actually starts. An entry \
         switched off in Task Manager does nothing, and one whose file is gone is a \
         leftover of an uninstalled program.",
    );
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn takes_the_program_out_of_a_command_line() {
        assert_eq!(
            program_of("\"C:\\Program Files\\Riot Vanguard\\vgtray.exe\"").as_deref(),
            Some("C:\\Program Files\\Riot Vanguard\\vgtray.exe")
        );
        assert_eq!(
            program_of("D:\\Gry\\Steam\\steam.exe -silent").as_deref(),
            Some("D:\\Gry\\Steam\\steam.exe")
        );
        // a bare name is not a path, nothing can be said about the file
        assert_eq!(program_of("steam.exe -silent"), None);
    }

    #[test]
    fn reads_the_switch_out_of_its_binary_value() {
        for (byte, expected) in [
            (2u8, Some(true)),
            (6, Some(true)),
            (3, Some(false)),
            (7, Some(false)),
            (0, None),
            (9, None),
        ] {
            assert_eq!(switch_state(byte), expected);
        }
    }

    #[test]
    fn skips_expandable_and_plain_strings_the_same_way() {
        let bytes: Vec<u8> = "C:\\x.exe\0"
            .encode_utf16()
            .flat_map(|c| c.to_le_bytes())
            .collect();
        assert_eq!(text_of(REG_SZ, &bytes).as_deref(), Some("C:\\x.exe"));
        assert_eq!(text_of(REG_DWORD, &bytes), None);
    }
}
