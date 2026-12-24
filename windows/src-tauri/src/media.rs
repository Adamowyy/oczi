// now playing, whatever Windows itself reports

use std::sync::mpsc::{RecvTimeoutError, Sender};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use serde_json::{json, Value};
use tauri::{AppHandle, Manager};
use windows::Foundation::TimeSpan;
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession,
    GlobalSystemMediaTransportControlsSessionManager, GlobalSystemMediaTransportControlsSessionPlaybackStatus,
};
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{eConsole, eRender, IMMDeviceEnumerator, MMDeviceEnumerator};
use windows::Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED};
use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};

use crate::integrations;
use crate::log;

/// How often the player is read, quick enough to catch a track change
const EVERY: Duration = Duration::from_secs(2);
/// The same question when folded with nothing playing, asked far less often
const EVERY_ASLEEP: Duration = Duration::from_secs(12);

/// Transport buttons, applied by the media thread so the window never blocks
static ACTIONS: OnceLock<Mutex<Option<Sender<String>>>> = OnceLock::new();

/// Windows' id for the app in the session on screen, so the slider can find its mixer row
static PLAYER: OnceLock<Mutex<String>> = OnceLock::new();

fn set_player(aumid: String) {
    let lock = PLAYER.get_or_init(|| Mutex::new(String::new()));
    if let Ok(mut current) = lock.lock() {
        *current = aumid;
    }
}

fn player_id() -> String {
    PLAYER
        .get()
        .and_then(|lock| lock.lock().ok().map(|current| current.clone()))
        .unwrap_or_default()
}

/// Called by `media_control`, returns at once, the media thread applies and samples again
pub fn control(action: &str) {
    if let Some(tx) = ACTIONS.get() {
        if let Some(tx) = tx.lock().unwrap().as_ref() {
            let _ = tx.send(action.to_string());
        }
    }
}

/// The default render endpoint's volume knob, the same one the taskbar slider drives
fn endpoint() -> Option<IAudioEndpointVolume> {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let enumerator: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        let device = enumerator.GetDefaultAudioEndpoint(eRender, eConsole).ok()?;
        device.Activate(CLSCTX_ALL, None).ok()
    }
}

/// The playing app's own level, 0-100; the system master only when no app matches
pub fn volume() -> Option<u8> {
    let aumid = player_id();
    if !aumid.is_empty() {
        if let Some(pid) = crate::mixer::pid_for_player(&aumid) {
            if let Some(level) = crate::mixer::read_volume(pid) {
                return Some(level);
            }
        }
    }
    master_volume()
}

/// Sets the playing app's level, called from the slider; failures leave it where it was
pub fn set_volume(percent: f32) {
    let aumid = player_id();
    if !aumid.is_empty() {
        if let Some(pid) = crate::mixer::pid_for_player(&aumid) {
            crate::mixer::set_volume(pid, percent);
            return;
        }
    }
    set_master_volume(percent);
}

/// Master volume as a whole percent, the fallback when no player maps to an app
fn master_volume() -> Option<u8> {
    let endpoint = endpoint()?;
    let scalar = unsafe { endpoint.GetMasterVolumeLevelScalar().ok()? };
    Some((scalar.clamp(0.0, 1.0) * 100.0).round() as u8)
}

fn set_master_volume(percent: f32) {
    let Some(endpoint) = endpoint() else { return };
    let scalar = (percent / 100.0).clamp(0.0, 1.0);
    let _ = unsafe { endpoint.SetMasterVolumeLevelScalar(scalar, std::ptr::null()) };
}

/// True while the island is folded away with nothing near it
fn island_asleep(app: &AppHandle) -> bool {
    app.try_state::<crate::Shared>()
        .map(|shared| shared.gate.asleep.load(std::sync::atomic::Ordering::Relaxed))
        .unwrap_or(false)
}

