// this PC read straight from Windows, no key, no request, nothing leaves the machine

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use serde_json::{json, Value};
use windows::core::{PCWSTR, PCSTR};
use windows::Win32::Foundation::{CloseHandle, FILETIME, FARPROC, HMODULE};
use windows::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoInitializeSecurity, CoSetProxyBlanket, CLSCTX_INPROC_SERVER,
    COINIT_MULTITHREADED, EOAC_NONE, RPC_C_AUTHN_LEVEL_CALL, RPC_C_AUTHN_LEVEL_DEFAULT,
    RPC_C_IMP_LEVEL_IMPERSONATE,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::Performance::{
    PdhAddEnglishCounterW, PdhCloseQuery, PdhCollectQueryData, PdhGetFormattedCounterArrayW,
    PdhOpenQueryW, PDH_FMT_COUNTERVALUE_ITEM_W, PDH_FMT_DOUBLE, PDH_HCOUNTER, PDH_HQUERY, PDH_MORE_DATA,
    PDH_CSTATUS_NEW_DATA, PDH_CSTATUS_VALID_DATA,
};
use windows::Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS};
use windows::Win32::System::ProcessStatus::{K32GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows::Win32::System::SystemInformation::{
    GetSystemInfo, GetTickCount64, GlobalMemoryStatusEx, MEMORYSTATUSEX, SYSTEM_INFO,
};
use windows::Win32::System::Threading::{GetSystemTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION};
use windows::Win32::System::Variant::{
    VariantClear, VARIANT, VT_BSTR, VT_I2, VT_I4, VT_R8, VT_UI1, VT_UI2, VT_UI4,
};
use windows::Win32::System::Wmi::{
    IEnumWbemClassObject, IWbemClassObject, IWbemLocator, IWbemServices, WBEM_FLAG_FORWARD_ONLY,
    WBEM_FLAG_RETURN_IMMEDIATELY, WBEM_INFINITE,
};

/// `GetDriveTypeW` for a fixed disk, spelled out since Win32 names it only in C headers
const DRIVE_FIXED: u32 = 3;

/// Running totals the previous sample ended on, load is the difference between two calls
static LAST_CPU: Mutex<Option<(u64, u64)>> = Mutex::new(None);

fn ticks(t: FILETIME) -> u64 {
    ((t.dwHighDateTime as u64) << 32) | t.dwLowDateTime as u64
}

/// 0 to 100 since the last sample, `None` on the very first one
fn cpu_percent() -> Option<f64> {
    let mut idle = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }.ok()?;

    // kernel time already contains idle, so the total is kernel + user
    let total = ticks(kernel) + ticks(user);
    let idle = ticks(idle);

    let mut last = LAST_CPU.lock().unwrap();
    let percent = match *last {
        Some((prev_idle, prev_total)) if total > prev_total => {
            let busy = (total - prev_total).saturating_sub(idle.saturating_sub(prev_idle));
            100.0 * busy as f64 / (total - prev_total) as f64
        }
        _ => f64::NAN,
    };
    *last = Some((idle, total));
    percent.is_finite().then(|| percent.clamp(0.0, 100.0))
}

/// (total, used) physical memory in bytes
fn memory() -> Option<(u64, u64)> {
    let mut status = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    unsafe { GlobalMemoryStatusEx(&mut status) }.ok()?;
    Some((status.ullTotalPhys, status.ullTotalPhys.saturating_sub(status.ullAvailPhys)))
}

/// Every fixed disk with its free room, removable and network drives are skipped
fn disks() -> Vec<Value> {
    let mut out = Vec::new();
    let mask = unsafe { GetLogicalDrives() };
    for i in 0..26u32 {
        if mask & (1 << i) == 0 {
            continue;
        }
        let letter = (b'A' + i as u8) as char;
        let wide: Vec<u16> = format!("{letter}:\\")
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let path = PCWSTR(wide.as_ptr());
        if unsafe { GetDriveTypeW(path) } != DRIVE_FIXED {
            continue;
        }
        let (mut free, mut total) = (0u64, 0u64);
        if unsafe { GetDiskFreeSpaceExW(path, None, Some(&mut total), Some(&mut free)) }.is_err() {
            continue;
        }
        if total == 0 {
            continue;
        }
        out.push(json!({
            "mount": format!("{letter}:"),
            "freeBytes": free,
            "totalBytes": total,
            "usedPercent": 100.0 * (total - free) as f64 / total as f64,
        }));
    }
    out
}

