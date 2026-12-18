// Cleaning: the temp folder and Recycle Bin, then the sweep of cache folders and update leftovers.
// Every number reported here is a measured difference, and every byte that stayed comes back with
// the reason it stayed: held open by a running program, refused by Windows, or too fresh to touch.

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};
use windows::core::PCWSTR;
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::UI::Shell::{
    IsUserAnAdmin, SHEmptyRecycleBinW, SHQueryRecycleBinW, SHQUERYRBINFO,
};

use crate::log;

/// Files younger than this stay in the temp folder: whatever wrote them may still be reading them
const TEMP_MIN_AGE: Duration = Duration::from_secs(24 * 60 * 60);

// ── Temp folder and Recycle Bin ──────────────────────────────────────────────

/// What is lying around, in bytes.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Sizes {
    /// The user %TEMP% files old enough to sweep, summed
    pub temp: u64,
    pub recycle: u64,
    pub recycle_items: u64,
}

/// Outcome of one sweep: what was freed and what Windows would not let go
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Freed {
    pub temp: u64,
    pub recycle: u64,
    /// Files another program holds open or Windows refused, left where they are
    pub skipped: u64,
}

fn temp_dir() -> Option<PathBuf> {
    std::env::var_os("TEMP")
        .or_else(|| std::env::var_os("TMP"))
        .map(PathBuf::from)
        .filter(|path| path.is_dir())
}

/// Recycle Bin accounting from the shell, not guessed from $Recycle.Bin
fn recycle() -> (u64, u64) {
    let mut info = SHQUERYRBINFO {
        cbSize: std::mem::size_of::<SHQUERYRBINFO>() as u32,
        i64Size: 0,
        i64NumItems: 0,
    };
    // A null path asks about every drive at once.
    let asked = unsafe { SHQueryRecycleBinW(PCWSTR::null(), &mut info) };
    if asked.is_err() {
        return (0, 0);
    }
    (info.i64Size.max(0) as u64, info.i64NumItems.max(0) as u64)
}

pub fn scan() -> Sizes {
    let temp = temp_dir()
        .map(|dir| measure(&dir, TEMP_MIN_AGE).0)
        .unwrap_or(0);
    let (recycle, recycle_items) = recycle();
    log::line(format!(
        "clean scan: {temp} B temp, {recycle} B in {} recycled items",
        recycle_items
    ));
    Sizes {
        temp,
        recycle,
        recycle_items,
    }
}

/// Empties the temp folder of what is old enough and reports the measured difference
fn empty_temp() -> (u64, Pass) {
    let Some(dir) = temp_dir() else {
        return (0, Pass::default());
    };
    let before = size_of(&dir);
    let pass = sweep_tree(&dir, TEMP_MIN_AGE);
    let after = size_of(&dir);
    (before.saturating_sub(after), pass)
}

/// Empties the Recycle Bin without the dialog, then measures both piles again.
pub fn run() -> Freed {
    let (temp, pass) = empty_temp();
    let (recycle_before, _) = recycle();
    // SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND
    let emptied = unsafe { SHEmptyRecycleBinW(None, PCWSTR::null(), 0x7) };
    if let Err(e) = emptied {
        log::line(format!("clean: recycle bin refused: {e}"));
    }
    let (recycle_after, _) = recycle();
    let freed = Freed {
        temp,
        recycle: recycle_before.saturating_sub(recycle_after),
        skipped: pass.left(),
    };
    log::line(format!(
        "clean run: {} B freed ({} B temp, {} B recycle), {} B skipped, {} locked, {} refused",
        freed.temp + freed.recycle,
        freed.temp,
        freed.recycle,
        freed.skipped,
        pass.locked,
        pass.denied
    ));
    freed
}

// ── Walking and deleting ─────────────────────────────────────────────────────

/// A junction, a symlink or any other reparse point. Its target is somebody else's folder, so the
/// walk never enters one and the sweep never deletes through one.
fn is_link(meta: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    meta.file_attributes() & 0x400 != 0 // FILE_ATTRIBUTE_REPARSE_POINT
}

/// Every file under dir with its size and whether it is old enough to sweep, plus every folder
/// below it, deepest first, so empty ones can be pruned after the files are gone.
fn walk(dir: &Path, min_age: Duration) -> (Vec<(PathBuf, u64, bool)>, Vec<PathBuf>) {
    let cutoff = if min_age.is_zero() {
        None
    } else {
        std::time::SystemTime::now().checked_sub(min_age)
    };
    let mut files = Vec::new();
    let mut dirs = Vec::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(next) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&next) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            // `DirEntry::metadata` does not follow a link on Windows, so this is the link itself
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if is_link(&meta) {
                continue;
            }
            if meta.is_dir() {
                stack.push(path.clone());
                dirs.push(path);
            } else {
                let old = match cutoff {
                    None => true,
                    Some(at) => meta.modified().map(|when| when <= at).unwrap_or(true),
                };
                files.push((path, meta.len(), old));
            }
        }
    }
    dirs.sort_by_key(|dir| std::cmp::Reverse(dir.components().count()));
    (files, dirs)
}

/// Summed size and file count under dir, counted the way the sweep deletes
fn measure(dir: &Path, min_age: Duration) -> (u64, u64) {
    let (files, _) = walk(dir, min_age);
    let bytes = files
        .iter()
        .filter(|(_, _, old)| *old)
        .map(|(_, len, _)| *len)
        .sum();
    let count = files.iter().filter(|(_, _, old)| *old).count() as u64;
    (bytes, count)
}

/// Sums one folder; unreadable entries count as zero, not an error
fn size_of(dir: &Path) -> u64 {
    measure(dir, Duration::ZERO).0
}

fn measure_dirs(dirs: &[PathBuf]) -> u64 {
    dirs.iter().map(|dir| size_of(dir)).sum()
}

/// What one folder's pass did: bytes and files gone, and what stayed with the reason
#[derive(Debug, Clone, Default)]
struct Pass {
    files: u64,
    /// Bytes a running program still holds open
    locked: u64,
    locked_files: u64,
    /// Bytes Windows refused for another reason (permissions, ownership)
    denied: u64,
    denied_files: u64,
}

impl Pass {
    fn add(&mut self, other: Pass) {
        self.files += other.files;
        self.locked += other.locked;
        self.locked_files += other.locked_files;
        self.denied += other.denied;
        self.denied_files += other.denied_files;
    }

    fn left(&self) -> u64 {
        self.locked + self.denied
    }
}

/// A sharing or lock violation: another program has the file open
fn held_open(code: Option<i32>) -> bool {
    matches!(code, Some(32) | Some(33))
}

/// A read-only cache file goes once its attribute is cleared; one that is not read-only is left
fn clear_readonly(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    let mut perms = meta.permissions();
    if !perms.readonly() {
        return false;
    }
    #[allow(clippy::permissions_set_readonly_false)]
    perms.set_readonly(false);
    std::fs::set_permissions(path, perms).is_ok()
}

/// Deletes every file under root that is old enough, one file at a time: a file another program
/// holds open is left behind with its bytes counted instead of taking its whole folder down with
/// it. Empty subfolders are removed afterwards; the root itself stays, its owner expects the path.
fn sweep_tree(root: &Path, min_age: Duration) -> Pass {
    let (files, dirs) = walk(root, min_age);
    let mut pass = Pass::default();
    for (path, len, old) in files {
        if !old {
            continue;
        }
        let outcome = match std::fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(_) if clear_readonly(&path) => std::fs::remove_file(&path),
            Err(e) => Err(e),
        };
        match outcome {
            Ok(()) => pass.files += 1,
            Err(e) => {
                if held_open(e.raw_os_error()) {
                    pass.locked += len;
                    pass.locked_files += 1;
                } else {
                    pass.denied += len;
                    pass.denied_files += 1;
                }
            }
        }
    }
    for dir in dirs {
        // Only succeeds when the folder is now empty, which is the whole point
        let _ = std::fs::remove_dir(&dir);
    }
    pass
}

/// Empties a folder's contents and keeps the folder itself: caches regenerate and their owner
/// expects the path to exist. Returns what stayed behind.
#[cfg(test)]
fn empty_contents(dir: &Path) -> u64 {
    sweep_tree(dir, Duration::ZERO).left()
}

// ── Reading the machine ──────────────────────────────────────────────────────

fn local_app_data() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
}

fn roaming_app_data() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(PathBuf::from)
}

fn user_profile() -> Option<PathBuf> {
    std::env::var_os("USERPROFILE").map(PathBuf::from)
}

fn program_data() -> Option<PathBuf> {
    std::env::var_os("ProgramData").map(PathBuf::from)
}

fn windows_root() -> PathBuf {
    std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("C:\\Windows"))
}

/// True when the process runs with an administrator token already
pub fn elevated() -> bool {
    unsafe { IsUserAnAdmin().as_bool() }
}

/// Process names running right now, lowercase without `.exe`, as Toolhelp reports them
fn running_exes() -> HashSet<String> {
    let mut out = HashSet::new();
    let Ok(snapshot) = (unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else {
        return out;
    };
    let mut entry = PROCESSENTRY32W {
        dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    if unsafe { Process32FirstW(snapshot, &mut entry) }.is_ok() {
        loop {
            let end = entry
                .szExeFile
                .iter()
                .position(|c| *c == 0)
                .unwrap_or(entry.szExeFile.len());
            let name = String::from_utf16_lossy(&entry.szExeFile[..end]);
            let bare = name.trim_end_matches(".exe").to_ascii_lowercase();
            if !bare.is_empty() {
                out.insert(bare);
            }
            if unsafe { Process32NextW(snapshot, &mut entry) }.is_err() {
                break;
            }
        }
    }
    let _ = unsafe { windows::Win32::Foundation::CloseHandle(snapshot) };
    out
}

fn is_real_dir(path: &Path) -> bool {
    std::fs::symlink_metadata(path)
        .map(|meta| meta.is_dir() && !is_link(&meta))
        .unwrap_or(false)
}

// ── Cache discovery ──────────────────────────────────────────────────────────

/// Folder names a Chromium build keeps its HTTP cache in, side by side in a profile
const CHROMIUM_CACHES: [&str; 3] = ["Cache", "Code Cache", "GPUCache"];

/// Folder names no sweep may ever name: a profile's cookies, logins and site storage
const PROFILE_DATA: [&str; 7] = [
    "cookies",
    "network",
    "local storage",
    "session storage",
    "indexeddb",
    "login data",
    "web data",
];

/// A cache path ends in a folder the sweep knows and carries no profile data anywhere in it
fn allowed_cache_path(path: &Path) -> bool {
    let parts: Vec<String> = path
        .components()
        .filter_map(|part| part.as_os_str().to_str().map(|name| name.to_ascii_lowercase()))
        .collect();
    let leaf_ok = parts
        .last()
        .map(|leaf| {
            leaf.starts_with("webcache")
                || matches!(
                    leaf.as_str(),
                    "cache"
                        | "code cache"
                        | "gpucache"
                        | "cacheddata"
                        | "cachedextensionvsixs"
                        | "cache2"
                        | "_cacache"
                        | "v3-cache"
                        | "npm-cache"
                        | "src"
                        | "data"
                )
        })
        .unwrap_or(false);
    leaf_ok && !parts.iter().any(|part| PROFILE_DATA.contains(&part.as_str()))
}

/// Existing real folders, deduplicated, with anything the guard refuses dropped
fn sweepable(paths: Vec<PathBuf>) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for path in paths {
        if is_real_dir(&path) && allowed_cache_path(&path) && !out.iter().any(|seen| seen == &path) {
            out.push(path);
        }
    }
    out
}

fn cache_dirs(root: &Path, names: &[&str]) -> Vec<PathBuf> {
    sweepable(names.iter().map(|name| root.join(name)).collect())
}

/// True when the folder holds the Chromium layout: `Cache` beside `Code Cache` or `GPUCache`, or a
/// `Cache` with `Cache_Data` inside it
fn looks_like_chromium_profile(parent: &Path) -> bool {
    let has_cache = is_real_dir(&parent.join("Cache"));
    let has_sibling = is_real_dir(&parent.join("Code Cache")) || is_real_dir(&parent.join("GPUCache"));
    (has_cache && has_sibling) || is_real_dir(&parent.join("Cache").join("Cache_Data"))
}

/// The cache folders of a Chromium build found under root. Matching the layout instead of the name
/// alone is what keeps a game's own `Cache` folder and every shader cache out of the sweep.
fn chromium_caches_under(root: &Path, depth: usize) -> Vec<PathBuf> {
    let mut found: Vec<PathBuf> = Vec::new();
    if !is_real_dir(root) {
        return found;
    }
    let mut level = vec![root.to_path_buf()];
    for _ in 0..depth {
        let mut next: Vec<PathBuf> = Vec::new();
        for parent in level {
            let Ok(entries) = std::fs::read_dir(&parent) else {
                continue;
            };
            let dirs: Vec<PathBuf> = entries
                .flatten()
                .filter(|entry| {
                    entry
                        .metadata()
                        .map(|meta| meta.is_dir() && !is_link(&meta))
                        .unwrap_or(false)
                })
                .map(|entry| entry.path())
                .collect();
            if looks_like_chromium_profile(&parent) {
                for dir in &dirs {
                    let name = dir
                        .file_name()
                        .map(|name| name.to_string_lossy().to_string())
                        .unwrap_or_default();
                    if CHROMIUM_CACHES.contains(&name.as_str())
                        && !found.iter().any(|seen| dir.starts_with(seen))
                    {
                        found.push(dir.clone());
                    }
                }
            }
            next.extend(dirs.into_iter().filter(|dir| {
                let name = dir
                    .file_name()
                    .map(|name| name.to_string_lossy().to_string())
                    .unwrap_or_default();
                !CHROMIUM_CACHES.contains(&name.as_str())
            }));
        }
        level = next;
    }
    sweepable(found)
}

/// Cache folders of every profile in a Chromium `User Data` folder: `Default`, `Guest Profile` and
/// every `Profile N` (the WebView2 profiles of the new Teams are named `WV2Profile…`)
fn chromium_profile_caches(user_data: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(user_data) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        let profile = name == "Default"
            || name == "Guest Profile"
            || name.starts_with("Profile ")
            || name.starts_with("WV2Profile");
        if !profile {
            continue;
        }
        out.extend(cache_dirs(&entry.path(), &CHROMIUM_CACHES));
    }
    sweepable(out)
}

