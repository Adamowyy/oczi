// Oczi, app wiring and the commands the island calls.

mod agents;
mod clean;
mod clipboard;
mod crash;
mod debloat;
mod deepseek;
mod elevate;
mod files;
mod gamebar;
mod health;
mod integrations;
mod island;
mod log;
mod media;
mod mixer;
mod report;
mod ocr;
mod pc;
mod pin;
mod prices;
mod providers;
mod registry;
mod reminders;
mod routines;
mod secrets;
mod security;
mod settings;
mod shell;
mod snip;
mod startup;
mod steam;
mod text_tools;
mod tray;
mod tweaks;
mod update;
mod util;
mod web;
mod webview_guard;
mod youtube;

use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindowBuilder};
use tauri_plugin_autostart::{MacosLauncher, ManagerExt};

use deepseek::{Chat, ChatContext, ChatReply, Options};
use files::DroppedFile;
use island::{PollGate, ScreenInfo};
use settings::Settings;
use snip::Snip;

pub struct Shared {
    pub settings: Mutex<Settings>,
    pub gate: Arc<PollGate>,
}

/// The window handle for modules that have none, a tool call runs on its arguments only
static APP: std::sync::OnceLock<AppHandle> = std::sync::OnceLock::new();

/// The app handle once setup has run, before that there is no island to send to
pub fn app() -> Option<AppHandle> {
    APP.get().cloned()
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BootInfo {
    settings: Settings,
    screen: ScreenInfo,
    version: String,
}

#[tauri::command]
fn boot(app: AppHandle, shared: State<Shared>) -> BootInfo {
    let settings = shared.settings.lock().unwrap().clone();
    let screen = island::screen_info(&app, &settings.screen);
    BootInfo {
        settings,
        screen,
        version: env!("CARGO_PKG_VERSION").to_string(),
    }
}

/// Displays the settings window offers, read live so a new one shows next open
#[tauri::command]
fn list_monitors(app: AppHandle) -> Vec<island::MonitorInfo> {
    island::list_monitors(&app)
}

/// Price lookup: Steam finds the game, gg.deals prices it, the card is the answer
#[tauri::command]
async fn prices_lookup(title: String) -> Result<prices::Offer, String> {
    prices::lookup(&title).await
}

/// Is there a newer release than the one running? Called once per launch
#[tauri::command]
async fn check_update() -> Option<update::Release> {
    update::latest(env!("CARGO_PKG_VERSION")).await
}

// Remembers that this version's card has been shown, so it appears once
#[tauri::command]
fn mark_version_seen(shared: State<Shared>, version: String) {
    let snapshot = {
        let mut current = shared.settings.lock().unwrap();
        if current.last_seen_version == version {
            return;
        }
        current.last_seen_version = version;
        current.clone()
    };
    if let Err(err) = settings::save(&snapshot) {
        log::line(format!("could not save the seen version: {err}"));
    }
}

#[tauri::command]
fn save_settings(app: AppHandle, shared: State<Shared>, mut settings: Settings) {
    // Provider and model must agree, the island reads both straight out of this struct
    settings::sanitise(&mut settings);
    let (
        screen_changed,
        autostart_changed,
        hotkey_changed,
        snip_hotkey_changed,
        pin_hotkey_changed,
        language_changed,
    ) = {
        let mut current = shared.settings.lock().unwrap();
        // Owned by the island; writing the window's stale copy would re-show the card
        settings.last_seen_version = current.last_seen_version.clone();
        let screen_changed = current.screen != settings.screen;
        let autostart_changed = current.autostart != settings.autostart;
        let hotkey_changed = current.hotkey != settings.hotkey;
        let snip_hotkey_changed = current.snip_hotkey != settings.snip_hotkey;
        let pin_hotkey_changed = current.pin_hotkey != settings.pin_hotkey;
        let language_changed = current.language != settings.language;
        *current = settings.clone();
        (
            screen_changed,
            autostart_changed,
            hotkey_changed,
            snip_hotkey_changed,
            pin_hotkey_changed,
            language_changed,
        )
    };
    if let Err(err) = settings::save(&settings) {
        eprintln!("[oczi] could not save settings: {err}");
    }
    if autostart_changed {
        let manager = app.autolaunch();
        let result = if settings.autostart {
            manager.enable()
        } else {
            manager.disable()
        };
        if let Err(err) = result {
            eprintln!("[oczi] autostart: {err}");
        }
    }
    if screen_changed {
        island::apply_geometry(&app, &settings.screen, settings.island_anchor);
    }
    if hotkey_changed {
        island::update_hotkey(island::HotkeySlot::Summon, &settings.hotkey);
    }
    if snip_hotkey_changed {
        island::update_hotkey(island::HotkeySlot::Snip, &settings.snip_hotkey);
    }
    if pin_hotkey_changed {
        island::update_hotkey(island::HotkeySlot::Pin, &settings.pin_hotkey);
    }
    // Tray and window frame are drawn by the system, so they take the language here
    if language_changed {
        tray::set_language(&app, &settings.language);
        if let Some(win) = app.get_webview_window("settings") {
            let _ = win.set_title(settings_title(&settings.language));
        }
    }
    // Keep the other window in step
    let _ = app.emit("settings-changed", settings);
}

/// True while the island is retracted, so the cursor poll idles
#[tauri::command]
fn set_collapsed(app: AppHandle, shared: State<Shared>, collapsed: bool) {
    shared.gate.collapsed.store(collapsed, Ordering::Relaxed);
    shared.gate.forget_ignore_state();
    // Opening: the cursor poll may be parked on a fullscreen idle tick, wake it at once
    if !collapsed {
        shared.gate.kick();
    }
    let _ = app;
}

/// Whether a fullscreen app owns the display, for a page that booted and missed the event
#[tauri::command]
fn island_fullscreen(app: AppHandle) -> bool {
    island::detect_fullscreen(&app)
}

/// The island folded away, so pollers feeding a card can drop to their slow rate
#[tauri::command]
fn set_asleep(shared: State<Shared>, asleep: bool) {
    shared.gate.asleep.store(asleep, Ordering::Relaxed);
}

/// The PC card is on screen; nothing samples the machine while it is closed
#[tauri::command]
fn set_pc_watch(on: bool) {
    integrations::set_pc_watch(on);
}

/// The page pushes the island shape, Rust decides click-through from it
#[tauri::command]
fn set_island_rect(shared: State<Shared>, x: f64, y: f64, width: f64, height: f64) {
    shared.gate.set_rect(island::IslandRect {
        x,
        y,
        w: width,
        h: height,
    });
    // The shape decides the hit test: a grown island must take the mouse now, not next tick
    shared.gate.kick();
}

/// Files are only taken while the upload flow is on screen
#[tauri::command]
fn set_accept_drops(shared: State<Shared>, accept: bool) {
    shared.gate.accept_drops.store(accept, Ordering::Relaxed);
}

/// Gives the island keyboard focus for its chat field, and takes the flag back on leave
#[tauri::command]
fn focus_window(app: AppHandle, focused: bool) {
    let Some(win) = island::window(&app) else {
        return;
    };
    island::set_activating(&win, focused);
    if focused {
        // Not a bare set_focus: Windows grants the foreground only to a process that has it
        island::focus(&app);
    }
}

#[tauri::command]
fn reposition(app: AppHandle, shared: State<Shared>) {
    let (pref, anchor) = {
        let s = shared.settings.lock().unwrap();
        (s.screen.clone(), s.island_anchor)
    };
    island::apply_geometry(&app, &pref, anchor);
}

/// A corner drag; 0,0 puts the panel back, and nothing is stored so a stretch is not kept
#[tauri::command]
fn resize_island(app: AppHandle, shared: State<Shared>, width: f64, height: f64) {
    let (pref, anchor) = {
        let s = shared.settings.lock().unwrap();
        (s.screen.clone(), s.island_anchor)
    };
    let size = (width > 0.0 && height > 0.0).then_some((width, height));
    island::set_panel(&app, &pref, anchor, size);
}

/// Dragging the island; where it was left is written down for the next start
#[tauri::command]
fn set_island_anchor(app: AppHandle, shared: State<Shared>, anchor: f64, persist: bool) {
    let anchor = anchor.clamp(0.0, 1.0);
    let (pref, mut settings) = {
        let s = shared.settings.lock().unwrap();
        (s.screen.clone(), s.clone())
    };
    island::set_anchor(&app, &pref, anchor);
    if persist {
        settings.island_anchor = anchor;
        *shared.settings.lock().unwrap() = settings.clone();
        if let Err(err) = settings::save(&settings) {
            log::line(format!("could not save the island position: {err}"));
        }
    }
}

#[tauri::command]
fn set_intervals(shared: State<Shared>, auto_close: Option<f64>, notch_hide: Option<f64>) {
    let mut settings = shared.settings.lock().unwrap();
    if let Some(seconds) = auto_close {
        settings.auto_close_interval = seconds;
    }
    if let Some(seconds) = notch_hide {
        settings.notch_hide_interval = seconds;
    }
    let snapshot = settings.clone();
    drop(settings);
    if let Err(err) = settings::save(&snapshot) {
        log::line(format!("could not save the island intervals: {err}"));
    }
}

#[tauri::command]
fn open_url(url: String) {
    // One route for a card link and the model's open_url; a failure opens no dialog
    let _ = shell::open_url(&url);
}

#[tauri::command]
fn quit_app(app: AppHandle) {
    app.exit(0);
}

/// Restart now: the installer only runs once Oczi is gone, so the swap is marked first
#[tauri::command]
fn install_now(app: AppHandle) {
    update::relaunch_after_apply();
    crate::log::line("update: restarting into the new build");
    app.exit(0);
}

/// Tray Pause: the pollers stop talking to the network, not just the island showing things
#[tauri::command]
fn set_paused(paused: bool) {
    integrations::set_paused(paused);
}

// ── Chat, files and secrets ───────────────────────────────────────────────────

/// One chat turn; the API key and any file bytes stay on the Rust side
#[tauri::command]
async fn chat_send(
    shared: State<'_, Shared>,
    chat: State<'_, Chat>,
    snip: State<'_, Snip>,
    query: String,
    context: Option<ChatContext>,
) -> Result<ChatReply, String> {
    let (model, provider_id, thinking, web_search, search_provider, terminal, language) = {
        let settings = shared.settings.lock().unwrap();
        (
            settings.model.clone(),
            settings.provider.clone(),
            settings.thinking,
            settings.web_search,
            settings.search_provider.clone(),
            settings.terminal_enabled,
            settings.language.clone(),
        )
    };
    // A pending screenshot is read off disk here, once, and only for the turn it was
    // taken for: the front end sends the image context exactly while a shot is pinned,
    // so a shot taken mid-conversation still travels with the question it was for.
    let screenshot = match &context {
        Some(ChatContext::Image { .. }) => {
            snip.take().and_then(|path| match snip::data_url(&path) {
                Ok(url) => Some(url),
                Err(err) => {
                    log::line(format!("snip  could not attach the screenshot: {err}"));
                    None
                }
            })
        }
        _ => None,
    };
    // The turn's own ceiling stays under the card's deadline, so what the user reads is the real
    // reason and not the card's generic sentence.
    let turn = tokio::time::timeout(
        std::time::Duration::from_secs(deepseek::TURN_CEILING_SECS),
        deepseek::send(
            &chat,
            Options {
                model: &model,
                thinking,
                llm: &provider_id,
                web: web_search,
                provider: &search_provider,
                terminal,
                language: &language,
            },
            query,
            context,
            screenshot,
        ),
    )
    .await;
    match turn {
        Ok(answer) => answer,
        Err(_) => {
            log::line(format!(
                "chat  turn gave up after {}s",
                deepseek::TURN_CEILING_SECS
            ));
            Err(format!(
                "No answer in {}s — the connection to {} looks down. Try again.",
                deepseek::TURN_CEILING_SECS, provider_id
            ))
        }
    }
}

/// A picture waiting for the next question; the file goes with the slot
#[tauri::command]
fn drop_snip(snip: State<'_, Snip>) -> bool {
    let dropped = snip.drop_pending();
    if dropped {
        log::line("snip  picture dropped before it was sent".to_string());
    }
    dropped
}

/// A screenshot pasted into the chat with Ctrl+V: a PNG data URL becomes the waiting snip
#[tauri::command]
fn paste_image(snip: State<'_, Snip>, data: String) -> Result<snip::SnipInfo, String> {
    let raw = data.split_once(',').map_or(data.as_str(), |(_, rest)| rest);
    let bytes = util::base64_from(raw)
        .ok_or_else(|| "that clipboard image could not be read".to_string())?;
    let info = snip::store_pasted(&snip, &bytes)?;
    log::line(format!(
        "snip  pasted {}x{} ({} bytes)",
        info.width, info.height, info.bytes
    ));
    Ok(info)
}

/// Puts the overlay away and brings the island back. Every exit from the snip flow
/// goes through here, cancelled or not, so the island can never be left hidden.
fn dismiss_snip(app: &AppHandle) {
    if let Some(overlay) = app.get_webview_window("snip") {
        let _ = overlay.hide();
    }
    island::show(app);
    // The overlay is prewarmed for the next capture, but not forever: a hidden window
    // still holds a whole renderer of its own, and one snip in the morning must not cost
    // that all day. Two quiet minutes and it goes; the next capture builds it again off
    // the main thread, before the screen is grabbed, exactly as the first one did.
    let late = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(120));
        let Some(overlay) = late.get_webview_window("snip") else {
            return;
        };
        // Shown again in the meantime: somebody is capturing, leave it alone.
        if overlay.is_visible().unwrap_or(false) {
            return;
        }
        log::line("snip  overlay released after two quiet minutes".to_string());
        let _ = overlay.destroy();
    });
}