/// (percent, on mains), both `None` without a battery, which Windows reports as 255
fn battery() -> (Option<u8>, Option<bool>) {
    let mut status = SYSTEM_POWER_STATUS::default();
    if unsafe { GetSystemPowerStatus(&mut status) }.is_err() {
        return (None, None);
    }
    let percent = (status.BatteryLifePercent != 255).then_some(status.BatteryLifePercent);
    let plugged = match status.ACLineStatus {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    };
    (percent, plugged)
}

// ── GPU load and the two temperatures Windows will part with ──────────────────

/// The GPU Engine query kept between polls: the counter is a rate, so one query
/// collected every few seconds gives the load since the last read. Raw handles
/// travel as numbers because they do not carry Rust's thread rules.
static GPU_QUERY: Mutex<Option<(usize, usize)>> = Mutex::new(None);

/// The busiest engine of the busiest adapter: (adapter, engine type) sums every
/// process driving that engine, and the highest of those sums is the load.
fn engine_key(instance: &str) -> String {
    let luid = instance
        .find("luid_")
        .and_then(|start| {
            let rest = &instance[start..];
            rest.find("_phys_").map(|end| &rest[..end])
        })
        .unwrap_or("");
    let kind = instance
        .find("engtype_")
        .map(|start| &instance[start + "engtype_".len()..])
        .unwrap_or(instance);
    format!("{luid}|{kind}")
}

fn gpu_handles() -> Option<(PDH_HQUERY, PDH_HCOUNTER, bool)> {
    let mut guard = GPU_QUERY.lock().unwrap();
    if let Some((query, counter)) = *guard {
        return Some((
            PDH_HQUERY(query as *mut _),
            PDH_HCOUNTER(counter as *mut _),
            false,
        ));
    }
    unsafe {
        let mut query = PDH_HQUERY::default();
        if PdhOpenQueryW(PCWSTR::null(), 0, &mut query) != 0 {
            return None;
        }
        let path: Vec<u16> = "\\GPU Engine(*)\\Utilization Percentage\0"
            .encode_utf16()
            .collect();
        let mut counter = PDH_HCOUNTER::default();
        if PdhAddEnglishCounterW(query, PCWSTR(path.as_ptr()), 0, &mut counter) != 0 {
            PdhCloseQuery(query);
            return None;
        }
        *guard = Some((query.0 as usize, counter.0 as usize));
        Some((query, counter, true))
    }
}

/// Whether the GPU Engine query opened, i.e. this machine reports GPU load at all
fn gpu_supported() -> bool {
    GPU_QUERY.lock().unwrap().is_some()
}

/// 0 to 100 since the previous sample, `None` where Windows has no GPU Engine counters
fn gpu_percent() -> Option<f64> {
    let (query, counter, fresh) = gpu_handles()?;
    unsafe {
        // A rate counter has no value from one collection: open it, wait a moment, read
        if fresh {
            let _ = PdhCollectQueryData(query);
            std::thread::sleep(std::time::Duration::from_millis(120));
        }
        if PdhCollectQueryData(query) != 0 {
            return None;
        }
        let (mut size, mut count) = (0u32, 0u32);
        let probe = PdhGetFormattedCounterArrayW(counter, PDH_FMT_DOUBLE, &mut size, &mut count, None);
        if probe != PDH_MORE_DATA || size == 0 {
            return None;
        }
        // u64 words keep the item array aligned like the C struct expects
        let mut buffer = vec![0u64; (size as usize).div_ceil(8)];
        let status = PdhGetFormattedCounterArrayW(
            counter,
            PDH_FMT_DOUBLE,
            &mut size,
            &mut count,
            Some(buffer.as_mut_ptr() as *mut PDH_FMT_COUNTERVALUE_ITEM_W),
        );
        if status != 0 || count == 0 {
            return None;
        }
        let items = std::slice::from_raw_parts(
            buffer.as_ptr() as *const PDH_FMT_COUNTERVALUE_ITEM_W,
            count as usize,
        );
        let mut engines: HashMap<String, f64> = HashMap::new();
        for item in items {
            let cstatus = item.FmtValue.CStatus;
            if cstatus != PDH_CSTATUS_VALID_DATA && cstatus != PDH_CSTATUS_NEW_DATA {
                continue;
            }
            let value = item.FmtValue.Anonymous.doubleValue;
            if !value.is_finite() || value <= 0.0 {
                continue;
            }
            let Ok(name) = item.szName.to_string() else { continue };
            *engines.entry(engine_key(&name)).or_insert(0.0) += value;
        }
        engines
            .values()
            .copied()
            .fold(None, |acc: Option<f64>, v| Some(acc.map_or(v, |a| a.max(v))))
            .map(|v| v.clamp(0.0, 100.0))
    }
}

