// is there a newer release, one GitHub call, its installer applied after Oczi exits

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Emitter};

/// The repository releases come from, one place to point a fork elsewhere
const REPO: &str = "Adamowyy/oczi";

/// Shorter than the chat's 15 s, this runs at startup
const TIMEOUT: Duration = Duration::from_secs(6);

/// GitHub refuses a request without a User-Agent
const USER_AGENT: &str = concat!("Oczi/", env!("CARGO_PKG_VERSION"));

/// How long after launch the check waits, the island comes first
const SETTLE: Duration = Duration::from_secs(12);

/// Dropped by the card's Restart now, the swap script starts the new build
const RELAUNCH: &str = "relaunch.flag";

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Release {
    /// The release tag without `windows-` or `v`
    pub version: String,
    /// The release page, for the clickable line in the card
    pub url: String,
}

/// An installer on disk and checked, waiting for the next exit
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Ready {
    pub version: String,
    /// Absolute path of the downloaded installer
    pub installer: String,
}

/// True when `remote` beats `current`, compared as numbers, unreadable never does
pub fn is_newer(remote: &str, current: &str) -> bool {
    let parse = |v: &str| -> Option<Vec<u64>> {
        let mut fields = Vec::new();
        for part in v.trim().trim_start_matches(['v', 'V']).split('.') {
            // a suffix such as -beta.1 stops the field there
            let digits: String = part.chars().take_while(|c| c.is_ascii_digit()).collect();
            if digits.is_empty() {
                return None;
            }
            fields.push(digits.parse().ok()?);
        }
        Some(fields)
    };
    let (Some(remote), Some(current)) = (parse(remote), parse(current)) else {
        return false;
    };
    // padded, so 0.2 and 0.2.0 compare as the same version
    for i in 0..remote.len().max(current.len()) {
        let a = remote.get(i).copied().unwrap_or(0);
        let b = current.get(i).copied().unwrap_or(0);
        if a != b {
            return a > b;
        }
    }
    false
}

/// The version a tag carries, `windows-v0.5.10` and `v0.5.10` are both 0.5.10
pub fn version_of_tag(tag: &str) -> String {
    let trimmed = tag.trim();
    let without_prefix = trimmed
        .strip_prefix("windows-")
        .or_else(|| trimmed.strip_prefix("Windows-"))
        .unwrap_or(trimmed);
    without_prefix
        .trim_start_matches(['v', 'V'])
        .trim()
        .to_string()
}

/// The newest published release, when it beats the running one
pub async fn latest(current: &str) -> Option<Release> {
    let Some(release) = fetch().await else {
        return None;
    };
    if !is_newer(&release.version, current) {
        return None;
    }
    Some(release)
}

/// Where a downloaded installer waits for the next exit
fn update_dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|p| PathBuf::from(p).join("Oczi").join("update"))
}

/// This copy's own path, a build run from `target` is never replaced
fn installed_exe() -> Option<PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA")?;
    let expected = PathBuf::from(local).join("Oczi").join("oczi.exe");
    let running = std::env::current_exe().ok()?;
    (running == expected).then_some(expected)
}

/// What a release offers: the installer, its size, its checksum
struct Asset {
    url: String,
    size: u64,
    digest: String,
}

async fn fetch() -> Option<Release> {
    let body = release_json().await?;
    let version = version_of_tag(body.get("tag_name")?.as_str()?);
    let url = body.get("html_url")?.as_str()?.to_string();
    if version.is_empty() || url.is_empty() {
        return None;
    }
    Some(Release { version, url })
}

