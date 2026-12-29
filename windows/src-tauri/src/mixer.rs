// audio mixer: what plays on which output, and moving an app to another one
//
// The routing half is the interface Windows' own Volume mixer uses, which has no public
// documentation: Windows.Media.Internal.AudioPolicyConfig, reachable through
// RoGetActivationFactory. Its IID changed once (Win10 vs 21H2+), the vtable layout is the
// same: IUnknown, IInspectable, 19 methods we never call, then
// SetPersistedDefaultAudioEndpoint (slot 25), GetPersistedDefaultAudioEndpoint (26),
// ClearAllPersistedApplicationDefaultEndpoints (27). Everything else here — listing
// outputs, sessions, per-app volume and mute — is documented WASAPI.

use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::{Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use windows::core::{GUID, HRESULT, HSTRING, Interface, PCWSTR, PWSTR};
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Foundation::{CloseHandle, HWND, PROPERTYKEY};
use windows::Win32::Graphics::Gdi::{
    CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDC, ReleaseDC, SelectObject,
    BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS, HGDIOBJ,
};
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{
    eConsole, eMultimedia, eRender, AudioSessionStateActive, AudioSessionStateExpired,
    IAudioSessionControl2, IAudioSessionManager2, IMMDevice, IMMDeviceEnumerator,
    ISimpleAudioVolume, DEVICE_STATE_ACTIVE, MMDeviceEnumerator,
};
use windows::Win32::System::Com::StructuredStorage::{PropVariantClear, PROPVARIANT};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED, STGM_READ,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::System::Variant::VT_LPWSTR;
use windows::Win32::System::WinRT::RoGetActivationFactory;
use windows::Win32::UI::Shell::ExtractIconExW;
use windows::Win32::UI::WindowsAndMessaging::{DestroyIcon, DrawIconEx, DI_NORMAL, HICON};

use crate::log;

/// The render interface GUID the policy service wants inside a device id
const RENDER_INTERFACE: &str = "#{e6327cad-dcec-4949-ae8a-991e976a79d2}";
/// eRender, as the policy calls take it
const FLOW_RENDER: i32 = 0;

// ── the policy interface ──────────────────────────────────────────────────────

/// The factory's vtable, as Windows lays it out: 3 IUnknown slots, 3 IInspectable, 19
/// methods that belong to other callers, then Set / Get / ClearAll.
#[repr(C)]
pub struct PolicyVtable {
    query_interface: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    get_iids: unsafe extern "system" fn(*mut c_void, *mut u32, *mut *mut GUID) -> HRESULT,
    get_runtime_class_name: unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> HRESULT,
    get_trust_level: unsafe extern "system" fn(*mut c_void, *mut i32) -> HRESULT,
    stubs: [unsafe extern "system" fn(*mut c_void) -> HRESULT; 19],
    set_persisted: unsafe extern "system" fn(*mut c_void, u32, i32, i32, *mut c_void) -> HRESULT,
    get_persisted: unsafe extern "system" fn(*mut c_void, u32, i32, i32, *mut *mut c_void) -> HRESULT,
    clear_all: unsafe extern "system" fn(*mut c_void) -> HRESULT,
}

windows_core::define_interface!(IAudioPolicyConfigFactory, PolicyVtable, 0xab3d4648_e242_459f_b02f_541c70306324);

fn policy() -> Option<IAudioPolicyConfigFactory> {
    let class = HSTRING::from("Windows.Media.Internal.AudioPolicyConfig");
    unsafe { RoGetActivationFactory::<IAudioPolicyConfigFactory>(&class).ok() }
}

fn hstring_ptr(value: &HSTRING) -> *mut c_void {
    // HSTRING is repr(transparent) over one pointer, which is what the ABI wants
    unsafe { std::mem::transmute_copy(value) }
}

/// Moves a process to `device`, "" puts it back on the system default. Every role is set
/// because a voice chat asks for eCommunications while a player asks for eMultimedia.
fn policy_set(pid: u32, device: &str) -> bool {
    let Some(factory) = policy() else { return false };
    let raw = windows_core::Interface::as_raw(&factory);
    let table = unsafe { &**(raw as *const *const PolicyVtable) };
    let owned = (!device.is_empty()).then(|| HSTRING::from(pack_device_id(device)));
    let ptr = owned.as_ref().map(hstring_ptr).unwrap_or(std::ptr::null_mut());
    let mut ok = true;
    for role in [eMultimedia.0, eConsole.0, 2] {
        let hr = unsafe { (table.set_persisted)(raw, pid, FLOW_RENDER, role, ptr) };
        if hr.0 < 0 {
            log::line(format!("mixer: route pid {pid} failed 0x{:08X}", hr.0));
            ok = false;
        }
    }
    ok
}

/// Where Windows will send this process next, "" when it follows the default
fn policy_get(pid: u32) -> String {
    let Some(factory) = policy() else { return String::new() };
    let raw = windows_core::Interface::as_raw(&factory);
    let table = unsafe { &**(raw as *const *const PolicyVtable) };
    let mut out: *mut c_void = std::ptr::null_mut();
    let hr = unsafe { (table.get_persisted)(raw, pid, FLOW_RENDER, eMultimedia.0, &mut out) };
    if hr.0 < 0 || out.is_null() {
        return String::new();
    }
    let owned: HSTRING = unsafe { std::mem::transmute_copy(&out) };
    unpack_device_id(&owned.to_string_lossy())
}

// ── the system default output ─────────────────────────────────────────────────

/// Which output Windows sends new sound to is the same undocumented corner: the
/// CPolicyConfigClient class the sound settings app uses. Its vtable puts
/// SetDefaultEndpoint at index 13; the ten getters and setters before it (mix format,
/// device format, processing period, share mode, property value) are never called.
const CLSID_POLICY_CONFIG: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);

