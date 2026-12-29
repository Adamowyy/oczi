// Island window: placement, size, click-through and the cursor poll

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, Monitor, PhysicalPosition, PhysicalSize, WebviewWindow};

use std::cell::UnsafeCell;

use windows::core::{implement, BOOL, Interface};
use windows::Win32::Foundation::{HWND, LPARAM, POINT, POINTL, RECT};
use windows::Win32::System::Com::{DVASPECT_CONTENT, FORMATETC, IDataObject, TYMED_HGLOBAL};
use windows::Win32::System::Ole::{
    CF_HDROP, DROPEFFECT, DROPEFFECT_COPY, DROPEFFECT_NONE, IDropTarget, IDropTarget_Impl,
    OleInitialize, RegisterDragDrop, RevokeDragDrop,
};
use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::Foundation::CloseHandle;
use windows::core::PWSTR;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
use windows::Win32::UI::Input::KeyboardAndMouse::HOT_KEY_MODIFIERS;
use windows::Win32::UI::Shell::{DragFinish, DragQueryFileW, HDROP};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::WindowsAndMessaging::{EnumChildWindows, WindowFromPoint};
use windows::Win32::UI::WindowsAndMessaging::{
    GetClassNameW, GetCursorPos, GetForegroundWindow, GetWindowLongPtrW, GetWindowRect,
    GetWindowThreadProcessId, IsIconic, IsWindowVisible, IsZoomed, SetWindowLongPtrW, GWL_EXSTYLE,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
};

/// Default logical size; a corner drag overrides it until the island folds
pub const PANEL_W: f64 = 720.0;
pub const PANEL_H: f64 = 320.0;
/// Size left by a drag. Zero means none, so a restart never remembers it
static PANEL_DRAG_W: AtomicU32 = AtomicU32::new(0);
static PANEL_DRAG_H: AtomicU32 = AtomicU32::new(0);
/// Smallest window a drag may leave
const PANEL_MIN_W: f64 = 320.0;
const PANEL_MIN_H: f64 = 96.0;

pub const WINDOW_LABEL: &str = "island";

const POLL_HZ_ACTIVE: u64 = 16;
/// 33 ms is enough for a hover test and cheap enough to run all day
const POLL_HZ_NEARBY: u64 = 33;
const POLL_HZ_IDLE: u64 = 125;
const POLL_MS_FULLSCREEN: u64 = 200;
/// How close counts as about to reach the island
const NEAR_PX: f64 = 260.0;

/// Hotkey id for summon (Alt+R by default)
const HOTKEY_ID: i32 = 0xC0CC;
/// Hotkey id for the snip chord (Ctrl+Shift+S)
const HOTKEY_SNIP_ID: i32 = 0xC0CD;
/// Hotkey id for pin; registered in every build since a pin needs no engine
const HOTKEY_PIN_ID: i32 = 0xC0CF;

/// Slack around the island that still counts as on it; mirrors HIT_MARGIN in the page
const HIT_MARGIN: f64 = 14.0;

#[derive(Serialize, Clone)]
pub struct CursorPayload {
    pub x: f64,
    pub y: f64,
}

#[derive(Serialize, Clone)]
pub struct ScreenInfo {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    pub scale: f64,
}

/// True when another app is fullscreen on the island's display
#[derive(Serialize, Clone)]
pub struct FullscreenPayload {
    pub on: bool,
}

// Island shape in window-logical coordinates, pushed by the front end
#[derive(Clone, Copy, Default)]
pub struct IslandRect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// Parks the cursor poll thread so a hidden island costs nothing
pub struct PollGate {
    active: Mutex<bool>,
    cv: Condvar,
    pub collapsed: AtomicBool,
    pub rect: Mutex<IslandRect>,
/// Set only during the plus-tab upload flow; DragEnter answers NONE otherwise
    pub accept_drops: AtomicBool,
/// Folded with nothing near it (syncAsleep). Chords and clicks never wait on it
    pub asleep: AtomicBool,
/// Mirrors the window flag so Win32 is only called when it changes
    ignoring: AtomicBool,
}

impl PollGate {
    pub fn new() -> Self {
        Self {
            active: Mutex::new(false),
            cv: Condvar::new(),
            collapsed: AtomicBool::new(true),
            rect: Mutex::new(IslandRect::default()),
            accept_drops: AtomicBool::new(false),
            asleep: AtomicBool::new(false),
            ignoring: AtomicBool::new(false),
        }
    }

    pub fn set_rect(&self, rect: IslandRect) {
        *self.rect.lock().unwrap() = rect;
    }

/// Forces the next tick to re-apply click-through after a resize
    pub fn forget_ignore_state(&self) {
        self.ignoring.store(false, Ordering::Relaxed);
    }

    pub fn set_active(&self, on: bool) {
        let mut guard = self.active.lock().unwrap();
        *guard = on;
        self.cv.notify_all();
    }

    fn is_active(&self) -> bool {
        *self.active.lock().unwrap()
    }

    /// Sleeps up to `wait`; `kick` cuts it short so a fresh chord is not stuck behind an idle tick
    fn park(&self, wait: Duration) {
        let guard = self.active.lock().unwrap();
        let _ = self.cv.wait_timeout(guard, wait);
    }

    /// Wakes the cursor poll now: a shape or a hit test changed and the idle sleep is stale
    pub fn kick(&self) {
        // Held while notifying so a waiter that has not parked yet cannot miss the wake
        let _guard = self.active.lock().unwrap();
        self.cv.notify_all();
    }
}

pub fn window(app: &AppHandle) -> Option<WebviewWindow> {
    app.get_webview_window(WINDOW_LABEL)
}

/// Shows the island and focuses it so typing works straight after a snip
pub fn show(app: &AppHandle) {
    if let Some(win) = window(app) {
        let _ = win.show();
    }
    focus(app);
}