/// Where the overlay sits and how big its CSS pixels are. The frame is physical;
/// the overlay reports CSS pixels, so both are needed to crop the right box.
fn overlay_metrics(app: &AppHandle) -> (f64, f64, f64) {
    let Some(overlay) = app.get_webview_window("snip") else {
        return (1.0, 0.0, 0.0);
    };
    let scale = overlay.scale_factor().unwrap_or(1.0);
    let (x, y) = overlay
        .outer_position()
        .map(|p| (p.x as f64, p.y as f64))
        .unwrap_or((0.0, 0.0));
    (scale, x, y)
}

// The eye, step one: freeze the desktop, then put the overlay on screen. `pin_mode` is what the pin
// chord passes; `finish_snip` reads and clears it.
#[tauri::command]
async fn begin_snip(app: AppHandle, pin_mode: Option<bool>) -> Result<(), String> {
    if pin_mode.unwrap_or(false) {
        pin::start_pin_mode();
        log::line("snip  pin mode armed".to_string());
    } else {
        // An ordinary capture never inherits a pin that was started and then abandoned: the flag
        // is consumed by whichever capture finishes, and an abandoned one never finishes.
        pin::take_mode();
    }
    if let Some(win) = island::window(&app) {
        let _ = win.hide();
    }
    // Built before the island goes away, and off the main thread like the grab below: the first
    // capture of a run pays for the overlay here instead of on the screen.
    let building = app.clone();
    tauri::async_runtime::spawn_blocking(move || ensure_snip_window(&building))
        .await
        .map_err(|e| format!("the selection overlay crashed: {e}"))??;
    let grabbing = app.clone();
    let frozen = tauri::async_runtime::spawn_blocking(move || {
        // The pause gives the compositor time to really drop the island before the
        // pixels are read.
        std::thread::sleep(std::time::Duration::from_millis(220));
        let snip = grabbing.state::<Snip>();
        snip::grab(&snip)
    })
    .await
    .map_err(|e| format!("the screen grab crashed: {e}"))?;

    if let Err(err) = frozen {
        log::line(format!("snip  could not grab the screen: {err}"));
        island::show(&app);
        return Err(err);
    }

    let Some(overlay) = app.get_webview_window("snip") else {
        log::line("snip  overlay window is missing".to_string());
        island::show(&app);
        return Err("the selection overlay is missing".into());
    };
    let _ = overlay.show();
    let _ = overlay.set_focus();
    Ok(())
}