#[repr(C)]
pub struct PolicyConfigVtable {
    query_interface: unsafe extern "system" fn(*mut c_void, *const GUID, *mut *mut c_void) -> HRESULT,
    add_ref: unsafe extern "system" fn(*mut c_void) -> u32,
    release: unsafe extern "system" fn(*mut c_void) -> u32,
    stubs: [unsafe extern "system" fn(*mut c_void) -> HRESULT; 10],
    set_default_endpoint: unsafe extern "system" fn(*mut c_void, PCWSTR, i32) -> HRESULT,
    set_endpoint_visibility: unsafe extern "system" fn(*mut c_void, PCWSTR, i32) -> HRESULT,
}

windows_core::define_interface!(IPolicyConfig, PolicyConfigVtable, 0xf8679f50_850a_41cf_9c72_430f290290c8);

/// Makes `id` the output Windows plays to by default, for every role — the same click as
/// "Use as default" in the sound settings. The id is the short WASAPI form: the policy
/// interface refuses the packed `\\?\SWD#MMDEVAPI#…` path per-app routing takes
pub fn set_default_device(id: String) -> Result<(), String> {
    com_up();
    let short = HSTRING::from(id.trim());
    let config: IPolicyConfig = unsafe { CoCreateInstance(&CLSID_POLICY_CONFIG, None, CLSCTX_ALL) }
        .map_err(|err| err.message())?;
    let raw = windows_core::Interface::as_raw(&config);
    let table = unsafe { &**(raw as *const *const PolicyConfigVtable) };
    let mut ok = false;
    for role in [eConsole.0, eMultimedia.0, 2] {
        let hr = unsafe { (table.set_default_endpoint)(raw, PCWSTR(short.as_ptr()), role) };
        if hr.0 < 0 {
            log::line(format!("mixer: default {id} role {role} failed 0x{:08X}", hr.0));
        } else {
            ok = true;
        }
    }
    if ok {
        log::line(format!("mixer: default output -> {id}"));
        Ok(())
    } else {
        Err("windows refused the change".to_string())
    }
}

// ── pure helpers ──────────────────────────────────────────────────────────────

/// The policy speaks in full device interface paths; WASAPI hands out the short id
fn pack_device_id(short: &str) -> String {
    format!("\\\\?\\SWD#MMDEVAPI#{short}{RENDER_INTERFACE}")
}

/// A persisted endpoint comes back as a full path; the app compares short ids
fn unpack_device_id(full: &str) -> String {
    let mut id = full;
    if let Some(rest) = id.strip_prefix("\\\\?\\SWD#MMDEVAPI#") {
        id = rest;
    }
    if let Some(rest) = id.strip_suffix(RENDER_INTERFACE) {
        id = rest;
    }
    id.to_string()
}

/// Where dropping an app on `device` sends it: the default card clears the override, so
/// the app follows the system default again instead of sticking to today's device
#[cfg(test)]
fn drop_target(device: &DeviceSnap) -> String {
    if device.is_default {
        String::new()
    } else {
        device.id.clone()
    }
}

