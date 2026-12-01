// Cleaning: measures the temp folder and Recycle Bin, empties them, then measures again

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use windows::core::PCWSTR;
use windows::Win32::UI::Shell::{SHQueryRecycleBinW, SHQUERYRBINFO};

use crate::log;

/// What is lying around, in bytes.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Sizes {
    /// The user %TEMP%, summed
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
    /// Files another program holds open, left where they are
    pub skipped: u64,
}

fn temp_dir() -> Option<PathBuf> {
    std::env::var_os("TEMP")
        .or_else(|| std::env::var_os("TMP"))
        .map(PathBuf::from)
        .filter(|path| path.is_dir())
}

/// Sums one level of nesting under dir; unreadable entries count as zero, not an error
fn size_of(dir: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut total = 0u64;
    for entry in entries.flatten() {
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if meta.is_dir() {
            total += size_of(&entry.path());
        } else {
            total += meta.len();
        }
    }
    total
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
    let temp = temp_dir().map(|dir| size_of(&dir)).unwrap_or(0);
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

/// Empties what it can and reports the measured difference, not the hoped one
fn empty_temp() -> (u64, u64) {
    let Some(dir) = temp_dir() else {
        return (0, 0);
    };
    let before = size_of(&dir);
    let mut skipped = 0u64;
    let Ok(entries) = std::fs::read_dir(&dir) else {
        return (0, 0);
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let result = if meta.is_dir() {
            std::fs::remove_dir_all(&path)
        } else {
            std::fs::remove_file(&path)
        };
        if result.is_err() {
            // In use by something running: leave it, and count what stayed
            skipped += if meta.is_dir() { 0 } else { meta.len() };
        }
    }
    let after = size_of(&dir);
    (before.saturating_sub(after), skipped)
}

/// Empties the Recycle Bin without the dialog, then measures both piles again.
pub fn run() -> Freed {
    let (temp, skipped) = empty_temp();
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
        skipped,
    };
    log::line(format!(
        "clean run: {} B freed ({} B temp, {} B recycle), {} B skipped",
        freed.temp + freed.recycle,
        freed.temp,
        freed.recycle,
        freed.skipped
    ));
    freed
}

/// Leftovers from drivers, updates, installers and dev tools, measured apart from temp
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Residue {
    /// Downloaded driver packages plus the older package in the driver store
    pub nvidia: u64,
    /// Update payloads already installed, still in SoftwareDistribution
    pub update: u64,
    /// Package Cache folders: installers kept for repair, rebuilt by nothing
    pub package_cache: u64,
    /// Installer packages no registered product names; unreadable without administrator
    pub msi: u64,
    /// Cargo crates, npm metadata and uv wheels, all re-downloaded on the next build
    pub dev: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResidueFreed {
    pub nvidia: u64,
    pub update: u64,
    pub package_cache: u64,
    pub msi: u64,
    pub dev: u64,
    /// Bytes the sweep could not take: held open, or needing a prompt nobody answered
    pub skipped: u64,
}


/// Driver update leftovers. Shader caches and Installer2 are deliberately excluded
fn nvidia_dirs() -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    if let Some(program) = std::env::var_os("ProgramData") {
        let program = PathBuf::from(program);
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
    out.retain(|path| path.is_dir());
    out
}

/// Update leftovers; partly unreadable without admin, so the number can read low
fn update_dirs() -> Vec<PathBuf> {
    let root = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("C:\\Windows"));
    let drive = root
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("C:\\"));
    let mut out = vec![
        root.join("SoftwareDistribution").join("Download"),
        root.join("Windows.old"),
        drive.join("$WinREAgent"),
        drive.join("$WINDOWS.~BT"),
        drive.join("$Windows.~WS"),
    ];
    out.retain(|dir| dir.is_dir());
    out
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
    let root = std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("C:\\Windows"));
    let store = root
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

/// NVIDIA row: older driver packages plus the two installer folders
fn nvidia_residue() -> u64 {
    let store: u64 = older_packages().iter().map(|package| package.size).sum();
    let downloads: u64 = nvidia_dirs().iter().map(|dir| size_of(dir)).sum();
    store + downloads
}

/// Package Cache: installers an MSI setup keeps for repair; nothing cleans them
fn package_cache_dirs() -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    if let Some(program) = std::env::var_os("ProgramData") {
        out.push(PathBuf::from(program).join("Package Cache"));
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        out.push(PathBuf::from(local).join("Package Cache"));
    }
    out.retain(|path| path.is_dir());
    out
}