/// Starts the sampler on its own thread, WinRT needs an apartment on the caller
pub fn start(app: AppHandle) {
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    ACTIONS.get_or_init(|| Mutex::new(Some(tx)));

    std::thread::spawn(move || {
        // MTA, this thread has no message pump and an STA without one can block
        if let Err(err) = unsafe { RoInitialize(RO_INIT_MULTITHREADED) } {
            log::line(format!("media: WinRT unavailable ({err})"));
            return;
        }

        let mut manager: Option<GlobalSystemMediaTransportControlsSessionManager> = None;
        let mut last: Option<String> = None;
        let mut last_title = String::new();
        // no player means no track change, so a folded island is asked less often
        let mut playing = false;

        loop {
            // sleeps on the channel, a transport button wakes it at once
            let wait = if playing || !island_asleep(&app) { EVERY } else { EVERY_ASLEEP };
            let action = match rx.recv_timeout(wait) {
                Ok(action) => Some(action),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => break,
            };

            if manager.is_none() {
                manager = connect();
            }
            let Some(player) = manager.as_ref() else {
                continue;
            };

            // nothing to poll while the pill is off in settings
            if !integrations::active(&app, "integration_music") {
                last = None;
                last_title.clear();
                continue;
            }

            if let Some(action) = action {
                apply(player, &action);
            }

            let data = sample(player);
            playing = data.get("playing").and_then(Value::as_bool).unwrap_or(false);
            // position left out of the key on purpose, the card runs its own clock
            let key = [
                "playing", "status", "title", "artist", "album", "app", "durationSecs",
                "canPrev", "canNext", "canToggle",
            ]
            .iter()
            .map(|field| data.get(*field).map(Value::to_string).unwrap_or_default())
            .collect::<Vec<_>>()
            .join("|");
            if last.as_deref() == Some(key.as_str()) {
                continue;
            }
            last = Some(key);

            let title = data.get("title").and_then(Value::as_str).unwrap_or("");
            let event = (playing && !title.is_empty() && title != last_title).then(|| {
                integrations::IntegrationEvent {
                    success: true,
                    label: title.to_string(),
                    detail: data.get("artist").and_then(Value::as_str).map(str::to_string),
                }
            });
            if !title.is_empty() {
                last_title = title.to_string();
            }

            // every change, playing or not, a flickering player shows up as a row of them
            log::line(format!(
                "media: {} [{}] — {}",
                data.get("app").and_then(Value::as_str).unwrap_or(""),
                data.get("status").and_then(Value::as_str).unwrap_or(""),
                title
            ));

            integrations::emit_update(&app, "integration_music", data, event);
        }
    });
}

/// The session manager, the one call that can fail for good
fn connect() -> Option<GlobalSystemMediaTransportControlsSessionManager> {
    match GlobalSystemMediaTransportControlsSessionManager::RequestAsync().and_then(|op| op.get()) {
        Ok(manager) => {
            // one line, once, this is what proves WinRT came up
            log::line("media: session manager ready");
            Some(manager)
        }
        Err(err) => {
            log::line(format!("media: no session manager ({err})"));
            None
        }
    }
}

/// The current session, if any, an error means no player
fn session(player: &GlobalSystemMediaTransportControlsSessionManager) -> Option<GlobalSystemMediaTransportControlsSession> {
    player.GetCurrentSession().ok()
}

fn apply(player: &GlobalSystemMediaTransportControlsSessionManager, action: &str) {
    let Some(session) = session(player) else { return };
    let op = match action {
        "next" => session.TrySkipNextAsync(),
        "prev" => session.TrySkipPreviousAsync(),
        "pause" if is_playing(&session) => session.TryTogglePlayPauseAsync(),
        "play" if !is_playing(&session) => session.TryTogglePlayPauseAsync(),
        "toggle" => session.TryTogglePlayPauseAsync(),
        _ => return,
    };
    if let Ok(op) = op {
        let _ = op.get();
    }
}

fn is_playing(session: &GlobalSystemMediaTransportControlsSession) -> bool {
    status_of(session) == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing
}

fn status_of(session: &GlobalSystemMediaTransportControlsSession) -> GlobalSystemMediaTransportControlsSessionPlaybackStatus {
    session
        .GetPlaybackInfo()
        .and_then(|info| info.PlaybackStatus())
        .unwrap_or(GlobalSystemMediaTransportControlsSessionPlaybackStatus::Closed)
}