/// One app whose cache folders the sweep knows by name: the processes that hold them open, and
/// the folders themselves. Every path comes from a fixed layout, never from a search of the disk.
struct AppCache {
    /// As the window names it when the app is running
    name: &'static str,
    /// Executable names, lowercase, as Toolhelp reports them
    exes: &'static [&'static str],
    paths: Vec<PathBuf>,
}

fn add_cache(
    out: &mut Vec<AppCache>,
    name: &'static str,
    exes: &'static [&'static str],
    paths: Vec<PathBuf>,
) {
    let paths = sweepable(paths);
    if !paths.is_empty() {
        out.push(AppCache { name, exes, paths });
    }
}

/// App caches that regenerate: chat clients, the editor, the music app, Steam's browser and the
/// Chromium inside the game launchers. Offline downloads, logins and game data are never named.
fn app_caches() -> Vec<AppCache> {
    let mut out: Vec<AppCache> = Vec::new();
    let local = local_app_data();
    let roaming = roaming_app_data();

    if let Some(roaming) = &roaming {
        for product in ["discord", "discordptb", "discordcanary"] {
            add_cache(
                &mut out,
                "Discord",
                &["discord", "discordptb", "discordcanary"],
                cache_dirs(&roaming.join(product), &CHROMIUM_CACHES),
            );
        }
        add_cache(
            &mut out,
            "Slack",
            &["slack"],
            cache_dirs(&roaming.join("Slack"), &CHROMIUM_CACHES),
        );
        add_cache(
            &mut out,
            "Teams",
            &["teams", "ms-teams"],
            cache_dirs(&roaming.join("Microsoft").join("Teams"), &CHROMIUM_CACHES),
        );
        let code = roaming.join("Code");
        let mut editor = cache_dirs(&code, &CHROMIUM_CACHES);
        editor.push(code.join("CachedData"));
        editor.push(code.join("CachedExtensionVSIXs"));
        add_cache(&mut out, "VS Code", &["code"], editor);
    }

    if let Some(local) = &local {
        for product in ["discord", "discordptb", "discordcanary"] {
            add_cache(
                &mut out,
                "Discord",
                &["discord", "discordptb", "discordcanary"],
                cache_dirs(&local.join(product), &CHROMIUM_CACHES),
            );
        }
        let spotify = local.join("Spotify");
        let mut music = cache_dirs(&spotify.join("Browser"), &CHROMIUM_CACHES);
        // The streaming cache; offline downloads live in Storage and are left alone
        music.push(spotify.join("Data"));
        music.push(
            local
                .join("Packages")
                .join("SpotifyAB.SpotifyMusic_zpdnekdrzrea0")
                .join("LocalCache")
                .join("Spotify")
                .join("Data"),
        );
        add_cache(&mut out, "Spotify", &["spotify"], music);

        // Steam's in-app browser is a full Chromium profile; only its trio is named, never the
        // profile's cookies and never its shader caches
        add_cache(
            &mut out,
            "Steam",
            &["steam"],
            chromium_caches_under(&local.join("Steam").join("htmlcache"), 3),
        );
        add_cache(
            &mut out,
            "Teams",
            &["ms-teams", "teams"],
            chromium_profile_caches(
                &local
                    .join("Packages")
                    .join("MSTeams_8wekyb3d8bbwe")
                    .join("LocalCache")
                    .join("Microsoft")
                    .join("MSTeams")
                    .join("EBWebView"),
            ),
        );
        add_cache(
            &mut out,
            "Battle.net",
            &["battle.net"],
            chromium_caches_under(&local.join("Battle.net"), 4),
        );
        add_cache(
            &mut out,
            "EA app",
            &["eadesktop"],
            chromium_caches_under(&local.join("Electronic Arts").join("EA Desktop"), 4),
        );
        add_cache(
            &mut out,
            "Riot Client",
            &["riotclientservices"],
            chromium_caches_under(&local.join("Riot Games").join("Riot Client"), 3),
        );
        add_cache(
            &mut out,
            "GOG Galaxy",
            &["galaxyclient"],
            chromium_caches_under(&local.join("GOG.com").join("Galaxy"), 4),
        );
        add_cache(
            &mut out,
            "Ubisoft Connect",
            &["upc"],
            chromium_caches_under(&local.join("Ubisoft Game Launcher"), 4),
        );
        // Epic's launcher keeps its web cache in webcache* folders under Saved, not in a Chromium profile
        let saved = local.join("EpicGamesLauncher").join("Saved");
        let mut epic: Vec<PathBuf> = Vec::new();
        if let Ok(entries) = std::fs::read_dir(&saved) {
            for entry in entries.flatten() {
                let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
                if name.starts_with("webcache") {
                    epic.push(entry.path());
                }
            }
        }
        add_cache(&mut out, "Epic Games Launcher", &["epicgameslauncher"], epic);
    }
    out
}

/// Browser HTTP caches only: the Chromium trio inside every profile, Firefox's `cache2` and Opera's
/// `Cache`. Cookies, logins and site storage sit in other folders and are never named here.
fn browser_caches() -> Vec<AppCache> {
    let mut out: Vec<AppCache> = Vec::new();
    let local = local_app_data();
    let roaming = roaming_app_data();

    if let Some(local) = &local {
        let browsers: [(&'static str, &'static [&'static str], &[&str]); 5] = [
            ("Edge", &["msedge"], &["Microsoft", "Edge"]),
            ("Chrome", &["chrome"], &["Google", "Chrome"]),
            ("Brave", &["brave"], &["BraveSoftware", "Brave-Browser"]),
            ("Vivaldi", &["vivaldi"], &["Vivaldi"]),
            ("Chromium", &["chromium"], &["Chromium"]),
        ];
        for (name, exes, parts) in browsers {
            let user_data = parts.iter().fold(local.clone(), |path, part| path.join(part));
            add_cache(
                &mut out,
                name,
                exes,
                chromium_profile_caches(&user_data.join("User Data")),
            );
        }
        // Firefox keeps its disk cache outside the profile folder on Windows
        let profiles = local.join("Mozilla").join("Firefox").join("Profiles");
        let mut firefox = Vec::new();
        if let Ok(entries) = std::fs::read_dir(&profiles) {
            for entry in entries.flatten() {
                firefox.push(entry.path().join("cache2"));
            }
        }
        add_cache(&mut out, "Firefox", &["firefox"], firefox);
    }

    if let Some(roaming) = &roaming {
        let opera = roaming.join("Opera Software");
        let mut paths = cache_dirs(&opera.join("Opera Stable"), &CHROMIUM_CACHES);
        paths.extend(cache_dirs(&opera.join("Opera GX Stable"), &CHROMIUM_CACHES));
        add_cache(&mut out, "Opera", &["opera"], paths);
    }
    out
}

fn app_cache_paths(caches: &[AppCache]) -> Vec<PathBuf> {
    caches
        .iter()
        .flat_map(|cache| cache.paths.iter().cloned())
        .collect()
}

/// Apps from this list running right now, named once each, in the list's order
fn running_names(caches: &[AppCache], running: &HashSet<String>) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for cache in caches {
        if cache.exes.iter().any(|exe| running.contains(*exe))
            && !names.iter().any(|seen| seen == cache.name)
        {
            names.push(cache.name.to_string());
        }
    }
    names
}

// ── Leftovers after updates ──────────────────────────────────────────────────

/// NVIDIA driver leftovers. Shader caches (`DXCache`, `GLCache`, `ComputeCache`) and `Installer2`
/// are deliberately excluded: the caches regrow during play and the installer folder is what an
/// uninstall reads.
fn nvidia_dirs() -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    if let Some(program) = program_data() {
        out.push(program.join("NVIDIA Corporation").join("Downloader"));
        // Every driver update downloads and unpacks a fresh copy here
        out.push(
            program
                .join("NVIDIA Corporation")
                .join("NVIDIA App")
                .join("UpdateFramework"),
        );
    }
    // Where the installer unpacks a package handed to it by hand
    out.push(PathBuf::from("C:\\NVIDIA"));
    out.retain(|path| is_real_dir(path));
    out
}

/// Update leftovers. `Windows.old` is left to Windows' own Disk Cleanup: taking ownership of it by
/// hand breaks the rollback and the uninstall of a feature update.
fn update_dirs() -> Vec<PathBuf> {
    let root = windows_root();
    let drive = root
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("C:\\"));
    let mut out = vec![
        root.join("SoftwareDistribution").join("Download"),
        drive.join("$WinREAgent"),
        drive.join("$WINDOWS.~BT"),
        drive.join("$Windows.~WS"),
    ];
    out.retain(|dir| is_real_dir(dir));
    out
}

/// Crash dumps and error reports the user's own account wrote. Not caches: Windows writes them
/// again after the next crash, and keeping them only helps when someone reads them.
fn crash_dirs() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(local) = local_app_data() {
        out.push(local.join("CrashDumps"));
        out.push(local.join("Microsoft").join("Windows").join("WER"));
    }
    out.retain(|path| is_real_dir(path));
    out
}

/// A system folder or file only an administrator may clean, and how fresh a file may be to stay
struct SystemTarget {
    path: PathBuf,
    min_age: Duration,
}