/// Windows refuses SetForegroundWindow from a background process, so tap Alt first
pub fn focus(app: &AppHandle) {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        keybd_event, KEYEVENTF_KEYUP, VK_MENU,
    };
    use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

    let Some(win) = window(app) else { return };
    let already_front = match hwnd_of(&win) {
        Some(hwnd) => unsafe { GetForegroundWindow() == hwnd },
        None => false,
    };
    if !already_front {
        unsafe {
            keybd_event(VK_MENU.0 as u8, 0, Default::default(), 0);
            keybd_event(VK_MENU.0 as u8, 0, KEYEVENTF_KEYUP, 0);
        }
    }
    let _ = win.set_focus();
}

fn cursor_physical() -> Option<(f64, f64)> {
    let mut p = POINT::default();
    unsafe { GetCursorPos(&mut p).ok()? }
    Some((p.x as f64, p.y as f64))
}

/// The display the island lives on, from the stored `screen` setting
pub fn island_monitor(app: &AppHandle) -> Option<Monitor> {
    let pref = app
        .try_state::<crate::Shared>()
        .map(|s| s.settings.lock().unwrap().screen.clone())
        .unwrap_or_else(|| "primary".into());
    target_monitor(app, &pref)
}

/// True when another app is fullscreen on the island's display
pub fn detect_fullscreen(app: &AppHandle) -> bool {
    game_mode_on(app)
        && island_monitor(app)
            .map(|m| foreground_fullscreen(&m))
            .unwrap_or(false)
}

/// Read live from settings, so flipping the switch needs no restart
fn game_mode_on(app: &AppHandle) -> bool {
    app.try_state::<crate::Shared>()
        .map(|s| s.settings.lock().unwrap().game_mode)
        .unwrap_or(true)
}

/// The Top edge switch. Off means the band is not a way in; chords still open it
fn wake_band_on(app: &AppHandle) -> bool {
    app.try_state::<crate::Shared>()
        .map(|s| s.settings.lock().unwrap().wake_band)
        .unwrap_or(true)
}

/// Desktop shell windows cover the monitor like a game does; never count them
const SHELL_CLASSES: [&str; 3] = ["Progman", "WorkerW", "Shell_TrayWnd"];

fn foreground_fullscreen(m: &Monitor) -> bool {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.0.is_null() {
            return false;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(fg, Some(&mut pid));
// Our own windows (snip overlay, pins, settings) never count as fullscreen
        if pid == GetCurrentProcessId() {
            return false;
        }
        if !IsWindowVisible(fg).as_bool() || IsIconic(fg).as_bool() {
            return false;
        }
// A maximised window touches the monitor edges too, so test IsZoomed first
        if IsZoomed(fg).as_bool() {
            return false;
        }
        let mut class = [0u16; 64];
        let len = GetClassNameW(fg, &mut class);
        if len > 0 {
            let name = String::from_utf16_lossy(&class[..len as usize]);
            if SHELL_CLASSES.contains(&name.as_str()) {
                return false;
            }
        }
        let mut r = RECT::default();
        if GetWindowRect(fg, &mut r).is_err() {
            return false;
        }
        let p = m.position();
        let s = m.size();
        covers_monitor(
            r.left,
            r.top,
            r.right,
            r.bottom,
            p.x,
            p.y,
            s.width as i32,
            s.height as i32,
        )
    }
}

/// Whether a rect covers the monitor, allowing two pixels of slack for driver rounding
fn covers_monitor(
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
    mx: i32,
    my: i32,
    mw: i32,
    mh: i32,
) -> bool {
    const SLACK: i32 = 2;
    left <= mx + SLACK
        && top <= my + SLACK
        && right >= mx + mw - SLACK
        && bottom >= my + mh - SLACK
}

#[cfg(test)]
mod fullscreen_tests {
    use super::covers_monitor;

    #[test]
    fn a_window_on_the_whole_monitor_counts() {
        assert!(covers_monitor(0, 0, 1920, 1080, 0, 0, 1920, 1080));
        assert!(covers_monitor(0, 0, 1920, 1078, 0, 0, 1920, 1080));
    }

    #[test]
    fn a_window_that_leaves_room_for_the_taskbar_does_not() {
        assert!(!covers_monitor(0, 0, 1920, 1040, 0, 0, 1920, 1080));
    }

    #[test]
    fn only_the_islands_own_display_counts() {
        assert!(covers_monitor(1920, 0, 3840, 1080, 1920, 0, 1920, 1080));
        assert!(!covers_monitor(1920, 0, 3840, 1080, 0, 0, 1920, 1080));
        assert!(covers_monitor(0, -1080, 1920, 0, 0, -1080, 1920, 1080));
    }
}


/// WebView2 owns the drop target; ours has to go on the window and every child
pub fn own_file_drops(app: &AppHandle) {
    let _ = APP.set(app.clone());
    let Some(win) = window(app) else { return };
    let Some(hwnd) = hwnd_of(&win) else { return };
// RegisterDragDrop needs OLE; WebView2 only sets up plain COM. Idempotent, so ignore errors
    unsafe {
        let _ = OleInitialize(None);
    }
    let target = drop_target();
    unsafe {
        install_target(hwnd, target);
        let _ = EnumChildWindows(Some(hwnd), Some(install_target_each), LPARAM(0));
    }
}

unsafe fn install_target(hwnd: HWND, target_raw: *mut core::ffi::c_void) {
    unsafe {
        let _ = RevokeDragDrop(hwnd);
// from_raw rebuilds the interface pointer; forget leaks it for the app's lifetime
        let target = IDropTarget::from_raw(target_raw);
        let _ = RegisterDragDrop(hwnd, &target);
        std::mem::forget(target);
    }
}

unsafe extern "system" fn install_target_each(hwnd: HWND, _: LPARAM) -> BOOL {
    unsafe { install_target(hwnd, drop_target()) };
    true.into()
}