/// Crop what was dragged; not on the main thread, a window build waits.
#[tauri::command(async)]
fn finish_snip(
    app: AppHandle,
    snip: State<Snip>,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
) -> Result<(), String> {
    let (scale, origin_x, origin_y) = overlay_metrics(&app);
    // The overlay's rectangles are relative to the overlay, the frame's are relative
    // to the whole desktop, and the desktop does not start at 0 when a second
    // monitor sits to the left: without this the crop would be off by its width.
    let (vx, vy, ..) = snip::desktop_bounds();
    let cx = (origin_x - vx as f64 + x * scale).round() as i32;
    let cy = (origin_y - vy as f64 + y * scale).round() as i32;
    let cw = (width * scale).round() as i32;
    let ch = (height * scale).round() as i32;

    // A pin and a question leave the same overlay, and the difference is the whole of the
    // flow: a pin keeps its crop on screen, a question hands its crop to the chat.
    if pin::take_mode() {
        // The window is picked before the crop is written: the file is named after the slot, and
        // each pin keeps its own picture, so a new one never eats the pin already on screen.
        // With every slot taken the crop is refused and the overlay stays up to say so: a pin that
        // is already on the desk is somebody's reference, and it is closed by hand or not at all.
        let index = match pin::reserve() {
            Ok(index) => index,
            Err(err) => {
                log::line(format!("pin  the crop was refused: {err}"));
                return Err(err);
            }
        };
        let (info, _path) = snip::finish_pin(&snip, cx, cy, cw, ch, index)?;
        log::line(format!(
            "pin  {} cut {}x{} ({} bytes)",
            pin::label(index),
            info.width,
            info.height,
            info.bytes
        ));
        // Back over the pixels it was cut from, in desktop coordinates
        if let Err(err) = pin::show(&app, index, vx + cx, vy + cy, cw, ch) {
            log::line(format!("pin  could not show: {err}"));
        }
        // The island waits for snip-done; an unanswered wait would refuse every later chord
        let _ = app.emit_to(island::WINDOW_LABEL, "snip-done", snip::SnipInfo::CANCELLED);
        dismiss_snip(&app);
        return Ok(());
    }

    let info = snip::finish(&snip, cx, cy, cw, ch)?;
    log::line(format!(
        "snip  {}x{} ({} bytes)",
        info.width, info.height, info.bytes
    ));
    let _ = app.emit_to(island::WINDOW_LABEL, "snip-done", info);
    dismiss_snip(&app);
    Ok(())
}

/// Esc, right-click, or a click with no drag
#[tauri::command]
fn cancel_snip(app: AppHandle, snip: State<Snip>) {
    snip.discard_frame();
    // The mode belongs to the next finished capture, and this one never finishes
    if pin::take_mode() {
        log::line("snip  cancelled (the pin mode is cleared too)".to_string());
    } else {
        log::line("snip  cancelled".to_string());
    }
    let _ = app.emit_to(island::WINDOW_LABEL, "snip-done", snip::SnipInfo::CANCELLED);
    dismiss_snip(&app);
}

/// Which pinned window a command is about, an unknown label is an error
fn pin_slot(label: &str) -> Result<usize, String> {
    pin::index_of(label).ok_or_else(|| format!("there is no pin called {label}"))
}

/// The press that starts moving a pin, the loop ends with the button
#[tauri::command]
fn pin_drag_start(app: AppHandle, label: String) {
    if let Some(index) = pin::index_of(&label) {
        pin::start_drag(&app, index);
    }
}

/// Copies the text a pin shows, through OCR
#[tauri::command]
async fn pin_copy_text(label: String) -> Result<String, String> {
    let index = pin_slot(&label)?;
    tauri::async_runtime::spawn_blocking(move || pin::copy_text(index))
        .await
        .map_err(|e| format!("the text reader crashed: {e}"))?
}

#[tauri::command]
fn pin_copy_image(label: String) -> Result<(), String> {
    pin::copy_image(pin_slot(&label)?)
}

/// Windows' own save dialog, then the file is written where the user pointed
#[tauri::command]
fn pin_save_as(label: String) -> Result<Option<String>, String> {
    pin::save_as(pin_slot(&label)?)
}

/// Ask the chat about the pin without taking it off the screen
#[tauri::command]
fn pin_ask(app: AppHandle, snip: State<Snip>, label: String) -> Result<(), String> {
    pin::ask(&app, &snip, pin_slot(&label)?)
}

/// A wheel step over the pin: bigger or smaller, around its own middle
#[tauri::command]
fn pin_scale(app: AppHandle, label: String, step: i32) -> Result<(), String> {
    pin::scale(&app, pin_slot(&label)?, step)
}

/// Makes room for the menu, replies with the picture's offset in CSS pixels
#[tauri::command]
fn pin_menu(
    app: AppHandle,
    label: String,
    open: bool,
    need_w: f64,
    need_h: f64,
) -> Result<(f64, f64), String> {
    pin::menu(&app, pin_slot(&label)?, open, need_w, need_h)
}

/// The annotated picture; the strokes live on the page's canvas, Rust only stores them
#[tauri::command]
fn pin_mark(label: String, data: String) -> Result<(), String> {
    let index = pin_slot(&label)?;
    if data.trim().is_empty() {
        return pin::set_marked(index, None);
    }
    let encoded = data
        .split_once("base64,")
        .map(|(_, rest)| rest)
        .unwrap_or(&data);
    let bytes = crate::util::base64_from(encoded)
        .ok_or_else(|| "the drawing came back unreadable".to_string())?;
    pin::set_marked(index, Some(bytes))
}

/// Above everything, or an ordinary window
#[tauri::command]
fn pin_topmost(app: AppHandle, label: String, on: bool) -> Result<(), String> {
    pin::set_topmost(&app, pin_slot(&label)?, on)
}

/// Closing every pin at once
#[tauri::command]
fn pin_close_all(app: AppHandle) {
    pin::close_all(&app);
}

/// Closing a pin; the file goes with the window
#[tauri::command]
fn pin_close(app: AppHandle, label: String) {
    if let Some(index) = pin::index_of(&label) {
        pin::close(&app, index);
    }
}

/// The pin a previous run left here, asked for when the page loads
#[tauri::command]
fn pin_restore(app: AppHandle, label: String) -> Option<pin::Restored> {
    pin::index_of(&label).and_then(|index| pin::restore(&app, index))
}

/// The fade picked on the pin, kept so the next start draws it the same
#[tauri::command]
fn pin_opacity(label: String, percent: u32) -> Result<(), String> {
    pin::set_opacity(pin_slot(&label)?, percent)
}