/// Windows' own leftovers: the system temp folder, the Delivery Optimization cache, kernel crash
/// dumps and the error reports the system account wrote. `Windows.old` stays with Disk Cleanup.
fn system_targets() -> Vec<SystemTarget> {
    let root = windows_root();
    let mut out = vec![
        SystemTarget {
            path: root.join("Temp"),
            min_age: TEMP_MIN_AGE,
        },
        SystemTarget {
            path: root
                .join("ServiceProfiles")
                .join("NetworkService")
                .join("AppData")
                .join("Local")
                .join("Microsoft")
                .join("Windows")
                .join("DeliveryOptimization")
                .join("Cache"),
            min_age: Duration::ZERO,
        },
        SystemTarget {
            path: root.join("Minidump"),
            min_age: Duration::ZERO,
        },
        SystemTarget {
            path: root.join("MEMORY.DMP"),
            min_age: Duration::ZERO,
        },
    ];
    if let Some(program) = program_data() {
        let wer = program.join("Microsoft").join("Windows").join("WER");
        out.push(SystemTarget {
            path: wer.join("ReportArchive"),
            min_age: Duration::ZERO,
        });
        out.push(SystemTarget {
            path: wer.join("ReportQueue"),
            min_age: Duration::ZERO,
        });
    }
    out.retain(|target| target.path.exists());
    out
}

fn measure_target(target: &SystemTarget) -> (u64, u64) {
    let Ok(meta) = std::fs::metadata(&target.path) else {
        return (0, 0);
    };
    if meta.is_file() {
        return (meta.len(), 1);
    }
    measure(&target.path, target.min_age)
}

fn system_measure() -> (u64, u64) {
    let mut bytes = 0u64;
    let mut files = 0u64;
    for target in system_targets() {
        let (b, f) = measure_target(&target);
        bytes += b;
        files += f;
    }
    (bytes, files)
}

/// A `Where-Object` clause that keeps only files older than min_age; nothing for a zero age
fn age_filter(min_age: Duration) -> String {
    if min_age.is_zero() {
        String::new()
    } else {
        format!(
            " | Where-Object {{ $_.LastWriteTime -lt (Get-Date).AddSeconds(-{}) }}",
            min_age.as_secs()
        )
    }
}

/// One administrator statement for a system target: a file goes as it is, a folder keeps itself
fn system_statement(target: &SystemTarget) -> String {
    let quoted = ps_quote(&target.path);
    format!(
        " if (Test-Path -LiteralPath {quoted} -PathType Leaf) {{ Remove-Item -LiteralPath {quoted} -Force }};\
          if (Test-Path -LiteralPath {quoted} -PathType Container) {{ Get-ChildItem -LiteralPath {quoted} -Force{} | Remove-Item -Recurse -Force }};",
        age_filter(target.min_age)
    )
}

// ── Folders that outlived their app ──────────────────────────────────────────

const LEFTOVER_MIN_AGE: Duration = Duration::from_secs(90 * 24 * 60 * 60);
const LEFTOVER_MIN_BYTES: u64 = 50 * 1024 * 1024;

/// Folder names that belong to Windows, a driver, a tool or an app the sweep handles elsewhere
const LEFTOVER_NEVER: &[&str] = &[
    "microsoft",
    "microsoft help",
    "microsoft_corporation",
    "microsoftedge",
    "windows",
    "packages",
    "temp",
    "programs",
    "publishers",
    "comms",
    "connecteddevicesplatform",
    "d3dscache",
    "crashdumps",
    "crashpad",
    "isolatedstorage",
    "virtualstore",
    "package cache",
    "placeholdertilelogofolder",
    "application data",
    "history",
    "nvidia",
    "nvidia corporation",
    "amd",
    "ati",
    "intel",
    "realtek",
    "npm",
    "npm-cache",
    "pip",
    "yarn",
    "nuget",
    "pnpm",
    "node-gyp",
    "python",
    "java",
    "sun",
    "oracle",
    "adobe",
    "google",
    "mozilla",
    "bravesoftware",
    "opera software",
    "vivaldi",
    "chromium",
    "steam",
    "discord",
    "discordptb",
    "discordcanary",
    "spotify",
    "slack",
    "code",
    "battle.net",
    "epicgameslauncher",
    "electronic arts",
    "ubisoft game launcher",
    "riot games",
    "gog.com",
    "oczi",
    "hermes",
    "squirreltemp",
    "downloaded installations",
    "elevateddiagnostics",
];

/// Lowercase letters and digits only, so "My App" and "my-app" compare equal
fn norm_name(text: &str) -> String {
    text.chars()
        .filter(|ch| ch.is_alphanumeric())
        .flat_map(|ch| ch.to_lowercase())
        .collect()
}

fn add_installed_name(names: &mut HashSet<String>, text: &str) {
    let whole = norm_name(text);
    if whole.len() >= 3 {
        names.insert(whole);
    }
    for word in text.split([' ', '.', '_', '-', '(', ')', ',', '\\', '/']) {
        let normalized = norm_name(word);
        if normalized.len() >= 4 {
            names.insert(normalized);
        }
    }
}

/// Everything Windows knows is installed, as normalized names and words: uninstall entries,
/// Store packages and whatever sits straight in the install folders
fn installed_names() -> HashSet<String> {
    let mut names: HashSet<String> = HashSet::new();
    let script = "$ErrorActionPreference='SilentlyContinue';\
         foreach($root in @('HKLM:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\*','HKLM:\\SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\*','HKCU:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\*')){\
           foreach($p in (Get-ItemProperty -Path $root -ErrorAction SilentlyContinue)){\
             if($p.DisplayName){'N|'+[string]$p.DisplayName};\
             if($p.Publisher){'N|'+[string]$p.Publisher};\
             if($p.InstallLocation){'L|'+[string]$p.InstallLocation}\
           }\
         };";
    match crate::debloat::powershell(script) {
        Ok(text) => {
            for line in text.lines() {
                let line = line.trim();
                if let Some(location) = line.strip_prefix("L|") {
                    let leaf = location
                        .trim_end_matches(['\\', '/'])
                        .rsplit(['\\', '/'])
                        .next()
                        .unwrap_or("");
                    add_installed_name(&mut names, leaf);
                } else if let Some(name) = line.strip_prefix("N|") {
                    add_installed_name(&mut names, name);
                }
            }
        }
        Err(e) => log::line(format!("clean: the installed list would not come back: {e}")),
    }
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(local) = local_app_data() {
        dirs.push(local.join("Packages"));
        dirs.push(local.join("Programs"));
    }
    for var in ["ProgramW6432", "ProgramFiles", "ProgramFiles(x86)"] {
        if let Some(root) = std::env::var_os(var) {
            dirs.push(PathBuf::from(root));
        }
    }
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let raw = entry.file_name().to_string_lossy().to_string();
            // Store packages are named Publisher.Product_hash
            let base = raw.split('_').next().unwrap_or(&raw);
            add_installed_name(&mut names, base);
        }
    }
    names
}

/// True when the folder name could belong to something installed; compared loosely, so a doubtful
/// folder is never offered
fn belongs_to_installed(folder: &str, installed: &HashSet<String>) -> bool {
    let name = norm_name(folder);
    if name.len() < 4 {
        return true;
    }
    installed
        .iter()
        .any(|known| (known.len() >= 4 && name.contains(known.as_str())) || known.contains(name.as_str()))
}

/// Bytes, file count and newest write under dir, never following a link. The newest time comes
/// from the files inside, not the folder itself: a folder's own date moves when a file is added.
fn folder_stats(dir: &Path) -> (u64, u64, Option<SystemTime>) {
    let mut bytes = 0u64;
    let mut files = 0u64;
    let mut newest: Option<SystemTime> = None;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(next) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&next) else {
            continue;
        };
        for entry in entries.flatten() {
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if is_link(&meta) {
                continue;
            }
            if meta.is_dir() {
                stack.push(entry.path());
            } else {
                bytes += meta.len();
                files += 1;
                if let Ok(at) = meta.modified() {
                    if newest.map(|seen| at > seen).unwrap_or(true) {
                        newest = Some(at);
                    }
                }
            }
        }
    }
    (bytes, files, newest)
}

/// Folders in the AppData roots that look abandoned: no installed product names them, nothing
/// inside changed for three months, and they still take real space
fn leftovers_in(roots: &[PathBuf], installed: &HashSet<String>, now: SystemTime) -> Vec<(PathBuf, u64)> {
    use std::os::windows::fs::MetadataExt;
    let mut found: Vec<(PathBuf, u64)> = Vec::new();
    for root in roots {
        let Ok(entries) = std::fs::read_dir(root) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.starts_with('.') || name.starts_with('{') {
                continue;
            }
            if LEFTOVER_NEVER.iter().any(|known| known.eq_ignore_ascii_case(&name)) {
                continue;
            }
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if !meta.is_dir() || is_link(&meta) || meta.file_attributes() & 0x4 != 0 {
                continue;
            }
            if belongs_to_installed(&name, installed) {
                continue;
            }
            let (bytes, files, newest) = folder_stats(&entry.path());
            if files == 0 || bytes < LEFTOVER_MIN_BYTES {
                continue;
            }
            let quiet = newest
                .and_then(|at| now.duration_since(at).ok())
                .map(|age| age >= LEFTOVER_MIN_AGE)
                .unwrap_or(false);
            if !quiet {
                continue;
            }
            found.push((entry.path(), bytes));
        }
    }
    found.sort_by(|a, b| b.1.cmp(&a.1));
    found
}

fn leftover_roots() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(local) = local_app_data() {
        if let Some(parent) = local.parent() {
            out.push(parent.join("LocalLow"));
        }
        out.push(local);
    }
    if let Some(roaming) = roaming_app_data() {
        out.push(roaming);
    }
    out.retain(|root| is_real_dir(root));
    out
}

fn leftovers() -> Vec<(PathBuf, u64)> {
    leftovers_in(&leftover_roots(), &installed_names(), SystemTime::now())
}

// ── Old installers in Downloads ──────────────────────────────────────────────

const INSTALLER_EXT: [&str; 6] = ["exe", "msi", "msix", "msixbundle", "appx", "appxbundle"];
const INSTALLER_MIN_AGE: Duration = Duration::from_secs(7 * 24 * 60 * 60);

fn downloads_dir() -> Option<PathBuf> {
    let dir = user_profile()?.join("Downloads");
    dir.is_dir().then_some(dir)
}

/// Loose installer files in Downloads and nothing inside a subfolder: an .exe in an extracted
/// folder is usually a portable app, not a setup
fn old_installers_in(downloads: &Path, now: SystemTime) -> Vec<(PathBuf, u64)> {
    let Ok(entries) = std::fs::read_dir(downloads) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() || is_link(&meta) {
            continue;
        }
        let path = entry.path();
        let ext = path
            .extension()
            .map(|ext| ext.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        if !INSTALLER_EXT.contains(&ext.as_str()) {
            continue;
        }
        let latest = [meta.modified().ok(), meta.created().ok()]
            .into_iter()
            .flatten()
            .max();
        let old = latest
            .and_then(|at| now.duration_since(at).ok())
            .map(|age| age >= INSTALLER_MIN_AGE)
            .unwrap_or(false);
        if old {
            out.push((path, meta.len()));
        }
    }
    out
}

fn old_installers() -> Vec<(PathBuf, u64)> {
    downloads_dir()
        .map(|dir| old_installers_in(&dir, SystemTime::now()))
        .unwrap_or_default()
}

/// A display driver package Windows keeps in its driver store
struct DriverPackage {
    /// Four-number version from the INF; the highest is the driver in use
    version: (u32, u32, u32, u32),
    /// The oem*.inf name pnputil deletes it by
    published: String,
    size: u64,
}

/// A version out of an INF or pnputil, like 32.0.16.2124
fn parse_version(text: &str) -> Option<(u32, u32, u32, u32)> {
    let mut parts = text
        .trim()
        .split('.')
        .map(|part| part.trim().parse::<u32>().ok());
    let mut next = || parts.next().flatten();
    Some((next()?, next()?, next()?, next()?))
}