/// Created once and leaked: RegisterDragDrop keeps its own refs until the windows die
fn drop_target() -> *mut core::ffi::c_void {
    let mut raw = DROP_TARGET_PTR.load(Ordering::Relaxed) as *mut core::ffi::c_void;
    if raw.is_null() {
        let target: IDropTarget = DropTarget::new().into();
        raw = target.into_raw();
        DROP_TARGET_PTR.store(raw as usize, Ordering::Relaxed);
        crate::log::line("drop  island takes files itself (IDropTarget)".to_string());
    }
    raw
}

/// COM drop target: accepts file payloads only and drives the drop box from enter/leave
#[implement(IDropTarget)]
struct DropTarget {
    valid: UnsafeCell<bool>,
    effect: UnsafeCell<DROPEFFECT>,
}

impl DropTarget {
    fn new() -> Self {
        Self {
            valid: UnsafeCell::new(false),
            effect: UnsafeCell::new(DROPEFFECT_NONE),
        }
    }

/// Paths in a CF_HDROP payload; caller must DragFinish the returned handle
    unsafe fn paths(data: windows::core::Ref<'_, IDataObject>) -> Option<(Vec<String>, HDROP)> {
        let format = FORMATETC {
            cfFormat: CF_HDROP.0,
            ptd: std::ptr::null_mut(),
            dwAspect: DVASPECT_CONTENT.0,
            lindex: -1,
            tymed: TYMED_HGLOBAL.0 as u32,
        };
        let medium = unsafe { data.as_ref()?.GetData(&format).ok()? };
        let hdrop = HDROP(medium.u.hGlobal.0 as _);
        let count = unsafe { DragQueryFileW(hdrop, 0xFFFF_FFFF, None) };
        let mut paths = Vec::new();
        for index in 0..count {
            let len = unsafe { DragQueryFileW(hdrop, index, None) };
            if len == 0 {
                continue;
            }
            let mut buffer = vec![0u16; len as usize + 1];
            unsafe { DragQueryFileW(hdrop, index, Some(&mut buffer)) };
            paths.push(String::from_utf16_lossy(&buffer[..len as usize]));
        }
        Some((paths, hdrop))
    }
}

#[allow(non_snake_case)]
impl IDropTarget_Impl for DropTarget_Impl {
    fn DragEnter(
        &self,
        data: windows::core::Ref<'_, IDataObject>,
        _keys: MODIFIERKEYS_FLAGS,
        _pt: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
// Only the plus tab takes files; anywhere else the drag passes through
        let accepting = APP
            .get()
            .and_then(|app| app.try_state::<crate::Shared>())
            .map(|s| s.gate.accept_drops.load(Ordering::Relaxed))
            .unwrap_or(false);
        let valid = accepting && unsafe { DropTarget::paths(data).is_some() };
        let value = if valid { DROPEFFECT_COPY } else { DROPEFFECT_NONE };
        unsafe {
            *self.valid.get() = valid;
            *self.effect.get() = value;
            *effect = value;
        }
// Never turn the island into a drop box for text, icons or other non-file payloads
        if valid {
            if let Some(app) = APP.get() {
                let _ = app.emit_to(WINDOW_LABEL, "drag", DragEvent { kind: "enter", paths: Vec::new() });
            }
        }
        Ok(())
    }

    fn DragOver(
        &self,
        _keys: MODIFIERKEYS_FLAGS,
        _pt: &POINTL,
        effect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        unsafe { *effect = *self.effect.get() };
        Ok(())
    }

    fn DragLeave(&self) -> windows::core::Result<()> {
        if unsafe { *self.valid.get() } {
            unsafe { *self.valid.get() = false };
            if let Some(app) = APP.get() {
                let _ = app.emit_to(WINDOW_LABEL, "drag", DragEvent { kind: "leave", paths: Vec::new() });
            }
        }
        Ok(())
    }

    fn Drop(
        &self,
        data: windows::core::Ref<'_, IDataObject>,
        _keys: MODIFIERKEYS_FLAGS,
        _pt: &POINTL,
        _effect: *mut DROPEFFECT,
    ) -> windows::core::Result<()> {
        let mut paths = Vec::new();
        if let Some((p, hdrop)) = unsafe { DropTarget::paths(data) } {
            paths = p;
            unsafe { DragFinish(hdrop) };
        }
        if let Some(app) = APP.get() {
            let _ = app.emit_to(WINDOW_LABEL, "drag", DragEvent { kind: "drop", paths });
        }
        Ok(())
    }
}

/// The page the island is supposed to be showing, remembered from the first URL that
/// looks like ours. Used to put it back if anything navigates it away.
static HOME_URL: std::sync::OnceLock<String> = std::sync::OnceLock::new();
static PAGE_LOG: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

/// Anything that navigates away leaves no way back, send it home.
pub fn keep_on_its_own_page(win: &WebviewWindow) {
    let Ok(url) = win.url() else { return };
    let url = url.to_string();
    match HOME_URL.get() {
        // Compared by origin, not by full URL: the page's own paths must not look like
        // a failed navigation, or the island would be reloaded every half second.
        Some(home) if !url.starts_with(home.as_str()) => {
            crate::log::line(format!("island was on {url} — sending it back home"));
            let _ = win.eval(format!("location.replace({:?})", format!("{home}/index.html")));
        }
        Some(_) => {}
        None => {
            let origin = url
                .split_once("://")
                .and_then(|(_, rest)| rest.split('/').next())
                .unwrap_or("");
            let ours = origin.starts_with("tauri.localhost") || origin.starts_with("localhost");
            if ours {
                let scheme = url.split_once("://").map(|(s, _)| s).unwrap_or("http");
                let home = format!("{scheme}://{origin}");
                crate::log::line(format!("island page  {url}"));
                let _ = HOME_URL.set(home);
            } else if PAGE_LOG.fetch_add(1, Ordering::Relaxed) < 8 {
                crate::log::line(format!("island page  {url}  (not an Oczi page)"));
            }
        }
    }
}