async fn release_json() -> Option<serde_json::Value> {
    let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
    let client = reqwest::Client::builder()
        .timeout(TIMEOUT)
        .user_agent(USER_AGENT)
        .build()
        .map_err(|e| crate::log::line(format!("update check: no client: {e}")))
        .ok()?;
    client
        .get(url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        // a 404 is normal while no release exists
        .and_then(|r| r.error_for_status())
        .map_err(|e| crate::log::line(format!("update check: {e}")))
        .ok()?
        .json()
        .await
        .map_err(|e| crate::log::line(format!("update check: unreadable reply: {e}")))
        .ok()
}

/// The installer a release carries, checked or not run at all
fn installer_of(body: &serde_json::Value, version: &str) -> Option<Asset> {
    let wanted = format!("Oczi-Windows-{version}-setup.exe");
    let assets = body.get("assets")?.as_array()?;
    let pick = assets
        .iter()
        .find(|a| a.get("name").and_then(|n| n.as_str()) == Some(wanted.as_str()))
        .or_else(|| {
            assets.iter().find(|a| {
                let name = a.get("name").and_then(|n| n.as_str()).unwrap_or("");
                name.starts_with("Oczi-Windows-") && name.ends_with("-setup.exe")
            })
        })?;
    let url = pick.get("browser_download_url")?.as_str()?.to_string();
    let size = pick.get("size").and_then(|s| s.as_u64()).unwrap_or(0);
    let digest = pick.get("digest")?.as_str()?.to_string();
    if !digest.starts_with("sha256:") {
        return None;
    }
    Some(Asset { url, size, digest })
}

fn hex(bytes: &[u8]) -> String {
    use sha2::Digest;
    let sum = sha2::Sha256::digest(bytes);
    sum.iter().map(|b| format!("{b:02x}")).collect()
}

/// What the island draws while it comes down
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Progress {
    pub version: String,
    pub received: u64,
    /// Zero when the response carries no length
    pub total: u64,
    /// The file is written and checked, it installs after the app closes
    pub done: bool,
}

fn emit_progress(app: &AppHandle, progress: Progress) {
    // the island card and the modal inside the settings window listen to the same events
    let _ = app.emit_to(crate::island::WINDOW_LABEL, "update-progress", progress.clone());
    let _ = app.emit_to("settings", "update-progress", progress);
}

/// Downloads the installer, refusing a checksum or size that does not match
async fn download(
    version: &str,
    asset: &Asset,
    on_progress: impl Fn(u64, u64),
) -> Option<Ready> {
    let dir = update_dir()?;
    std::fs::create_dir_all(&dir).ok()?;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(120))
        .user_agent(USER_AGENT)
        .build()
        .ok()?;
    let mut response = client
        .get(&asset.url)
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .map_err(|e| crate::log::line(format!("update download: {e}")))
        .ok()?;
    let total = if asset.size > 0 {
        asset.size
    } else {
        response.content_length().unwrap_or(0)
    };

    // chunk by chunk, so the bar moves
    let mut bytes: Vec<u8> = Vec::with_capacity(total as usize);
    let mut sent = 0u64;
    loop {
        let chunk = match response.chunk().await {
            Ok(Some(chunk)) => chunk,
            Ok(None) => break,
            Err(e) => {
                crate::log::line(format!("update download: {e}"));
                return None;
            }
        };
        bytes.extend_from_slice(&chunk);
        let received = bytes.len() as u64;
        if received - sent >= 96 * 1024 {
            sent = received;
            on_progress(received, total);
        }
    }
    on_progress(bytes.len() as u64, total);

    if asset.size > 0 && bytes.len() as u64 != asset.size {
        crate::log::line(format!(
            "update download: {} B, release says {} B — refused",
            bytes.len(),
            asset.size
        ));
        return None;
    }
    let want = asset.digest.trim_start_matches("sha256:").to_ascii_lowercase();
    let got = hex(&bytes);
    if got != want {
        crate::log::line(format!(
            "update download: sha256 {got} — release says {want}"
        ));
        return None;
    }

    let part = dir.join("installer.part");
    std::fs::write(&part, &bytes).ok()?;
    let final_path = dir.join(format!("Oczi-Windows-{version}-setup.exe"));
    std::fs::rename(&part, &final_path).ok()?;
    Some(Ready {
        version: version.to_string(),
        installer: final_path.to_string_lossy().to_string(),
    })
}