/// Parses pnputil blocks by content, not labels, which are translated on a Polish machine
fn published_names_from(text: &str) -> std::collections::HashMap<(u32, u32, u32, u32), String> {
    let mut out = std::collections::HashMap::new();
    let flat = text.replace('\r', "");
    for block in flat.split("\n\n") {
        if !block.to_ascii_lowercase().contains("nvami.inf") {
            continue;
        }
        let published = block.lines().find_map(|line| {
            line.split_whitespace()
                .map(|word| word.trim())
                .find(|word| {
                    let lower = word.to_ascii_lowercase();
                    lower.starts_with("oem") && lower.ends_with(".inf")
                })
                .map(str::to_string)
        });
        let version = block
            .lines()
            .find_map(|line| line.split_whitespace().find_map(parse_version));
        if let (Some(published), Some(version)) = (published, version) {
            out.insert(version, published);
        }
    }
    out
}

/// Published driver store names; pnputil is the tool that can delete them
fn published_names() -> std::collections::HashMap<(u32, u32, u32, u32), String> {
    match crate::debloat::powershell("pnputil /enum-drivers /class Display") {
        Ok(text) => published_names_from(&text),
        Err(e) => {
            log::line(format!("clean: pnputil would not list the display drivers: {e}"));
            Default::default()
        }
    }
}

fn nvidia_packages() -> Vec<DriverPackage> {
    let store = windows_root()
        .join("System32")
        .join("DriverStore")
        .join("FileRepository");
    let Ok(entries) = std::fs::read_dir(&store) else {
        return Vec::new();
    };
    let published = published_names();
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if !name.starts_with("nvami.inf_amd64") {
            continue;
        }
        let Ok(inf) = std::fs::read_to_string(entry.path().join("nvami.inf")) else {
            continue;
        };
        let version = inf.lines().find_map(|line| {
            let rest = line.trim().strip_prefix("DriverVer")?.trim_start();
            let rest = rest.strip_prefix('=')?.trim();
            let (_, numbers) = rest.split_once(',')?;
            parse_version(numbers)
        });
        let Some(version) = version else { continue };
        let Some(published) = published.get(&version) else {
            continue;
        };
        out.push(DriverPackage {
            version,
            published: published.clone(),
            size: size_of(&entry.path()),
        });
    }
    out
}

/// The newest package is in use; the rest are rollback copies an update left
fn older_packages() -> Vec<DriverPackage> {
    let mut all = nvidia_packages();
    let Some(newest) = all.iter().map(|package| package.version).max() else {
        return Vec::new();
    };
    all.retain(|package| package.version < newest);
    all
}

/// Older driver packages plus the installer folders, as (bytes, files)
fn nvidia_measure() -> (u64, u64) {
    let packages = older_packages();
    let store_bytes: u64 = packages.iter().map(|package| package.size).sum();
    let mut dir_bytes = 0u64;
    let mut dir_files = 0u64;
    for dir in nvidia_dirs() {
        let (bytes, files) = measure(&dir, Duration::ZERO);
        dir_bytes += bytes;
        dir_files += files;
    }
    (store_bytes + dir_bytes, packages.len() as u64 + dir_files)
}

/// Package Cache: installers an MSI setup keeps for repair; nothing cleans them
fn package_cache_dirs() -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    if let Some(program) = program_data() {
        out.push(program.join("Package Cache"));
    }
    if let Some(local) = local_app_data() {
        out.push(local.join("Package Cache"));
    }
    out.retain(|path| is_real_dir(path));
    out
}

/// The machine's own copy sits under ProgramData and needs an administrator
fn in_program_data(dir: &Path) -> bool {
    program_data()
        .map(|program| dir.starts_with(program))
        .unwrap_or(false)
}

/// Caches a dev toolchain can rebuild: cargo crates, npm metadata, uv and pip wheels, yarn, nuget
fn dev_dirs() -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    if let Some(local) = local_app_data() {
        let local = PathBuf::from(local);
        out.push(local.join("npm-cache"));
        out.push(local.join("uv").join("cache"));
        out.push(local.join("pip").join("Cache"));
        out.push(local.join("Yarn").join("Cache"));
    }
    if let Some(roaming) = roaming_app_data() {
        let roaming = PathBuf::from(roaming);
        out.push(roaming.join("npm-cache"));
        out.push(roaming.join("Yarn").join("Cache"));
        out.push(roaming.join("NuGet").join("v3-cache"));
    }
    if let Some(home) = user_profile() {
        let registry = PathBuf::from(home).join(".cargo").join("registry");
        out.push(registry.join("cache"));
        out.push(registry.join("src"));
    }
    out.retain(|path| is_real_dir(path));
    out
}

fn msi_store() -> PathBuf {
    windows_root().join("Installer")
}

/// Names registered products still use, lowercased; None means nothing came back
fn msi_reference_set() -> Option<HashSet<String>> {
    let script = "$ErrorActionPreference='SilentlyContinue';\
         foreach($root in @('HKLM:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Installer\\UserData','HKCU:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Installer\\UserData','HKLM:\\SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Installer\\UserData')){{\
           foreach($sid in (Get-ChildItem -LiteralPath $root -ErrorAction SilentlyContinue)){{\
             foreach($prod in (Get-ChildItem -LiteralPath (Join-Path $sid.PSPath 'Products') -ErrorAction SilentlyContinue)){{\
               $lp=(Get-ItemProperty -LiteralPath (Join-Path $prod.PSPath 'InstallProperties') -Name LocalPackage -ErrorAction SilentlyContinue).LocalPackage;\
               if($lp){{[IO.Path]::GetFileName($lp).ToLower()}};\
               foreach($patch in (Get-ChildItem -LiteralPath (Join-Path $prod.PSPath 'Patches') -ErrorAction SilentlyContinue)){{\
                 foreach($prop in (Get-ItemProperty -LiteralPath $patch.PSPath -ErrorAction SilentlyContinue).PSObject.Properties){{\
                   $value=[string]$prop.Value;\
                   if($value -match '\\.(msp|msi)$'){{[IO.Path]::GetFileName($value).ToLower()}}\
                 }}\
               }}\
             }}\
           }}\
         }}";
    let text = match crate::debloat::powershell(script) {
        Ok(text) => text,
        Err(e) => {
            log::line(format!("clean: the installer references would not list: {e}"));
            return None;
        }
    };
    let set: HashSet<String> = text
        .lines()
        .map(|line| line.trim().to_ascii_lowercase())
        .filter(|line| line.ends_with(".msi") || line.ends_with(".msp"))
        .collect();
    if set.is_empty() {
        return None;
    }
    Some(set)
}

/// Packages no product names, as (bytes, count); anything from this week is left alone
fn msi_orphans() -> (u64, u64) {
    let Some(references) = msi_reference_set() else {
        return (0, 0);
    };
    let Ok(entries) = std::fs::read_dir(msi_store()) else {
        return (0, 0);
    };
    let week = Duration::from_secs(7 * 24 * 60 * 60);
    let mut bytes = 0u64;
    let mut count = 0u64;
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
        if !(name.ends_with(".msi") || name.ends_with(".msp")) || references.contains(&name) {
            continue;
        }
        let Ok(meta) = entry.metadata() else { continue };
        let fresh = meta
            .modified()
            .ok()
            .and_then(|at| at.elapsed().ok())
            .map(|age| age < week)
            .unwrap_or(true);
        if fresh {
            continue;
        }
        bytes += meta.len();
        count += 1;
    }
    (bytes, count)
}

/// A path as a PowerShell single-quoted literal; a quote inside is doubled
fn ps_quote(path: &Path) -> String {
    format!("'{}'", path.display().to_string().replace('\'', "''"))
}

/// The PowerShell that empties a folder and keeps the folder itself
fn empty_statement(path: &Path) -> String {
    let quoted = ps_quote(path);
    format!(" if (Test-Path -LiteralPath {quoted}) {{ Get-ChildItem -LiteralPath {quoted} -Force | Remove-Item -Recurse -Force }};")
}

/// `pnputil` calls for the older driver packages, each name checked before it lands in a script
fn driver_lines(packages: &[DriverPackage]) -> String {
    let mut out = String::new();
    for package in packages.iter().filter(|p| is_published(&p.published)) {
        out.push_str(&format!(
            " pnputil.exe /delete-driver {} /uninstall /force;",
            package.published
        ));
    }
    out
}

/// Script that removes older driver packages: one pnputil call per package
#[cfg(test)]
fn driver_script(packages: &[DriverPackage]) -> String {
    format!(
        "$ErrorActionPreference='SilentlyContinue';{}",
        driver_lines(packages)
    )
}

/// Stops the services that hold the update payloads open, empties the folders, starts them again
fn update_lines(dirs: &[PathBuf]) -> String {
    if dirs.is_empty() {
        return String::new();
    }
    let mut out = String::from(" Stop-Service -Name wuauserv,bits -Force;");
    for dir in dirs {
        out.push_str(&empty_statement(dir));
    }
    out.push_str(" Start-Service -Name wuauserv,bits;");
    out
}

/// Elevated update sweep: services stop first because Windows holds the payloads open
fn update_script(dirs: &[PathBuf]) -> String {
    format!(
        "$ErrorActionPreference='SilentlyContinue';{}",
        update_lines(dirs)
    )
}

/// Elevated Package Cache sweep: the folder stays, its contents go
fn package_cache_script(dirs: &[PathBuf]) -> String {
    let mut script = String::from("$ErrorActionPreference='SilentlyContinue';");
    for dir in dirs {
        script.push_str(&empty_statement(dir));
    }
    script
}

/// Elevated half of the orphan sweep: re-reads the references as administrator
fn msi_sweep() -> String {
    format!(
        "$refs=New-Object 'System.Collections.Generic.HashSet[string]';\
         foreach($root in @('HKLM:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Installer\\UserData','HKCU:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Installer\\UserData','HKLM:\\SOFTWARE\\WOW6432Node\\Microsoft\\Windows\\CurrentVersion\\Installer\\UserData')){{\
           foreach($sid in (Get-ChildItem -LiteralPath $root -ErrorAction SilentlyContinue)){{\
             foreach($prod in (Get-ChildItem -LiteralPath (Join-Path $sid.PSPath 'Products') -ErrorAction SilentlyContinue)){{\
               $lp=(Get-ItemProperty -LiteralPath (Join-Path $prod.PSPath 'InstallProperties') -Name LocalPackage -ErrorAction SilentlyContinue).LocalPackage;\
               if($lp){{[void]$refs.Add([IO.Path]::GetFileName($lp).ToLower())}};\
               foreach($patch in (Get-ChildItem -LiteralPath (Join-Path $prod.PSPath 'Patches') -ErrorAction SilentlyContinue)){{\
                 foreach($prop in (Get-ItemProperty -LiteralPath $patch.PSPath -ErrorAction SilentlyContinue).PSObject.Properties){{\
                   $value=[string]$prop.Value;\
                   if($value -match '\\.(msp|msi)$'){{[void]$refs.Add([IO.Path]::GetFileName($value).ToLower())}}\
                 }}\
               }}\
             }}\
           }}\
         }};\
         foreach($f in (Get-ChildItem -LiteralPath '{store}' -File -Force -ErrorAction SilentlyContinue)){{\
           if($f.Extension -notin '.msi','.msp'){{continue}};\
           if($refs.Contains($f.Name.ToLower())){{continue}};\
           if($f.LastWriteTime -gt (Get-Date).AddDays(-7)){{continue}};\
           Remove-Item -LiteralPath $f.FullName -Force -ErrorAction SilentlyContinue\
         }};",
        store = msi_store().display().to_string().replace('\'', "''")
    )
}

fn msi_script() -> String {
    format!("$ErrorActionPreference='SilentlyContinue';{}", msi_sweep())
}