#[tauri::command]
fn chat_reset(chat: State<Chat>) {
    chat.reset();
}

/// Copies a dropped file into the inbox and reports its name
#[tauri::command]
fn ingest_file(path: String) -> Result<DroppedFile, String> {
    files::ingest(&path)
}

/// The island may only ask whether a key exists, never read it
#[tauri::command]
fn secret_present(key: String) -> bool {
    secrets::present(&key)
}

#[tauri::command]
fn secret_set(app: AppHandle, key: String, value: String) -> Result<(), String> {
    secrets::set(&key, &value)?;
    // New n8n credentials mean the old execution is not what the card shows any more
    if key == "n8n-url" || key == "n8n-api-key" {
        integrations::n8n_credentials_changed(&app);
    }
    Ok(())
}

/// Non-secret settings are shown back, secrets::readable decides which keys those are
#[tauri::command]
fn secret_value(key: String) -> Option<String> {
    secrets::readable(&key)
}

#[tauri::command]
fn secret_clear(app: AppHandle, key: String) -> Result<(), String> {
    secrets::clear(&key)?;
    // Cleared n8n credentials: the card has nothing left to show
    if key == "n8n-url" || key == "n8n-api-key" {
        integrations::n8n_credentials_changed(&app);
    }
    Ok(())
}

/// Opens the configured n8n instance; the URL lives in the Credential Manager
#[tauri::command]
fn open_n8n() {
    if let Some(url) = secrets::get("n8n-url") {
        open_url(url);
    }
}

// ── Reminders ─────────────────────────────────────────────────────────────────

/// What is still pending, read from the file every time
#[tauri::command]
fn reminders_list() -> Vec<reminders::Reminder> {
    reminders::all()
}

/// Set one without a chat turn, for the plus ten minutes button on a card
#[tauri::command]
fn reminder_add(
    text: String,
    at: String,
    repeat: Option<String>,
) -> Result<reminders::Reminder, String> {
    let when = reminders::parse_when(&at)?;
    let repeat = reminders::parse_repeat(repeat.as_deref().unwrap_or(""))?;
    reminders::add(&text, when, repeat)
}

#[tauri::command]
fn reminder_cancel(id: u64) -> Result<bool, String> {
    reminders::remove(id)
}

/// A card has been answered; a repeating reminder moves to its next occurrence
#[tauri::command]
fn reminder_done(id: u64) -> Result<Option<i64>, String> {
    reminders::answered(id)
}

/// The listener is wired, so a reminder may be pushed from now on
#[tauri::command]
fn reminders_ready(app: AppHandle) {
    reminders::ready(&app);
}

// ── Routines ──────────────────────────────────────────────────────────────────

/// What Oczi will do by itself, read from the file every time
#[tauri::command]
fn routines_list() -> Vec<routines::Routine> {
    routines::all()
}

#[tauri::command]
fn routine_cancel(id: u64) -> Result<bool, String> {
    routines::remove(id)
}

/// The report card has been read; a one-off leaves the list
#[tauri::command]
fn routine_done(id: u64) -> Result<bool, String> {
    routines::answered(id)
}

/// The listener is wired; anything reported while Oczi was not listening comes here
#[tauri::command]
fn routines_ready(app: AppHandle) {
    routines::ready(&app);
}

/// Run one on the spot, reported like any other run
#[tauri::command]
fn routine_run_now(app: AppHandle, id: u64) -> Result<(), String> {
    routines::run_now(&app, id)
}

/// Refresh buttons in the integration cards
#[tauri::command]
async fn refresh_integration(app: AppHandle, id: String) {
    integrations::poll_once(app, &id).await;
}

/// Transport buttons, queued to the media thread so the window never waits on WinRT
#[tauri::command]
fn media_control(action: String) {
    media::control(&action);
}

/// The playing app's own volume, read on card build and written on drag
#[tauri::command]
async fn media_volume_get() -> Option<u8> {
    tauri::async_runtime::spawn_blocking(media::volume).await.unwrap_or(None)
}

#[tauri::command]
async fn media_volume(percent: f64) {
    let _ = tauri::async_runtime::spawn_blocking(move || media::set_volume(percent as f32)).await;
}

/// Lets the island write to the same log as the Rust side
#[tauri::command]
fn log_line(message: String) {
    log::line(format!("ui  {message}"));
}

// ── Settings window ───────────────────────────────────────────────────────────

/// WebView2 allows one environment per app, so every window needs the island's args
const BROWSER_ARGS: &str = "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection --autoplay-policy=no-user-gesture-required";

/// Dev builds are served by Vite, a bundled build resolves the page inside the bundle
fn settings_page_url(app: &AppHandle) -> WebviewUrl {
    #[cfg(dev)]
    if let Some(mut base) = app.config().build.dev_url.clone() {
        base.set_path("/settings.html");
        return WebviewUrl::External(base);
    }
    let _ = app;
    WebviewUrl::App("settings.html".into())
}

fn settings_title(language: &str) -> &'static str {
    if language == "pl" {
        // i18n-ok: the Polish branch, picked at run time from the UI language.
        "Ustawienia — Oczi"
    } else {
        "Settings — Oczi"
    }
}

/// A page inside the bundled frontend, or the dev server while running with `dev`.
fn page_url(app: &AppHandle, page: &str) -> WebviewUrl {
    #[cfg(dev)]
    if let Some(mut base) = app.config().build.dev_url.clone() {
        base.set_path(&format!("/{page}"));
        return WebviewUrl::External(base);
    }
    let _ = app;
    WebviewUrl::App(page.into())
}

/// Shows a window that was hidden rather than destroyed.
fn reveal_window(win: &tauri::WebviewWindow) {
    let _ = win.unminimize();
    let _ = win.show();
    let _ = win.set_focus();
}

/// Shows the window if on_page_load never fires.
fn reveal_unless_painted(win: tauri::WebviewWindow, label: &'static str) {
    std::thread::spawn(move || {
        for _ in 0..8 {
            std::thread::sleep(std::time::Duration::from_millis(100));
            match win.is_visible() {
                Ok(true) => return,
                Ok(false) => {}
                // The window is gone, closed before it showed
                Err(_) => return,
            }
        }
        log::line(format!(
            "{label} window shown by fallback — the page-load callback did not fire"
        ));
        reveal_window(&win);
    });
}

/// Health and debloat: one window each, built on first open and destroyed on close
fn ensure_pc_window(
    app: &AppHandle,
    label: &'static str,
    page: &'static str,
) -> Option<tauri::WebviewWindow> {
    match WebviewWindowBuilder::new(app, label, page_url(app, page))
        .additional_browser_args(BROWSER_ARGS)
        .title("Oczi")
        .inner_size(600.0, 720.0)
        .min_inner_size(460.0, 420.0)
        .resizable(true)
        .focused(false)
        .visible(false)
        .center()
        // Shown once painted, or the frame arrives empty; the window is the one handed in
        .on_page_load(move |win, payload| {
            if payload.event() == tauri::webview::PageLoadEvent::Finished {
                log::line(format!("{label} window painted"));
                reveal_window(&win);
            }
        })
        .build()
    {
        Ok(win) => {
            log::line(format!("{label} window built"));
            webview_guard::quiet_context_menu(app, label);
            reveal_unless_painted(win.clone(), label);
            Some(win)
        }
        Err(err) => {
            log::line(format!("{label} window failed: {err}"));
            None
        }
    }
}