/// Caches a dev toolchain can rebuild: cargo crates, npm metadata, uv wheels
fn dev_dirs() -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let local = PathBuf::from(local);
        out.push(local.join("npm-cache"));
        out.push(local.join("uv").join("cache"));
    }
    if let Some(roaming) = std::env::var_os("APPDATA") {
        out.push(PathBuf::from(roaming).join("npm-cache"));
    }
    if let Some(home) = std::env::var_os("USERPROFILE") {
        let registry = PathBuf::from(home).join(".cargo").join("registry");
        out.push(registry.join("cache"));
        out.push(registry.join("src"));
    }
    out.retain(|path| path.is_dir());
    out
}

fn msi_store() -> PathBuf {
    std::env::var_os("SystemRoot")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("C:\\Windows"))
        .join("Installer")
}

/// Names registered products still use, lowercased; None means nothing came back
fn msi_reference_set() -> Option<std::collections::HashSet<String>> {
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
    let set: std::collections::HashSet<String> = text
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
    let week = std::time::Duration::from_secs(7 * 24 * 60 * 60);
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

/// The older driver packages, the installer's own folders, the two `Package Cache`s and the
/// toolchain caches are all plain file work; only the driver store needs an administrator.
fn clear_package_cache() -> Result<ResidueFreed, String> {
    let dirs = package_cache_dirs();
    let before: u64 = dirs.iter().map(|dir| size_of(dir)).sum();
    let machine: Vec<&PathBuf> = dirs
        .iter()
        .filter(|dir| {
            std::env::var_os("ProgramData")
                .map(|program| dir.starts_with(PathBuf::from(program)))
                .unwrap_or(false)
        })
        .collect();
    let mut skipped = 0u64;
    for dir in dirs.iter().filter(|dir| !machine.contains(dir)) {
        skipped += empty_contents(dir);
    }
    if !machine.is_empty() {
        crate::elevate::run_elevated_wait(&package_cache_script(&machine))?;
    }
    let after: u64 = dirs.iter().map(|dir| size_of(dir)).sum();
    let freed = before.saturating_sub(after);
    log::line(format!(
        "clean package cache: {freed} B freed of {before} B in {} folders, {skipped} B kept",
        dirs.len()
    ));
    Ok(ResidueFreed {
        package_cache: freed,
        skipped: skipped + after,
        ..Default::default()
    })
}

/// Elevated Package Cache sweep: the folder stays, its contents go
fn package_cache_script(dirs: &[&PathBuf]) -> String {
    let mut script = String::from("$ErrorActionPreference='SilentlyContinue';");
    for dir in dirs {
        script.push_str(&format!(
            " if (Test-Path -LiteralPath '{path}') {{ Get-ChildItem -LiteralPath '{path}' -Force | Remove-Item -Recurse -Force }};",
            path = dir.display().to_string().replace('\'', "''")
        ));
    }
    script
}

/// Which packages no product names any more. Readable without a prompt, so the window shows a
/// number; deleting them is what needs the administrator.
fn clear_msi_orphans() -> Result<ResidueFreed, String> {
    let before = msi_orphans().0;
    if before == 0 {
        return Ok(ResidueFreed::default());
    }
    crate::elevate::run_elevated_wait(&msi_script())?;
    let after = msi_orphans().0;
    let freed = before.saturating_sub(after);
    log::line(format!(
        "clean msi orphans: {freed} B freed of {before} B"
    ));
    Ok(ResidueFreed {
        msi: freed,
        skipped: after,
        ..Default::default()
    })
}

/// The toolchain caches; nothing here needs a prompt.
fn clear_dev() -> Result<ResidueFreed, String> {
    let dirs = dev_dirs();
    let before: u64 = dirs.iter().map(|dir| size_of(dir)).sum();
    let mut skipped = 0u64;
    for dir in &dirs {
        skipped += empty_contents(dir);
    }
    let after: u64 = dirs.iter().map(|dir| size_of(dir)).sum();
    let freed = before.saturating_sub(after);
    log::line(format!(
        "clean dev caches: {freed} B freed of {before} B in {} folders",
        dirs.len()
    ));
    Ok(ResidueFreed {
        dev: freed,
        skipped: skipped + after,
        ..Default::default()
    })
}

/// What every pile weighs right now, by the same reading the rows show.
fn pile_sizes() -> Residue {
    Residue {
        nvidia: nvidia_residue(),
        update: update_dirs().iter().map(|dir| size_of(dir)).sum(),
        package_cache: package_cache_dirs().iter().map(|dir| size_of(dir)).sum(),
        msi: msi_orphans().0,
        dev: dev_dirs().iter().map(|dir| size_of(dir)).sum(),
    }
}

/// Everything in one pass: the folders a plain process may empty are emptied here, and one
/// administrator prompt carries the driver store, the update payloads, the machine's `Package Cache`
/// and the orphaned installers. One prompt instead of four is the whole point of this button.
fn clear_all() -> Result<ResidueFreed, String> {
    let before = pile_sizes();
    let mut skipped = 0u64;
    for dir in nvidia_dirs() {
        skipped += empty_contents(&dir);
    }
    let cache_dirs = package_cache_dirs();
    let machine_cache: Vec<&PathBuf> = cache_dirs
        .iter()
        .filter(|dir| {
            std::env::var_os("ProgramData")
                .map(|program| dir.starts_with(PathBuf::from(program)))
                .unwrap_or(false)
        })
        .collect();
    let user_cache: Vec<&PathBuf> = cache_dirs
        .iter()
        .filter(|dir| !machine_cache.iter().any(|machine| machine == dir))
        .collect();
    for dir in &user_cache {
        skipped += empty_contents(dir);
    }
    for dir in dev_dirs() {
        skipped += empty_contents(&dir);
    }

    let mut script = String::from("$ErrorActionPreference='SilentlyContinue';");
    let packages = older_packages();
    if !packages.is_empty() {
        for package in packages.iter().filter(|p| is_published(&p.published)) {
            script.push_str(&format!(
                " pnputil.exe /delete-driver {} /uninstall /force;",
                package.published
            ));
        }
    }
    let dirs = update_dirs();
    if !dirs.is_empty() {
        script.push_str(" Stop-Service -Name wuauserv,bits -Force;");
        for dir in &dirs {
            script.push_str(&format!(
                " if (Test-Path -LiteralPath '{path}') {{ Get-ChildItem -LiteralPath '{path}' -Force | Remove-Item -Recurse -Force }};",
                path = dir.display().to_string().replace('\'', "''")
            ));
        }
        script.push_str(" Start-Service -Name wuauserv,bits;");
    }
    if !machine_cache.is_empty() {
        script.push_str(&package_cache_script(&machine_cache));
    }
    script.push_str(&msi_sweep());
    crate::elevate::run_elevated_wait(&script)?;

    let after = pile_sizes();
    let freed = ResidueFreed {
        nvidia: before.nvidia.saturating_sub(after.nvidia),
        update: before.update.saturating_sub(after.update),
        package_cache: before.package_cache.saturating_sub(after.package_cache),
        msi: before.msi.saturating_sub(after.msi),
        dev: before.dev.saturating_sub(after.dev),
        skipped: skipped
            + after.nvidia
            + after.update
            + after.package_cache
            + after.msi
            + after.dev,
    };
    log::line(format!(
        "clean everything: {} B freed, {} B kept, {} old driver packages",
        freed.nvidia + freed.update + freed.package_cache + freed.msi + freed.dev,
        freed.skipped,
        packages.len()
    ));
    Ok(freed)
}

/// What the residue rows show before anything is clicked.
pub fn residue_scan() -> Residue {
    let sizes = pile_sizes();
    log::line(format!(
        "clean residue scan: {} B nvidia, {} B windows update, {} B package cache, {} B msi orphans, {} B dev caches",
        sizes.nvidia, sizes.update, sizes.package_cache, sizes.msi, sizes.dev
    ));
    sizes
}

/// Clears one of the piles, or all of them under one prompt. None of them touches the temp folder,
/// the Recycle Bin or a shader cache.
pub fn residue_run(kind: &str) -> Result<ResidueFreed, String> {
    match kind {
        "nvidia" => clear_nvidia(),
        "update" => clear_update(),
        "installer" => clear_package_cache(),
        "msi" => clear_msi_orphans(),
        "dev" => clear_dev(),
        "all" => clear_all(),
        other => Err({
            // i18n-ok: a programming mistake, not a sentence for the window.
            format!("unknown residue: {other}")
        }),
    }
}

/// Empties a folder's contents and keeps the folder itself: NVIDIA and Windows both expect their
/// cache folder to be there, and both rebuild what is missing. Returns what stayed behind.
fn empty_contents(dir: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut skipped = 0u64;
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let result = if meta.is_dir() {
            std::fs::remove_dir_all(&path)
        } else {
            std::fs::remove_file(&path)
        };
        if result.is_err() {
            skipped += if meta.is_dir() {
                size_of(&path)
            } else {
                meta.len()
            };
        }
    }
    skipped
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

/// Script that removes older driver packages: one pnputil call per package
fn driver_script(packages: &[DriverPackage]) -> String {
    let mut script = String::from("$ErrorActionPreference='SilentlyContinue';");
    for package in packages.iter().filter(|p| is_published(&p.published)) {
        script.push_str(&format!(
            " pnputil.exe /delete-driver {} /uninstall /force;",
            package.published
        ));
    }
    script
}

/// Older driver packages and installer folders; only the store needs a prompt
fn clear_nvidia() -> Result<ResidueFreed, String> {
    let before = nvidia_residue();
    let packages = older_packages();
    if !packages.is_empty() {
        crate::elevate::run_elevated_wait(&driver_script(&packages))?;
    }
    let mut skipped = 0u64;
    for dir in nvidia_dirs() {
        skipped += empty_contents(&dir);
    }
    let after = nvidia_residue();
    let freed = before.saturating_sub(after);
    log::line(format!(
        "clean nvidia residue: {freed} B freed of {before} B ({} old packages), {skipped} B kept",
        packages.len()
    ));
    Ok(ResidueFreed {
        nvidia: freed,
        update: 0,
        skipped: skipped + after,
        ..Default::default()
    })
}

/// Elevated update sweep: services stop first because Windows holds the payloads open
fn update_script(dirs: &[PathBuf]) -> String {
    let mut script = String::from("$ErrorActionPreference='SilentlyContinue'; Stop-Service -Name wuauserv,bits -Force;");
    for dir in dirs {
        script.push_str(&format!(
            " if (Test-Path -LiteralPath '{path}') {{ Get-ChildItem -LiteralPath '{path}' -Force | Remove-Item -Recurse -Force }};",
            path = dir.display()
        ));
    }
    script.push_str(" Start-Service -Name wuauserv,bits");
    script
}

/// Empties update leftovers under one prompt; reports the measured difference
fn clear_update() -> Result<ResidueFreed, String> {
    let dirs = update_dirs();
    if dirs.is_empty() {
        return Ok(ResidueFreed::default());
    }
    let before: u64 = dirs.iter().map(|dir| size_of(dir)).sum();
    crate::elevate::run_elevated_wait(&update_script(&dirs))?;
    let after: u64 = dirs.iter().map(|dir| size_of(dir)).sum();
    let freed = before.saturating_sub(after);
    log::line(format!(
        "clean update residue: {freed} B freed of {before} B in {} folders",
        dirs.len()
    ));
    Ok(ResidueFreed {
        nvidia: 0,
        update: freed,
        skipped: after,
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_size_is_the_sum_of_what_is_there() {
        let dir = std::env::temp_dir().join("oczi-clean-probe");
        let _ = std::fs::remove_dir_all(&dir);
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

    /// Emptying keeps the folder: NVIDIA rebuilds what is missing
    #[test]
    fn emptying_a_folder_takes_its_contents_and_leaves_it_standing() {
        let dir = std::env::temp_dir().join("oczi-residue-probe");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("nested")).unwrap();
        std::fs::write(dir.join("a.bin"), vec![0u8; 800]).unwrap();
        std::fs::write(dir.join("nested").join("b.bin"), vec![0u8; 224]).unwrap();
        assert_eq!(size_of(&dir), 1024);
        assert_eq!(empty_contents(&dir), 0);
        assert!(dir.is_dir(), "the cache folder itself has to stay");
        assert_eq!(size_of(&dir), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Two names, two piles; anything else is a caller mistake, not something to guess
    #[test]
    fn an_unknown_residue_is_refused_rather_than_guessed() {
        assert!(residue_run("everything").is_err());
        assert!(!nvidia_dirs().iter().any(|dir| dir.ends_with("Installer2")));
        // Shader caches rebuild during play, so no sweep may name them.
        assert!(!nvidia_dirs().iter().any(|dir| {
            matches!(
                dir.file_name().and_then(|name| name.to_str()),
                Some("DXCache" | "GLCache" | "ComputeCache")
            )
        }));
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
                matches!(name.as_str(), "cache" | "src" | "npm-cache"),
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

    #[test]
    fn only_the_known_piles_have_names() {
        assert!(residue_run("nvidia cache").is_err());
        assert!(residue_run("").is_err());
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
}

// HWND and root path are null on purpose: every drive, no window
use windows::Win32::UI::Shell::SHEmptyRecycleBinW;