/// One administrator pass for everything machine-owned: the older driver packages, NVIDIA's
/// download folders (both under ProgramData and `C:\NVIDIA`), the update payloads, the machine's
/// `Package Cache` and, when asked, the orphaned installers. One prompt for all of them.
fn elevated_script(
    packages: &[DriverPackage],
    nvidia: &[PathBuf],
    update: &[PathBuf],
    package_cache: &[PathBuf],
    system: &[SystemTarget],
    msi: bool,
) -> String {
    let mut script = String::from("$ErrorActionPreference='SilentlyContinue';");
    script.push_str(&driver_lines(packages));
    for dir in nvidia {
        script.push_str(&empty_statement(dir));
    }
    script.push_str(&update_lines(update));
    if !package_cache.is_empty() {
        for dir in package_cache {
            script.push_str(&empty_statement(dir));
        }
    }
    for target in system {
        script.push_str(&system_statement(target));
    }
    if msi {
        script.push_str(&msi_sweep());
    }
    script
}

/// A pnputil name checked before it lands in an administrator script
fn is_published(name: &str) -> bool {
    let Some(number) = name
        .strip_prefix("oem")
        .and_then(|rest| rest.strip_suffix(".inf"))
    else {
        return false;
    };
    !number.is_empty() && number.chars().all(|c| c.is_ascii_digit())
}

// ── The sweep the cleaning tab shows ─────────────────────────────────────────

/// One folder or file a manual category would delete, with its own weight so the row can list it
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SweepItem {
    pub name: String,
    pub bytes: u64,
}

/// One kind of leftover the sweep knows, as the window shows it
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SweepCategory {
    pub id: String,
    pub bytes: u64,
    pub files: u64,
    /// `safe` runs under the one safe button, `manual` only by its own button
    pub tier: String,
    /// Clearing it goes through the administrator prompt
    pub admin: bool,
    /// It could not even be measured without an administrator
    pub blocked: bool,
    /// Apps holding this cache open right now
    pub running: Vec<String>,
    /// Folders or files a manual category would delete, biggest first, for the row to list them
    pub items: Vec<SweepItem>,
}

/// What the tab shows before anything is clicked
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SweepReport {
    pub categories: Vec<SweepCategory>,
    pub safe_bytes: u64,
    pub manual_bytes: u64,
    pub elevated: bool,
}

/// What one pass did to one category: the measured difference, and why the rest stayed
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SweepPart {
    pub id: String,
    pub freed: u64,
    pub files: u64,
    /// Bytes a running program still holds open
    pub locked: u64,
    pub locked_files: u64,
    /// Bytes Windows refused for another reason
    pub denied: u64,
    pub denied_files: u64,
    /// What the category still weighs afterwards
    pub left: u64,
}

/// Outcome of pressing one sweep button
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SweepFreed {
    pub parts: Vec<SweepPart>,
    pub freed: u64,
    pub files: u64,
    pub left: u64,
    pub locked: u64,
    pub denied: u64,
    /// A refused administrator prompt or a script that would not start; the local part still ran
    pub error: Option<String>,
}

/// Every category the sweep knows, in the order the tab lists them
const SWEEP_IDS: [&str; 11] = [
    "apps",
    "browsers",
    "dev",
    "crash",
    "system",
    "nvidia",
    "update",
    "installer",
    "msi",
    "leftovers",
    "downloads",
];

/// How a category is treated: safe ones run under the one safe button, manual ones only by name
fn tier(id: &str) -> &'static str {
    if matches!(id, "leftovers" | "downloads") {
        "manual"
    } else {
        "safe"
    }
}

/// Categories whose cleanup goes through the administrator prompt
fn needs_admin(id: &str) -> bool {
    matches!(id, "nvidia" | "update" | "installer" | "msi" | "system")
}

/// Bytes and files in a list of folders, and whether any of them refused to be read at all
fn sum_paths(paths: &[PathBuf]) -> (u64, u64, bool) {
    let mut bytes = 0u64;
    let mut files = 0u64;
    let mut blocked = false;
    for path in paths {
        if std::fs::read_dir(path).is_err() {
            blocked = true;
            continue;
        }
        let (b, f) = measure(path, Duration::ZERO);
        bytes += b;
        files += f;
    }
    (bytes, files, blocked)
}

/// One item per folder or file a manual category would delete, biggest first with its size
fn entry_items(entries: &[(PathBuf, u64)]) -> Vec<SweepItem> {
    let mut out: Vec<SweepItem> = entries
        .iter()
        .filter_map(|(path, size)| {
            path.file_name().map(|name| SweepItem {
                name: name.to_string_lossy().to_string(),
                bytes: *size,
            })
        })
        .collect();
    // Biggest first, ties by name so the list never shuffles between two scans
    out.sort_by(|a, b| b.bytes.cmp(&a.bytes).then(a.name.cmp(&b.name)));
    out
}

/// Measure one category the way the row shows it
fn category(id: &str) -> SweepCategory {
    let mut items: Vec<SweepItem> = Vec::new();
    let (bytes, files, blocked) = match id {
        "apps" => {
            let paths = app_cache_paths(&app_caches());
            sum_paths(&paths)
        }
        "browsers" => {
            let paths = app_cache_paths(&browser_caches());
            sum_paths(&paths)
        }
        "dev" => sum_paths(&dev_dirs()),
        "crash" => sum_paths(&crash_dirs()),
        "system" => {
            let (bytes, files) = system_measure();
            (bytes, files, false)
        }
        "nvidia" => {
            let (bytes, files) = nvidia_measure();
            (bytes, files, false)
        }
        "update" => sum_paths(&update_dirs()),
        "installer" => sum_paths(&package_cache_dirs()),
        "msi" => {
            let (bytes, files) = msi_orphans();
            (bytes, files, false)
        }
        "leftovers" => {
            let found = leftovers();
            items = entry_items(&found);
            let bytes = found.iter().map(|(_, size)| *size).sum();
            (bytes, found.len() as u64, false)
        }
        "downloads" => {
            let found = old_installers();
            items = entry_items(&found);
            let bytes = found.iter().map(|(_, size)| *size).sum();
            (bytes, found.len() as u64, false)
        }
        _ => (0, 0, false),
    };
    SweepCategory {
        id: id.to_string(),
        bytes,
        files,
        tier: tier(id).to_string(),
        admin: needs_admin(id),
        blocked,
        running: Vec::new(),
        items,
    }
}

/// Everything the sweep knows, measured right now; nothing here deletes
pub fn sweep_scan() -> SweepReport {
    let running = running_exes();
    let apps = app_caches();
    let browsers = browser_caches();
    let mut categories = Vec::new();
    for id in SWEEP_IDS {
        let mut entry = category(id);
        entry.running = match id {
            "apps" => running_names(&apps, &running),
            "browsers" => running_names(&browsers, &running),
            _ => Vec::new(),
        };
        categories.push(entry);
    }
    let safe_bytes: u64 = categories
        .iter()
        .filter(|c| c.tier == "safe")
        .map(|c| c.bytes)
        .sum();
    let manual_bytes: u64 = categories
        .iter()
        .filter(|c| c.tier == "manual")
        .map(|c| c.bytes)
        .sum();
    let report = SweepReport {
        categories,
        safe_bytes,
        manual_bytes,
        elevated: elevated(),
    };
    log::line(format!(
        "clean sweep scan: {} B safe, {} B manual, elevated {}",
        report.safe_bytes, report.manual_bytes, report.elevated
    ));
    report
}

/// Deletes the sweepable files of one plain-user category and reports the measured difference;
/// what stayed is split into held open and refused
fn plain_part(id: &str, paths: &[PathBuf]) -> SweepPart {
    let before = measure_dirs(paths);
    let mut pass = Pass::default();
    for path in paths {
        pass.add(sweep_tree(path, Duration::ZERO));
    }
    let after = measure_dirs(paths);
    let part = SweepPart {
        id: id.to_string(),
        freed: before.saturating_sub(after),
        files: pass.files,
        locked: pass.locked,
        locked_files: pass.locked_files,
        denied: pass.denied,
        denied_files: pass.denied_files,
        left: after,
    };
    log::line(format!(
        "clean sweep {id}: {} B freed of {before} B, {} B held open in {} files, {} B refused",
        part.freed, part.locked, part.locked_files, part.denied
    ));
    part
}

/// Sums a set of parts into the answer the window gets
fn finish(parts: Vec<SweepPart>, error: Option<String>) -> SweepFreed {
    let freed: u64 = parts.iter().map(|part| part.freed).sum();
    let files: u64 = parts.iter().map(|part| part.files).sum();
    let left: u64 = parts.iter().map(|part| part.left).sum();
    let locked: u64 = parts.iter().map(|part| part.locked).sum();
    let denied: u64 = parts.iter().map(|part| part.denied).sum();
    log::line(format!(
        "clean sweep done: {freed} B freed, {left} B left ({locked} held open, {denied} refused), {files} files{}",
        if error.is_some() { ", administrator prompt refused" } else { "" }
    ));
    SweepFreed {
        parts,
        freed,
        files,
        left,
        locked,
        denied,
        error,
    }
}

/// Older driver packages and the machine's NVIDIA folders: before, one prompt, after
fn sweep_nvidia() -> (SweepPart, Option<String>) {
    let (before, _) = nvidia_measure();
    let packages = older_packages();
    let dirs = nvidia_dirs();
    let mut error = None;
    if !packages.is_empty() || !dirs.is_empty() {
        let script = elevated_script(&packages, &dirs, &[], &[], &[], false);
        if let Err(e) = crate::elevate::run_elevated_wait(&script) {
            error = Some(e);
        }
    }
    let after = nvidia_measure().0;
    let part = SweepPart {
        id: "nvidia".to_string(),
        freed: before.saturating_sub(after),
        left: after,
        ..Default::default()
    };
    log::line(format!(
        "clean nvidia: {} B freed of {before} B ({} old packages)",
        part.freed,
        packages.len()
    ));
    (part, error)
}

/// Update payloads under one prompt; the services stop and start inside the script
fn sweep_update() -> (SweepPart, Option<String>) {
    let dirs = update_dirs();
    let before = measure_dirs(&dirs);
    let mut error = None;
    if !dirs.is_empty() {
        if let Err(e) = crate::elevate::run_elevated_wait(&update_script(&dirs)) {
            error = Some(e);
        }
    }
    let after = measure_dirs(&dirs);
    let part = SweepPart {
        id: "update".to_string(),
        freed: before.saturating_sub(after),
        left: after,
        ..Default::default()
    };
    log::line(format!(
        "clean update residue: {} B freed of {before} B in {} folders",
        part.freed,
        dirs.len()
    ));
    (part, error)
}

/// Package Cache: the user's copy is plain file work, the machine's copy needs the prompt
fn sweep_installer() -> (SweepPart, Option<String>) {
    let dirs = package_cache_dirs();
    let before = measure_dirs(&dirs);
    let machine: Vec<PathBuf> = dirs
        .iter()
        .filter(|dir| in_program_data(dir))
        .cloned()
        .collect();
    let mut pass = Pass::default();
    for dir in dirs.iter().filter(|dir| !in_program_data(dir)) {
        pass.add(sweep_tree(dir, Duration::ZERO));
    }
    let mut error = None;
    if !machine.is_empty() {
        if let Err(e) = crate::elevate::run_elevated_wait(&package_cache_script(&machine)) {
            error = Some(e);
        }
    }
    let after = measure_dirs(&dirs);
    let part = SweepPart {
        id: "installer".to_string(),
        freed: before.saturating_sub(after),
        files: pass.files,
        locked: pass.locked,
        locked_files: pass.locked_files,
        denied: pass.denied,
        denied_files: pass.denied_files,
        left: after,
    };
    log::line(format!(
        "clean package cache: {} B freed of {before} B in {} folders, {} B kept",
        part.freed,
        dirs.len(),
        part.left
    ));
    (part, error)
}