/// Built on first open, destroyed on close, because a hidden window holds a renderer
fn ensure_settings_window(app: &AppHandle) -> Option<tauri::WebviewWindow> {
    let language = settings::load().language;
    match WebviewWindowBuilder::new(app, "settings", settings_page_url(app))
        .additional_browser_args(BROWSER_ARGS)
        .title(settings_title(&language))
        .inner_size(760.0, 720.0)
        .min_inner_size(560.0, 480.0)
        .resizable(true)
        // Built hidden and unfocused so nothing takes the keyboard from the user
        .focused(false)
        .visible(false)
        .center()
        .on_page_load(move |win, payload| {
            if payload.event() == tauri::webview::PageLoadEvent::Finished {
                log::line("settings window painted".to_string());
                reveal_window(&win);
            }
        })
        .build()
    {
        Ok(win) => {
            webview_guard::attach(app, "settings");
            webview_guard::quiet_context_menu(app, "settings");
            log::line("settings window built".to_string());
            reveal_unless_painted(win.clone(), "settings");
            Some(win)
        }
        Err(err) => {
            log::line(format!("settings window failed: {err}"));
            None
        }
    }
}

pub fn show_settings_window(app: &AppHandle) {
    match app.get_webview_window("settings") {
        Some(win) => {
            reveal_window(&win);
            // The page lives on between visits, so it must re-read the monitors
            let _ = win.emit("settings-shown", ());
        }
        // Own thread: a WebView2 built inside a webview callback never delivers its page
        None => {
            let app = app.clone();
            std::thread::spawn(move || {
                ensure_settings_window(&app);
            });
        }
    }
}

fn snip_page_url(app: &AppHandle) -> WebviewUrl {
    #[cfg(dev)]
    if let Some(mut base) = app.config().build.dev_url.clone() {
        base.set_path("/snip.html");
        return WebviewUrl::External(base);
    }
    let _ = app;
    WebviewUrl::App("snip.html".into())
}

/// Built by the first capture and only hidden after, it covers the virtual desktop
fn ensure_snip_window(app: &AppHandle) -> Result<tauri::WebviewWindow, String> {
    if let Some(win) = app.get_webview_window("snip") {
        return Ok(win);
    }
    let (x, y, w, h) = snip::desktop_bounds();
    let scale = app
        .primary_monitor()
        .ok()
        .flatten()
        .map(|m| m.scale_factor())
        .unwrap_or(1.0);
    let painted = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let flag = painted.clone();
    let win = WebviewWindowBuilder::new(app, "snip", snip_page_url(app))
        .additional_browser_args(BROWSER_ARGS)
        .title("Snip — Oczi")
        .decorations(false)
        .resizable(false)
        .transparent(true)
        .shadow(false)
        .skip_taskbar(true)
        .always_on_top(true)
        .position(x as f64 / scale, y as f64 / scale)
        .inner_size(w as f64 / scale, h as f64 / scale)
        .focused(false)
        .visible(false)
        .on_page_load(move |_, payload| {
            if payload.event() == tauri::webview::PageLoadEvent::Finished {
                flag.store(true, Ordering::SeqCst);
            }
        })
        .build()
        .map_err(|e| format!("the selection overlay could not be built: {e}"))?;
    webview_guard::attach(app, "snip");
    webview_guard::quiet_context_menu(app, "snip");
    log::line(format!(
        "snip overlay ready — desktop {x},{y} {w}x{h} @{scale}x"
    ));

    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(1500);
    while !painted.load(Ordering::SeqCst) && std::time::Instant::now() < deadline {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    if !painted.load(Ordering::SeqCst) {
        log::line("snip overlay: the page did not finish painting");
    }
    Ok(win)
}

fn pin_page_url(app: &AppHandle) -> WebviewUrl {
    #[cfg(dev)]
    if let Some(mut base) = app.config().build.dev_url.clone() {
        base.set_path("/pin.html");
        return WebviewUrl::External(base);
    }
    let _ = app;
    WebviewUrl::App("pin.html".into())
}

/// Hidden and unfocused, built on demand: a slot costs nothing until something is pinned
pub(crate) fn build_pin_window(
    app: &AppHandle,
    name: &str,
) -> Result<tauri::WebviewWindow, String> {
    let win = WebviewWindowBuilder::new(app, name, pin_page_url(app))
        .additional_browser_args(BROWSER_ARGS)
        .title("Pin — Oczi")
        .decorations(false)
        .resizable(false)
        .transparent(true)
        .shadow(false)
        .skip_taskbar(true)
        .always_on_top(true)
        .inner_size(320.0, 200.0)
        .focused(false)
        .visible(false)
        .build()
        .map_err(|e| format!("the pin window {name} could not be built: {e}"))?;
    webview_guard::quiet_context_menu(app, name);
    Ok(win)
}

/// One health scan; off the main thread because reading the log there freezes the window
#[tauri::command]
async fn health_scan(deep: bool) -> health::Report {
    let mut report = tauri::async_runtime::spawn_blocking(move || health::scan(deep))
        .await
        .unwrap_or_default();
    // Deep scans get a model reading of the findings, no key just leaves it out
    if deep {
        match deepseek::advice(&health::describe(&report)).await {
            Ok(text) => report.advice = text,
            Err(e) => log::line(format!("health advice skipped: {e}")),
        }
    }
    health::show(&report);
    report
}

/// One freeze watch for `minutes`, the loop ends by itself
#[tauri::command]
async fn health_watch(minutes: u32) -> health::Watch {
    tauri::async_runtime::spawn_blocking(move || health::watch(minutes))
        .await
        .unwrap_or_default()
}

/// Stops the watch, the loop ends between samples
#[tauri::command]
fn health_watch_cancel() {
    health::cancel();
}

/// The last watch ever run, so a report survives a restart
#[tauri::command]
fn health_last_watch() -> Option<health::Watch> {
    health::last_watch()
}

/// Last scan's verdict for the hub's stats line, None until the first
#[tauri::command]
fn health_last() -> Option<health::Report> {
    health::last()
}

/// The one place a scan can change something, only for the action the user picked
#[tauri::command]
fn health_fix(action: String, arg: String) -> Result<String, String> {
    health::fix(&action, &arg)
}

/// Packages Windows ships; the Appx cmdlets take a second, so off the main thread
#[tauri::command]
async fn debloat_list() -> Result<Vec<debloat::AppItem>, String> {
    tauri::async_runtime::spawn_blocking(debloat::list)
        .await
        .unwrap_or_else(|e| Err(e.to_string()))
}

/// Removes the ticked packages, then reports what Windows says is gone
#[tauri::command]
async fn debloat_remove(names: Vec<String>) -> Result<debloat::Removal, String> {
    tauri::async_runtime::spawn_blocking(move || debloat::remove(&names))
        .await
        .unwrap_or_else(|e| Err(e.to_string()))
}

/// What this app has taken away, newest first
#[tauri::command]
fn debloat_history() -> Vec<debloat::Removed> {
    debloat::removed_history()
}

/// Game Bar and capture switches as Windows has them now, no opinion held here
#[tauri::command]
async fn gamebar_status() -> Result<gamebar::GameBar, String> {
    tauri::async_runtime::spawn_blocking(gamebar::status)
        .await
        .unwrap_or_else(|e| Err(e.to_string()))
}

/// Turns capture on or off at both levels, answers with a fresh reading
#[tauri::command]
async fn gamebar_capture(on: bool) -> Result<gamebar::GameBar, String> {
    tauri::async_runtime::spawn_blocking(move || gamebar::set_capture(on))
        .await
        .unwrap_or_else(|e| Err(e.to_string()))
}

/// The machine level, through the one UAC prompt; blocks until the registry agrees
#[tauri::command]
async fn gamebar_policy_elevated(on: bool) -> Result<gamebar::GameBar, String> {
    tauri::async_runtime::spawn_blocking(move || gamebar::policy_elevated(on))
        .await
        .unwrap_or_else(|e| Err(e.to_string()))
}

/// Puts Game Bar back from the Store; winget takes a minute, so off the main thread
#[tauri::command]
async fn gamebar_install() -> Result<gamebar::GameBar, String> {
    tauri::async_runtime::spawn_blocking(gamebar::install)
        .await
        .unwrap_or_else(|e| Err(e.to_string()))
}

/// Recording off, then the package; the package list refuses this name
#[tauri::command]
async fn gamebar_uninstall() -> Result<gamebar::GameBar, String> {
    tauri::async_runtime::spawn_blocking(gamebar::uninstall)
        .await
        .unwrap_or_else(|e| Err(e.to_string()))
}

/// Memory integrity and hardware virtualization as Windows has them now
#[tauri::command]
fn security_status() -> security::Security {
    security::status()
}

// ── The tweaks tab ────────────────────────────────────────────────────────────
// One table of thirteen values, and every command answers with the table re-read

/// Every tweak as Windows has it now
#[tauri::command]
async fn tweaks_list() -> Vec<tweaks::TweakState> {
    tauri::async_runtime::spawn_blocking(tweaks::list)
        .await
        .unwrap_or_default()
}

/// One switch both ways: on is the quiet state whatever number Windows spells it with
#[tauri::command]
async fn tweak_set(id: String, on: bool) -> Result<Vec<tweaks::TweakState>, String> {
    tauri::async_runtime::spawn_blocking(move || tweaks::set(&id, on))
        .await
        .unwrap_or_else(|e| Err(e.to_string()))
}

/// A row with more than two states, the number is the one the table lists
#[tauri::command]
async fn tweak_choose(id: String, value: u32) -> Result<Vec<tweaks::TweakState>, String> {
    tauri::async_runtime::spawn_blocking(move || tweaks::set_value(&id, value))
        .await
        .unwrap_or_else(|e| Err(e.to_string()))
}

/// Back to Windows' own default: the value is deleted, not guessed
#[tauri::command]
async fn tweak_reset(id: String) -> Result<Vec<tweaks::TweakState>, String> {
    tauri::async_runtime::spawn_blocking(move || tweaks::reset(&id))
        .await
        .unwrap_or_else(|e| Err(e.to_string()))
}

/// The same write through one UAC prompt for the machine hive, blocks until it lands
#[tauri::command]
async fn tweak_elevated(id: String, on: bool) -> Result<Vec<tweaks::TweakState>, String> {
    tauri::async_runtime::spawn_blocking(move || tweaks::set_elevated(&id, on))
        .await
        .unwrap_or_else(|e| Err(e.to_string()))
}

/// Puts back the value the last change replaced, and forgets that change
#[tauri::command]
async fn tweak_undo(id: String) -> Result<Vec<tweaks::TweakState>, String> {
    tauri::async_runtime::spawn_blocking(move || tweaks::undo(&id))
        .await
        .unwrap_or_else(|e| Err(e.to_string()))
}

/// Everything this app changed, newest first
#[tauri::command]
fn tweaks_history() -> Vec<tweaks::Change> {
    tweaks::changes()
}

/// Whether this process can write the machine hive, asked before promising a change
#[tauri::command]
fn tweaks_elevated_probe() -> bool {
    tweaks::is_elevated()
}

/// Restarts Explorer, half of these settings are read only at startup
#[tauri::command]
async fn restart_explorer() -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(tweaks::restart_explorer)
        .await
        .unwrap_or_else(|e| Err(e.to_string()))
}