/// Default output first, then the order the user dragged; outputs it never saw stay last
fn order_devices(devices: Vec<DeviceSnap>, saved: &[String]) -> Vec<DeviceSnap> {
    let (defaults, mut rest): (Vec<DeviceSnap>, Vec<DeviceSnap>) =
        devices.into_iter().partition(|d| d.is_default);
    let mut ordered: Vec<DeviceSnap> = Vec::with_capacity(rest.len());
    for id in saved {
        if let Some(idx) = rest.iter().position(|d| &d.id == id) {
            ordered.push(rest.remove(idx));
        }
    }
    ordered.extend(rest);
    let mut out = defaults;
    out.extend(ordered);
    out
}

// ── the user's own output order ───────────────────────────────────────────────

#[derive(Serialize, Deserialize, Default)]
struct SavedOrder {
    #[serde(default)]
    order: Vec<String>,
}

fn order_path() -> std::path::PathBuf {
    crate::settings::config_dir().join("mixer.json")
}

fn saved_order() -> Vec<String> {
    std::fs::read(order_path())
        .ok()
        .and_then(|bytes| serde_json::from_slice::<SavedOrder>(&bytes).ok())
        .map(|saved| saved.order)
        .unwrap_or_default()
}

/// Persists the outputs the user put where; the default output always stays first
pub fn save_order(ids: Vec<String>) -> Result<(), String> {
    let dir = crate::settings::config_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let json = serde_json::to_vec_pretty(&SavedOrder { order: ids }).map_err(|e| e.to_string())?;
    std::fs::write(order_path(), json).map_err(|e| e.to_string())
}

// ── app icons ─────────────────────────────────────────────────────────────────

/// Extracting an icon is tens of milliseconds, so each program pays it once
static ICONS: OnceLock<Mutex<HashMap<String, Option<String>>>> = OnceLock::new();

/// The full path of a running process, for the icon and the program's name
fn exe_path(pid: u32) -> String {
    let Ok(process) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }) else {
        return String::new();
    };
    let mut buf = vec![0u16; 1024];
    let mut size = buf.len() as u32;
    let ok = unsafe {
        QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut size)
    }
    .is_ok();
    let _ = unsafe { CloseHandle(process) };
    if ok {
        String::from_utf16_lossy(&buf[..size as usize])
    } else {
        String::new()
    }
}

/// The program's icon, drawn by Windows into a 32-pixel DIB and encoded as PNG
fn icon_data_url(path: &str) -> Option<String> {
    if path.is_empty() {
        return None;
    }
    let cache = ICONS.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(map) = cache.lock() {
        if let Some(hit) = map.get(path) {
            return hit.clone();
        }
    }
    let drawn = render_icon(path);
    if let Ok(mut map) = cache.lock() {
        map.insert(path.to_string(), drawn.clone());
    }
    drawn
}

fn render_icon(path: &str) -> Option<String> {
    let wide = crate::registry::wide(path);
    let size = 32i32;
    unsafe {
        let mut large = HICON::default();
        let got = ExtractIconExW(PCWSTR(wide.as_ptr()), 0, Some(&mut large), None, 1);
        if got == 0 || large.0.is_null() {
            return None;
        }
        let screen = GetDC(Some(HWND::default()));
        let mem = CreateCompatibleDC(Some(screen));
        let info = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: size,
                // top-down rows, the order the pixels are read back in
                biHeight: -size,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bits: *mut c_void = std::ptr::null_mut();
        let bitmap = CreateDIBSection(Some(mem), &info, DIB_RGB_COLORS, &mut bits, None, 0).ok();
        let Some(bitmap) = bitmap else {
            let _ = DeleteDC(mem);
            let _ = ReleaseDC(Some(HWND::default()), screen);
            let _ = DestroyIcon(large);
            return None;
        };
        let old = SelectObject(mem, HGDIOBJ(bitmap.0));
        let drew = DrawIconEx(mem, 0, 0, large, size, size, 0, None, DI_NORMAL).is_ok();
        let _ = SelectObject(mem, old);
        let mut rgba = vec![0u8; (size * size * 4) as usize];
        if drew && !bits.is_null() {
            let src = std::slice::from_raw_parts(bits as *const u8, rgba.len());
            for (dst, px) in rgba.chunks_exact_mut(4).zip(src.chunks_exact(4)) {
                // the DIB is BGRA with premultiplied alpha; PNG wants straight RGBA
                let a = px[3];
                let straight = |c: u8| -> u8 {
                    if a == 0 || a == 255 {
                        c
                    } else {
                        (((c as u32) * 255 + (a as u32) / 2) / (a as u32)).min(255) as u8
                    }
                };
                dst[0] = straight(px[2]);
                dst[1] = straight(px[1]);
                dst[2] = straight(px[0]);
                dst[3] = a;
            }
        }
        let _ = DeleteObject(HGDIOBJ(bitmap.0));
        let _ = DeleteDC(mem);
        let _ = ReleaseDC(Some(HWND::default()), screen);
        let _ = DestroyIcon(large);
        if !drew {
            return None;
        }
        let png = crate::snip::encode_png(size as u32, size as u32, &rgba).ok()?;
        Some(format!("data:image/png;base64,{}", base64(&png)))
    }
}