/// One stage of a file drag, in the shape the page's onDragDrop expects
#[derive(Clone, serde::Serialize)]
struct DragEvent {
    #[serde(rename = "type")]
    kind: &'static str,
    paths: Vec<String>,
}

static APP: std::sync::OnceLock<AppHandle> = std::sync::OnceLock::new();
/// Raw pointer to the leaked `DropTarget`. A COM interface is neither `Send` nor
/// `Sync`, so only the `usize` is stored here and the interface is rebuilt on the
/// (main) thread that actually registers it.
static DROP_TARGET_PTR: AtomicUsize = AtomicUsize::new(0);

/// True while the left button is held, a drag may be starting.
fn left_button_down() -> bool {
    unsafe { (GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000) != 0 }
}

/// The Windows clipboard history and emoji panel (Win+V, Win+.) are the input host's flyout:
/// clicking an item there pastes into the island, so that click is work inside Oczi and must
/// not fold it. The panel answers WindowFromPoint as a TextInputHost.exe window; the
/// light-dismiss overlay around it still counts as a real click outside.
fn input_panel_at(x: i32, y: i32) -> bool {
    unsafe {
        let hwnd = WindowFromPoint(POINT { x, y });
        if hwnd.0.is_null() {
            return false;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        if pid == 0 || pid == GetCurrentProcessId() {
            return false;
        }
        let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return false;
        };
        let mut buf = vec![0u16; 1024];
        let mut size = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut size,
        )
        .is_ok();
        let _ = CloseHandle(process);
        if !ok {
            return false;
        }
        let exe = String::from_utf16_lossy(&buf[..size as usize]).to_ascii_lowercase();
        exe.ends_with("\\textinputhost.exe")
    }
}

fn monitor_contains(m: &Monitor, x: f64, y: f64) -> bool {
    let p = m.position();
    let s = m.size();
    x >= p.x as f64
        && x < (p.x + s.width as i32) as f64
        && y >= p.y as f64
        && y < (p.y + s.height as i32) as f64
}

/// Device name for the pin (`\.\DISPLAY2`), falls back to top-left.
pub fn monitor_key(m: &Monitor) -> String {
    match m.name() {
        Some(name) if !name.is_empty() => name.clone(),
        _ => {
            let p = m.position();
            format!("{}x{}", p.x, p.y)
        }
    }
}

/// The trailing number of a device name: `\\.\DISPLAY2` → 2. `None` when the
/// name carries none, so the settings window falls back to the list position.
fn number_in_name(name: Option<&str>) -> Option<u32> {
    let tail: String = name?
        .chars()
        .rev()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    if tail.is_empty() {
        return None;
    }
    tail.chars().rev().collect::<String>().parse().ok()
}

/// The number Windows shows for a display (1, 2, 3…). See `number_in_name`.
fn monitor_number(m: &Monitor) -> Option<u32> {
    number_in_name(m.name().map(String::as_str))
}

/// The key inside a `monitor:` preference, when the preference is one.
fn monitor_pref_key(pref: &str) -> Option<&str> {
    pref.strip_prefix("monitor:").filter(|k| !k.is_empty())
}

/// Unplugged display falls back to the main one, never off-screen.
fn target_monitor(app: &AppHandle, pref: &str) -> Option<Monitor> {
    let monitors = app.available_monitors().ok()?;
    if pref == "cursor" {
        if let Some((cx, cy)) = cursor_physical() {
            if let Some(m) = monitors.iter().find(|m| monitor_contains(m, cx, cy)) {
                return Some(m.clone());
            }
        }
    }
    if let Some(key) = monitor_pref_key(pref) {
        if let Some(m) = monitors.iter().find(|m| monitor_key(m) == key) {
            return Some(m.clone());
        }
    }
    app.primary_monitor()
        .ok()
        .flatten()
        .or_else(|| monitors.into_iter().next())
}

/// One entry of the monitor picker in the settings window. `key` is what comes
/// back in the `screen` setting to pin the island to this display.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MonitorInfo {
    pub key: String,
    /// The number Windows shows for it (1, 2, 3…), when its name carries one.
    pub number: Option<u32>,
    /// The raw device name, kept for the tooltip and the log.
    pub name: Option<String>,
    pub width: u32,
    pub height: u32,
    pub scale: f64,
    /// Windows' own main display.
    pub primary: bool,
}

/// Sorted like the Windows display panel: numbered displays first, then by position
pub fn list_monitors(app: &AppHandle) -> Vec<MonitorInfo> {
    let Ok(mut monitors) = app.available_monitors() else {
        return Vec::new();
    };
    let primary_key = app.primary_monitor().ok().flatten().as_ref().map(monitor_key);
    monitors.sort_by_key(|m| {
        let p = m.position();
        match monitor_number(m) {
            Some(n) => (0u8, n, p.x, p.y),
            None => (1u8, 0, p.x, p.y),
        }
    });
    monitors
        .iter()
        .map(|m| {
            let s = m.size();
            let key = monitor_key(m);
            MonitorInfo {
                number: monitor_number(m),
                name: m.name().cloned(),
                width: s.width,
                height: s.height,
                scale: m.scale_factor(),
                primary: primary_key.as_deref() == Some(key.as_str()),
                key,
            }
        })
        .collect()
}

pub fn screen_info(app: &AppHandle, pref: &str) -> ScreenInfo {
    match target_monitor(app, pref) {
        Some(m) => {
            let scale = m.scale_factor();
            let p = m.position();
            let s = m.size();
            ScreenInfo {
                x: p.x as f64 / scale,
                y: p.y as f64 / scale,
                width: s.width as f64 / scale,
                height: s.height as f64 / scale,
                scale,
            }
        }
        None => ScreenInfo { x: 0.0, y: 0.0, width: 1920.0, height: 1080.0, scale: 1.0 },
    }
}

/// 0 is flush left, 0.5 centred, 1 flush right; result stays on the monitor
fn anchored_x(mp: PhysicalPosition<i32>, mw: u32, pw: u32, anchor: f64) -> i32 {
    let free = (mw as f64 - pw as f64).max(0.0);
    mp.x + (free * anchor.clamp(0.0, 1.0)).round() as i32
}