/// Orphaned installers in `Windows\Installer`: only the prompt can delete them
fn sweep_msi() -> (SweepPart, Option<String>) {
    let before = msi_orphans().0;
    if before == 0 {
        return (SweepPart { id: "msi".to_string(), ..Default::default() }, None);
    }
    let mut error = None;
    if let Err(e) = crate::elevate::run_elevated_wait(&msi_script()) {
        error = Some(e);
    }
    let after = msi_orphans().0;
    let part = SweepPart {
        id: "msi".to_string(),
        freed: before.saturating_sub(after),
        left: after,
        ..Default::default()
    };
    log::line(format!(
        "clean msi orphans: {} B freed of {before} B",
        part.freed
    ));
    (part, error)
}

/// Crash dumps and error reports: plain files the user's own account wrote
fn sweep_crash() -> SweepFreed {
    finish(vec![plain_part("crash", &crash_dirs())], None)
}

/// Windows' own leftovers under one prompt: system temp, Delivery Optimization, kernel dumps
fn sweep_system() -> (SweepPart, Option<String>) {
    let targets = system_targets();
    let (before, _) = system_measure();
    let mut error = None;
    if !targets.is_empty() {
        let mut script = String::from("$ErrorActionPreference='SilentlyContinue';");
        for target in &targets {
            script.push_str(&system_statement(target));
        }
        if let Err(e) = crate::elevate::run_elevated_wait(&script) {
            error = Some(e);
        }
    }
    let after = system_measure().0;
    let part = SweepPart {
        id: "system".to_string(),
        freed: before.saturating_sub(after),
        left: after,
        ..Default::default()
    };
    log::line(format!(
        "clean system: {} B freed of {before} B in {} targets",
        part.freed,
        targets.len()
    ));
    (part, error)
}

/// Removes one ticked manual entry for good: a folder's files go one at a time (like a cache
/// sweep) and the folder itself goes once empty; a loose installer file goes on its own. Whatever
/// another program holds open stays and comes back counted.
fn sweep_manual(id: &str, entries: Vec<(PathBuf, u64)>) -> SweepFreed {
    let before: u64 = entries.iter().map(|(_, bytes)| *bytes).sum();
    let mut pass = Pass::default();
    for (path, bytes) in &entries {
        let Ok(meta) = std::fs::symlink_metadata(path) else {
            continue;
        };
        if is_link(&meta) {
            continue;
        }
        if meta.is_dir() {
            pass.add(sweep_tree(path, Duration::ZERO));
            // Only succeeds when the folder is empty, which is the whole point
            let _ = std::fs::remove_dir(path);
            continue;
        }
        let outcome = match std::fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(_) if clear_readonly(path) => std::fs::remove_file(path),
            Err(e) => Err(e),
        };
        match outcome {
            Ok(()) => pass.files += 1,
            Err(e) => {
                if held_open(e.raw_os_error()) {
                    pass.locked += *bytes;
                    pass.locked_files += 1;
                } else {
                    pass.denied += *bytes;
                    pass.denied_files += 1;
                }
            }
        }
    }
    let left: u64 = entries
        .iter()
        .filter(|(path, _)| path.exists())
        .map(|(path, _)| size_of(path))
        .sum();
    let freed = before.saturating_sub(left);
    log::line(format!(
        "clean {id}: {freed} B freed in {} files, {} B held open, {} B refused",
        pass.files, pass.locked, pass.denied
    ));
    let part = SweepPart {
        id: id.to_string(),
        freed,
        files: pass.files,
        locked: pass.locked,
        locked_files: pass.locked_files,
        denied: pass.denied,
        denied_files: pass.denied_files,
        left,
    };
    SweepFreed {
        parts: vec![part],
        freed,
        files: pass.files,
        left,
        locked: pass.locked,
        denied: pass.denied,
        ..Default::default()
    }
}

/// The categories a tick in the list may clear, in tab order
const PICKABLE_IDS: [&str; 9] = [
    "apps",
    "browsers",
    "dev",
    "crash",
    "system",
    "nvidia",
    "update",
    "installer",
    "msi",
];

/// The two rows that start unticked; "clean everything" clears them all the same
const MANUAL_IDS: [&str; 2] = ["leftovers", "downloads"];

/// Splits a ticked selection into safe category ids and manual ones; anything else is refused
fn split_selection<'a>(ids: &'a [String]) -> Result<(HashSet<&'a str>, Vec<&'a str>), String> {
    let mut safe: HashSet<&str> = HashSet::new();
    let mut manual: Vec<&str> = Vec::new();
    for id in ids {
        let name = id.as_str();
        if PICKABLE_IDS.contains(&name) {
            safe.insert(name);
        } else if MANUAL_IDS.contains(&name) {
            if !manual.contains(&name) {
                manual.push(name);
            }
        } else {
            return Err(id.clone());
        }
    }
    Ok((safe, manual))
}

/// Clears the ticked categories: the safe ones under one administrator prompt, the ticked manual
/// ones deleted for good the same way. An id outside the list is refused rather than guessed.
pub fn sweep_selected(ids: &[String]) -> SweepFreed {
    let (safe, manual) = match split_selection(ids) {
        Ok(parts) => parts,
        Err(unknown) => {
            return finish(
                Vec::new(),
                // i18n-ok: a programming mistake, not a sentence for the window.
                Some(format!("unknown sweep: {unknown}")),
            )
        }
    };
    let mut result = if safe.is_empty() {
        SweepFreed::default()
    } else {
        sweep_chosen(&safe)
    };
    for id in manual {
        let entries = if id == "leftovers" {
            leftovers()
        } else {
            old_installers()
        };
        merge_manual(&mut result, sweep_manual(id, entries));
    }
    result
}

/// Adds a manual category's result on top of a running answer
fn merge_manual(result: &mut SweepFreed, moved: SweepFreed) {
    result.freed += moved.freed;
    result.files += moved.files;
    result.left += moved.left;
    result.locked += moved.locked;
    result.denied += moved.denied;
    if result.error.is_none() {
        result.error = moved.error;
    }
    result.parts.extend(moved.parts);
}

/// Everything the tab lists: every safe category under one administrator prompt and both manual
/// categories deleted for good. The ticks do not matter here; that is what "clean selected" is for.
fn sweep_everything() -> SweepFreed {
    let mut result = sweep_chosen(&PICKABLE_IDS.iter().copied().collect());
    for id in MANUAL_IDS {
        let entries = if id == "leftovers" {
            leftovers()
        } else {
            old_installers()
        };
        merge_manual(&mut result, sweep_manual(id, entries));
    }
    log::line(format!(
        "clean everything: {} B freed, {} B left, {} B held open, {} B refused",
        result.freed, result.left, result.locked, result.denied
    ));
    result
}

/// Every safe category in one pass: the folders a plain process may empty go first, then one
/// administrator prompt carries the driver store, NVIDIA's machine folders (the UpdateFramework
/// copy is gigabytes and used to be left behind), the update payloads, the machine's Package Cache,
/// the system leftovers and the orphaned installers. Never the temp folder, the Recycle Bin or a
/// name that belongs to the manual categories.
fn sweep_chosen(wanted: &HashSet<&str>) -> SweepFreed {
    let app_paths = app_cache_paths(&app_caches());
    let browser_paths = app_cache_paths(&browser_caches());
    let dev_paths = dev_dirs();
    let crash_paths = crash_dirs();
    let cache_dirs = package_cache_dirs();
    let updates = if wanted.contains("update") { update_dirs() } else { Vec::new() };
    let packages = if wanted.contains("nvidia") { older_packages() } else { Vec::new() };
    let nvidia = if wanted.contains("nvidia") { nvidia_dirs() } else { Vec::new() };
    let systems = if wanted.contains("system") { system_targets() } else { Vec::new() };

    let mut parts: Vec<SweepPart> = Vec::new();
    let mut plain_locked = 0u64;
    let mut plain_denied = 0u64;
    for (id, paths) in [
        ("apps", &app_paths),
        ("browsers", &browser_paths),
        ("dev", &dev_paths),
        ("crash", &crash_paths),
    ] {
        if wanted.contains(id) {
            let part = plain_part(id, paths);
            plain_locked += part.locked;
            plain_denied += part.denied;
            parts.push(part);
        }
    }

    let cache_before = measure_dirs(&cache_dirs);
    let mut cache_pass = Pass::default();
    let machine_cache: Vec<PathBuf> = if wanted.contains("installer") {
        cache_dirs
            .iter()
            .filter(|dir| in_program_data(dir))
            .cloned()
            .collect()
    } else {
        Vec::new()
    };
    if wanted.contains("installer") {
        for dir in cache_dirs.iter().filter(|dir| !in_program_data(dir)) {
            cache_pass.add(sweep_tree(dir, Duration::ZERO));
        }
    }

    let nvidia_before = if wanted.contains("nvidia") { nvidia_measure().0 } else { 0 };
    let update_before = measure_dirs(&updates);
    let msi_before = if wanted.contains("msi") { msi_orphans().0 } else { 0 };
    let system_before = if wanted.contains("system") { system_measure().0 } else { 0 };

    let mut error = None;
    if !packages.is_empty()
        || !nvidia.is_empty()
        || !updates.is_empty()
        || !machine_cache.is_empty()
        || !systems.is_empty()
        || msi_before > 0
    {
        let script = elevated_script(
            &packages,
            &nvidia,
            &updates,
            &machine_cache,
            &systems,
            msi_before > 0,
        );
        if let Err(e) = crate::elevate::run_elevated_wait(&script) {
            error = Some(e);
        }
    }

    if wanted.contains("installer") {
        let cache_after = measure_dirs(&cache_dirs);
        parts.push(SweepPart {
            id: "installer".to_string(),
            freed: cache_before.saturating_sub(cache_after),
            files: cache_pass.files,
            locked: cache_pass.locked,
            locked_files: cache_pass.locked_files,
            denied: cache_pass.denied,
            denied_files: cache_pass.denied_files,
            left: cache_after,
        });
    }
    if wanted.contains("system") {
        let system_after = system_measure().0;
        parts.push(SweepPart {
            id: "system".to_string(),
            freed: system_before.saturating_sub(system_after),
            left: system_after,
            ..Default::default()
        });
    }
    if wanted.contains("nvidia") {
        let nvidia_after = nvidia_measure().0;
        parts.push(SweepPart {
            id: "nvidia".to_string(),
            freed: nvidia_before.saturating_sub(nvidia_after),
            left: nvidia_after,
            ..Default::default()
        });
    }
    if wanted.contains("update") {
        let update_after = measure_dirs(&updates);
        parts.push(SweepPart {
            id: "update".to_string(),
            freed: update_before.saturating_sub(update_after),
            left: update_after,
            ..Default::default()
        });
    }
    if wanted.contains("msi") {
        let msi_after = msi_orphans().0;
        parts.push(SweepPart {
            id: "msi".to_string(),
            freed: msi_before.saturating_sub(msi_after),
            left: msi_after,
            ..Default::default()
        });
    }
    log::line(format!(
        "clean chosen ({:?}): {} old driver packages, {} B held open, {} B refused",
        wanted,
        packages.len(),
        cache_pass.locked + plain_locked,
        cache_pass.denied + plain_denied
    ));
    finish(parts, error)
}