/// Enough base64 for a 32-pixel icon, so no crate is pulled in for it
fn base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity((bytes.len() + 2) / 3 * 4);
    for chunk in bytes.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        out.push(TABLE[(b[0] >> 2) as usize] as char);
        out.push(TABLE[(((b[0] & 0x03) << 4) | (b[1] >> 4)) as usize] as char);
        out.push(if chunk.len() > 1 { TABLE[(((b[1] & 0x0f) << 2) | (b[2] >> 6)) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { TABLE[(b[2] & 0x3f) as usize] as char } else { '=' });
    }
    out
}

// ── what crosses to the window ────────────────────────────────────────────────

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct MixerDevice {
    pub id: String,
    pub name: String,
    pub is_default: bool,
    pub volume: u8,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct MixerApp {
    pub pid: u32,
    pub exe: String,
    pub name: String,
    pub volume: u8,
    pub muted: bool,
    pub playing: bool,
    /// Where the app's active session is right now
    pub device_id: String,
    /// The persisted override Windows keeps for it, "" when it follows the default
    pub routed_to: String,
    /// The program's own icon as a PNG data URL, "" when Windows gave none
    pub icon: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MixerSnapshot {
    pub can_route: bool,
    pub devices: Vec<MixerDevice>,
    pub apps: Vec<MixerApp>,
    pub error: Option<String>,
}

struct DeviceSnap {
    id: String,
    name: String,
    is_default: bool,
    volume: u8,
}

// ── WASAPI side ───────────────────────────────────────────────────────────────

fn com_up() {
    // already-STA threads return an error here, which is fine
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
}

fn enumerator() -> Option<IMMDeviceEnumerator> {
    unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok() }
}

/// A device's display name out of its property store
fn device_name(device: &IMMDevice) -> String {
    let Ok(store) = (unsafe { device.OpenPropertyStore(STGM_READ) }) else { return String::new() };
    let Ok(mut prop) = (unsafe { store.GetValue(&PKEY_Device_FriendlyName as *const PROPERTYKEY) }) else {
        return String::new();
    };
    let text = unsafe {
        if prop.Anonymous.Anonymous.vt == VT_LPWSTR {
            prop.Anonymous.Anonymous.Anonymous.pwszVal.to_string().unwrap_or_default()
        } else {
            String::new()
        }
    };
    // the store owns that string: clear it the way it was allocated, never by hand
    let _ = unsafe { PropVariantClear(&mut prop as *mut PROPVARIANT) };
    text
}

/// Executables by process id, read once per snapshot
/// The key that makes two processes one app: the executable path, lowercased.
/// Chromium browsers play sound from a helper process of the same exe (`--type=utility
/// --utility-sub-type=audio...`), so a row per process would show Edge twice.
fn app_key(pid: u32) -> String {
    let path = exe_path(pid).to_lowercase();
    if path.is_empty() {
        format!("pid:{pid}")
    } else {
        path
    }
}

struct ProcInfo {
    name: String,
    parent: u32,
}

/// Every live process with its file name and parent, read once per pass
fn process_table() -> HashMap<u32, ProcInfo> {
    let mut map = HashMap::new();
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return map };
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        if Process32FirstW(snapshot, &mut entry).is_ok() {
            loop {
                let len = entry.szExeFile.iter().position(|&c| c == 0).unwrap_or(entry.szExeFile.len());
                let name = String::from_utf16_lossy(&entry.szExeFile[..len]);
                map.insert(
                    entry.th32ProcessID,
                    ProcInfo { name, parent: entry.th32ParentProcessID },
                );
                if Process32NextW(snapshot, &mut entry).is_err() {
                    break;
                }
            }
        }
    }
    map
}