#[cfg(test)]
mod anchor_tests {
    use super::anchored_x;
    use tauri::PhysicalPosition;

    #[test]
    fn the_middle_is_the_middle() {
        assert_eq!(anchored_x(PhysicalPosition::new(0, 0), 1920, 720, 0.5), 600);
    }

    #[test]
    fn the_ends_are_the_ends() {
        assert_eq!(anchored_x(PhysicalPosition::new(0, 0), 1920, 720, 0.0), 0);
        assert_eq!(anchored_x(PhysicalPosition::new(0, 0), 1920, 720, 1.0), 1200);
// Out-of-range anchors and a monitor narrower than the panel both clamp inside
        assert_eq!(anchored_x(PhysicalPosition::new(0, 0), 1920, 720, 2.0), 1200);
        assert_eq!(anchored_x(PhysicalPosition::new(0, 0), 1920, 720, -1.0), 0);
        assert_eq!(anchored_x(PhysicalPosition::new(0, 0), 640, 720, 0.7), 0);
    }

    #[test]
    fn a_second_monitor_gets_its_own_origin() {
        assert_eq!(anchored_x(PhysicalPosition::new(-1920, 0), 1920, 720, 1.0), -720);
    }
}

#[cfg(test)]
mod hotkey_tests {
    use super::{chord_is_usable, key_code, parse_hotkey};
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN,
    };

    #[test]
    fn a_chord_needs_a_modifier_and_exactly_one_known_key() {
        let (mods, key) = parse_hotkey("Ctrl+Shift+S").expect("the default screenshot chord");
        assert_eq!(mods, MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT);
        assert_eq!(key, 'S' as u32);
// Win is allowed and modifier order does not matter
        assert!(parse_hotkey("Win+F5").is_some());
        assert!(parse_hotkey("Shift+Ctrl+Space").is_some());
        assert!(parse_hotkey("Ctrl+PageDown").is_some());
// A bare key would be swallowed everywhere on the desktop
        assert!(parse_hotkey("M").is_none());
        assert!(parse_hotkey("").is_none());
        assert!(parse_hotkey("Ctrl+M+S").is_none());
        assert!(parse_hotkey("Ctrl+Enter").is_none());
        assert!(parse_hotkey("Ctrl+").is_none());
        assert!(parse_hotkey("Ctrl+Alt+").is_none());
    }

    #[test]
    fn the_win_modifier_reaches_register_hot_key() {
        let (mods, _) = parse_hotkey("Win+F1").expect("a Win chord");
        assert!(mods.contains(MOD_WIN));
    }

    #[test]
    fn alt_shift_alone_is_refused_but_usable_with_a_third_modifier() {
// Alt+Shift alone is the layout switch: it registers fine and then never fires
        assert!(parse_hotkey("Alt+Shift+R").is_some());
        assert!(!chord_is_usable("Alt+Shift+R"));
        assert!(!chord_is_usable("Shift+Alt+D"));
        assert!(chord_is_usable("Ctrl+Alt+Shift+R"));
        assert!(chord_is_usable("Win+Alt+Shift+R"));
        assert!(chord_is_usable("Ctrl+Shift+D"));
        assert!(chord_is_usable("Alt+R"));
        assert!(chord_is_usable("Ctrl+Shift+S"));
        assert!(!chord_is_usable("Ctrl+Enter"));
        assert!(!chord_is_usable(""));
    }

    #[test]
    fn key_names_map_to_their_virtual_keys() {
        assert_eq!(key_code("A"), Some('A' as u32));
        assert_eq!(key_code("a"), Some('A' as u32));
        assert_eq!(key_code("0"), Some('0' as u32));
        assert_eq!(key_code("7"), Some('7' as u32));
// F1 is 0x70 and the run is unbroken to F24
        assert_eq!(key_code("F1"), Some(0x70));
        assert_eq!(key_code("F24"), Some(0x87));
        assert_eq!(key_code("F25"), None);
        assert_eq!(key_code("F0"), None);
        assert_eq!(key_code("Space"), Some(0x20));
        assert_eq!(key_code("PageDown"), Some(0x22));
        assert_eq!(key_code("PageUp"), Some(0x21));
        assert_eq!(key_code("Nonsense"), None);
    }
}

#[cfg(test)]
mod monitor_tests {
    use super::{monitor_pref_key, number_in_name};

    #[test]
    fn the_number_comes_off_the_device_name() {
        assert_eq!(number_in_name(Some("\\\\.\\DISPLAY1")), Some(1));
        assert_eq!(number_in_name(Some("\\\\.\\DISPLAY12")), Some(12));
        assert_eq!(number_in_name(Some("\\\\.\\DISPLAY")), None);
        assert_eq!(number_in_name(Some("")), None);
        assert_eq!(number_in_name(None), None);
    }

    #[test]
    fn only_monitor_prefs_carry_a_key() {
        assert_eq!(monitor_pref_key("monitor:\\\\.\\DISPLAY2"), Some("\\\\.\\DISPLAY2"));
        assert_eq!(monitor_pref_key("monitor:0x0"), Some("0x0"));
        assert_eq!(monitor_pref_key("primary"), None);
        assert_eq!(monitor_pref_key("cursor"), None);
        assert_eq!(monitor_pref_key("monitor:"), None);
    }
}

fn panel_size() -> (f64, f64) {
    let w = PANEL_DRAG_W.load(Ordering::Relaxed);
    let h = PANEL_DRAG_H.load(Ordering::Relaxed);
    if w == 0 || h == 0 {
        (PANEL_W, PANEL_H)
    } else {
        (w as f64, h as f64)
    }
}