// ── The autostart tab ─────────────────────────────────────────────────────────

/// Everything Windows would start at logon, switched or not
#[tauri::command]
async fn startup_list() -> Vec<startup::Entry> {
    tauri::async_runtime::spawn_blocking(startup::list)
        .await
        .unwrap_or_default()
}

/// Flips one entry the way Task Manager does, then re-reads the list
#[tauri::command]
async fn startup_set(id: String, name: String, on: bool) -> Result<Vec<startup::Entry>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        startup::set(&id, &name, on)?;
        Ok(startup::list())
    })
    .await
    .unwrap_or_else(|e| Err(e.to_string()))
}

// ── The cleaning tab ──────────────────────────────────────────────────────────

/// How much sits in the temp folder and the Recycle Bin right now
#[tauri::command]
async fn clean_scan() -> clean::Sizes {
    tauri::async_runtime::spawn_blocking(clean::scan)
        .await
        .unwrap_or_default()
}

/// Empties both, then measures again, the report is the difference
#[tauri::command]
async fn clean_run() -> clean::Freed {
    tauri::async_runtime::spawn_blocking(clean::run)
        .await
        .unwrap_or_default()
}

/// Every cache category the cleaning tab sweeps, with the apps holding one open right now
#[tauri::command]
async fn sweep_scan() -> clean::SweepReport {
    tauri::async_runtime::spawn_blocking(clean::sweep_scan)
        .await
        .unwrap_or_default()
}

/// Sweeps one category, or `safe` for all of them under a single prompt, then reports the
/// measured difference; what stayed comes back split into held open and refused
#[tauri::command]
async fn sweep_run(id: String) -> clean::SweepFreed {
    tauri::async_runtime::spawn_blocking(move || clean::sweep_run(&id))
        .await
        .unwrap_or_default()
}

/// Sweeps the ticked safe categories under one prompt; a manual category is refused here
#[tauri::command]
async fn sweep_selected(ids: Vec<String>) -> clean::SweepFreed {
    tauri::async_runtime::spawn_blocking(move || clean::sweep_selected(&ids))
        .await
        .unwrap_or_default()
}

/// Shows one of the two PC windows, built on first ask; nothing is kept between visits
#[tauri::command]
fn open_pc_window(app: AppHandle, which: String) {
    let (label, page) = match which.as_str() {
        "health" => ("health", "health.html"),
        "debloat" => ("debloat", "debloat.html"),
        other => {
            log::line(format!("open_pc_window: unknown window {other}"));
            return;
        }
    };
    match app.get_webview_window(label) {
        Some(win) => {
            reveal_window(&win);
            let _ = win.emit("pc-shown", ());
        }
        // Off the main thread for the same reason as the settings window
        None => {
            let app = app.clone();
            std::thread::spawn(move || {
                ensure_pc_window(&app, label, page);
            });
        }
    }
}

#[tauri::command]
fn open_settings_window(app: AppHandle) {
    show_settings_window(&app);
}

/// One pass over the outputs and their apps, read live from Windows
#[tauri::command]
async fn mixer_snapshot() -> mixer::MixerSnapshot {
    tauri::async_runtime::spawn_blocking(mixer::snapshot)
        .await
        .unwrap_or_else(|_| mixer::MixerSnapshot {
            can_route: false,
            devices: Vec::new(),
            apps: Vec::new(),
            error: Some("mixer thread failed".to_string()),
        })
}

/// Moves an app to an output; "" puts it back on the system default
#[tauri::command]
async fn mixer_route(pid: u32, device: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || mixer::route(pid, device))
        .await
        .unwrap_or_else(|_| Err("mixer thread failed".to_string()))
}

#[tauri::command]
async fn mixer_volume(pid: u32, percent: f64) {
    let _ = tauri::async_runtime::spawn_blocking(move || mixer::set_volume(pid, percent as f32)).await;
}

#[tauri::command]
async fn mixer_mute(pid: u32, muted: bool) {
    let _ = tauri::async_runtime::spawn_blocking(move || mixer::set_mute(pid, muted)).await;
}