/// NUMA-friendly wrappers around the three NVML calls needed for a GPU temperature
struct NvmlTemp {
    temperature: unsafe extern "system" fn(usize, i32, *mut u32) -> i32,
    device: usize,
}
unsafe impl Send for NvmlTemp {}
unsafe impl Sync for NvmlTemp {}

static NVML: OnceLock<Option<NvmlTemp>> = OnceLock::new();

fn nvml_symbol(module: HMODULE, name: &str) -> FARPROC {
    let cname = format!("{name}\0");
    unsafe { GetProcAddress(module, PCSTR(cname.as_ptr())) }
}

fn nvml_init() -> Option<NvmlTemp> {
    unsafe {
        let wide: Vec<u16> = "nvml.dll\0".encode_utf16().collect();
        let module = LoadLibraryW(PCWSTR(wide.as_ptr())).ok()?;
        let init: unsafe extern "system" fn() -> i32 =
            std::mem::transmute(nvml_symbol(module, "nvmlInit_v2")?);
        if init() != 0 {
            return None;
        }
        let handle_fn: unsafe extern "system" fn(u32, *mut usize) -> i32 =
            std::mem::transmute(nvml_symbol(module, "nvmlDeviceGetHandleByIndex_v2")?);
        let mut device = 0usize;
        if handle_fn(0, &mut device) != 0 || device == 0 {
            return None;
        }
        let temperature: unsafe extern "system" fn(usize, i32, *mut u32) -> i32 =
            std::mem::transmute(nvml_symbol(module, "nvmlDeviceGetTemperature")?);
        Some(NvmlTemp { temperature, device })
    }
}

/// GPU temperature in Celsius through the NVIDIA driver, `None` without one
fn gpu_temp() -> Option<f64> {
    let nvml = NVML.get_or_init(|| nvml_init()).as_ref()?;
    let mut celsius = 0u32;
    // sensor 0 is NVML_TEMPERATURE_GPU
    if unsafe { (nvml.temperature)(nvml.device, 0, &mut celsius) } != 0 {
        return None;
    }
    (celsius < 130).then_some(celsius as f64)
}

/// COM for the WMI call, taken once per thread and kept for the life of the
/// process: a full uninitialize drops the security settings WMI was opened with
/// and every later query comes back empty.
fn enter_com() {
    use std::cell::Cell;
    thread_local! { static INITIALISED: Cell<bool> = const { Cell::new(false) }; }
    INITIALISED.with(|done| {
        if !done.get() {
            if unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) }.is_ok() {
                done.set(true);
            }
        }
    });
}

static WMI_SECURITY: OnceLock<()> = OnceLock::new();

const RPC_C_AUTHN_WINNT: u32 = 10;
const RPC_C_AUTHZ_NONE: u32 = 0;

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// A VARIANT from WMI read as a number, whichever integer or string it came back as
fn variant_number(value: &VARIANT) -> Option<f64> {
    let inner = unsafe { &value.Anonymous.Anonymous };
    unsafe {
        match inner.vt {
            VT_UI4 => Some(inner.Anonymous.ulVal as f64),
            VT_I4 => Some(inner.Anonymous.lVal as f64),
            VT_UI2 => Some(inner.Anonymous.uiVal as f64),
            VT_I2 => Some(inner.Anonymous.iVal as f64),
            VT_UI1 => Some(inner.Anonymous.bVal as f64),
            VT_R8 => Some(inner.Anonymous.dblVal),
            VT_BSTR => inner.Anonymous.bstrVal.to_string().trim().parse().ok(),
            _ => None,
        }
    }
}