/// Temporary by design: nothing is written to settings, so a restart never keeps the size
pub fn set_panel(app: &AppHandle, pref: &str, anchor: f64, size: Option<(f64, f64)>) {
    match size {
        Some((w, h)) => {
            let w = w.clamp(PANEL_MIN_W, 3840.0);
            let h = h.clamp(PANEL_MIN_H, 2160.0);
            PANEL_DRAG_W.store(w.round() as u32, Ordering::Relaxed);
            PANEL_DRAG_H.store(h.round() as u32, Ordering::Relaxed);
            crate::log::line(format!("island panel {w:.0}x{h:.0} (from a drag)"));
        }
        None => {
            PANEL_DRAG_W.store(0, Ordering::Relaxed);
            PANEL_DRAG_H.store(0, Ordering::Relaxed);
            crate::log::line("island panel back to 720x320".to_string());
        }
    }
    apply_geometry(app, pref, anchor);
}

/// Moves only; re-asserting size and topmost per mouse move makes the drag stutter
pub fn set_anchor(app: &AppHandle, pref: &str, anchor: f64) {
    let Some(win) = window(app) else { return };
    let Some(m) = target_monitor(app, pref) else { return };
    let scale = m.scale_factor();
    let mp = *m.position();
    let ms = *m.size();
    let pw = (panel_size().0 * scale).round().max(1.0) as u32;
    let _ = win.set_position(PhysicalPosition::new(anchored_x(mp, ms.width, pw, anchor), mp.y));
}

pub fn apply_geometry(app: &AppHandle, pref: &str, anchor: f64) {
    let Some(win) = window(app) else { return };
    let Some(m) = target_monitor(app, pref) else { return };

    let scale = m.scale_factor();
    let mp = *m.position();
    let ms = *m.size();

// A drag can ask for more than the display has; the display wins
    let (want_w, want_h) = panel_size();
    let room_w = ms.width as f64 / scale;
    let room_h = ms.height as f64 / scale;
    let pw = (want_w.min(room_w) * scale).round().max(1.0) as u32;
    let ph = (want_h.min(room_h) * scale).round().max(1.0) as u32;
    let x = anchored_x(mp, ms.width, pw, anchor);
    let y = mp.y;

    let _ = win.set_size(PhysicalSize::new(pw, ph));
    let _ = win.set_position(PhysicalPosition::new(x, y));
// Crossing to another display rescales the window, so set the physical size again
    let _ = win.set_size(PhysicalSize::new(pw, ph));
    let _ = win.set_always_on_top(true);
}

fn hwnd_of(win: &WebviewWindow) -> Option<HWND> {
    let raw = win.hwnd().ok()?.0 as isize;
    if raw == 0 {
        return None;
    }
    Some(HWND(raw as *mut _))
}

/// NOACTIVATE stops clicks stealing focus; TOOLWINDOW keeps the island out of Alt-Tab
pub fn make_non_activating(win: &WebviewWindow) {
    let Some(hwnd) = hwnd_of(win) else { return };
    unsafe {
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let want = ex | WS_EX_NOACTIVATE.0 as isize | WS_EX_TOOLWINDOW.0 as isize;
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, want);
    }
}

pub fn set_activating(win: &WebviewWindow, activating: bool) {
    let Some(hwnd) = hwnd_of(win) else { return };
    unsafe {
        let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
        let want = if activating {
            ex & !(WS_EX_NOACTIVATE.0 as isize)
        } else {
            ex | WS_EX_NOACTIVATE.0 as isize
        };
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, want);
    }
}

/// Tuple used to notice display changes; any difference means re-place the island
fn current_screen_key(app: &AppHandle) -> Option<(i32, i32, u32, u32, u64)> {
    let m = island_monitor(app)?;
    let p = m.position();
    let size = m.size();
    Some((p.x, p.y, size.width, size.height, m.scale_factor().to_bits()))
}