/// Leaves a windowless watcher that waits for this process, then installs silently
fn arm(ready: &Ready) -> bool {
    let Some(exe) = installed_exe() else {
        return false;
    };
    let Some(dir) = update_dir() else {
        return false;
    };
    let pid = std::process::id();
    // `ping` is the sleep, `timeout` wants a console
    let flag = dir.join(RELAUNCH);
    let lines = [
        "@echo off".to_string(),
        ":wait".to_string(),
        format!("tasklist /NH /FI \"PID eq {pid}\" 2>nul | findstr /R /C:\"\\<{pid}\\>\" >nul || goto apply"),
        "ping -n 3 127.0.0.1 >nul".to_string(),
        "goto wait".to_string(),
        ":apply".to_string(),
        format!("start \"\" /wait \"{installer}\" /S", installer = ready.installer),
        format!("del /f /q \"{installer}\" 2>nul", installer = ready.installer),
        // Restart now leaves a marker, the new build starts by itself
        format!("if not exist \"{}\" goto done", flag.display()),
        format!("del /f /q \"{}\" 2>nul", flag.display()),
        format!("start \"\" \"{}\"", exe.display()),
        ":done".to_string(),
        String::new(),
    ];
    let script = lines.join("\r\n");
    let bat = dir.join("apply_update.bat");
    if std::fs::write(&bat, script).is_err() {
        return false;
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // CREATE_NO_WINDOW, a detached cmd flashes a console
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let spawned = std::process::Command::new("cmd.exe")
            .arg("/c")
            .arg(&bat)
            .creation_flags(CREATE_NO_WINDOW)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn();
        match spawned {
            Ok(_) => true,
            Err(e) => {
                crate::log::line(format!("update: could not start the swap: {e}"));
                false
            }
        }
    }
    #[cfg(not(windows))]
    {
        let _ = bat;
        false
    }
}

/// Restart now, leaves the marker the swap script looks for
pub fn relaunch_after_apply() {
    let Some(dir) = update_dir() else {
        return;
    };
    if let Err(e) = std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(dir.join(RELAUNCH), b"")) {
        crate::log::line(format!("update: could not ask for a relaunch: {e}"));
    }
}

/// An installer in the update folder that is newer than this build
pub fn pending() -> Option<Ready> {
    let dir = update_dir()?;
    let current = env!("CARGO_PKG_VERSION");
    let mut best: Option<Ready> = None;
    for entry in std::fs::read_dir(&dir).ok()?.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        let Some(rest) = name.strip_prefix("Oczi-Windows-") else {
            continue;
        };
        let Some(version) = rest.strip_suffix("-setup.exe") else {
            continue;
        };
        if !is_newer(version, current) {
            continue;
        }
        if best
            .as_ref()
            .map(|b| is_newer(version, &b.version))
            .unwrap_or(true)
        {
            best = Some(Ready {
                version: version.to_string(),
                installer: path.to_string_lossy().to_string(),
            });
        }
    }
    best
}

/// True while an installer is coming down: one download at a time
static DOWNLOADING: AtomicBool = AtomicBool::new(false);

/// The version a release is compared against; OCZI_UPDATE_FROM pretends an older one
fn current_marker() -> String {
    std::env::var("OCZI_UPDATE_FROM")
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| env!("CARGO_PKG_VERSION").to_string())
}

/// What the Check for updates button gets back
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Outcome {
    /// current | busy | downloaded
    pub status: String,
    pub version: String,
}

/// A build run from target is somebody's own copy: nothing to swap into
fn can_replace() -> bool {
    installed_exe().is_some()
        || std::env::var("OCZI_UPDATE_FROM")
            .map(|v| !v.trim().is_empty())
            .unwrap_or(false)
}

/// Settings → General → Check for updates: asks GitHub and downloads at once.
/// Progress leaves as update-progress events so both the settings modal and the island card move.
pub async fn check_now(app: &tauri::AppHandle) -> Result<Outcome, String> {
    // a copy run from target still checks and downloads; only the swap needs an installed one
    let current = current_marker();
    fetch_and_download(app, &current).await
}

async fn fetch_and_download(app: &tauri::AppHandle, current: &str) -> Result<Outcome, String> {
    if DOWNLOADING.swap(true, Ordering::SeqCst) {
        return Ok(Outcome {
            status: "busy".into(),
            version: String::new(),
        });
    }
    let result = fetch_and_download_inner(app, current).await;
    DOWNLOADING.store(false, Ordering::SeqCst);
    result
}