/// CPU thermal zone in Celsius from Windows' thermal-zone performance class.
/// The plain ACPI zone needs an administrator, this one is readable without.
fn cpu_temp() -> Option<f64> {
    enter_com();
    WMI_SECURITY.get_or_init(|| {
        // Already set by another part of the process: the error means nothing was changed
        let _ = unsafe {
            CoInitializeSecurity(
                None,
                -1,
                None,
                None,
                RPC_C_AUTHN_LEVEL_DEFAULT,
                RPC_C_IMP_LEVEL_IMPERSONATE,
                None,
                EOAC_NONE,
                None,
            )
        };
    });
    unsafe {
        // {4590F811-1D3A-11D0-891F-00AA004B2E24} CLSID_WbemLocator
        let locator: IWbemLocator = CoCreateInstance(
            &windows::core::GUID::from_u128(0x4590f811_1d3a_11d0_891f_00aa004b2e24),
            None,
            CLSCTX_INPROC_SERVER,
        )
        .ok()?;
        let empty = || windows::core::BSTR::from("");
        let services: IWbemServices = locator
            .ConnectServer(
                &windows::core::BSTR::from("ROOT\\CIMV2"),
                &empty(),
                &empty(),
                &empty(),
                0,
                &empty(),
                None,
            )
            .ok()?;
        // The process may already have its own COM security (WebView2 sets it), so
        // the WMI proxy is told who we are at call level right here.
        let _ = CoSetProxyBlanket(
            &services,
            RPC_C_AUTHN_WINNT,
            RPC_C_AUTHZ_NONE,
            None,
            RPC_C_AUTHN_LEVEL_CALL,
            RPC_C_IMP_LEVEL_IMPERSONATE,
            None,
            EOAC_NONE,
        );
        let enumerator: IEnumWbemClassObject = services
            .ExecQuery(
                &windows::core::BSTR::from("WQL"),
                &windows::core::BSTR::from(
                    "SELECT Temperature FROM Win32_PerfFormattedData_Counters_ThermalZoneInformation",
                ),
                WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
                None,
            )
            .ok()?;
        let name = wide("Temperature");
        let mut warmest: Option<f64> = None;
        loop {
            let mut batch: [Option<IWbemClassObject>; 4] = [None, None, None, None];
            let mut got = 0u32;
            let hr = enumerator.Next(WBEM_INFINITE, &mut batch, &mut got);
            for slot in batch.iter_mut().take(got as usize) {
                let Some(object) = slot.take() else { continue };
                let mut value = VARIANT::default();
                if object
                    .Get(PCWSTR(name.as_ptr()), 0, &mut value, None, None)
                    .is_ok()
                {
                    if let Some(kelvin) = variant_number(&value) {
                        let celsius = kelvin - 273.15;
                        if (1.0..120.0).contains(&celsius) {
                            warmest = Some(warmest.map_or(celsius, |w: f64| w.max(celsius)));
                        }
                    }
                    let _ = VariantClear(&mut value);
                }
            }
            if hr.is_err() || got < batch.len() as u32 {
                break;
            }
        }
        warmest
    }
}

const IGNORED: &[&str] = &[
    // the shell and its hosts
    "explorer",
    "shellexperiencehost",
    "startmenuexperiencehost",
    "applicationframehost",
    "runtimebroker",
    "systemsettings",
    "lockapp",
    "searchhost",
    "searchapp",
    "searchindexer",
    "textinputhost",
    "widgetservice",
    "widgets",
    "sihost",
    "ctfmon",
    "dllhost",
    "conhost",
    "taskhostw",
    "backgroundtaskhost",
    "phoneexperiencehost",
    "crossdeviceresourcetask",
    // Windows services, session hosts and update machinery
    "svchost",
    "services",
    "lsass",
    "smss",
    "csrss",
    "wininit",
    "winlogon",
    "fontdrvhost",
    "lsaiso",
    "wmiprvse",
    "spoolsv",
    "sppsvc",
    "audiodg",
    "dwm",
    "system",
    "registry",
    "memory compression",
    "secure system",
    "mousocoreworker",
    "usoclient",
    "tiworker",
    "trustedinstaller",
    // Defender, near the top on most machines and not there by choice
    "msmpeng",
    "nissrv",
    "smartscreen",
    // NVIDIA driver helpers, present on most machines and never closed on purpose
    "nvcontainer",
    "nvdisplay.container",
    "nvidia app",
    "nvbackend",
    "nvsphelper64",
    "nvcplui",
    "nvtelemetrycontainer",
    "nvprofileupdater64",
    "nvsmartmaxapp",
    // a browser's WebView2 helpers
    "msedgewebview2",
];