/// The program a process belongs to. WebView2 (which Oczi itself uses, and Windows
/// Search, Widgets and friends) runs its audio in `msedgewebview2.exe` helpers under the
/// host app, so climb to the first process that is not WebView2 itself.
fn host_pid(pid: u32, table: &HashMap<u32, ProcInfo>) -> u32 {
    let mut cur = pid;
    for _ in 0..8 {
        let Some(p) = table.get(&cur) else { break };
        if !p.name.eq_ignore_ascii_case("msedgewebview2.exe") {
            break;
        }
        if p.parent == 0 || p.parent == cur {
            break;
        }
        cur = p.parent;
    }
    cur
}

/// Whether `pid` is a live process in the snapshot; a session whose owner is gone is a leftover
fn owner_alive(pid: u32, table: &HashMap<u32, ProcInfo>) -> bool {
    pid != 0 && table.contains_key(&pid)
}

/// Every live process that plays for the same program as `pid`: the same executable, or
/// a WebView2 helper sitting under the same host
fn app_pids(pid: u32, table: &HashMap<u32, ProcInfo>) -> Vec<u32> {
    let home = host_pid(pid, table);
    let key = app_key(home);
    let mut out = vec![pid];
    if home != pid {
        out.push(home);
    }
    for other in table.keys().copied() {
        if out.contains(&other) {
            continue;
        }
        if host_pid(other, table) == home || app_key(other) == key {
            out.push(other);
        }
    }
    out
}

/// Sessions of one endpoint, summed up per process
struct SessionInfo {
    pid: u32,
    active: bool,
    volume: f32,
    muted: bool,
}

fn endpoint_sessions(device: &IMMDevice) -> Vec<SessionInfo> {
    let mut out = Vec::new();
    let Ok(manager): Result<IAudioSessionManager2, _> = (unsafe { device.Activate(CLSCTX_ALL, None) }) else {
        return out;
    };
    let Ok(sessions) = (unsafe { manager.GetSessionEnumerator() }) else { return out };
    let count = unsafe { sessions.GetCount() }.unwrap_or(0);
    for i in 0..count {
        let Ok(control) = (unsafe { sessions.GetSession(i) }) else { continue };
        let state = unsafe { control.GetState() }.unwrap_or(AudioSessionStateExpired);
        if state == AudioSessionStateExpired {
            continue;
        }
        let Ok(control2) = control.cast::<IAudioSessionControl2>() else { continue };
        let pid = unsafe { control2.GetProcessId() }.unwrap_or(0);
        // the system sounds session belongs to no app and has no row of its own
        if pid == 0 {
            continue;
        }
        let (volume, muted) = match control.cast::<ISimpleAudioVolume>() {
            Ok(volume_ctl) => (
                unsafe { volume_ctl.GetMasterVolume() }.unwrap_or(1.0),
                unsafe { volume_ctl.GetMute() }.map(|m| m.as_bool()).unwrap_or(false),
            ),
            Err(_) => (1.0, false),
        };
        out.push(SessionInfo {
            pid,
            active: state == AudioSessionStateActive,
            volume,
            muted,
        });
    }
    out
}

/// The output's own slider, the number the Windows volume flyout shows
fn endpoint_level(device: &IMMDevice) -> f32 {
    let Ok(volume): Result<IAudioEndpointVolume, _> = (unsafe { device.Activate(CLSCTX_ALL, None) }) else {
        return 1.0;
    };
    unsafe { volume.GetMasterVolumeLevelScalar() }.unwrap_or(1.0)
}

/// Sets an output's own loudness, found by its endpoint id
pub fn set_device_volume(id: String, percent: f32) -> bool {
    com_up();
    let Some(enumerator) = enumerator() else { return false };
    let Ok(collection) = (unsafe { enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) }) else {
        return false;
    };
    let count = unsafe { collection.GetCount() }.unwrap_or(0);
    for i in 0..count {
        let Ok(device) = (unsafe { collection.Item(i) }) else { continue };
        let Ok(id_ptr) = (unsafe { device.GetId() }) else { continue };
        if unsafe { id_ptr.to_string() }.unwrap_or_default() != id {
            continue;
        }
        let Ok(volume): Result<IAudioEndpointVolume, _> = (unsafe { device.Activate(CLSCTX_ALL, None) }) else {
            return false;
        };
        let level = (percent / 100.0).clamp(0.0, 1.0);
        return unsafe { volume.SetMasterVolumeLevelScalar(level, std::ptr::null()) }.is_ok();
    }
    false
}