/// Emits cursor positions and owns click-through; never parks, just slows down
pub fn spawn_cursor_poll(app: AppHandle, gate: Arc<PollGate>) {
    std::thread::spawn(move || {
        let mut was_down = false;
// Kept across ticks so a display change while hidden is caught when it comes back
        let mut last_screen: Option<(i32, i32, u32, u32, u64)> = None;
        let mut last = (f64::MIN, f64::MIN);
        let mut near = true;
        let mut ticks: u32 = 0;
        let mut drag_probe: u32 = 0;
        let mut island_mon: Option<Monitor> = None;
        let mut screen_full = false;
// Game mode read on the same slow pass; off means the wake band always works
        let mut game_mode = true;
        let mut wake_band = true;
        loop {
            let idle = !gate.is_active() || gate.collapsed.load(Ordering::Relaxed);
// Fullscreen app on our display and the island down: just wait for it to end
            let wait = if idle {
                if screen_full {
                    POLL_MS_FULLSCREEN
                } else {
                    POLL_HZ_IDLE
                }
            } else if near {
                POLL_HZ_ACTIVE
            } else {
                POLL_HZ_NEARBY
            };
            // A kick from the page lands here at once: the hit test must not wait out an idle tick
            gate.park(Duration::from_millis(wait));
            ticks = ticks.wrapping_add(1);

// Monitors get rearranged and rescaled; re-check about twice a second
            let check_every = if idle { 8 } else { 30 };
            if ticks % check_every == 0 {
                if let Some(win) = window(&app) {
                    keep_on_its_own_page(&win);
                }
                let now = current_screen_key(&app);
                if now.is_some() && now != last_screen {
                    let first = last_screen.is_none();
                    last_screen = now;
                    if !first {
                        crate::log::line("display layout changed — repositioning".to_string());
                        let _ = app.emit_to(WINDOW_LABEL, "screen-changed", ());
                    }
                }
            }

            if ticks % check_every == 0 {
                island_mon = island_monitor(&app);
                game_mode = game_mode_on(&app);
                wake_band = wake_band_on(&app);
            }
// A game on another monitor is not our problem; the wake band there still works
            let now_full = game_mode
                && island_mon
                    .as_ref()
                    .map(foreground_fullscreen)
                    .unwrap_or(false);
            if now_full != screen_full {
                screen_full = now_full;
                gate.forget_ignore_state();
                crate::log::line(format!(
                    "display  fullscreen app on the island's screen: {}",
                    if screen_full { "yes — wake band off" } else { "no — wake band back" }
                ));
                let _ = app.emit_to(
                    WINDOW_LABEL,
                    "fullscreen",
                    FullscreenPayload { on: screen_full },
                );
            }

            let Some(win) = window(&app) else { continue };
            let Ok(origin) = win.outer_position() else { continue };
            let scale = win.scale_factor().unwrap_or(1.0);
            let Some((cx, cy)) = cursor_physical() else { continue };
            let x = (cx - origin.x as f64) / scale;
            let y = (cy - origin.y as f64) / scale;
            let size = match win.inner_size() {
                Ok(s) => (s.width as f64 / scale, s.height as f64 / scale),
                Err(_) => (PANEL_W, PANEL_H),
            };

// Takes the mouse only over the island shape; when hidden it is the top wake band
            let r = *gate.rect.lock().unwrap();
            let on_island = r.w > 0.0
                && x >= r.x - HIT_MARGIN
                && x <= r.x + r.w + HIT_MARGIN
                && y >= r.y - HIT_MARGIN
                && y <= r.y + r.h + HIT_MARGIN;

// WS_EX_TRANSPARENT hides the window from WindowFromPoint, so OLE sees no target
            let down = left_button_down();
            if down && !was_down {
                let handle = app.clone();
                let _ = app.run_on_main_thread(move || own_file_drops(&handle));
                // Picking from the Win+V clipboard panel is pasting into Oczi, not a click
                // somewhere else — the panel belongs to the input host, so it holds the card
                let panel = input_panel_at(cx.round() as i32, cy.round() as i32);
                if !on_island && !idle && !panel {
                    let _ = app.emit_to(WINDOW_LABEL, "click-outside", ());
                }
            }
            was_down = down;

// A held button anywhere counts as near: that is a drag looking for us
            near = down
                || (x >= r.x - NEAR_PX
                    && x <= r.x + r.w + NEAR_PX
                    && y >= r.y - NEAR_PX
                    && y <= r.y + r.h + NEAR_PX);

            let dragging = down && x >= 0.0 && x <= size.0 && y >= 0.0 && y <= size.1;

// In fullscreen only the island's own shape takes the mouse, never the band above it
            let accept = if screen_full {
                !idle && on_island
            } else if idle && !wake_band {
                false
            } else {
                on_island || dragging
            };

// Re-assert while held: WebView2 recreates its widget and brings its own drop target back
            if down {
                drag_probe = drag_probe.wrapping_add(1);
                if drag_probe % 4 == 0 {
                    let handle = app.clone();
                    let _ = app.run_on_main_thread(move || own_file_drops(&handle));
                }
            } else {
                drag_probe = 0;
            }

// Must run before the cursor-moved shortcut, or a parked cursor never flips the flag
            if gate.ignoring.load(Ordering::Relaxed) == accept {
                gate.ignoring.store(!accept, Ordering::Relaxed);
                let _ = win.set_ignore_cursor_events(!accept);
            }

// Page stays asleep during a fullscreen app while the island is down
            if screen_full && idle {
                continue;
            }

            if (x - last.0).abs() < 1.0 && (y - last.1).abs() < 1.0 {
                continue;
            }
            last = (x, y);

            let _ = win.emit("cursor", CursorPayload { x, y });
        }
    });
}

/// Which of the three global chords a change applies to.
#[derive(Clone, Copy)]
pub enum HotkeySlot {
    Summon,
    Snip,
    Pin,
}

impl HotkeySlot {
    fn id(self) -> i32 {
        match self {
            HotkeySlot::Summon => HOTKEY_ID,
            HotkeySlot::Snip => HOTKEY_SNIP_ID,
            HotkeySlot::Pin => HOTKEY_PIN_ID,
        }
    }

    fn label(self) -> &'static str {
        match self {
            HotkeySlot::Summon => "summon",
            HotkeySlot::Snip => "screenshot",
            HotkeySlot::Pin => "pin",
        }
    }
}

// Registers one chord under its own id, replacing whatever that id held before.
unsafe fn apply_hotkey(slot: HotkeySlot, chord: &str, current: &mut [Option<String>; 3]) {
    use windows::Win32::UI::Input::KeyboardAndMouse::{RegisterHotKey, UnregisterHotKey};

    const SUMMON: usize = 0;
    const SNIP: usize = 1;
    const PIN: usize = 2;
    let idx = match slot {
        HotkeySlot::Summon => SUMMON,
        HotkeySlot::Snip => SNIP,
        HotkeySlot::Pin => PIN,
    };
    if current[idx].as_deref() == Some(chord) {
        return;
    }
    if current[idx].is_some() {
        let _ = UnregisterHotKey(None, slot.id());
    }
    let registered = parse_hotkey(chord)
        .map(|(mods, vk)| RegisterHotKey(None, slot.id(), mods, vk).is_ok())
        .unwrap_or(false);
    current[idx] = Some(chord.to_string());
    // Three outcomes, and they need telling apart: a chord we cannot read at all, one we
    // read but Windows already owns, and one that is only taken by the layout switch.
    let outcome = if registered {
        if parse_hotkey(chord).is_some() && !chord_is_usable(chord) {
            "ready, but Alt+Shift is the layout switch — presses will not reach us"
        } else {
            "ready"
        }
    } else if parse_hotkey(chord).is_none() {
        "unusable — unknown key name"
    } else {
        "taken by another app"
    };
    crate::log::line(format!("hotkey {}: {chord} {outcome}", slot.label()));
}