/// An output's own loudness, the slider Windows keeps on the playback device
#[tauri::command]
async fn mixer_device_volume(id: String, percent: f64) {
    let _ = tauri::async_runtime::spawn_blocking(move || mixer::set_device_volume(id, percent as f32)).await;
}

/// Makes an output the one Windows plays to by default
#[tauri::command]
async fn mixer_set_default(id: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || mixer::set_default_device(id))
        .await
        .unwrap_or_else(|_| Err("mixer thread failed".to_string()))
}

/// Remembers the outputs' order the user dragged; the default stays first
#[tauri::command]
fn mixer_set_order(ids: Vec<String>) -> Result<(), String> {
    mixer::save_order(ids)
}

/// Seconds left before another bug report is allowed
#[tauri::command]
fn report_cooldown() -> i64 {
    report::cooldown()
}

/// Sends a bug report or an idea to the app's own Discord webhook
#[tauri::command]
async fn report_send(text: String) -> Result<(), String> {
    report::send(text).await
}

/// The value after `--flag`, for the headless checks that take one
fn flag_value(flag: &str) -> Option<String> {
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        if arg == flag {
            return args.next();
        }
    }
    None
}

pub fn run() {
    // Claude Code's hook relay: JSON on stdin, one line to the running island, exit 0
    if std::env::args().skip(1).any(|a| a == "--hook") {
        agents::run_hook_cli();
        return;
    }

    // The network half of play_video alone: resolves, opens and prints what it picked
    if let Some(query) = flag_value("--play") {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("async runtime");
        match runtime.block_on(youtube::play(&query)) {
            Ok(started) => println!(
                "{} — {} ({})",
                if started.opened {
                    "playing"
                } else {
                    "already playing, not reopened"
                },
                started.hit.title,
                started.hit.id
            ),
            Err(e) => println!("failed: {e}"),
        }
        return;
    }

    // The pin's copy-text OCR, printed for a file on disk
    if let Some(file) = flag_value("--pin-ocr") {
        match ocr::text_from_png(std::path::Path::new(&file)) {
            Ok(text) if text.is_empty() => println!("(no text)"),
            Ok(text) => println!("{text}"),
            Err(err) => println!("failed: {err}"),
        }
        return;
    }

    // Read-only look at autostart, the same text the model gets
    if std::env::args().any(|arg| arg == "--startup") {
        println!("{}", startup::text());
        return;
    }

    // The mixer's own read: outputs, their apps and where Windows sends each one
    if std::env::args().any(|arg| arg == "--mixer") {
        println!("{}", mixer::describe());
        return;
    }

    // The report path without the window, so the webhook is provable from a shell
    if let Some(text) = flag_value("--report") {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("async runtime");
        match runtime.block_on(report::send(text)) {
            Ok(()) => println!("sent"),
            Err(err) => println!("failed: {err}"),
        }
        return;
    }

    // Moves one process, so the routing half is provable without a window
    if let Some(pid) = flag_value("--mixer-route") {
        let pid: u32 = pid.trim().parse().unwrap_or(0);
        let target = flag_value("--to").unwrap_or_default();
        let device = if target == "default" { String::new() } else { target };
        match mixer::route(pid, device) {
            Ok(()) => println!("routed"),
            Err(err) => println!("failed: {err}"),
        }
        return;
    }

    // Picks the system default output, so the default half is provable without a window
    if let Some(id) = flag_value("--mixer-default") {
        match mixer::set_default_device(id.trim().to_string()) {
            Ok(()) => println!("default set"),
            Err(err) => println!("failed: {err}"),
        }
        return;
    }

    // The Steam library as the launch sees it, printed
    if std::env::args().any(|arg| arg == "--steam") {
        let games = steam::all();
        if games.is_empty() {
            println!("no steam library found");
        }
        for game in games {
            println!("{}\t{}", game.appid, game.name);
        }
        return;
    }

    // Times every Gemini model with the stored key; own runtime, Tauri has none this early
    if std::env::args().any(|arg| arg == "--chat-latency") {
        match tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
        {
            Ok(runtime) => runtime.block_on(deepseek::latency_probe()),
            Err(err) => println!("failed: {err}"),
        }
        return;
    }

    // The system prompt as assembled, which the source alone cannot show
    if std::env::args().any(|arg| arg == "--prompt") {
        println!("{}", deepseek::system_prompt(true, true, "pl", false));
        return;
    }

    // One page through the model's fetch, and the start of its text
    if let Some(url) = flag_value("--fetch") {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("async runtime");
        match runtime.block_on(web::fetch(&url)) {
            Ok(text) => println!("{}", text.chars().take(1500).collect::<String>()),
            Err(err) => println!("fetch: {err}"),
        }
        return;
    }

    // One search through the model's backends, printed as the hits it would read;
    // `--provider duckduckgo` forces one backend, so the keyless path is provable
    // on a machine that has a key saved
    if let Some(query) = flag_value("--search") {
        let provider = flag_value("--provider").unwrap_or_else(|| settings::load().search_provider);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("async runtime");
        match runtime.block_on(web::search(&provider, &query)) {
            Ok(hits) => println!("{}", web::format_hits(&hits)),
            Err(err) => println!("search: {err}"),
        }
        return;
    }

    // One question through `send`, printed, no window needed
    if let Some(query) = flag_value("--chat") {
        let settings = settings::load();
        let chat = Chat::default();
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .expect("async runtime");
        let options = Options {
            model: &settings.model,
            thinking: settings.thinking,
            llm: &settings.provider,
            web: settings.web_search,
            provider: &settings.search_provider,
            terminal: false,
            language: &settings.language,
        };
        match runtime.block_on(deepseek::send(&chat, options, query, None, None)) {
            Ok(reply) => {
                println!("{}", reply.text);
                if let Some(notice) = reply.notice {
                    println!("notice: {notice}");
                }
            }
            Err(err) => println!("chat: {err}"),
        }
        return;
    }

    // The sweep's own reading of this machine, category by category, printed for a comparison
    if std::env::args().any(|arg| arg == "--sweep") {
        let report = clean::sweep_scan();
        for category in &report.categories {
            let mut line = format!(
                "{:>12} B {:>6} files  {:<10} {}{}",
                category.bytes,
                category.files,
                category.id,
                category.tier,
                if category.blocked { " blocked" } else { "" }
            );
            if !category.running.is_empty() {
                line.push_str(&format!("  running: {}", category.running.join(", ")));
            }
            if !category.items.is_empty() {
                let listed: Vec<String> = category
                    .items
                    .iter()
                    .map(|item| format!("{} ({} B)", item.name, item.bytes))
                    .collect();
                line.push_str(&format!("  items: {}", listed.join(", ")));
            }
            println!("{line}");
        }
        println!(
            "safe {} B, manual {} B, elevated {}",
            report.safe_bytes, report.manual_bytes, report.elevated
        );
        return;
    }

    // The debloat catalogue as Windows reports it right now
    if std::env::args().any(|arg| arg == "--debloat") {
        match debloat::list() {
            Ok(items) => println!("{}", debloat::describe(&items)),
            Err(e) => println!("debloat: {e}"),
        }
        return;
    }

    // Every tweak row's value as this machine holds it
    if std::env::args().any(|arg| arg == "--tweaks") {
        println!("{}", tweaks::describe(&tweaks::list()));
        return;
    }

    // Game Bar and capture switches without a window
    if std::env::args().any(|arg| arg == "--gamebar") {
        match gamebar::status() {
            Ok(state) => println!("{}", gamebar::describe(&state)),
            Err(e) => println!("gamebar: {e}"),
        }
        return;
    }

    // Memory integrity and virtualization without a window
    if std::env::args().any(|arg| arg == "--security") {
        println!("{}", security::describe(&security::status()));
        return;
    }

    // --health prints what the tool hands the model; --watch 15 samples for fifteen minutes
    if let Some(at) = std::env::args().position(|arg| arg == "--watch") {
        let minutes = std::env::args()
            .nth(at + 1)
            .and_then(|raw| raw.trim().parse::<u32>().ok())
            .unwrap_or(15);
        let watch = health::watch(minutes);
        println!("{}", health::describe_watch(&watch));
        return;
    }

    // The crash report without a window, one pass, nothing left running
    if std::env::args().any(|arg| arg == "--crash") {
        println!("{}", crash::describe());
        return;
    }

    if std::env::args().any(|arg| arg == "--health") {
        let report = health::scan(std::env::args().any(|arg| arg == "--deep"));
        println!("{}", health::describe(&report));
        return;
    }

    // The release build aborts on panic, so this hook is the only trace left
    std::panic::set_hook(Box::new(|info| {
        let at = info
            .location()
            .map(|l| format!("{}:{}", l.file(), l.line()))
            .unwrap_or_else(|| "unknown".to_string());
        log::line(format!("PANIC at {at}: {info}"));
    }));

    let loaded = settings::load();
    let gate = Arc::new(PollGate::new());

    // Logged because a stale model name in settings.json only shows up as 400s
    log::line(format!(
        "chat model {} (thinking {})",
        loaded.model,
        if loaded.thinking { "on" } else { "off" }
    ));

    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
            let _ = app.emit_to(island::WINDOW_LABEL, "tray", "open".to_string());
        }))
        .plugin(tauri_plugin_autostart::init(
            MacosLauncher::LaunchAgent,
            None,
        ))
        .manage(Shared {
            settings: Mutex::new(loaded.clone()),
            gate: gate.clone(),
        })
        .manage(Chat::default())
        .manage(Snip::default())
        .invoke_handler(tauri::generate_handler![
            boot,
            list_monitors,
            check_update,
            update::check_update_now,
            mark_version_seen,
            save_settings,
            set_intervals,
            set_collapsed,
            set_asleep,
            set_pc_watch,
            island_fullscreen,
            set_island_rect,
            set_accept_drops,
            focus_window,
            reposition,
            resize_island,
            open_url,
            quit_app,
            install_now,
            log_line,
            chat_send,
            chat_reset,
            begin_snip,
            finish_snip,
            cancel_snip,
            drop_snip,
            paste_image,
            pin_close,
            pin_drag_start,
            pin_ask,
            pin_copy_text,
            pin_copy_image,
            pin_save_as,
            pin_scale,
            pin_menu,
            pin_topmost,
            pin_mark,
            pin_restore,
            pin_opacity,
            pin_close_all,
            ingest_file,
            secret_present,
            secret_value,
            secret_set,
            secret_clear,
            refresh_integration,
            agents::claude_hooks_install,
            agents::claude_hooks_remove,
            agents::hermes_plugin_install,
            media_control,
            media_volume_get,
            media_volume,
            open_n8n,
            reminders_list,
            reminder_add,
            reminder_cancel,
            reminder_done,
            reminders_ready,
            routines_list,
            routine_cancel,
            routine_done,
            routines_ready,
            routine_run_now,
            open_settings_window,
            set_paused,
            set_island_anchor,
            prices_lookup,
            health_scan,
            health_watch,
            health_watch_cancel,
            health_last_watch,
            health_last,
            health_fix,
            debloat_list,
            debloat_remove,
            debloat_history,
            gamebar_status,
            gamebar_capture,
            gamebar_policy_elevated,
            gamebar_install,
            gamebar_uninstall,
            security_status,
            startup_list,
            startup_set,
            clean_scan,
            clean_run,
            sweep_scan,
            sweep_run,
            sweep_selected,
            tweaks_list,
            tweak_set,
            tweak_choose,
            tweak_reset,
            tweak_elevated,
            tweak_undo,
            tweaks_history,
            tweaks_elevated_probe,
            restart_explorer,
            open_pc_window,
            mixer_snapshot,
            mixer_route,
            mixer_volume,
            mixer_mute,
            mixer_device_volume,
            mixer_set_default,
            mixer_set_order,
            report_cooldown,
            report_send,
        ])
        .setup(move |app| {
            let handle = app.handle().clone();
            // A tool call has no window handle, so the price card needs this one
            let _ = APP.set(handle.clone());
            tray::build(&handle, &loaded.language)?;
            // An upgrade can drop the Run value or the Task Manager switch, both go back
            if loaded.autostart {
                let manager = handle.autolaunch();
                let name = handle.package_info().name.clone();
                let mut repair = !manager.is_enabled().unwrap_or(false);
                if !repair {
                    // The value can point at a copy that is no longer there
                    let expected = std::env::current_exe().unwrap_or_default();
                    let pointed = startup::own_run_command(&name).unwrap_or_default();
                    repair = !pointed
                        .to_lowercase()
                        .contains(&expected.to_string_lossy().to_lowercase());
                }
                if repair {
                    if manager.enable().is_ok() {
                        log::line("autostart: entry restored".to_string());
                    }
                }
                if startup::switch_on_if_off(&name) {
                    log::line("autostart: Task Manager switch back on".to_string());
                }
            }
            // Only the island is built here; every other window is built on first open
            if let Some(win) = island::window(&handle) {
                island::make_non_activating(&win);
                island::apply_geometry(&handle, &loaded.screen, loaded.island_anchor);
                let _ = win.show();
                // Handed to the window, not the webview: the COM route cannot work here
                island::own_file_drops(&handle);
            }
            // After the island has its real size, or the greeting starts 240 px wide
            pin::restore_kept(&handle);
            // A switch that fakes the pill click, so the mixer view can be checked from a script
            if std::env::var("OCZI_OPEN_MIXER").ok().as_deref() == Some("1") {
                let handoff = handle.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_secs(5));
                    let _ = handoff.emit_to(island::WINDOW_LABEL, "open-view", "mixer");
                });
            }
            // Last, with every window built: WebView2 must not fall back to its error page
            webview_guard::watch(&handle);
            gate.collapsed.store(false, Ordering::Relaxed);
            gate.set_active(true);
            island::spawn_cursor_poll(handle.clone(), gate.clone());
            island::spawn_hotkey(
                handle.clone(),
                loaded.hotkey.clone(),
                loaded.snip_hotkey.clone(),
                loaded.pin_hotkey.clone(),
            );

            // Entries left by an older build roam with the profile; rewrite them local
            std::thread::spawn(secrets::harden);
            // Killed runs leave children behind, and logs that no longer mean anything
            shell::kill_orphans();
            shell::clear_logs();
            log::line(format!(
                "--- Oczi {} started ---",
                env!("CARGO_PKG_VERSION")
            ));
            // Off the main thread: the last shutdown is read once per boot
            std::thread::spawn(|| {
                let crash = crash::record();
                if crash.is_none() {
                    // i18n-ok: log-facing.
                    log::line("crash: poprzednie zamknięcie czyste");
                }
            });
            integrations::start(handle.clone());
            agents::start(handle.clone());
            media::start(handle.clone());
            // Reminders are the app's own promise, watched here and not by the user
            reminders::start(handle.clone());
            // Same clock, same file under %APPDATA%, nothing left on the machine
            routines::start(handle.clone());
            // Not a poller: a newer release is downloaded now and applied after exit
            update::start(handle.clone());
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building Oczi")
        .run(|_app, event| {
            // Nothing of ours may outlive the app, jobs are killed and logs cleared
            if let tauri::RunEvent::Exit = event {
                shell::shutdown();
            }
        });
}