/// Clears one category, or everything the tab lists (safe categories and both manual ones).
/// Never the temp folder, the Recycle Bin or a shader cache.
pub fn sweep_run(id: &str) -> SweepFreed {
    match id {
        "apps" => finish(vec![plain_part("apps", &app_cache_paths(&app_caches()))], None),
        "browsers" => finish(
            vec![plain_part("browsers", &app_cache_paths(&browser_caches()))],
            None,
        ),
        "dev" => finish(vec![plain_part("dev", &dev_dirs())], None),
        "crash" => sweep_crash(),
        "system" => {
            let (part, error) = sweep_system();
            finish(vec![part], error)
        }
        "nvidia" => {
            let (part, error) = sweep_nvidia();
            finish(vec![part], error)
        }
        "update" => {
            let (part, error) = sweep_update();
            finish(vec![part], error)
        }
        "installer" => {
            let (part, error) = sweep_installer();
            finish(vec![part], error)
        }
        "msi" => {
            let (part, error) = sweep_msi();
            finish(vec![part], error)
        }
        "leftovers" => sweep_manual("leftovers", leftovers()),
        "downloads" => sweep_manual("downloads", old_installers()),
        "safe" | "all" => sweep_everything(),
        other => finish(
            Vec::new(),
            // i18n-ok: a programming mistake, not a sentence for the window.
            Some(format!("unknown sweep: {other}")),
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn probe(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("oczi-clean-{name}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_size_is_the_sum_of_what_is_there() {
        let dir = probe("size");
        std::fs::create_dir_all(dir.join("nested")).unwrap();
        std::fs::write(dir.join("a.bin"), vec![0u8; 1000]).unwrap();
        std::fs::write(dir.join("nested").join("b.bin"), vec![0u8; 24]).unwrap();
        assert_eq!(size_of(&dir), 1024);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_empty_or_missing_folder_is_zero_and_not_an_error() {
        assert_eq!(size_of(Path::new("H:\\no\\such\\folder")), 0);
    }

    /// The script gets the update folders only and puts the services back as found
    #[test]
    fn the_update_script_stops_the_services_and_names_the_folders() {
        let dirs = [
            PathBuf::from("C:\\Windows\\SoftwareDistribution\\Download"),
            PathBuf::from("C:\\$WinREAgent"),
        ];
        let script = update_script(&dirs);
        assert!(script.contains("Stop-Service -Name wuauserv,bits -Force"));
        assert!(script.contains("Start-Service -Name wuauserv,bits"));
        assert!(script.contains("'C:\\Windows\\SoftwareDistribution\\Download'"));
        // The name starts with $, which PowerShell expands outside single quotes
        assert!(script.contains("'C:\\$WinREAgent'"));
        // Naming the Recycle Bin here is the surprise the two buttons exist to avoid
        assert!(!script.contains("Recycle"));
    }

    /// Windows.old belongs to Windows: taking it over by hand breaks the rollback
    #[test]
    fn windows_old_is_left_to_windows() {
        assert!(!update_dirs().iter().any(|dir| dir.ends_with("Windows.old")));
    }

    /// Emptying keeps the folder: caches regenerate and their owner expects the path
    #[test]
    fn emptying_a_folder_takes_its_contents_and_leaves_it_standing() {
        let dir = probe("residue");
        std::fs::create_dir_all(dir.join("nested")).unwrap();
        std::fs::write(dir.join("a.bin"), vec![0u8; 800]).unwrap();
        std::fs::write(dir.join("nested").join("b.bin"), vec![0u8; 224]).unwrap();
        assert_eq!(size_of(&dir), 1024);
        assert_eq!(empty_contents(&dir), 0);
        assert!(dir.is_dir(), "the cache folder itself has to stay");
        assert_eq!(size_of(&dir), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A file another program holds open stays, its folder does not carry the whole loss, and the
    /// bytes left are reported as held open rather than silently dropped
    #[test]
    fn a_file_held_open_is_counted_and_does_not_stop_its_folder() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = probe("locked");
        std::fs::create_dir_all(dir.join("nested")).unwrap();
        let held = dir.join("nested").join("held.bin");
        std::fs::write(&held, vec![0u8; 700]).unwrap();
        std::fs::write(dir.join("nested").join("free.bin"), vec![0u8; 300]).unwrap();
        std::fs::write(dir.join("old.bin"), vec![0u8; 24]).unwrap();
        // No FILE_SHARE_DELETE: the sweep cannot delete this one, as with a running program
        let _lock = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(0x1 | 0x2)
            .open(&held)
            .unwrap();
        let pass = sweep_tree(&dir, Duration::ZERO);
        assert_eq!(pass.locked, 700, "the held file's bytes are counted");
        assert_eq!(pass.locked_files, 1);
        assert_eq!(pass.denied, 0);
        assert_eq!(pass.files, 2, "its neighbours still go");
        assert!(held.exists());
        assert!(!dir.join("nested").join("free.bin").exists());
        assert!(!dir.join("old.bin").exists());
        drop(_lock);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Age is a hard filter: a fresh file belongs to whatever just wrote it
    #[test]
    fn a_fresh_file_is_left_alone_when_an_age_is_asked_for() {
        let dir = probe("age");
        std::fs::write(dir.join("fresh.bin"), vec![0u8; 128]).unwrap();
        let (bytes, files) = measure(&dir, Duration::from_secs(24 * 60 * 60));
        assert_eq!((bytes, files), (0, 0));
        assert_eq!(measure(&dir, Duration::ZERO).0, 128);
        let pass = sweep_tree(&dir, Duration::from_secs(24 * 60 * 60));
        assert_eq!(pass.files, 0);
        assert!(dir.join("fresh.bin").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A cache folder is `Cache`, `Code Cache`, `GPUCache` or `cache2` and never a profile's data
    #[test]
    fn a_cache_path_is_checked_before_it_enters_a_sweep() {
        assert!(allowed_cache_path(Path::new(
            "C:\\Users\\x\\AppData\\Local\\Microsoft\\Edge\\User Data\\Default\\Cache"
        )));
        assert!(allowed_cache_path(Path::new(
            "C:\\Users\\x\\AppData\\Roaming\\Mozilla\\Firefox\\Profiles\\a.default\\cache2"
        )));
        assert!(allowed_cache_path(Path::new(
            "C:\\Users\\x\\AppData\\Local\\EpicGamesLauncher\\Saved\\webcache_4147"
        )));
        // A profile's own databases are not a cache, however the path is built
        assert!(!allowed_cache_path(Path::new(
            "C:\\Users\\x\\AppData\\Local\\Microsoft\\Edge\\User Data\\Default\\Network\\Cookies"
        )));
        assert!(!allowed_cache_path(Path::new(
            "C:\\Users\\x\\AppData\\Local\\Microsoft\\Edge\\User Data\\Default\\Cache\\..\\Network"
        )));
        assert!(!allowed_cache_path(Path::new(
            "C:\\Users\\x\\AppData\\Local\\Microsoft\\Edge\\User Data\\Default\\Local Storage"
        )));
        // Nor is an arbitrary folder that merely exists
        assert!(!allowed_cache_path(Path::new(
            "C:\\Users\\x\\AppData\\Local\\NVIDIA\\DXCache"
        )));
        assert!(!allowed_cache_path(Path::new(
            "C:\\Users\\x\\AppData\\Local\\D3DSCache"
        )));
    }

    /// The layout picks the Chromium trio and leaves a stray `Cache` and every shader cache alone
    #[test]
    fn the_chromium_layout_is_what_makes_a_cache_folder() {
        let root = probe("chromium");
        let profile = root.join("Default");
        std::fs::create_dir_all(profile.join("Cache")).unwrap();
        std::fs::create_dir_all(profile.join("Code Cache")).unwrap();
        std::fs::create_dir_all(profile.join("ShaderCache")).unwrap();
        std::fs::write(profile.join("Cache").join("entry"), b"x").unwrap();
        // A game's own folder called Cache, with nothing beside it
        let stray = root.join("SomeGame").join("Cache");
        std::fs::create_dir_all(&stray).unwrap();
        let found = chromium_caches_under(&root, 3);
        assert!(found.iter().any(|path| path.ends_with("Default\\Cache")),
            "the trio was missed: {found:?}");
        assert!(found.iter().any(|path| path.ends_with("Default\\Code Cache")));
        assert!(!found.iter().any(|path| path.ends_with("SomeGame\\Cache")),
            "a stray Cache was swept: {found:?}");
        assert!(!found.iter().any(|path| path.ends_with("ShaderCache")),
            "a shader cache was swept: {found:?}");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A profile's Cache with Cache_Data inside is a Chromium cache even alone
    #[test]
    fn a_cache_holding_cache_data_is_a_chromium_cache() {
        let root = probe("cache-data");
        let profile = root.join("Profile 1");
        std::fs::create_dir_all(profile.join("Cache").join("Cache_Data")).unwrap();
        let found = chromium_caches_under(&root, 3);
        assert_eq!(found.len(), 1, "found: {found:?}");
        assert!(found[0].ends_with("Cache"));
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Every browser path the sweep would touch is a cache folder, never cookies or storage
    #[test]
    fn the_browser_sweep_names_only_cache_folders() {
        for cache in browser_caches() {
            for path in &cache.paths {
                let text = path.display().to_string().to_ascii_lowercase();
                assert!(
                    text.ends_with("cache")
                        || text.ends_with("code cache")
                        || text.ends_with("gpucache")
                        || text.ends_with("cache2"),
                    "not a cache folder: {}",
                    path.display()
                );
                for private in PROFILE_DATA {
                    assert!(
                        !text.contains(private),
                        "profile data in a sweep path: {}",
                        path.display()
                    );
                }
            }
        }
    }

    /// No category names a shader cache: Adam's rule, and the test that answers the question
    #[test]
    fn no_sweep_path_is_a_shader_cache() {
        let mut paths: Vec<PathBuf> = dev_dirs();
        paths.extend(nvidia_dirs());
        paths.extend(update_dirs());
        paths.extend(package_cache_dirs());
        for caches in [app_caches(), browser_caches()] {
            paths.extend(app_cache_paths(&caches));
        }
        for path in paths {
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().to_ascii_lowercase())
                .unwrap_or_default();
            assert!(
                !matches!(
                    name.as_str(),
                    "dxcache"
                        | "glcache"
                        | "computecache"
                        | "d3dscache"
                        | "shadercache"
                        | "grshadercache"
                        | "graphitedawncache"
                        | "dawnwebgpucache"
                        | "nv_cache"
                        | "installer2"
                ),
                "a shader cache or uninstall data was named: {}",
                path.display()
            );
        }
    }

    /// Only caches: nothing a toolchain keeps as its own install belongs in the dev sweep
    #[test]
    fn the_dev_sweep_names_caches_and_nothing_installed() {
        for dir in dev_dirs() {
            let name = dir
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or_default()
                .to_ascii_lowercase();
            assert!(
                matches!(name.as_str(), "cache" | "src" | "npm-cache" | "v3-cache"),
                "not a cache: {}",
                dir.display()
            );
            assert!(!dir.ends_with(".cargo"), "the toolchains themselves stay");
            assert!(!dir.ends_with(".rustup"));
        }
    }

    /// Orphan sweep names its store, skips this week, and never touches a shader cache
    #[test]
    fn the_msi_sweep_stays_inside_the_installer_folder() {
        let script = msi_script();
        assert!(script.contains("Installer"));
        assert!(script.contains(".msi") && script.contains(".msp"));
        assert!(script.contains("AddDays(-7)"), "a fresh setup is not an orphan");
        assert!(script.contains("PSPath"), "a registry key's Name has no drive in it");
        assert!(!script.contains("DXCache") && !script.contains("GLCache"));
        // Unbalanced braces never parse, and a sweep that never runs looks like it worked
        assert_eq!(
            script.matches('{').count(),
            script.matches('}').count(),
            "unbalanced braces"
        );
    }

    /// The one administrator pass has to carry the machine-owned NVIDIA folders: they used to be
    /// left out, which is why gigabytes stayed after the safe button reported success
    #[test]
    fn the_elevated_pass_empties_the_machine_nvidia_folders() {
        let script = elevated_script(
            &[],
            &[PathBuf::from("C:\\ProgramData\\NVIDIA Corporation\\NVIDIA App\\UpdateFramework")],
            &[],
            &[],
            &[],
            false,
        );
        assert!(script.contains("UpdateFramework"));
        assert!(script.contains("Remove-Item -Recurse -Force"));
        assert!(!script.contains("DXCache") && !script.contains("GLCache"));
        assert_eq!(script.matches('{').count(), script.matches('}').count());
    }

    /// A quote in a path cannot end the PowerShell string it sits in
    #[test]
    fn a_path_in_a_script_is_quoted_and_escaped() {
        let path = PathBuf::from("C:\\Load 'em\\Cache");
        let script = empty_statement(&path);
        assert!(script.contains("'C:\\Load ''em\\Cache'"), "script: {script}");
    }

    /// Two names, two piles; anything else is a caller mistake, not something to guess
    #[test]
    fn an_unknown_sweep_is_refused_rather_than_guessed() {
        let unknown = sweep_run("everything");
        assert!(unknown.error.is_some());
        assert!(unknown.parts.is_empty());
        assert!(!nvidia_dirs().iter().any(|dir| dir.ends_with("Installer2")));
    }

    #[test]
    fn only_the_known_piles_have_names() {
        assert!(sweep_run("nvidia cache").error.is_some());
        assert!(sweep_run("").error.is_some());
    }

    /// Manual is the only tier that stays out of the safe button, and a bare category reports
    /// itself with its tier and whether it needs a prompt
    #[test]
    fn the_tab_orders_the_categories_and_marks_the_manual_ones() {
        let report = sweep_scan();
        let ids: Vec<&str> = report.categories.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids, SWEEP_IDS.to_vec());
        let manual: Vec<&str> = report
            .categories
            .iter()
            .filter(|c| c.tier == "manual")
            .map(|c| c.id.as_str())
            .collect();
        assert_eq!(manual, vec!["leftovers", "downloads"], "only these ask first");
        // Browser caches are HTTP cache and nothing else, so they go with the safe button
        let browsers = report
            .categories
            .iter()
            .find(|c| c.id == "browsers")
            .expect("the browser row");
        assert_eq!(browsers.tier, "safe");
        for category in &report.categories {
            assert_eq!(category.admin, needs_admin(&category.id));
        }
        let safe: u64 = report
            .categories
            .iter()
            .filter(|c| c.tier == "safe")
            .map(|c| c.bytes)
            .sum();
        assert_eq!(report.safe_bytes, safe);
        let manual_bytes: u64 = report
            .categories
            .iter()
            .filter(|c| c.tier == "manual")
            .map(|c| c.bytes)
            .sum();
        assert_eq!(report.manual_bytes, manual_bytes);
    }

    /// A tick selection is split into safe ids and manual ones, and an unknown name is refused
    #[test]
    fn a_selection_splits_safe_and_manual_categories() {
        let empty = sweep_selected(&[]);
        assert!(empty.parts.is_empty());
        assert!(empty.error.is_none());
        let refused = sweep_selected(&["browserz".to_string()]);
        assert!(refused.error.is_some());
        assert!(refused.parts.is_empty());
        let ids = ["apps".to_string(), "leftovers".to_string(), "downloads".to_string()];
        let (safe, manual) = split_selection(&ids).expect("a known selection");
        assert!(safe.contains("apps") && safe.len() == 1);
        assert_eq!(manual, vec!["leftovers", "downloads"]);
        let one = ["leftovers".to_string()];
        let (only_safe, only_manual) = split_selection(&one).expect("a manual tick");
        assert!(only_safe.is_empty());
        assert_eq!(only_manual, vec!["leftovers"]);
        let report = sweep_scan();
        let safe_in_tab: Vec<String> = report
            .categories
            .iter()
            .filter(|c| c.tier == "safe")
            .map(|c| c.id.clone())
            .collect();
        assert_eq!(safe_in_tab, PICKABLE_IDS.to_vec());
        let manual_in_tab: Vec<String> = report
            .categories
            .iter()
            .filter(|c| c.tier == "manual")
            .map(|c| c.id.clone())
            .collect();
        assert_eq!(manual_in_tab, MANUAL_IDS.to_vec());
    }

    /// The everything button is built from both lists, so it covers every row the tab shows
    #[test]
    fn everything_covers_every_row_on_the_tab() {
        let mut all: Vec<&str> = PICKABLE_IDS.to_vec();
        all.extend(MANUAL_IDS);
        let report = sweep_scan();
        let tab: Vec<String> = report.categories.iter().map(|c| c.id.clone()).collect();
        assert_eq!(all, tab.iter().map(String::as_str).collect::<Vec<_>>());
    }

    /// A folder is only offered when it is old, big and names nothing installed
    #[test]
    fn an_abandoned_folder_is_offered_only_when_old_big_and_unknown() {
        let root = probe("leftovers");
        let big = root.join("AbandonedApp");
        std::fs::create_dir_all(&big).unwrap();
        std::fs::write(big.join("data.bin"), vec![0u8; 54_000_000]).unwrap();
        let small = root.join("TinyApp");
        std::fs::create_dir_all(&small).unwrap();
        std::fs::write(small.join("data.bin"), vec![0u8; 1000]).unwrap();
        let known = root.join("Discord");
        std::fs::create_dir_all(&known).unwrap();
        std::fs::write(known.join("data.bin"), vec![0u8; 54_000_000]).unwrap();

        let later = SystemTime::now() + Duration::from_secs(200 * 24 * 60 * 60);
        let empty: HashSet<String> = HashSet::new();
        // Big enough and long untouched, so both real folders pass the size and age rules
        let found = leftovers_in(
            &[root.clone()],
            &empty,
            later,
        );
        let names: Vec<String> = entry_items(&found).into_iter().map(|item| item.name).collect();
        assert!(names.iter().any(|name| name == "AbandonedApp"), "found: {names:?}");
        assert!(!names.iter().any(|name| name == "TinyApp"), "too small: {names:?}");
        assert!(!names.iter().any(|name| name == "Discord"), "a known app folder: {names:?}");

        // A folder the installed list knows is never offered
        let mut installed: HashSet<String> = HashSet::new();
        installed.insert("abandonedapp".to_string());
        let named = leftovers_in(&[root.clone()], &installed, later);
        assert!(named.is_empty(), "an installed app was offered: {named:?}");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// A fresh folder is left alone however big it is
    #[test]
    fn a_fresh_folder_is_never_a_leftover() {
        let root = probe("leftovers-fresh");
        let dir = root.join("JustWritten");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("data.bin"), vec![0u8; 54_000_000]).unwrap();
        let empty: HashSet<String> = HashSet::new();
        let found = leftovers_in(&[root.clone()], &empty, SystemTime::now());
        assert!(found.is_empty(), "a folder written today was offered: {found:?}");
        let _ = std::fs::remove_dir_all(&root);
    }

    /// Only loose installer files older than a week; anything in a subfolder is a portable app
    #[test]
    fn only_old_loose_installers_are_offered() {
        let dir = probe("downloads");
        std::fs::create_dir_all(dir.join("Extracted")).unwrap();
        std::fs::write(dir.join("setup.exe"), b"x").unwrap();
        std::fs::write(dir.join("notes.txt"), b"x").unwrap();
        std::fs::write(dir.join("Extracted").join("app.exe"), b"x").unwrap();
        let later = SystemTime::now() + Duration::from_secs(8 * 24 * 60 * 60);
        let found = old_installers_in(&dir, later);
        let items = entry_items(&found);
        let names: Vec<&str> = items.iter().map(|item| item.name.as_str()).collect();
        assert_eq!(names, vec!["setup.exe"], "found: {items:?}");
        assert_eq!(items[0].bytes, 1, "the row needs the size of the installer");
        // Today's download is not an old installer yet
        assert!(old_installers_in(&dir, SystemTime::now()).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The system sweep names the system temp folder with its day filter and keeps its braces even
    #[test]
    fn the_system_sweep_scripts_are_balanced_and_keep_the_age_filter() {
        let temp = SystemTarget {
            path: PathBuf::from("C:\\Windows\\Temp"),
            min_age: Duration::from_secs(24 * 60 * 60),
        };
        let script = system_statement(&temp);
        assert!(script.contains("Get-Date).AddSeconds(-86400)"), "script: {script}");
        assert!(script.contains("-PathType Leaf") && script.contains("-PathType Container"));
        assert_eq!(script.matches('{').count(), script.matches('}').count());
        let fresh = SystemTarget {
            path: PathBuf::from("C:\\Windows\\Minidump"),
            min_age: Duration::ZERO,
        };
        assert!(!system_statement(&fresh).contains("AddSeconds"));
    }

    /// A ticked manual folder goes for good, folder and all, and its bytes come back as freed
    #[test]
    fn a_ticked_manual_folder_is_deleted_for_good() {
        let dir = probe("manual");
        let folder = dir.join("Abandoned");
        std::fs::create_dir_all(folder.join("nested")).unwrap();
        std::fs::write(folder.join("nested").join("a.bin"), vec![0u8; 512]).unwrap();
        let freed = sweep_manual("leftovers", vec![(folder.clone(), 512)]);
        assert!(!folder.exists(), "the folder itself goes too");
        assert_eq!(freed.freed, 512);
        assert_eq!(freed.files, 1);
        assert_eq!(freed.left, 0);
        // A loose installer file goes the same way
        let setup = dir.join("old-setup.exe");
        std::fs::write(&setup, vec![0u8; 64]).unwrap();
        let freed = sweep_manual("downloads", vec![(setup.clone(), 64)]);
        assert!(!setup.exists());
        assert_eq!(freed.freed, 64);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_version_is_four_numbers_or_nothing() {
        assert_eq!(parse_version("32.0.16.2124"), Some((32, 0, 16, 2124)));
        assert_eq!(parse_version(" 32.0.16.2124 "), Some((32, 0, 16, 2124)));
        assert_eq!(parse_version("1.2.3"), None);
        assert_eq!(parse_version("10/27/2026"), None);
    }

    /// Only NVIDIA blocks become names; AMD and spacedesk are somebody else's driver
    #[test]
    fn only_the_nvidia_blocks_become_names() {
        let text = "Published Name:     oem88.inf\n\
                    Original Name:      nvami.inf\n\
                    Driver Version:     10/27/2026 32.0.16.2114\n\
                    \n\
                    Published Name:     oem74.inf\n\
                    Original Name:      spacedeskdisplay.inf\n\
                    Driver Version:     06/02/2025 10.2.398.176\n";
        let names = published_names_from(text);
        assert_eq!(
            names.get(&(32, 0, 16, 2114)).map(String::as_str),
            Some("oem88.inf")
        );
        assert_eq!(names.len(), 1, "a foreign driver became a name");
    }

    /// A name out of program output still has to look like a driver name
    #[test]
    fn a_published_name_has_to_look_like_one() {
        assert!(is_published("oem88.inf"));
        assert!(!is_published("nvami.inf"));
        assert!(!is_published("oem.inf"));
        assert!(!is_published("oem88.inf; whoami"));
        let packages = [
            DriverPackage {
                version: (32, 0, 16, 2114),
                published: "oem88.inf".to_string(),
                size: 0,
            },
            DriverPackage {
                version: (32, 0, 16, 2100),
                published: "; Start-Process calc".to_string(),
                size: 0,
            },
        ];
        let script = driver_script(&packages);
        assert!(script.contains("pnputil.exe /delete-driver oem88.inf /uninstall /force"));
        assert!(!script.contains("Start-Process"));
    }

    /// The list of apps the sweep knows never names offline data or a profile database
    #[test]
    fn the_app_list_does_not_name_offline_data() {
        for cache in app_caches() {
            for path in &cache.paths {
                let text = path.display().to_string().to_ascii_lowercase();
                assert!(!text.ends_with("\\storage"), "offline downloads: {}", path.display());
                assert!(!text.ends_with("\\cookies"), "{}", path.display());
            }
        }
    }

    /// The folder rows list the biggest folder first and carry each size, so the list reads before a click
    #[test]
    fn manual_items_are_listed_biggest_first_with_their_size() {
        let entries = vec![
            (PathBuf::from(r"C:\Apps\Small"), 100u64),
            (PathBuf::from(r"C:\Apps\Big"), 900u64),
            (PathBuf::from(r"C:\Apps\Same"), 900u64),
        ];
        let items = entry_items(&entries);
        let names: Vec<&str> = items.iter().map(|item| item.name.as_str()).collect();
        assert_eq!(names, vec!["Big", "Same", "Small"], "order: {names:?}");
        assert_eq!(items.iter().map(|item| item.bytes).sum::<u64>(), 1900);
    }
}