fn top_processes() -> Vec<Value> {
    let snapshot = match unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) } {
        Ok(handle) => handle,
        Err(_) => return Vec::new(),
    };

    let mut entry = PROCESSENTRY32W {
        dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut totals: HashMap<String, u64> = HashMap::new();

    if unsafe { Process32FirstW(snapshot, &mut entry) }.is_ok() {
        loop {
            let end = entry
                .szExeFile
                .iter()
                .position(|c| *c == 0)
                .unwrap_or(entry.szExeFile.len());
            let name = String::from_utf16_lossy(&entry.szExeFile[..end]);
            let bare = name.trim_end_matches(".exe").to_ascii_lowercase();
            if !name.is_empty() && !IGNORED.contains(&bare.as_str()) {
                if let Ok(process) =
                    unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, entry.th32ProcessID) }
                {
                    let mut counters = PROCESS_MEMORY_COUNTERS {
                        cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
                        ..Default::default()
                    };
                    if unsafe { K32GetProcessMemoryInfo(process, &mut counters, counters.cb) }.as_bool() {
                        *totals.entry(name).or_insert(0) += counters.WorkingSetSize as u64;
                    }
                    let _ = unsafe { CloseHandle(process) };
                }
            }
            if unsafe { Process32NextW(snapshot, &mut entry) }.is_err() {
                break;
            }
        }
    }
    let _ = unsafe { CloseHandle(snapshot) };

    let mut rows: Vec<(String, u64)> = totals.into_iter().filter(|(_, bytes)| *bytes > 0).collect();
    // name breaks ties, a five second redraw would otherwise shuffle the order
    rows.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    rows.truncate(3);
    rows.into_iter()
        .map(|(name, bytes)| {
            json!({
                "name": name.trim_end_matches(".exe"),
                "bytes": bytes,
            })
        })
        .collect()
}

/// Fixed drive count and the letters of the nearly full ones, for the health scan
pub(crate) fn disk_health() -> (usize, Vec<String>) {
    let all = disks();
    let low = all
        .iter()
        .filter(|d| d.get("usedPercent").and_then(Value::as_f64).unwrap_or(0.0) >= 90.0)
        .filter_map(|d| d.get("mount").and_then(Value::as_str).map(str::to_string))
        .collect();
    (all.len(), low)
}

/// One sample of the machine, the card's data blob
pub fn sample() -> Value {
    let mut info = SYSTEM_INFO::default();
    unsafe { GetSystemInfo(&mut info) };

    let (total_mem, used_mem) = memory().unwrap_or((0, 0));
    let (battery_percent, plugged) = battery();

    let gpu_percent = gpu_percent();
    json!({
        "cpu": cpu_percent(),
        "cpuTempC": cpu_temp(),
        "gpuSupported": gpu_supported(),
        "gpuPercent": gpu_percent,
        "gpuTempC": gpu_temp(),
        "cores": info.dwNumberOfProcessors,
        "memTotalBytes": total_mem,
        "memUsedBytes": used_mem,
        "memPercent": if total_mem > 0 {
            100.0 * used_mem as f64 / total_mem as f64
        } else {
            0.0
        },
        "disks": disks(),
        "procs": top_processes(),
        "battery": battery_percent,
        "plugged": plugged,
        "uptimeSecs": unsafe { GetTickCount64() } / 1000,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_engine_instance_groups_by_adapter_and_kind() {
        let a = engine_key("pid_992_luid_0x00000000_0x0000e404_phys_0_eng_0_engtype_3d");
        let b = engine_key("pid_2012_luid_0x00000000_0x0000e404_phys_0_eng_0_engtype_3d");
        let c = engine_key("pid_992_luid_0x00000000_0x0000e404_phys_0_eng_6_engtype_video codec");
        let other_adapter = engine_key("pid_4_luid_0x00000000_0x0000fee8_phys_0_eng_0_engtype_3d");
        assert_eq!(a, b);
        assert_ne!(a, c);
        assert_ne!(a, other_adapter);
        assert_eq!(c, "luid_0x00000000_0x0000e404|video codec");
    }

    #[test]
    #[ignore = "reads the live machine, run with --ignored --nocapture to see the numbers"]
    fn live_probe() {
        let started = std::time::Instant::now();
        let first = sample();
        let first_ms = started.elapsed().as_millis();
        std::thread::sleep(std::time::Duration::from_millis(600));
        let started = std::time::Instant::now();
        let second = sample();
        let second_ms = started.elapsed().as_millis();
        println!("first {first_ms} ms: {first}");
        println!("second {second_ms} ms: {}", json!({
            "cpu": second["cpu"], "cpuTempC": second["cpuTempC"],
            "gpuPercent": second["gpuPercent"], "gpuTempC": second["gpuTempC"],
            "memPercent": second["memPercent"]
        }));
    }
}