async fn fetch_and_download_inner(app: &tauri::AppHandle, current: &str) -> Result<Outcome, String> {
    let body = release_json()
        .await
        .ok_or_else(|| "could not reach GitHub".to_string())?;
    let tag = body.get("tag_name").and_then(|t| t.as_str()).unwrap_or("");
    let version = version_of_tag(tag);
    if !is_newer(&version, current) {
        return Ok(Outcome {
            status: "current".into(),
            version: current.to_string(),
        });
    }
    let Some(asset) = installer_of(&body, &version) else {
        crate::log::line(format!("update: {version} carries no installer with a checksum"));
        return Err("the release carries no installer with a checksum".into());
    };
    crate::log::line(format!("update: {version} found, downloading"));
    // the bar is on screen before the first byte lands, so nobody stares at nothing
    emit_progress(
        app,
        Progress {
            version: version.clone(),
            received: 0,
            total: 0,
            done: false,
        },
    );
    let reporter = app.clone();
    let reported = version.clone();
    let Some(ready) = download(&version, &asset, move |received, total| {
        emit_progress(
            &reporter,
            Progress {
                version: reported.clone(),
                received,
                total,
                done: false,
            },
        );
    })
    .await
    else {
        // a failed download leaves the bar mid-way, take the card away
        emit_progress(
            app,
            Progress {
                version: version.clone(),
                received: 0,
                total: 0,
                done: true,
            },
        );
        return Err("the download failed".into());
    };
    crate::log::line(format!(
        "update: {} downloaded ({} B) — installs after exit",
        ready.version, asset.size
    ));
    emit_progress(
        app,
        Progress {
            version: ready.version.clone(),
            received: asset.size,
            total: asset.size,
            done: true,
        },
    );
    // so the card can say the app already has it
    let _ = app.emit_to(crate::island::WINDOW_LABEL, "update-ready", ready.clone());
    if arm(&ready) {
        crate::log::line("update: swap armed".to_string());
    }
    Ok(Outcome {
        status: "downloaded".into(),
        version: ready.version,
    })
}

/// The command behind Settings → General → Check for updates
#[tauri::command]
pub async fn check_update_now(app: AppHandle) -> Result<Outcome, String> {
    check_now(&app).await
}

/// Called once from `setup`, off the UI thread, offline and dev builds do nothing
pub fn start(app: tauri::AppHandle) {
    if !can_replace() {
        return;
    }
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(SETTLE).await;
        // something left by a previous run, arm it before asking again
        if let Some(ready) = pending() {
            if arm(&ready) {
                crate::log::line(format!("update: {} waits for the next exit", ready.version));
            }
        }
        let current = current_marker();
        if let Err(e) = fetch_and_download(&app, &current).await {
            crate::log::line(format!("update: {e}"));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::{is_newer, version_of_tag};

    #[test]
    fn a_higher_release_is_newer() {
        assert!(is_newer("0.1.4", "0.1.3"));
        assert!(is_newer("0.2.0", "0.1.9"));
        // field by field, 0.10.0 comes after 0.9.0
        assert!(is_newer("0.10.0", "0.9.0"));
        assert!(is_newer("1.0.0", "0.99.99"));
        // a release tag usually carries a v
        assert!(is_newer("v0.1.4", "0.1.3"));
    }

    #[test]
    fn the_version_running_is_not_newer() {
        assert!(!is_newer("0.1.3", "0.1.3"));
        assert!(!is_newer("v0.1.3", "0.1.3"));
        assert!(!is_newer("0.1.2", "0.1.3"));
        // padding, a shorter tag is not an older one
        assert!(!is_newer("0.2", "0.2.0"));
    }

    #[test]
    fn an_unreadable_tag_never_nags() {
        assert!(!is_newer("", "0.1.3"));
        assert!(!is_newer("nightly", "0.1.3"));
        assert!(!is_newer("v", "0.1.3"));
        assert!(!is_newer("0.1.x", "0.1.3"));
    }

    #[test]
    fn a_release_tag_reads_as_a_version() {
        // the tag Oczi publishes under
        assert_eq!(version_of_tag("windows-v0.5.10"), "0.5.10");
        assert_eq!(version_of_tag("v0.5.10"), "0.5.10");
        assert_eq!(version_of_tag("0.5.10"), "0.5.10");
        assert_eq!(version_of_tag(" windows-v0.6.0 "), "0.6.0");
        assert!(is_newer(&version_of_tag("windows-v0.5.11"), "0.5.10"));
    }
}