/// One pass over every active render endpoint: outputs, and their sessions grouped by app
pub fn snapshot() -> MixerSnapshot {
    com_up();
    let Some(enumerator) = enumerator() else {
        return MixerSnapshot {
            can_route: false,
            devices: Vec::new(),
            apps: Vec::new(),
            error: Some("no audio enumerator".to_string()),
        };
    };
    let default_id = unsafe { enumerator.GetDefaultAudioEndpoint(eRender, eConsole) }
        .ok()
        .and_then(|d| unsafe { d.GetId() }.ok())
        .map(|id| unsafe { id.to_string() }.unwrap_or_default())
        .unwrap_or_default();

    let mut devices: Vec<DeviceSnap> = Vec::new();
    let mut sessions: Vec<(String, SessionInfo)> = Vec::new();
    let collection = unsafe { enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) };
    if let Ok(collection) = collection {
        let count = unsafe { collection.GetCount() }.unwrap_or(0);
        for i in 0..count {
            let Ok(device) = (unsafe { collection.Item(i) }) else { continue };
            let Ok(id_ptr) = (unsafe { device.GetId() }) else { continue };
            let id = unsafe { id_ptr.to_string() }.unwrap_or_default();
            let raw_name = device_name(&device);
            let name = if raw_name.trim().is_empty() { device_label(&id, i) } else { raw_name.trim().to_string() };
            let is_default = id == default_id;
            let volume = (endpoint_level(&device).clamp(0.0, 1.0) * 100.0).round() as u8;
            for session in endpoint_sessions(&device) {
                sessions.push((id.clone(), session));
            }
            devices.push(DeviceSnap { id, name, is_default, volume });
        }
    }

    let table = process_table();
    let own = std::process::id();
    let names: HashMap<u32, String> = table.iter().map(|(k, v)| (*k, v.name.clone())).collect();
    // per app (one executable, WebView2 helpers counted under their host): where it plays
    // (an active session wins over a leftover inactive one), its loudness, and every
    // process id it plays through
    struct Acc {
        pid: u32,
        pids: Vec<u32>,
        device: Option<String>,
        active: bool,
        volume: f32,
        muted: bool,
    }
    let mut acc: HashMap<String, Acc> = HashMap::new();
    for (device_id, session) in &sessions {
        let host = host_pid(session.pid, &table);
        // A process that exited (or was killed) can leave an idle session on its last
        // output, still reporting its old pid. There is no name or icon to show for it,
        // so the row reads as that output's own name with a "?" avatar — skip it.
        if !owner_alive(host, &table) {
            continue;
        }
        // Oczi's own sounds (the blips) are not an app the user moves around
        if host == own || table.get(&host).map(|p| p.name.eq_ignore_ascii_case("oczi.exe")).unwrap_or(false) {
            continue;
        }
        let entry = acc.entry(app_key(host)).or_insert(Acc {
            pid: host,
            pids: Vec::new(),
            device: None,
            active: false,
            volume: session.volume,
            muted: session.muted,
        });
        for p in [session.pid, host] {
            if !entry.pids.contains(&p) {
                entry.pids.push(p);
            }
        }
        if session.active || !entry.active {
            if session.active {
                entry.pid = host;
            }
            entry.device = Some(device_id.clone());
            entry.volume = session.volume;
            entry.muted = session.muted;
            entry.active = session.active || entry.active;
        }
    }

    let mut apps: Vec<MixerApp> = acc
        .into_values()
        .filter_map(|info| {
            let pid = info.pid;
            let exe = names.get(&pid).cloned().unwrap_or_default();
            let device_id = info.device.unwrap_or_default();
            // an app without a row-name is a leftover the user cannot act on
            if device_id.is_empty() && exe.is_empty() {
                return None;
            }
            let icon = icon_data_url(&exe_path(pid)).unwrap_or_default();
            // the persisted override may sit on any of its processes
            let routed_to = info
                .pids
                .iter()
                .map(|p| policy_get(*p))
                .find(|r| !r.is_empty())
                .unwrap_or_default();
            Some(MixerApp {
                pid,
                name: crate::media::player_name(&exe),
                exe,
                volume: (info.volume.clamp(0.0, 1.0) * 100.0).round() as u8,
                muted: info.muted,
                playing: info.active,
                device_id,
                routed_to,
                icon,
            })
        })
        .collect();
    apps.sort_by(|a, b| {
        b.playing
            .cmp(&a.playing)
            .then(a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then(a.pid.cmp(&b.pid))
    });

    let devices = order_devices(devices, &saved_order());

    MixerSnapshot {
        can_route: policy().is_some(),
        devices: devices
            .into_iter()
            .map(|d| MixerDevice { id: d.id, name: d.name, is_default: d.is_default, volume: d.volume })
            .collect(),
        apps,
        error: None,
    }
}

