// preferences in %APPDATA%\Oczi\settings.json, no secret ever lands here

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Settings {
    pub sound_enabled: bool,
    pub sound_volume: f64,
    pub auto_close_interval: f64,
    /// Seconds the small bar waits before it hides
    #[serde(default = "default_notch_hide")]
    pub notch_hide_interval: f64,
    /// Where the island sits along the top, 0 flush left, 1 flush right
    #[serde(default = "default_anchor")]
    pub island_anchor: f64,
    pub absence_interval: f64,
    pub active_integrations: Vec<String>,
    /// "primary" or "cursor"
    pub screen: String,
    pub autostart: bool,
    /// Which provider answers the chat, see `crate::providers`
    /// The model belongs to the provider, the two are validated together
    #[serde(default = "default_provider")]
    pub provider: String,
    /// The chat model, from the selected provider's allowlist
    #[serde(default = "default_model")]
    pub model: String,
    /// Thinking mode, on makes the model reason first and bill the trace
    #[serde(default)]
    pub thinking: bool,
    /// Chord that summons the island
    #[serde(default = "default_hotkey")]
    pub hotkey: String,
    /// Chord that starts a snip, validated like `hotkey`
    #[serde(default = "default_snip_hotkey")]
    pub snip_hotkey: String,

    /// Chord that pins a region to the screen
    #[serde(default = "default_pin_hotkey")]
    pub pin_hotkey: String,

    /// Whether the chat may search the live web, on by default
    #[serde(default = "default_true")]
    pub web_search: bool,
    /// Game mode, the island folds away while someone else's app runs fullscreen
    #[serde(default = "default_true")]
    pub game_mode: bool,
    /// The top edge wakes the island, off makes the chords the only way in
    #[serde(default = "default_true")]
    pub wake_band: bool,
    /// She moves for the pointer and her stars orbit; off rests her drawing
    #[serde(default = "default_true")]
    pub avatar_motion: bool,
    /// Which search backend the web tools use, the keyless one by default
    #[serde(default = "default_search_provider")]
    pub search_provider: String,
    /// UI language, English unless Polish was picked
    #[serde(default = "default_language")]
    pub language: String,
    /// Let the chat run commands here, off unless the warning was accepted
    #[serde(default)]
    pub terminal_enabled: bool,
    /// Version whose what's new card was shown, empty on a fresh install
    #[serde(default)]
    pub last_seen_version: String,
}

fn default_anchor() -> f64 {
    0.5
}

fn default_notch_hide() -> f64 {
    5.0
}

fn default_true() -> bool {
    true
}

fn default_search_provider() -> String {
    crate::web::PROVIDERS[0].to_string()
}

fn default_provider() -> String {
    crate::providers::DEFAULT_PROVIDER.to_string()
}

/// The default model for a fresh install
fn default_model() -> String {
    crate::providers::get(crate::providers::DEFAULT_PROVIDER)
        .default_model
        .to_string()
}

fn default_hotkey() -> String {
    "Alt+R".to_string()
}

fn default_snip_hotkey() -> String {
    "Ctrl+Shift+S".to_string()
}

/// Ctrl+Shift+P, the snip chord with a letter swapped so the two never collide
fn default_pin_hotkey() -> String {
    "Ctrl+Shift+P".to_string()
}

/// Languages the UI ships with, anything else becomes English
pub const LANGUAGES: [&str; 2] = ["en", "pl"];

fn default_language() -> String {
    "en".to_string()
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            sound_enabled: true,
            sound_volume: 0.12,
            auto_close_interval: 5.0,
            notch_hide_interval: default_notch_hide(),
            island_anchor: default_anchor(),
            absence_interval: 180.0,
            // the two that need no key are on for a first run
            active_integrations: vec!["integration_pc".into(), "integration_music".into()],
            screen: "primary".into(),
            autostart: false,
            provider: default_provider(),
            model: default_model(),
            thinking: false,
            hotkey: default_hotkey(),
            snip_hotkey: default_snip_hotkey(),
            pin_hotkey: default_pin_hotkey(),
            web_search: true,
            game_mode: true,
            wake_band: true,
            avatar_motion: true,
            search_provider: default_search_provider(),
            language: default_language(),
            terminal_enabled: false,
            last_seen_version: String::new(),
        }
    }
}

/// %APPDATA%\Oczi
pub fn config_dir() -> PathBuf {
    let base = std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("Oczi")
}

/// %LOCALAPPDATA%\Oczi, the log and the file inbox
pub fn local_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("Oczi")
}

fn settings_path() -> PathBuf {
    config_dir().join("settings.json")
}

/// Puts provider and model back in step, run on load and on save
pub fn sanitise(settings: &mut Settings) {
    settings.provider = crate::providers::get(&settings.provider).id.to_string();
    if !crate::providers::model_ok(&settings.provider, &settings.model) {
        settings.model = crate::providers::get(&settings.provider)
            .default_model
            .to_string();
    }
}

pub fn load() -> Settings {
    match std::fs::read(settings_path()) {
        Ok(bytes) => {
            let mut settings: Settings = serde_json::from_slice(&bytes).unwrap_or_default();
            sanitise(&mut settings);
            if crate::island::parse_hotkey(&settings.hotkey).is_none() {
                settings.hotkey = default_hotkey();
            }
            if crate::island::parse_hotkey(&settings.snip_hotkey).is_none() {
                settings.snip_hotkey = default_snip_hotkey();
            }
            if crate::island::parse_hotkey(&settings.pin_hotkey).is_none() {
                settings.pin_hotkey = default_pin_hotkey();
            }
            if !crate::web::PROVIDERS.contains(&settings.search_provider.as_str()) {
                settings.search_provider = default_search_provider();
            }
            if !LANGUAGES.contains(&settings.language.as_str()) {
                settings.language = default_language();
            }
            settings
        }
        Err(_) => Settings::default(),
    }
}

pub fn save(settings: &Settings) -> std::io::Result<()> {
    let dir = config_dir();
    std::fs::create_dir_all(&dir)?;
    let json = serde_json::to_vec_pretty(settings)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    std::fs::write(settings_path(), json)
}