/// RegisterHotKey needs its own PeekMessage loop on this thread.
pub fn spawn_hotkey(
    app: AppHandle,
    summon: String,
    snip: String,
    pin: String,
) {
    use windows::Win32::UI::WindowsAndMessaging::{PeekMessageW, MSG, PM_REMOVE, WM_HOTKEY};

    let (tx, rx) = std::sync::mpsc::channel::<(HotkeySlot, String)>();
    HOTKEY_TX.get_or_init(|| std::sync::Mutex::new(Some(tx)));

    std::thread::spawn(move || unsafe {
        let mut current: [Option<String>; 3] = [None, None, None];
        apply_hotkey(HotkeySlot::Summon, &summon, &mut current);
        apply_hotkey(HotkeySlot::Snip, &snip, &mut current);
        apply_hotkey(HotkeySlot::Pin, &pin, &mut current);

        let mut msg = MSG::default();
        loop {
            while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
                if msg.message != WM_HOTKEY {
                    continue;
                }
                match msg.wParam.0 as i32 {
                    HOTKEY_SNIP_ID => {
                        let _ = app.emit_to(WINDOW_LABEL, "hotkey-snip", ());
                    }
                    HOTKEY_PIN_ID => {
                        let _ = app.emit_to(WINDOW_LABEL, "hotkey-pin", ());
                    }
                    HOTKEY_ID => {
                        let _ = app.emit_to(WINDOW_LABEL, "hotkey", ());
                    }
                    _ => {}
                }
            }
            match rx.try_recv() {
                Ok((slot, chord)) => apply_hotkey(slot, &chord, &mut current),
                Err(std::sync::mpsc::TryRecvError::Disconnected) => break,
                Err(_) => {}
            }
            std::thread::sleep(Duration::from_millis(40));
        }
    });
}

/// Parsing cannot tell whether a chord reaches us, see below.
///
/// Alt+Shift registers but Windows eats it, so it is refused.
pub fn chord_is_usable(hotkey: &str) -> bool {
    use windows::Win32::UI::Input::KeyboardAndMouse::{MOD_ALT, MOD_NOREPEAT, MOD_SHIFT};
    // MOD_NOREPEAT is ORed in by parse_hotkey, so it has to come back out before the
    // modifiers can be compared with the pair the layout switcher owns.
    const LAYOUT_SWITCH: u32 = MOD_ALT.0 | MOD_SHIFT.0;
    match parse_hotkey(hotkey) {
        Some((mods, _)) => (mods.0 & !MOD_NOREPEAT.0) != LAYOUT_SWITCH,
        None => false,
    }
}

/// "Alt+R" → the RegisterHotKey modifiers and virtual key. The settings
/// window's recorder writes exactly these names; anything else is refused, so a
/// hand-edited settings.json falls back to the default.
///
/// Ctrl+Alt is AltGr on a Polish layout, allowed but costly.
pub fn parse_hotkey(hotkey: &str) -> Option<(HOT_KEY_MODIFIERS, u32)> {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN,
    };
    let mut mods = MOD_NOREPEAT;
    let mut key: Option<u32> = None;
    let mut has_mod = false;
    for part in hotkey.split('+') {
        let name = part.trim();
        if name.is_empty() {
            return None;
        }
        match name {
            "Ctrl" | "Control" => {
                mods |= MOD_CONTROL;
                has_mod = true;
            }
            "Alt" => {
                mods |= MOD_ALT;
                has_mod = true;
            }
            "Shift" => {
                mods |= MOD_SHIFT;
                has_mod = true;
            }
            "Win" => {
                mods |= MOD_WIN;
                has_mod = true;
            }
            _ => {
                if key.is_some() {
                    return None;
                }
                key = Some(key_code(name)?);
            }
        }
    }
    if !has_mod {
        return None;
    }
    Some((mods, key?))
}

/// Key name to Windows virtual-key code; the recorder emits exactly these names
fn key_code(name: &str) -> Option<u32> {
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        VK_BACK, VK_DELETE, VK_DOWN, VK_END, VK_HOME, VK_INSERT, VK_LEFT, VK_NEXT, VK_PRIOR,
        VK_RIGHT, VK_SPACE, VK_UP,
    };
    let upper = name.to_ascii_uppercase();
// Letters and digits are their own virtual-key codes
    if upper.len() == 1 {
        let c = upper.as_bytes()[0];
        if c.is_ascii_alphanumeric() {
            return Some(c as u32);
        }
    }
// F1 is 0x70 and the function keys run to F24 without a gap
    if let Some(n) = upper.strip_prefix('F').and_then(|n| n.parse::<u32>().ok()) {
        if (1..=24).contains(&n) {
            return Some(0x70 + n - 1);
        }
    }
    match upper.as_str() {
        "SPACE" => Some(VK_SPACE.0 as u32),
        "LEFT" => Some(VK_LEFT.0 as u32),
        "RIGHT" => Some(VK_RIGHT.0 as u32),
        "UP" => Some(VK_UP.0 as u32),
        "DOWN" => Some(VK_DOWN.0 as u32),
        "HOME" => Some(VK_HOME.0 as u32),
        "END" => Some(VK_END.0 as u32),
        "PAGEUP" | "PGUP" => Some(VK_PRIOR.0 as u32),
        "PAGEDOWN" | "PGDN" => Some(VK_NEXT.0 as u32),
        "INSERT" => Some(VK_INSERT.0 as u32),
        "DELETE" => Some(VK_DELETE.0 as u32),
        "BACKSPACE" => Some(VK_BACK.0 as u32),
        _ => None,
    }
}

// Called from save_settings so a new chord applies at once
pub fn update_hotkey(slot: HotkeySlot, hotkey: &str) {
    if let Some(tx) = HOTKEY_TX.get() {
        let tx = tx.lock().unwrap();
        if let Some(tx) = tx.as_ref() {
            let _ = tx.send((slot, hotkey.to_string()));
        }
    }
}

static HOTKEY_TX: std::sync::OnceLock<
    std::sync::Mutex<Option<std::sync::mpsc::Sender<(HotkeySlot, String)>>>,
> = std::sync::OnceLock::new();