/// Some endpoints come with an empty friendly name; a numbered placeholder still reads
fn device_label(id: &str, index: u32) -> String {
    let tail = id.rsplit('}').nth(1).unwrap_or("").trim_start_matches('{');
    if tail.is_empty() {
        format!("Output {}", index + 1)
    } else {
        format!("Output {tail}")
    }
}

/// Every session of the app behind `pid`, whichever output it sits on
fn app_sessions(pid: u32) -> Vec<ISimpleAudioVolume> {
    let Some(enumerator) = enumerator() else { return Vec::new() };
    let Ok(collection) = (unsafe { enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) }) else {
        return Vec::new();
    };
    let count = unsafe { collection.GetCount() }.unwrap_or(0);
    let table = process_table();
    let home = host_pid(pid, &table);
    let key = app_key(home);
    let mut out = Vec::new();
    for i in 0..count {
        let Ok(device) = (unsafe { collection.Item(i) }) else { continue };
        let Ok(manager): Result<IAudioSessionManager2, _> = (unsafe { device.Activate(CLSCTX_ALL, None) }) else {
            continue;
        };
        let Ok(sessions) = (unsafe { manager.GetSessionEnumerator() }) else { continue };
        let n = unsafe { sessions.GetCount() }.unwrap_or(0);
        for j in 0..n {
            let Ok(control) = (unsafe { sessions.GetSession(j) }) else { continue };
            let Ok(control2) = control.cast::<IAudioSessionControl2>() else { continue };
            let spid = unsafe { control2.GetProcessId() }.unwrap_or(0);
            let spid_home = host_pid(spid, &table);
            if spid != home && spid_home != home && app_key(spid_home) != key && app_key(spid) != key {
                continue;
            }
            if let Ok(volume_ctl) = control.cast::<ISimpleAudioVolume>() {
                out.push(volume_ctl);
            }
        }
    }
    out
}

/// Level an app is set to, 0–100, `None` when it has no session right now
pub fn read_volume(pid: u32) -> Option<u8> {
    com_up();
    let sessions = app_sessions(pid);
    let level = unsafe { sessions.first()?.GetMasterVolume() }.ok()?;
    Some((level.clamp(0.0, 1.0) * 100.0).round() as u8)
}

/// The app process a now-playing session belongs to, matched by exe name or by the
/// friendly name both sides derive from it; a playing app wins over an idle one
pub fn pid_for_player(aumid: &str) -> Option<u32> {
    if aumid.is_empty() {
        return None;
    }
    com_up();
    let enumerator = enumerator()?;
    let collection = unsafe { enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) }.ok()?;
    let count = unsafe { collection.GetCount() }.unwrap_or(0);
    let table = process_table();
    let want_exe = aumid.rsplit(['\\', '/']).next().unwrap_or(aumid).to_lowercase();
    let want_name = crate::media::player_name(aumid).to_lowercase();
    let mut best: Option<(u32, bool)> = None;
    for i in 0..count {
        let Ok(device) = (unsafe { collection.Item(i) }) else { continue };
        for session in endpoint_sessions(&device) {
            let home = host_pid(session.pid, &table);
            let Some(info) = table.get(&home) else { continue };
            let exe = info.name.to_lowercase();
            let name = crate::media::player_name(&info.name).to_lowercase();
            let same = exe == want_exe || name == want_name;
            if !same {
                continue;
            }
            let better = match best {
                Some((_, true)) => false,
                Some((_, false)) | None => session.active,
            };
            if better || best.is_none() {
                best = Some((home, session.active || best.map(|(_, a)| a).unwrap_or(false)));
            }
        }
    }
    best.map(|(pid, _)| pid)
}

/// Runs `f` on every live session of `pid`, whatever output it sits on
fn with_volume(pid: u32, apply: impl Fn(&ISimpleAudioVolume)) -> bool {
    let sessions = app_sessions(pid);
    for volume in &sessions {
        apply(volume);
    }
    !sessions.is_empty()
}

/// Moves an app to an output, "" puts it back on the system default
pub fn route(pid: u32, device: String) -> Result<(), String> {
    com_up();
    if pid == 0 {
        return Err("no process".to_string());
    }
    let group = app_pids(pid, &process_table());
    let mut ok = false;
    for p in &group {
        ok = policy_set(*p, &device) || ok;
    }
    if ok {
        log::line(format!(
            "mixer: pid {pid} ({} processes) -> {}",
            group.len(),
            if device.is_empty() { "default".to_string() } else { device }
        ));
        Ok(())
    } else {
        Err("windows refused the change".to_string())
    }
}