/// Seconds from a 100-nanosecond TimeSpan
fn secs(t: TimeSpan) -> f64 {
    (t.Duration as f64 / 10_000_000.0).max(0.0)
}

/// Everything the card shows, missing pieces left out rather than zeroed
fn sample(player: &GlobalSystemMediaTransportControlsSessionManager) -> Value {
    let Some(session) = session(player) else {
        set_player(String::new());
        return json!({ "available": true, "playing": false, "status": "none" });
    };

    let status = status_of(&session);
    let playing = status == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing;
    let name = match status.0 {
        1 => "opened",
        2 => "changing",
        3 => "stopped",
        4 => "playing",
        5 => "paused",
        _ => "none",
    };

    let aumid = session.SourceAppUserModelId().map(|h| h.to_string()).unwrap_or_default();
    set_player(aumid.clone());
    let props = session.TryGetMediaPropertiesAsync().ok().and_then(|op| op.get().ok());
    let text = |value: Option<windows::core::HSTRING>| value.map(|h| h.to_string()).unwrap_or_default();
    let title = text(props.as_ref().and_then(|p| p.Title().ok()));
    let artist = text(props.as_ref().and_then(|p| p.Artist().ok()));
    let album = text(props.as_ref().and_then(|p| p.AlbumTitle().ok()));

    let controls = session.GetPlaybackInfo().and_then(|i| i.Controls()).ok();
    let can = |value: Option<bool>| value.unwrap_or(false);
    let (mut position, mut duration) = (0.0, 0.0);
    if let Ok(timeline) = session.GetTimelineProperties() {
        position = timeline.Position().map(secs).unwrap_or(0.0);
        duration = timeline.EndTime().map(secs).unwrap_or(0.0);
    }

    json!({
        "available": true,
        "playing": playing,
        "status": name,
        "title": title,
        "artist": artist,
        "album": album,
        "app": player_name(&aumid),
        "positionSecs": position,
        "durationSecs": duration,
        "canPrev": can(controls.as_ref().and_then(|c| c.IsPreviousEnabled().ok())),
        "canNext": can(controls.as_ref().and_then(|c| c.IsNextEnabled().ok())),
        "canToggle": can(controls.as_ref().and_then(|c| c.IsPlayPauseToggleEnabled().ok())),
    })
}

/// A name a person recognises, the OS may hand over `Spotify.exe` or a package id
pub(crate) fn player_name(source: &str) -> String {
    let head = source.split('!').next().unwrap_or(source);
    let head = head.rsplit(['\\', '/']).next().unwrap_or(head);
    let stem = head.trim_end_matches(".exe").trim_end_matches(".EXE");
    let lower = stem.to_lowercase();

    let known = [
        ("youtube", "YouTube Music"),
        ("spotify", "Spotify"),
        ("msedge", "Edge"),
        ("chrome", "Chrome"),
        ("firefox", "Firefox"),
        ("brave", "Brave"),
        ("vlc", "VLC"),
        ("foobar", "foobar2000"),
        ("musicbee", "MusicBee"),
        ("aimp", "AIMP"),
        ("winamp", "Winamp"),
        ("zune", "Groove"),
        ("groove", "Groove"),
    ];
    for (needle, label) in known {
        if lower.contains(needle) {
            return label.to_string();
        }
    }

    // "<name>-<hash>" is a package family name, the hash is not readable
    let name = match stem.rsplit_once('-') {
        Some((before, tail))
            if tail.len() > 6 && tail.chars().any(|c| c == '_' || c.is_ascii_digit()) =>
        {
            before
        }
        _ => stem,
    };
    let mut chars = name.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}


#[cfg(test)]
mod tests {
    use super::{set_volume, volume};

    /// The slider's whole backing: a machine with a sound card reports 0–100 and a
    /// round trip leaves it where it was; a machine without one must not panic.
    #[test]
    fn the_master_volume_round_trips() {
        let Some(before) = volume() else { return };
        assert!(before <= 100);
        set_volume(before as f32);
        let after = volume().expect("volume still readable after a write");
        assert!(after.abs_diff(before) <= 1, "{before} -> {after}");
    }
}