/// Per-app loudness, the same number the Windows Volume mixer shows
pub fn set_volume(pid: u32, percent: f32) {
    com_up();
    let level = (percent / 100.0).clamp(0.0, 1.0);
    with_volume(pid, |volume| {
        let _ = unsafe { volume.SetMasterVolume(level, std::ptr::null()) };
    });
}

pub fn set_mute(pid: u32, muted: bool) {
    com_up();
    with_volume(pid, |volume| {
        let _ = unsafe { volume.SetMute(muted, std::ptr::null()) };
    });
}

/// The mixer as text, for `oczi.exe --mixer`
pub fn describe() -> String {
    let snap = snapshot();
    let mut out = String::new();
    out.push_str(&format!("can route: {}\n", snap.can_route));
    if let Some(err) = &snap.error {
        out.push_str(&format!("error: {err}\n"));
    }
    out.push_str("outputs:\n");
    for device in &snap.devices {
        out.push_str(&format!(
            "  {}  {}  vol={}%{}\n",
            device.id,
            device.name,
            device.volume,
            if device.is_default { "  [default]" } else { "" }
        ));
    }
    out.push_str("apps:\n");
    for app in &snap.apps {
        out.push_str(&format!(
            "  {:>6}  {:<10} device={}  routed={}  vol={}%{}  {}  icon={}\n",
            app.pid,
            app.name,
            app.device_id,
            if app.routed_to.is_empty() { "default" } else { &app.routed_to },
            app.volume,
            if app.muted { " muted" } else { "" },
            if app.playing { "playing" } else { "idle" },
            if app.icon.is_empty() { 0 } else { app.icon.len() },
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{drop_target, order_devices, pack_device_id, unpack_device_id, DeviceSnap};

    fn device(id: &str, is_default: bool) -> DeviceSnap {
        DeviceSnap { id: id.into(), name: id.into(), is_default, volume: 100 }
    }

    #[test]
    fn the_device_id_round_trips() {
        let short = "{0.0.0.00000000}.{1c8a3657-10b4-40d0-a05c-7decd0ae6b96}";
        let full = pack_device_id(short);
        assert!(full.starts_with("\\\\?\\SWD#MMDEVAPI#"));
        assert!(full.contains("#{e6327cad-dcec-4949-ae8a-991e976a79d2}"));
        assert_eq!(unpack_device_id(&full), short);
        // already short stays short
        assert_eq!(unpack_device_id(short), short);
        assert_eq!(unpack_device_id(""), "");
    }

    #[test]
    fn the_base64_pads_the_tail() {
        assert_eq!(super::base64(b"Man"), "TWFu");
        assert_eq!(super::base64(b"Ma"), "TWE=");
        assert_eq!(super::base64(b"M"), "TQ==");
        assert_eq!(super::base64(b""), "");
    }

    #[test]
    fn the_default_card_clears_the_override() {
        let default = DeviceSnap { id: "{default}".into(), name: "Speakers".into(), is_default: true, volume: 100 };
        let headset = DeviceSnap { id: "{headset}".into(), name: "Headphones".into(), is_default: false, volume: 100 };
        assert_eq!(drop_target(&default), "");
        assert_eq!(drop_target(&headset), "{headset}");
    }

    #[test]
    fn a_session_whose_process_is_gone_is_not_a_row() {
        let mut table = std::collections::HashMap::new();
        table.insert(1240u32, super::ProcInfo { name: "steam.exe".into(), parent: 4 });
        assert!(super::owner_alive(1240, &table));
        assert!(!super::owner_alive(9999, &table));
        assert!(!super::owner_alive(0, &table));
    }

    #[test]
    fn the_saved_order_keeps_the_default_first() {
        let list = vec![
            device("a", false),
            device("def", true),
            device("b", false),
            device("c", false),
        ];
        // the user put c second and a last; anything unknown trails in Windows' order
        let saved = vec!["c".to_string(), "a".to_string(), "gone".to_string(), "c".to_string()];
        let ids: Vec<String> = order_devices(list, &saved).into_iter().map(|d| d.id).collect();
        assert_eq!(ids, vec!["def", "c", "a", "b"]);
        // a default that no longer is default follows the saved order like any other
        let list = vec![device("b", false), device("a", false)];
        let ids: Vec<String> = order_devices(list, &["b".to_string()]).into_iter().map(|d| d.id).collect();
        assert_eq!(ids, vec!["b", "a"]);
    }
}
