// Health scan: one read-only pass on demand, nothing keeps running after it

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use tauri::Emitter;
use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::{CloseHandle, FILETIME, HANDLE};
use windows::Win32::NetworkManagement::IpHelper::{
    GetBestRoute, IcmpCloseHandle, IcmpCreateFile, IcmpSendEcho, ICMP_ECHO_REPLY, MIB_IPFORWARDROW,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::EventLog::{
    EvtClose, EvtNext, EvtQuery, EvtQueryChannelPath, EvtQueryForwardDirection,
    EvtQueryReverseDirection, EvtQueryTolerateQueryErrors, EvtRender, EvtRenderEventXml, EVT_HANDLE,
};
use windows::Win32::System::SystemInformation::{
    GetSystemInfo, GetTickCount64, GlobalMemoryStatusEx, MEMORYSTATUSEX, SYSTEM_INFO,
};
use windows::Win32::System::Threading::{
    GetCurrentProcess, GetProcessTimes, GetSystemTimes, OpenProcess, QueryFullProcessImageNameW,
    PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};

use windows::Wdk::System::SystemInformation::{
    NtQuerySystemInformation, SystemProcessorPerformanceInformation,
};

use crate::log;

/// Ten samples 250 ms apart: long enough to catch a spike, short enough to feel instant
const BURST_STEP_MS: u64 = 250;
const BURST_STEPS: u32 = 10;
/// 240 steps at 250 ms is one minute
const DEEP_STEPS: u32 = 240;
/// XPath wants milliseconds; a day normally, a week on the deep pass
const EVENT_WINDOW_MS: i64 = 24 * 3_600 * 1_000;
const EVENT_WINDOW_DEEP_MS: i64 = 7 * 24 * 3_600 * 1_000;
/// Only events this recent still cost score, the window above is how far a scan looks
const FRESH_SECS: i64 = 24 * 3_600;
/// Crashes before a program earns a line, one crash is usually a normal exit
const APP_REPEAT: u32 = 3;

/// Processes whose CPU says nothing about health, the island's own window included
const NOISE: &[&str] = &[
    "msedgewebview2",
    "oczi",
    "hermes",
    "audiodg",
    "dwm",
    "csrss",
    "wininit",
    "winlogon",
    "services",
    "lsass",
    "smss",
    "svchost",
    "system",
    "registry",
    "memory compression",
    "secure system",
    "fontdrvhost",
    "runtimebroker",
    "shellexperiencehost",
    "startmenuexperiencehost",
    "searchhost",
    "searchindexer",
    "explorer",
    "conhost",
    "powershell",
    "msmpeng",
    "nissrv",
    "tiworker",
    "trustedinstaller",
    "usoclient",
    "wuauclt",
    "dllhost",
    "taskhostw",
    "backgroundtaskhost",
    "wmiprvse",
];

/// Programs started from a temp or downloads folder, whatever their name
const ODD_PATHS: &[&str] = &["\\appdata\\local\\temp\\", "\\downloads\\", "\\temp\\"];
/// Past this many errors the list stops being the story
const EVENT_CAP: usize = 600;

// ── What a scan produces ──────────────────────────────────────────────────────

/// One finding: kind and subject are tokens the island translates, never sentences
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Finding {
    pub kind: String,
    /// crit, warn or info
    pub severity: String,
    #[serde(default)]
    pub subject: String,
    #[serde(default)]
    pub value: String,
    /// Translated token for what it means, empty when there is nothing honest to add
    #[serde(default)]
    pub cause: String,
    /// True when fix() can act on it, the user still decides
    #[serde(default)]
    pub fixable: bool,
    /// fix() action name and its argument
    #[serde(default)]
    pub action: String,
    #[serde(default)]
    pub arg: String,
}

/// One line of the checklist the window shows beside the findings
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Check {
    pub id: String,
    /// ok, warn, bad or skip, where skip means this part could not be read
    pub state: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    /// 0 to 100, where 100 is a machine with nothing to report
    pub score: u32,
    /// Local seconds plus the same moment as text, the island cannot convert local time
    pub at: i64,
    pub at_text: String,
    /// Milliseconds the scan took, and how many load samples it used
    pub took_ms: u32,
    pub samples: u32,
    pub cpu_avg: f64,
    pub cpu_max: f64,
    pub mem_avg: f64,
    pub mem_max: f64,
    /// Logical processors, so a share can be read against the machine it belongs to
    pub cores: u32,
    /// Busiest process during the burst
    #[serde(default)]
    pub hog: String,
    pub hog_pct: f64,
    pub findings: Vec<Finding>,
    pub checks: Vec<Check>,
    /// Model's reading of a deep scan, empty without a key or when the call failed
    #[serde(default)]
    pub advice: String,
    /// One-second pings during a deep scan, just to see the line is steady
    #[serde(default)]
    pub net: NetWatch,
}

impl Report {
    pub fn crit(&self) -> usize {
        self.findings.iter().filter(|f| f.severity == "crit").count()
    }

    pub fn warn(&self) -> usize {
        self.findings.iter().filter(|f| f.severity == "warn").count()
    }
}

// ── The load burst ────────────────────────────────────────────────────────────

/// What one scan's samples add up to
#[derive(Debug, Clone, Default)]
struct Burst {
    /// Logical processors: one pinned core on sixteen is not a struggling machine
    cores: u32,
    samples: u32,
    cpu_sum: f64,
    cpu_max: f64,
    /// Every CPU reading, so the peak can drop the sample most likely to be our own scan
    cpus: Vec<f64>,
    /// CPU this scan spent on itself, subtracted so the numbers describe the machine
    own_cpu: f64,
    mem_sum: f64,
    mem_max: f64,
    /// Per process CPU summed over the samples, the average is what the card reports
    totals: HashMap<String, f64>,
    hog: Option<(String, f64)>,
    /// Busiest process at the peak sample, an unexplained spike still needs a name
    peak_top: Option<(String, f64)>,
}

fn ticks(t: FILETIME) -> u64 {
    ((t.dwHighDateTime as u64) << 32) | t.dwLowDateTime as u64
}

/// Kernel plus user ticks for this process; callers take the difference between two reads
fn own_cpu_ticks() -> u64 {
    let mut created = FILETIME::default();
    let mut exited = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    let process = unsafe { GetCurrentProcess() };
    if unsafe { GetProcessTimes(process, &mut created, &mut exited, &mut kernel, &mut user) }.is_err() {
        return 0;
    }
    ticks(kernel) + ticks(user)
}

/// 0 to 100 load since the previous call, None on the first one
fn system_cpu(previous: &mut Option<(u64, u64)>) -> Option<f64> {
    let mut idle = FILETIME::default();
    let mut kernel = FILETIME::default();
    let mut user = FILETIME::default();
    unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }.ok()?;
    // Kernel time already includes idle, so the total is kernel + user
    let total = ticks(kernel) + ticks(user);
    let idle = ticks(idle);
    let percent = match *previous {
        Some((prev_idle, prev_total)) if total > prev_total => {
            let busy = (total - prev_total).saturating_sub(idle.saturating_sub(prev_idle));
            100.0 * busy as f64 / (total - prev_total) as f64
        }
        _ => f64::NAN,
    };
    *previous = Some((idle, total));
    percent.is_finite().then(|| percent.clamp(0.0, 100.0))
}

fn memory_percent() -> Option<f64> {
    let mut status = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    unsafe { GlobalMemoryStatusEx(&mut status) }.ok()?;
    (status.ullTotalPhys > 0).then(|| {
        100.0 * status.ullTotalPhys.saturating_sub(status.ullAvailPhys) as f64
            / status.ullTotalPhys as f64
    })
}

fn process_list() -> Vec<(u32, String)> {
    let Ok(snapshot) = (unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) }) else {
        return Vec::new();
    };
    let mut entry = PROCESSENTRY32W {
        dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    let mut out = Vec::new();
    if unsafe { Process32FirstW(snapshot, &mut entry) }.is_ok() {
        loop {
            let end = entry
                .szExeFile
                .iter()
                .position(|c| *c == 0)
                .unwrap_or(entry.szExeFile.len());
            let name = String::from_utf16_lossy(&entry.szExeFile[..end]);
            let bare = name.trim_end_matches(".exe");
            if !bare.is_empty() {
                out.push((entry.th32ProcessID, bare.to_string()));
            }
            if unsafe { Process32NextW(snapshot, &mut entry) }.is_err() {
                break;
            }
        }
    }
    let _ = unsafe { CloseHandle(snapshot) };
    out
}

/// Busiest process since the previous sample, as a share of one core
fn process_cpu(previous: &mut HashMap<u32, u64>, elapsed_secs: f64) -> Vec<(String, f64)> {
    if elapsed_secs <= 0.0 {
        return Vec::new();
    }
    let mut next: HashMap<u32, u64> = HashMap::with_capacity(previous.len());
    let mut per_name: HashMap<String, f64> = HashMap::new();
    for (pid, name) in process_list() {
        let Ok(process) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) })
        else {
            continue;
        };
        let mut created = FILETIME::default();
        let mut exited = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        let ok =
            unsafe { GetProcessTimes(process, &mut created, &mut exited, &mut kernel, &mut user) }
                .is_ok();
        let _ = unsafe { CloseHandle(process) };
        if !ok {
            continue;
        }
        let total = ticks(kernel) + ticks(user);
        next.insert(pid, total);
        let Some(prev) = previous.get(&pid) else {
            // A process that appeared since the last sample has no baseline to subtract
            continue;
        };
        if total <= *prev {
            continue;
        }
        // 10 000 000 ticks is one second on one core
        let pct = (total - prev) as f64 / (elapsed_secs * 10_000_000.0) * 100.0;
        *per_name.entry(name).or_insert(0.0) += pct;
    }
    *previous = next;
    let mut ranked: Vec<(String, f64)> = per_name
        .into_iter()
        // Windows' own plumbing never wins the title, naming audiodg says nothing
        .filter(|(name, _)| !NOISE.contains(&name.to_lowercase().as_str()))
        // Capped at one core, so a dozen threads cannot report 900 %
        .map(|(name, pct)| (name, pct.min(100.0)))
        .filter(|(_, pct)| *pct >= 1.0)
        .collect();
    ranked.sort_by(|a, b| b.1.total_cmp(&a.1));
    ranked
}

/// Programs running from a temp or downloads folder, deep scans only, it costs a second
fn odd_processes() -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for (pid, name) in process_list() {
        if NOISE.contains(&name.to_lowercase().as_str()) {
            continue;
        }
        let Ok(process) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) })
        else {
            continue;
        };
        let mut path = vec![0u16; 1024];
        let mut size = path.len() as u32;
        let ok = unsafe {
            QueryFullProcessImageNameW(
                process,
                PROCESS_NAME_WIN32,
                PWSTR(path.as_mut_ptr()),
                &mut size,
            )
        }
        .is_ok();
        let _ = unsafe { CloseHandle(process) };
        if !ok {
            continue;
        }
        let path = String::from_utf16_lossy(&path[..size as usize]).to_lowercase();
        if ODD_PATHS.iter().any(|odd| path.contains(odd)) && !out.iter().any(|n| n == &name) {
            out.push(name);
        }
    }
    out.sort();
    out
}

/// Folds one sample in; pure, so the arithmetic is testable
fn fold(b: &mut Burst, cpu: f64, mem: f64, top: Option<(String, f64)>) {
    if cpu > b.cpu_max {
        if let Some((name, pct)) = &top {
            if !NOISE.contains(&name.to_lowercase().as_str()) {
                b.peak_top = Some((name.clone(), pct / b.cores.max(1) as f64));
            }
        }
    }
    b.samples += 1;
    b.cpu_sum += cpu;
    b.cpu_max = b.cpu_max.max(cpu);
    b.cpus.push(cpu);
    b.mem_sum += mem;
    b.mem_max = b.mem_max.max(mem);
    if let Some((name, pct)) = top {
        *b.totals.entry(name).or_insert(0.0) += pct;
    }
}

/// The process that held the CPU all window, under a fifth of a core is not worth naming
fn settle_hog(b: &mut Burst) {
    let samples = b.samples.max(1) as f64;
    b.hog = b
        .totals
        .iter()
        .map(|(name, total)| (name.clone(), total / samples))
        .filter(|(name, pct)| !NOISE.contains(&name.to_lowercase().as_str()) && *pct >= 20.0)
        .max_by(|a, b| a.1.total_cmp(&b.1));
}

/// The measurement half of a scan
fn burst(steps: u32) -> Burst {
    let mut system = SYSTEM_INFO::default();
    unsafe { GetSystemInfo(&mut system) };
    let mut out = Burst {
        cores: system.dwNumberOfProcessors.max(1),
        ..Default::default()
    };
    let mut previous_system: Option<(u64, u64)> = None;
    let mut previous_proc: HashMap<u32, u64> = HashMap::new();
    let mut last_tick = unsafe { GetTickCount64() };
    let mut own_previous = own_cpu_ticks();
    for step in 0..steps {
        std::thread::sleep(std::time::Duration::from_millis(BURST_STEP_MS));
        let now = unsafe { GetTickCount64() };
        let elapsed = now.saturating_sub(last_tick) as f64 / 1_000.0;
        last_tick = now;
        // The first sample only primes the deltas, there is no baseline yet
        let raw = system_cpu(&mut previous_system);
        let top = process_cpu(&mut previous_proc, elapsed).into_iter().next();
        let own_now = own_cpu_ticks();
        let own_pct = if elapsed > 0.0 {
            (own_now.saturating_sub(own_previous)) as f64 / (elapsed * 10_000_000.0) * 100.0
        } else {
            0.0
        };
        own_previous = own_now;
        out.own_cpu += own_pct;
        if step == 0 {
            continue;
        }
        // Our own CPU is subtracted: enumerating processes is a few percent on an idle box
        let cpu = (raw.unwrap_or(0.0) - own_pct / out.cores.max(1) as f64).max(0.0);
        fold(&mut out, cpu, memory_percent().unwrap_or(0.0), top);
    }
    settle_hog(&mut out);
    out
}

impl Burst {
    /// Peak with the highest sample dropped, that one is usually the scan itself
    fn cpu_peak(&self) -> f64 {
        if self.cpus.len() < 3 {
            return self.cpus.iter().copied().fold(0.0, f64::max);
        }
        let mut sorted = self.cpus.clone();
        sorted.sort_by(f64::total_cmp);
        sorted[sorted.len() - 2]
    }

    fn cpu_avg(&self) -> f64 {
        if self.samples == 0 {
            0.0
        } else {
            self.cpu_sum / self.samples as f64
        }
    }

    fn mem_avg(&self) -> f64 {
        if self.samples == 0 {
            0.0
        } else {
            self.mem_sum / self.samples as f64
        }
    }
}

// ── Watching for a freeze ─────────────────────────────────────────────────────

/// Windows writes these in a fixed order, the byte offsets below depend on it
#[repr(C)]
#[derive(Debug, Clone, Copy, Default)]
struct ProcPerf {
    idle: i64,
    kernel: i64,
    user: i64,
    dpc: i64,
    interrupt: i64,
    interrupt_count: u32,
}

fn buf_at(buffer: &[u8], at: usize) -> Option<[u8; 8]> {
    buffer.get(at..at + 8)?.try_into().ok()
}

/// DPC plus interrupt ticks over all processors, where a bad driver shows up
fn dpc_ticks() -> Option<(i64, i64)> {
    let mut system = SYSTEM_INFO::default();
    unsafe { GetSystemInfo(&mut system) };
    let cpus = system.dwNumberOfProcessors.max(1) as usize;
    let stride = std::mem::size_of::<ProcPerf>().max(56);
    let mut buffer = vec![0u8; cpus * stride + 64];
    let mut returned = 0u32;
    let status = unsafe {
        NtQuerySystemInformation(
            SystemProcessorPerformanceInformation,
            buffer.as_mut_ptr() as *mut std::ffi::c_void,
            buffer.len() as u32,
            &mut returned,
        )
    };
    if status.is_err() {
        return None;
    }
    // Windows reports the bytes written, that division is the only trustworthy stride
    let returned = returned as usize;
    let stride = if returned >= cpus * 48 {
        returned / cpus
    } else {
        stride
    };
    let mut dpc = 0i64;
    let mut interrupt = 0i64;
    for index in 0..cpus {
        let at = index * stride;
        if at + 40 > buffer.len() {
            break;
        }
        // dpc at byte 24, interrupt at 32: idle, kernel, user, dpc, interrupt, count
        let dpc_at = i64::from_ne_bytes(buf_at(&buffer, at + 24)?);
        let interrupt_at = i64::from_ne_bytes(buf_at(&buffer, at + 32)?);
        dpc += dpc_at;
        interrupt += interrupt_at;
    }
    // A counter that went backwards is a bad reading, not unsent time
    (dpc >= 0 && interrupt >= 0).then_some((dpc, interrupt))
}

/// One moment the machine stopped: a short freeze leaves nothing in any log but this
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Stall {
    /// When the machine came back, not when it stopped
    pub at: i64,
    pub at_text: String,
    /// Time lost beyond the second the sample was due
    pub ms: u32,
    #[serde(default)]
    pub top: String,
    pub top_pct: f64,
    /// Share of all processor time spent in driver code, double digits means a driver
    pub dpc: f64,
    #[serde(default)]
    pub cpu: f64,
    /// Three busiest programs then, a driver's own helper is rarely the first name
    #[serde(default)]
    pub tops: Vec<NameShare>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct NameShare {
    pub name: String,
    pub pct: f64,
}

/// One watch: long enough to catch a stutter, short enough to be a button
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Watch {
    pub minutes: u32,
    pub started: i64,
    pub started_text: String,
    pub samples: u32,
    pub cores: u32,
    pub stalls: Vec<Stall>,
    pub cpu_avg: f64,
    pub cpu_peak: f64,
    pub mem_peak: f64,
    /// Busiest process over the whole watch
    #[serde(default)]
    pub busiest: String,
    pub busiest_pct: f64,
    /// Peaks of driver and interrupt time, the stutter no process list shows
    pub dpc_peak: f64,
    pub interrupt_peak: f64,
    /// The user stopped it early, so the numbers cover what ran
    #[serde(default)]
    pub cancelled: bool,
    /// Who was on the processor at the stops, once per name: the count is the finding
    #[serde(default)]
    pub culprits: Vec<Culprit>,
    /// Stops where driver time, not a program, was the story
    #[serde(default)]
    pub driver_stalls: u32,
    /// Stops where nothing could be named at all
    #[serde(default)]
    pub blind_stalls: u32,
    /// Typical minutes between stops, which separates one fault from another
    #[serde(default)]
    pub gap_minutes: u32,
    /// Driver suites present when driver time was high, named as suspects only
    #[serde(default)]
    pub suspects: Vec<String>,
    /// What the network did meanwhile, the drops that end a session without touching the CPU
    #[serde(default)]
    pub net: NetWatch,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct Culprit {
    pub name: String,
    pub count: u32,
    /// Highest share of the machine this name held in any one stop
    pub pct: f64,
}

impl Watch {
    pub fn longest(&self) -> u32 {
        self.stalls.iter().map(|s| s.ms).max().unwrap_or(0)
    }
}

/// Pings during a watch: a freeze and a dropped session look nothing alike on the CPU
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct NetWatch {
    /// Address pinged to judge the internet
    pub target: String,
    /// Default gateway, empty when Windows named none
    pub gateway: String,
    pub sent: u32,
    pub lost: u32,
    pub min_ms: u32,
    pub avg_ms: f64,
    pub max_ms: u32,
    /// Normal round trip for this run, spikes are measured against it
    pub median_ms: u32,
    /// Round trips far above the median, with when they happened
    pub spikes: Vec<NetEvent>,
    /// Runs of two or more lost pings
    pub drops: Vec<NetEvent>,
    pub gateway_sent: u32,
    pub gateway_lost: u32,
    pub gateway_max_ms: u32,
}

/// One bad network moment, a spike or a drop, with what was on the CPU then
#[derive(Debug, Clone, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct NetEvent {
    pub at: i64,
    pub at_text: String,
    /// Seconds the bad patch lasted, zero for a spike
    pub seconds: u32,
    /// Worst round trip in ms, zero for a drop
    pub ms: u32,
    /// Busiest program then, the game a session went down with
    #[serde(default)]
    pub top: String,
}

impl NetWatch {
    pub fn loss_pct(&self) -> f64 {
        if self.sent == 0 {
            return 0.0;
        }
        self.lost as f64 / self.sent as f64 * 100.0
    }

    pub fn gateway_loss_pct(&self) -> f64 {
        if self.gateway_sent == 0 {
            return 0.0;
        }
        self.gateway_lost as f64 / self.gateway_sent as f64 * 100.0
    }

    /// Longest drop in seconds, which decides whether a session survives
    pub fn worst_drop(&self) -> u32 {
        self.drops.iter().map(|d| d.seconds).max().unwrap_or(0)
    }

    pub fn interesting(&self) -> bool {
        self.sent > 0 && (self.lost > 0 || !self.spikes.is_empty() || self.gateway_lost > 0)
    }

    /// Routers often drop ICMP on purpose, so true means unmeasurable, not losing packets
    pub fn router_silent(&self) -> bool {
        self.gateway_sent > 0 && self.gateway_lost >= self.gateway_sent
    }
}

/// Rounds raw pings into what a person acts on; pure, so the maths is testable
fn net_summary(rtts: &[(i64, u32, String)]) -> (u32, f64, u32, u32, Vec<(i64, u32, String)>) {
    if rtts.is_empty() {
        return (0, 0.0, 0, 0, Vec::new());
    }
    let mut times: Vec<u32> = rtts.iter().map(|(_, ms, _)| *ms).collect();
    times.sort_unstable();
    let min = times[0];
    let max = *times.last().unwrap();
    // An even count takes the lower middle, so the median is a value actually measured
    let median = times[(times.len() - 1) / 2];
    let avg = rtts.iter().map(|(_, ms, _)| *ms as f64).sum::<f64>() / rtts.len() as f64;
    // Judged against the run's own median, 60 ms is an ordinary packet on mobile
    let ceiling = NET_SPIKE_MS.max(median.saturating_mul(3));
    let spikes = rtts
        .iter()
        .filter(|(_, ms, _)| *ms >= ceiling)
        .take(NET_MAX_EVENTS)
        .cloned()
        .collect();
    (min, avg, max, median, spikes)
}

/// Set by health_watch_cancel; the watch loop reads it between samples
static CANCEL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// A watch pings every 2 s: enough to catch a dropout, small enough to be invisible
const NET_EVERY_MS: u64 = 2_000;
/// Spike threshold in ms above the run's median, games stutter around 120 ms
const NET_SPIKE_MS: u32 = 120;
/// Consecutive lost pings that count as a dropout
const NET_DROP_RUN: u32 = 2;
/// Events kept per list, a card is read rather than scrolled
const NET_MAX_EVENTS: usize = 8;
/// Public resolver: game servers and home routers drop ICMP
const NET_TARGET: &str = "1.1.1.1";

/// Four bytes in memory order, so from_ne_bytes; from_be_bytes would ping 4.3.2.1
fn ipv4(text: &str) -> Option<u32> {
    let mut bytes = [0u8; 4];
    let mut parts = text.split('.');
    for slot in bytes.iter_mut() {
        *slot = parts.next()?.trim().parse().ok()?;
    }
    if parts.next().is_some() {
        return None;
    }
    Some(u32::from_ne_bytes(bytes))
}

fn ipv4_text(address: u32) -> String {
    let b = address.to_ne_bytes();
    format!("{}.{}.{}.{}", b[0], b[1], b[2], b[3])
}

/// Documentation ranges are refused: a TAP adapter (WSL, VPN) answers 192.0.2.1
fn default_gateway(destination: u32) -> Option<u32> {
    let mut row = MIB_IPFORWARDROW::default();
    let code = unsafe { GetBestRoute(destination, None, &mut row) };
    if code != 0 || row.dwForwardNextHop == 0 {
        return None;
    }
    let hop = row.dwForwardNextHop;
    let b = hop.to_ne_bytes();
    let documentation = matches!(
        (b[0], b[1], b[2]),
        (192, 0, 2) | (198, 51, 100) | (203, 0, 113)
    );
    if documentation || b == [0, 0, 0, 0] {
        return None;
    }
    Some(hop)
}

/// One ping through Windows' ICMP handle, None when nothing came back in time
fn net_ping(handle: HANDLE, address: u32) -> Option<u32> {
    let payload = [0u8; 32];
    // ICMP_ECHO_REPLY holds a pointer, so the buffer must stay u64-aligned
    let mut reply = [0u64; 24];
    let got = unsafe {
        IcmpSendEcho(
            handle,
            address,
            payload.as_ptr() as *const core::ffi::c_void,
            payload.len() as u16,
            None,
            reply.as_mut_ptr() as *mut core::ffi::c_void,
            std::mem::size_of_val(&reply) as u32,
            1_000,
        )
    };
    if got == 0 {
        return None;
    }
    let answer = unsafe { &*(reply.as_ptr() as *const ICMP_ECHO_REPLY) };
    // IP_SUCCESS is zero, a refusal counts as a lost packet for the dropped session
    if answer.Status != 0 {
        return None;
    }
    Some(answer.RoundTripTime)
}

/// One ping a second on its own thread during a deep scan, to see the line is steady
fn probe_link(seconds: u32) -> NetWatch {
    let Some(target) = ipv4(NET_TARGET) else {
        return NetWatch::default();
    };
    let gateway = default_gateway(target);
    let Ok(handle) = (unsafe { IcmpCreateFile() }) else {
        return NetWatch::default();
    };
    let mut rtts: Vec<(i64, u32, String)> = Vec::new();
    let mut sent = 0u32;
    let mut gw_sent = 0u32;
    let mut gw_lost = 0u32;
    let mut gw_max = 0u32;
    for _ in 0..seconds.clamp(5, 60) {
        sent += 1;
        let at = crate::reminders::now_local();
        if let Some(rtt) = net_ping(handle, target) {
            rtts.push((at, rtt, String::new()));
        }
        if let Some(gw) = gateway {
            gw_sent += 1;
            match net_ping(handle, gw) {
                Some(rtt) => gw_max = gw_max.max(rtt),
                None => gw_lost += 1,
            }
        }
        std::thread::sleep(std::time::Duration::from_millis(1_000));
    }
    let _ = unsafe { IcmpCloseHandle(handle) };
    let (min, avg, max, median, spikes) = net_summary(&rtts);
    NetWatch {
        target: NET_TARGET.to_string(),
        gateway: gateway.map(ipv4_text).unwrap_or_default(),
        sent,
        lost: sent.saturating_sub(rtts.len() as u32),
        min_ms: min,
        avg_ms: avg,
        max_ms: max,
        median_ms: median,
        spikes: spikes
            .into_iter()
            .map(|(at, ms, top)| NetEvent {
                at,
                at_text: crate::reminders::format_local(at),
                seconds: 0,
                ms,
                top,
            })
            .collect(),
        drops: Vec::new(),
        gateway_sent: gw_sent,
        gateway_lost: gw_lost,
        gateway_max_ms: gw_max,
    }
}

pub fn cancel() {
    CANCEL.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// OCZI_WATCH_SIM=1 gives a fake report with a real shape, so the card can be checked fast
pub fn simulated_watch() -> Watch {
    let started = crate::reminders::now_local();
    let names = ["Discord", "DiscordSystemHelper", "EpicGamesLauncher", "explorer"];
    let mut stalls = Vec::new();
    for i in 0..10u32 {
        let at = started - 900 + i as i64 * 90;
        let name = names[i as usize % names.len()];
        stalls.push(Stall {
            at,
            at_text: crate::reminders::format_local(at),
            ms: if i == 3 { 1016 } else { 640 + i * 12 },
            top: name.to_string(),
            top_pct: if name == "Discord" { 5.0 } else { 2.0 },
            dpc: 1.5,
            cpu: 12.0 + i as f64,
            tops: vec![
                NameShare { name: name.to_string(), pct: 4.0 },
                NameShare { name: "DiscordSystemHelper".to_string(), pct: 2.0 },
            ],
        });
    }
    let event = |i: i64, seconds: u32| NetEvent {
        at: started - 800 + i * 120,
        at_text: crate::reminders::format_local(started - 800 + i * 120),
        seconds,
        ms: if seconds == 0 { 120 + i as u32 * 10 } else { 0 },
        top: "Discord".to_string(),
    };
    Watch {
        minutes: 15,
        started,
        started_text: crate::reminders::format_local(started),
        samples: 900,
        cores: 16,
        stalls,
        cpu_avg: 14.2,
        cpu_peak: 63.0,
        mem_peak: 61.0,
        busiest: "Discord".to_string(),
        busiest_pct: 6.0,
        dpc_peak: 2.0,
        interrupt_peak: 0.4,
        cancelled: false,
        culprits: vec![
            Culprit { name: "Discord".to_string(), count: 10, pct: 6.0 },
            Culprit { name: "DiscordSystemHelper".to_string(), count: 4, pct: 2.0 },
        ],
        driver_stalls: 0,
        blind_stalls: 1,
        gap_minutes: 2,
        suspects: Vec::new(),
        net: NetWatch {
            target: "1.1.1.1".to_string(),
            gateway: "192.168.100.1".to_string(),
            sent: 500,
            lost: 100,
            min_ms: 4,
            avg_ms: 18.0,
            max_ms: 149,
            median_ms: 9,
            spikes: vec![event(1, 0), event(2, 0)],
            drops: vec![event(4, 3), event(5, 4), event(6, 2)],
            gateway_sent: 500,
            gateway_lost: 1,
            gateway_max_ms: 2,
        },
    }
}

pub fn watch(minutes: u32) -> Watch {
    if std::env::var("OCZI_WATCH_SIM").is_ok() {
        let out = simulated_watch();
        log::line("health watch sim: report returned at once".to_string());
        return out;
    }
    let minutes = minutes.clamp(1, 60);
    let started = crate::reminders::now_local();
    let mut out = Watch {
        minutes,
        started,
        started_text: crate::reminders::format_local(started),
        ..Default::default()
    };
    let total = std::time::Duration::from_secs(minutes as u64 * 60);
    CANCEL.store(false, std::sync::atomic::Ordering::Relaxed);
    // Logged at both ends: a start with no done line is a loop that never returned
    log::line(format!("health watch start: {minutes} min"));
    let begin = std::time::Instant::now();
    let mut previous_system: Option<(u64, u64)> = None;
    let mut previous_proc: HashMap<u32, u64> = HashMap::new();
    let mut previous_tick = unsafe { GetTickCount64() };
    let mut own_previous = own_cpu_ticks();
    let mut dpc_previous = dpc_ticks();
    let mut system = SYSTEM_INFO::default();
    unsafe { GetSystemInfo(&mut system) };
    let cores = system.dwNumberOfProcessors.max(1) as f64;
    out.cores = cores as u32;

    // The ICMP handle is opened here and closed at the end; no route still gets a watch
    let target_ip = ipv4(NET_TARGET);
    let gateway_ip = target_ip.and_then(default_gateway);
    let icmp = unsafe { IcmpCreateFile() }.ok();
    let mut net_rtts: Vec<(i64, u32, String)> = Vec::new();
    let mut net_sent = 0u32;
    let mut gw_sent = 0u32;
    let mut gw_lost = 0u32;
    let mut gw_max = 0u32;
    let mut drops: Vec<NetEvent> = Vec::new();
    // Run of lost pings in progress: count, start time, and what was on the CPU
    let mut lost_run = 0u32;
    let mut lost_at: Option<i64> = None;
    let mut lost_top = String::new();
    let mut next_ping = 0u64;

    while begin.elapsed() < total {
        std::thread::sleep(std::time::Duration::from_millis(1_000));
        if CANCEL.load(std::sync::atomic::Ordering::Relaxed) {
            out.cancelled = true;
            break;
        }
        let now_tick = unsafe { GetTickCount64() };
        let elapsed = now_tick.saturating_sub(previous_tick) as f64 / 1_000.0;
        previous_tick = now_tick;
        let raw = system_cpu(&mut previous_system);
        // Whole ranking, because the thing behind a stall is often second or third
        let ranked = process_cpu(&mut previous_proc, elapsed);
        let top = ranked.first().map(|(name, pct)| (name.clone(), *pct));
        let own_now = own_cpu_ticks();
        let own_pct = if elapsed > 0.0 {
            own_now.saturating_sub(own_previous) as f64 / (elapsed * 10_000_000.0) * 100.0
        } else {
            0.0
        };
        own_previous = own_now;
        if raw.is_none() {
            continue;
        }
        let cpu = (raw.unwrap_or(0.0) - own_pct / cores).max(0.0);
        let mem = memory_percent().unwrap_or(0.0);
        // Driver and interrupt time as a share of what the processors could do this second
        let mut dpc_share = 0.0;
        if let Some((dpc, interrupt)) = dpc_ticks() {
            if let Some((prev_dpc, prev_interrupt)) = dpc_previous {
                let span = (elapsed * 10_000_000.0 * cores).max(1.0);
                dpc_share = dpc.saturating_sub(prev_dpc) as f64 / span * 100.0;
                let interrupt_share = interrupt.saturating_sub(prev_interrupt) as f64 / span * 100.0;
                out.dpc_peak = out.dpc_peak.max(dpc_share);
                out.interrupt_peak = out.interrupt_peak.max(interrupt_share);
            }
            dpc_previous = Some((dpc, interrupt));
        }
        out.samples += 1;
        out.cpu_avg += cpu;
        out.cpu_peak = out.cpu_peak.max(cpu);
        out.mem_peak = out.mem_peak.max(mem);
        // Every process share here is of the whole machine
        let top = top.map(|(name, pct)| (name, pct / cores));
        if let Some((name, pct)) = &top {
            // Same rule as the scan: Windows' own processes never get to be the busiest
            if *pct > out.busiest_pct && !NOISE.contains(&name.to_lowercase().as_str()) {
                out.busiest_pct = *pct;
                out.busiest = name.clone();
            }
        }
        // A sleep 1.6 s late means the machine stopped, past 120 s it was asleep not frozen
        if elapsed >= 1.6 && elapsed < 120.0 {
            let at = crate::reminders::now_local();
            let (name, pct) = top.clone().unwrap_or_default();
            out.stalls.push(Stall {
                at,
                at_text: crate::reminders::format_local(at),
                ms: ((elapsed - 1.0) * 1_000.0) as u32,
                top: name,
                top_pct: pct,
                dpc: dpc_share,
                cpu,
                tops: ranked
                    .iter()
                    .take(3)
                    .map(|(n, p)| NameShare {
                        name: n.clone(),
                        pct: p / cores,
                    })
                    .collect(),
            });
        }
        // Network on its own clock, every 2 s catches a session that dropped
        if let Some(handle) = icmp {
            if let (true, Some(target)) = (now_tick >= next_ping, target_ip) {
                next_ping = now_tick + NET_EVERY_MS;
                let at = crate::reminders::now_local();
                let who = top.as_ref().map(|(name, _)| name.clone()).unwrap_or_default();
                net_sent += 1;
                match net_ping(handle, target) {
                    Some(rtt) => {
                        net_rtts.push((at, rtt, who));
                        // A finished run is a dropout, saved with whatever was on the CPU
                        if lost_run >= NET_DROP_RUN && drops.len() < NET_MAX_EVENTS {
                            let start = lost_at.unwrap_or(at);
                            drops.push(NetEvent {
                                at: start,
                                at_text: crate::reminders::format_local(start),
                                seconds: lost_run * (NET_EVERY_MS / 1_000) as u32,
                                ms: 0,
                                top: lost_top.clone(),
                            });
                        }
                        lost_run = 0;
                        lost_at = None;
                    }
                    None => {
                        lost_run += 1;
                        if lost_at.is_none() {
                            lost_at = Some(at);
                            lost_top = who;
                        }
                    }
                }
                // Clean gateway next to a lossy internet means the provider, both bad is local
                if let Some(gw) = gateway_ip {
                    gw_sent += 1;
                    match net_ping(handle, gw) {
                        Some(rtt) => gw_max = gw_max.max(rtt),
                        None => gw_lost += 1,
                    }
                }
            }
        }
    }
    if out.samples > 0 {
        out.cpu_avg /= out.samples as f64;
    }

    if let Some(handle) = icmp {
        let _ = unsafe { IcmpCloseHandle(handle) };
    }
    // A run still open when the watch ended is a dropout like any other
    if lost_run >= NET_DROP_RUN && drops.len() < NET_MAX_EVENTS {
        let start = lost_at.unwrap_or(out.started);
        drops.push(NetEvent {
            at: start,
            at_text: crate::reminders::format_local(start),
            seconds: lost_run * (NET_EVERY_MS / 1_000) as u32,
            ms: 0,
            top: lost_top,
        });
    }
    let (min, avg, max, median, spikes) = net_summary(&net_rtts);
    out.net = NetWatch {
        target: NET_TARGET.to_string(),
        gateway: gateway_ip.map(ipv4_text).unwrap_or_default(),
        sent: net_sent,
        lost: net_sent.saturating_sub(net_rtts.len() as u32),
        min_ms: min,
        avg_ms: avg,
        max_ms: max,
        median_ms: median,
        spikes: spikes
            .into_iter()
            .map(|(at, ms, top)| NetEvent {
                at,
                at_text: crate::reminders::format_local(at),
                seconds: 0,
                ms,
                top,
            })
            .collect(),
        drops,
        gateway_sent: gw_sent,
        gateway_lost: gw_lost,
        gateway_max_ms: gw_max,
    };

    settle_stalls(&mut out);

    log::line(format!(
        "health watch done{}: {} min, {} samples, {} stalls (longest {} ms), busiest {} {:.0}%, dpc peak {:.0}%, net {} pings {:.1}% loss max {} ms, {} drops, {} spikes",
        if out.cancelled { " (cancelled)" } else { "" },
        out.minutes,
        out.samples,
        out.stalls.len(),
        out.longest(),
        out.busiest,
        out.busiest_pct,
        out.dpc_peak,
        out.net.sent,
        out.net.loss_pct(),
        out.net.max_ms,
        out.net.drops.len(),
        out.net.spikes.len()
    ));
    save_watch(&out);
    out
}

/// Folds the stops into per-name counts and driver suspects; pure, so it is testable
fn settle_stalls(out: &mut Watch) {
    let mut by_name: Vec<Culprit> = Vec::new();
    for stall in &out.stalls {
        if stall.dpc >= 8.0 {
            out.driver_stalls += 1;
            continue;
        }
        if stall.top.is_empty() {
            out.blind_stalls += 1;
            continue;
        }
        match by_name.iter_mut().find(|c| c.name == stall.top) {
            Some(c) => {
                c.count += 1;
                c.pct = c.pct.max(stall.top_pct);
            }
            None => by_name.push(Culprit {
                name: stall.top.clone(),
                count: 1,
                pct: stall.top_pct,
            }),
        }
    }
    by_name.sort_by(|a, b| b.count.cmp(&a.count).then(b.pct.total_cmp(&a.pct)));
    by_name.truncate(3);
    out.culprits = by_name;

    // Spacing matters: every ten minutes and twice in three hours send you elsewhere
    let mut times: Vec<i64> = out.stalls.iter().map(|s| s.at).collect();
    times.sort_unstable();
    if times.len() >= 2 {
        let mut gaps: Vec<i64> = times.windows(2).map(|w| (w[1] - w[0]) / 60).collect();
        gaps.sort_unstable();
        out.gap_minutes = gaps[gaps.len() / 2].max(0) as u32;
    }
    // Driver time in double digits means a driver, vendors are named as present not guilty
    if out.dpc_peak >= 8.0 {
        out.suspects = driver_suspects();
    }
}

/// User-space driver suites seen at stalls with heavy driver time, matched on names
fn driver_suspects() -> Vec<String> {
    const KNOWN: &[(&str, &str)] = &[
        ("sonar", "SteelSeries Sonar"),
        ("steelseries", "SteelSeries"),
        ("nahimic", "Nahimic"),
        ("rtkauduservice", "Realtek audio"),
        ("razer", "Razer"),
        ("voicemeeter", "Voicemeeter"),
        ("nvcontainer", "NVIDIA"),
        ("amdfendr", "AMD"),
        ("logi", "Logitech"),
    ];
    let running: Vec<String> = process_list()
        .into_iter()
        .map(|(_, name)| name.to_lowercase())
        .collect();
    let mut out: Vec<String> = Vec::new();
    for (needle, label) in KNOWN {
        if running.iter().any(|n| n.contains(needle)) && !out.iter().any(|o| o == label) {
            out.push((*label).to_string());
        }
    }
    out
}

fn watch_path() -> std::path::PathBuf {
    crate::settings::config_dir().join("watch.json")
}

fn save_watch(watch: &Watch) {
    let dir = crate::settings::config_dir();
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    if let Ok(json) = serde_json::to_vec_pretty(watch) {
        if let Err(e) = std::fs::write(watch_path(), json) {
            log::line(format!("watch report not saved: {e}"));
        }
    }
}

/// The last watch ever run, so a freeze report survives a restart
pub fn last_watch() -> Option<Watch> {
    let bytes = std::fs::read(watch_path()).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// Watch as text, for oczi.exe --watch and for the model
pub fn describe_watch(watch: &Watch) -> String {
    let mut out = format!(
        "Obserwacja {} min od {}{}: {} próbek, {} zatrzymań, najdłuższe {} ms\n",
        watch.minutes,
        watch.started_text,
        if watch.cancelled { " (przerwana)" } else { "" },
        watch.samples,
        watch.stalls.len(),
        watch.longest()
    );
    out.push_str(&format!(
        "CPU średnio {:.0}%, szczyt {:.0}%; RAM szczyt {:.0}%\n",
        watch.cpu_avg, watch.cpu_peak, watch.mem_peak
    ));
    if watch.dpc_peak > 0.0 || watch.interrupt_peak > 0.0 {
        out.push_str(&format!(
            "Szczyt czasu sterowników (DPC) {:.0}%, przerwań {:.0}%\n",
            watch.dpc_peak, watch.interrupt_peak
        ));
    }
    if !watch.busiest.is_empty() {
        out.push_str(&format!(
            "Najwięcej CPU: {} ({:.0}% mocy maszyny, {} rdzeni)\n",
            watch.busiest, watch.busiest_pct, watch.cores
        ));
    }
    // Once per name, so the model goes straight to the name that keeps appearing
    if !watch.culprits.is_empty() || watch.driver_stalls > 0 || watch.blind_stalls > 0 {
        let mut parts: Vec<String> = watch
            .culprits
            .iter()
            .map(|c| format!("{} ×{} (do {:.0}% maszyny)", c.name, c.count, c.pct))
            .collect();
        if watch.driver_stalls > 0 {
            parts.push(format!("czas sterowników ×{}", watch.driver_stalls));
        }
        if watch.blind_stalls > 0 {
            parts.push(format!("bez nazwy ×{}", watch.blind_stalls));
        }
        out.push_str(&format!("Przy zatrzymaniach: {}\n", parts.join(", ")));
    }
    if watch.gap_minutes > 0 {
        out.push_str(&format!("Zatrzymania mniej więcej co {} min\n", watch.gap_minutes));
    }
    if !watch.suspects.is_empty() {
        out.push_str(&format!(
            "Sterowniki obecne na maszynie (podejrzani, nie winni): {}\n",
            watch.suspects.join(", ")
        ));
    }
    // Network in the terms people use: steady, anything missing, did the router answer
    if watch.net.sent > 0 {
        out.push_str(&format!(
            "Sieć ({}): {} prób, {:.1}% strat, RTT min/średnio/median/max = {}/{:.0}/{}/{} ms\n",
            watch.net.target,
            watch.net.sent,
            watch.net.loss_pct(),
            watch.net.min_ms,
            watch.net.avg_ms,
            watch.net.median_ms,
            watch.net.max_ms
        ));
        if watch.net.router_silent() {
            out.push_str(&format!(
                "Router ({}): nie odpowiada na ping — w wielu sieciach to normalne (ICMP bywa filtrowany), więc lokalnej strony nie da się tu zmierzyć. Powyższe liczby dotyczą drogi do internetu.\n",
                watch.net.gateway
            ));
        } else if watch.net.gateway_sent > 0 {
            out.push_str(&format!(
                "Router ({}): {:.1}% strat, max {} ms{}\n",
                watch.net.gateway,
                watch.net.gateway_loss_pct(),
                if watch.net.gateway_max_ms == 0 {
                    "<1".to_string()
                } else {
                    watch.net.gateway_max_ms.to_string()
                },
                if watch.net.gateway_lost == 0 && watch.net.lost > 0 {
                    " — router odpowiadał, więc problem jest dalej niż w sieci lokalnej"
                } else if watch.net.gateway_lost > 0 {
                    " — router też gubił pakiety: to sieć lokalna, Wi-Fi albo sam router"
                } else {
                    ""
                }
            ));
        }
        for drop in &watch.net.drops {
            out.push_str(&format!(
                "- {} zerwanie {} s{} (straty w tym czasie mogły wyrzucić z serwera)\n",
                drop.at_text,
                drop.seconds,
                if drop.top.is_empty() {
                    String::new()
                } else {
                    format!(", proces: {}", drop.top)
                }
            ));
        }
        if !watch.net.drops.is_empty() {
            out.push_str(&format!(
                "Zerwań: {}, najdłuższe {} s\n",
                watch.net.drops.len(),
                watch.net.worst_drop()
            ));
        }
        for spike in &watch.net.spikes {
            out.push_str(&format!(
                "- {} skok opóźnienia {} ms{}\n",
                spike.at_text,
                spike.ms,
                if spike.top.is_empty() {
                    String::new()
                } else {
                    format!(", proces: {}", spike.top)
                }
            ));
        }
        if watch.net.sent > 0 && !watch.net.interesting() {
            out.push_str("Sieć bez strat i bez skoków w czasie obserwacji\n");
        }
    } else {
        out.push_str("Sieci nie udało się zmierzyć (brak trasy albo ICMP zablokowane)\n");
    }
    for stall in &watch.stalls {
        // Named here is whoever was on the CPU when the machine came back
        out.push_str(&format!(
            "- {} zatrzymanie {} ms (DPC {:.0}%), proces: {}\n",
            stall.at_text,
            stall.ms,
            stall.dpc,
            if stall.top.is_empty() { "nieznany".to_string() } else { format!("{} ({:.0}% mocy maszyny)", stall.top, stall.top_pct) }
        ));
        // Second and third matter more than they look, the game is always first
        if stall.tops.len() > 1 {
            let also: Vec<String> = stall
                .tops
                .iter()
                .skip(1)
                .map(|t| format!("{} {:.0}%", t.name, t.pct))
                .collect();
            out.push_str(&format!("  obok niego: {}\n", also.join(", ")));
        }
    }
    out
}

// ── The event log ─────────────────────────────────────────────────────────────

/// Fields this module reads: what Windows calls the event and its parameters
#[derive(Debug, Clone, Default)]
pub(crate) struct Event {
    pub(crate) id: u32,
    pub(crate) provider: String,
    /// Parameters in the order Windows wrote them: program, service or driver
    pub(crate) data: Vec<String>,
    /// The same parameters by name, for providers that label them; Kernel-Power 41 needs it
    pub(crate) named: HashMap<String, String>,
    /// Local wall-clock seconds, zero when Windows wrote no time
    pub(crate) at: i64,
}

/// EvtRender writes XML attributes in single quotes, matching on a double quote finds none
fn attr(text: &str, name: &str) -> Option<String> {
    let open = format!("{name}=");
    let start = text.find(&open)? + open.len();
    let rest = &text[start..];
    let quote = rest.chars().next()?;
    if quote != '"' && quote != '\'' {
        return None;
    }
    let body = &rest[1..];
    let end = body.find(quote)?;
    Some(body[..end].to_string())
}

/// Days since 1970-01-01 for a proleptic Gregorian date (Howard Hinnant's `days_from_civil`), the
/// one piece of calendar arithmetic needed to turn an event's UTC stamp into a comparable second.
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Local offset from UTC in seconds, event stamps are UTC and everything shown is local
pub(crate) fn local_offset() -> i64 {
    let utc = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    crate::reminders::now_local() - utc
}

/// Session start in local seconds: now minus uptime
pub(crate) fn boot_local() -> i64 {
    crate::reminders::now_local() - (unsafe { GetTickCount64() } / 1_000) as i64
}

/// A UTC event stamp as local wall-clock seconds
fn local_at(xml: &str) -> Option<i64> {
    let stamp = xml
        .split_once("<TimeCreated ")
        .and_then(|(_, rest)| attr(rest, "SystemTime"))?;
    let (date, time) = stamp.split_once('T')?;
    let mut parts = date.split('-');
    let y: i64 = parts.next()?.parse().ok()?;
    let mo: i64 = parts.next()?.parse().ok()?;
    let d: i64 = parts.next()?.parse().ok()?;
    let hh: i64 = time.get(0..2)?.parse().ok()?;
    let mm: i64 = time.get(3..5)?.parse().ok()?;
    let ss: i64 = time.get(6..8)?.parse().ok()?;
    Some(days_from_civil(y, mo, d) * 86_400 + hh * 3_600 + mm * 60 + ss + local_offset())
}

/// Text between a tag's brackets, for the flat fields of the event XML
fn tag_value(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}");
    let start = xml.find(&open)?;
    let after = xml[start..].find('>')? + start + 1;
    let close = xml[after..].find("</")? + after;
    Some(xml[after..close].to_string())
}

/// Every Data value in order; schemas differ, so the meaning is left to the caller
fn data_values(xml: &str) -> Vec<String> {
    let mut out = Vec::new();
    for chunk in xml.split("<Data").skip(1) {
        let Some(gt) = chunk.find('>') else {
            continue;
        };
        let rest = &chunk[gt + 1..];
        let Some(end) = rest.find("</Data>") else {
            continue;
        };
        let value = rest[..end].trim();
        if !value.is_empty() && !value.starts_with('<') {
            out.push(value.to_string());
        }
    }
    out
}

fn parse_event(xml: &str) -> Option<Event> {
    let id: u32 = tag_value(xml, "EventID")?.trim().parse().ok()?;
    let provider = xml
        .split_once("<Provider ")
        .and_then(|(_, rest)| attr(rest, "Name"))
        .unwrap_or_default();
    // Labelled parameters: the attribute carries the meaning a positional list cannot
    let mut named = HashMap::new();
    for chunk in xml.split("<Data ").skip(1) {
        let Some(gt) = chunk.find('>') else {
            continue;
        };
        let Some(name) = attr(&chunk[..gt], "Name") else {
            continue;
        };
        let rest = &chunk[gt + 1..];
        let Some(end) = rest.find("</Data>") else {
            continue;
        };
        named.insert(name, rest[..end].trim().to_string());
    }
    Some(Event {
        id,
        provider,
        data: data_values(xml),
        named,
        at: local_at(xml).unwrap_or(0),
    })
}

fn render(handle: EVT_HANDLE) -> Option<String> {
    // Event XML is a couple of kilobytes, larger is not ours to print
    let mut buffer = vec![0u8; 64 * 1024];
    let mut used = 0u32;
    let mut properties = 0u32;
    unsafe {
        EvtRender(
            None,
            handle,
            EvtRenderEventXml.0,
            buffer.len() as u32,
            Some(buffer.as_mut_ptr() as *mut std::ffi::c_void),
            &mut used,
            &mut properties,
        )
    }
    .ok()?;
    let units = used as usize / 2;
    let wide = unsafe { std::slice::from_raw_parts(buffer.as_ptr() as *const u16, units) };
    Some(String::from_utf16_lossy(wide))
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// One capped query on one channel, reverse reads newest first
pub(crate) fn query_events(channel: &str, xpath: &str, cap: usize, reverse: bool) -> Vec<Event> {
    let channel_w = wide(channel);
    let query_w = wide(xpath);
    // Tolerate errors per channel, and ask for the direction or Windows reads oldest first
    let flags = EvtQueryChannelPath.0
        | EvtQueryTolerateQueryErrors.0
        | if reverse {
            EvtQueryReverseDirection.0
        } else {
            EvtQueryForwardDirection.0
        };
    let Ok(set) = (unsafe {
        EvtQuery(
            None,
            PCWSTR(channel_w.as_ptr()),
            PCWSTR(query_w.as_ptr()),
            flags,
        )
    }) else {
        log::line(format!("health: cannot read the {channel} log"));
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut batch = vec![0isize; 32];
    while out.len() < cap {
        let mut got = 0u32;
        if unsafe { EvtNext(set, &mut batch, 2_000, 0, &mut got) }.is_err() || got == 0 {
            break;
        }
        for &raw in &batch[..got as usize] {
            let handle = EVT_HANDLE(raw);
            if let Some(xml) = render(handle) {
                if let Some(event) = parse_event(&xml) {
                    out.push(event);
                }
            }
            let _ = unsafe { EvtClose(handle) };
        }
    }
    let _ = unsafe { EvtClose(set) };
    out
}

/// Errors and warnings from one channel, filtered by level and age inside Windows
fn channel_events(channel: &str, cap: usize, window_ms: i64) -> Vec<Event> {
    let xpath =
        format!("*[System[(Level<=3) and TimeCreated[timediff(@SystemTime) <= {window_ms}]]]");
    query_events(channel, &xpath, cap, false)
}

/// One WER report: the faulting module and bugcheck code the event log does not carry
#[derive(Debug, Clone, Default)]
struct WerReport {
    event: String,
    fields: HashMap<String, String>,
    /// From the report file's own timestamp
    at: i64,
}

/// One key=value per line, BOM and blanks ignored
fn parse_wer(text: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for line in text.lines() {
        let line = line.trim_start_matches('\u{feff}');
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        if key.is_empty() || value.trim().is_empty() {
            continue;
        }
        out.insert(key.to_string(), value.trim().to_string());
    }
    out
}

/// Value of a label: fields are numbered, so read the sibling Sig[n].Value by name
fn wer_field(fields: &HashMap<String, String>, needle: &str) -> Option<String> {
    let needle = needle.to_lowercase();
    for (key, label) in fields {
        if !key.ends_with(".Name") || !label.to_lowercase().contains(&needle) {
            continue;
        }
        let value_key = key.replace(".Name", ".Value");
        if let Some(value) = fields.get(&value_key) {
            let value = value.trim();
            if !value.is_empty() && value != "0" {
                return Some(value.to_string());
            }
        }
    }
    None
}

/// WER reports newer than the window, newest first, and the walk is capped
fn wer_reports(window_secs: i64, now: i64) -> Vec<WerReport> {
    const CAP: usize = 200;
    let mut out = Vec::new();
    for root in [
        "C:\\ProgramData\\Microsoft\\Windows\\WER\\ReportArchive",
        "C:\\ProgramData\\Microsoft\\Windows\\WER\\ReportQueue",
    ] {
        let Ok(entries) = std::fs::read_dir(root) else {
            continue;
        };
        for entry in entries.flatten().take(CAP) {
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if !meta.is_dir() {
                continue;
            }
            // The file's own timestamp, EventTime can be a different epoch
            let at = meta
                .modified()
                .ok()
                .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            if at == 0 || now - at > window_secs {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(entry.path().join("Report.wer")) else {
                continue;
            };
            let fields = parse_wer(&text);
            let event = fields.get("EventType").cloned().unwrap_or_default();
            if event.is_empty() {
                continue;
            }
            out.push(WerReport { event, fields, at });
        }
    }
    out.sort_by(|a, b| b.at.cmp(&a.at));
    out
}

/// 159 becomes 0x9f, lower-cased so the language table keeps one row per family
fn bugcheck_code(raw: &str) -> Option<String> {
    let raw = raw.trim();
    // WER and the event log write decimal, a value already carrying 0x is hex
    let value = match raw.strip_prefix("0x").or_else(|| raw.strip_prefix("0X")) {
        Some(hex) => u32::from_str_radix(hex, 16).ok()?,
        None => raw.parse::<u32>().ok()?,
    };
    (value != 0).then(|| format!("0x{value:x}"))
}

/// What a bugcheck means as a token, unknown codes fall back to the code itself
fn bugcheck_cause(code: &str) -> String {
    let known = matches!(
        code,
        "0x9f" | "0x124" | "0x101" | "0x3b" | "0x50" | "0xd1" | "0x1a" | "0xef" | "0x7e" | "0xc2" | "0x139"
    );
    if known {
        format!("bugcheck.{code}")
    } else {
        "bugcheck.unknown".to_string()
    }
}

/// The verdict's whole vocabulary: anything not listed here is ignored
fn classify(e: &Event) -> Option<(&'static str, &'static str)> {
    let p = e.provider.trim_start_matches("Microsoft-Windows-");
    Some(match (p, e.id) {
        ("Kernel-Power", 41) => ("restart", "crit"),
        // 6008 repeats 41 with a date instead of a program, counting both doubles a crash
        ("WER-SystemErrorReporting", 1001) => ("bugcheck", "crit"),
        ("WHEA-Logger", _) => ("hardware", "crit"),
        ("Application Error", 1000) => ("appCrash", "warn"),
        ("Application Hang", 1002) => ("appHang", "warn"),
        ("Display", 4101) => ("driverReset", "warn"),
        // Service 7000 and 7009 pairs happen at every boot (Steam), nothing to act on
        ("Kernel-Processor-Power", 37) => ("throttle", "warn"),
        ("disk", 7) | ("disk", 51) | ("disk", 153) => ("diskError", "warn"),
        ("Ntfs", 55) | ("Ntfs", 130) => ("diskError", "crit"),
        _ => return None,
    })
}

/// A path becomes its last segment and a long value is cut to fit the card
fn short_subject(raw: &str) -> String {
    let name = raw
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(raw)
        .trim()
        .trim_end_matches(',')
        .to_string();
    name.chars().take(48).collect()
}

// ── The scan ──────────────────────────────────────────────────────────────────

fn check(id: &str, state: &str) -> Check {
    Check {
        id: id.to_string(),
        state: state.to_string(),
    }
}

/// Sentence under a finding, the token itself is translated on the island side
fn cause_of(kind: &str) -> String {
    let known = matches!(
        kind,
        "driverReset"
            | "restart"
            | "hardware"
            | "service"
            | "appCrash"
            | "appHang"
            | "hog"
            | "startupLeftover"
            | "startupMany"
            | "diskFull"
            | "diskError"
            | "oddProcess"
            | "reboot"
            | "throttle"
            | "cpuHigh"
            | "memHigh"
            | "uptime"
            | "module"
    );
    if known {
        format!("{kind}")
    } else {
        String::new()
    }
}

fn finding(kind: &str, severity: &str, subject: &str, value: &str) -> Finding {
    Finding {
        kind: kind.to_string(),
        severity: severity.to_string(),
        subject: subject.to_string(),
        value: value.to_string(),
        cause: cause_of(kind),
        fixable: false,
        action: String::new(),
        arg: String::new(),
    }
}

/// 100 minus what the findings cost, floored at 5 so a bad machine never reads as dead
fn score(findings: &[Finding]) -> u32 {
    let mut score = 100i32;
    for f in findings {
        score -= match f.severity.as_str() {
            "crit" => 22,
            "warn" => 8,
            // past stays on the card but costs no score, yesterday's hang is not today's
            "past" => 0,
            _ => 2,
        };
    }
    score.clamp(5, 100) as u32
}

/// Groups events by kind and subject, so forty crashed launches read as one row
fn event_findings(events: &[Event], now: i64, reported_boot: Option<i64>) -> Vec<Finding> {
    // (kind, subject) → (count, severity, newest stamp)
    let mut grouped: HashMap<(String, String), (u32, &'static str, i64)> = HashMap::new();
    for e in events {
        // The 41 written at the boot the crash report already covers describes the same freeze, and
        // that report says more about it than "an unexpected restart". One crash, one row.
        if let Some(boot) = reported_boot {
            if e.provider.ends_with("Kernel-Power") && e.id == 41 && (e.at - boot).abs() < 120 {
                continue;
            }
        }
        let Some((kind, severity)) = classify(e) else {
            continue;
        };
        // Event id 41 carries a bugcheck code, so the time is named instead.
        let subject = if e.provider.ends_with("Kernel-Power") && e.id == 41 {
            crate::reminders::format_local(e.at)
        } else {
            e.data
                .first()
                .map(|raw| short_subject(raw))
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| {
                    e.provider
                        .trim_start_matches("Microsoft-Windows-")
                        .to_string()
                })
        };
        let slot = grouped
            .entry((kind.to_string(), subject))
            .or_insert((0, severity, e.at));
        slot.0 += 1;
        slot.2 = slot.2.max(e.at);
        // One critical event makes the whole group critical.
        if severity == "crit" {
            slot.1 = "crit";
        }
    }
    let mut out: Vec<Finding> = grouped
        .into_iter()
        .filter_map(|((kind, subject), (count, severity, newest))| {
            // A program that fell over once is an exit, not a fault of the machine.
            if matches!(kind.as_str(), "appCrash" | "appHang") && count < APP_REPEAT {
                return None;
            }
            // A crash from before yesterday is history, not a fault: the card still lists it, but
            // dressed as a fact and worth nothing against the score. Without this the same two
            // freezes kept the machine at "5 %" for three days after they were understood.
            let severity = if now - newest > FRESH_SECS {
                "past"
            } else {
                severity
            };
            Some(finding(&kind, severity, &subject, &count.to_string()))
        })
        .collect();
    out.sort_by(|a, b| {
        let rank = |s: &str| match s {
            "crit" => 0,
            "warn" => 1,
            "past" => 3,
            _ => 2,
        };
        rank(&a.severity)
            .cmp(&rank(&b.severity))
            .then_with(|| b.value.cmp(&a.value))
    });
    out
}

/// The load a burst saw, as findings. Kept apart from `scan` so the thresholds that decide what
/// counts as "heavy" sit in one place, above the event log's story.
fn load_findings(load: &Burst) -> Vec<Finding> {
    let mut out = Vec::new();
    // The same trimmed peak the card prints, two different numbers look like a broken tool
    let peak = load.cpu_peak();
    if peak >= 95.0 {
        let mut f = finding("cpuHigh", "warn", "", &format!("{:.0}", peak));
        // A name turns something happened into an answer
        if let Some((name, _)) = &load.peak_top {
            f.cause = format!("peak.{name}");
        }
        out.push(f);
    }
    if load.mem_max >= 92.0 {
        out.push(finding(
            "memHigh",
            "warn",
            "",
            &format!("{:.0}", load.mem_max),
        ));
    }
    out
}

/// Everything a scan reports; deep samples for a minute instead of three seconds
pub fn scan(deep: bool) -> Report {
    let started = unsafe { GetTickCount64() };
    let at = crate::reminders::now_local();
    // Deep only and beside the sampling, not after it, so the scan keeps its minute
    let link = if deep {
        Some(std::thread::spawn(|| probe_link(45)))
    } else {
        None
    };
    let load = burst(if deep { DEEP_STEPS } else { BURST_STEPS });
    let net = link
        .and_then(|handle| handle.join().ok())
        .unwrap_or_default();

    let mut findings: Vec<Finding> = Vec::new();
    let mut checks: Vec<Check> = Vec::new();

    // What the machine is doing right now
    findings.extend(load_findings(&load));
    checks.push(check(
        "load",
        if load.cpu_max >= 90.0 || load.mem_max >= 90.0 {
            "warn"
        } else {
            "ok"
        },
    ));
    // One process holding the machine, measured against all cores and never a Windows one
    if let Some((name, pct)) = &load.hog {
        let share = pct / load.cores as f64;
        let noisy = NOISE.contains(&name.to_lowercase().as_str());
        if !noisy && share >= 25.0 && load.cpu_avg() >= 40.0 {
            let mut f = finding("hog", "warn", name, &format!("{share:.0}"));
            // Asked to close as its own quit would, so nothing is lost it would keep
            f.fixable = true;
            f.action = "closeProcess".to_string();
            f.arg = name.clone();
            findings.push(f);
        }
    }

    // The event log: what already happened. Deep looks a week back instead of a day
    let window = if deep {
        EVENT_WINDOW_DEEP_MS
    } else {
        EVENT_WINDOW_MS
    };
    // Read before the log: the crash report names its boot, and that boot's 41 is a repeat
    let crash = crate::crash::record();
    let mut events = channel_events("System", EVENT_CAP, window);
    events.extend(channel_events("Application", EVENT_CAP, window));
    let from_log = event_findings(&events, at, crash.as_ref().map(|c| c.boot_at));
    checks.push(check(
        "events",
        // Old log entries stay in the list but carry no dot, nobody can act on them
        if from_log.iter().any(|f| f.severity == "crit") {
            "bad"
        } else if from_log.iter().any(|f| f.severity == "warn") {
            "warn"
        } else {
            "ok"
        },
    ));
    findings.extend(from_log);

    // The last shutdown alone: kernel 41 parameters, missing dump, hardware error, history
    match crash {
        Some(crash) => {
            // Fresh means worth holding against the machine now, a day later it is a fact
            let fresh = at - crash.at <= FRESH_SECS;
            let when = crash.at_text.clone();
            // A bugcheck already has its finding from the log, this would count it twice
            if crash.verdict != "bugcheck" {
                let mut f = match crash.verdict.as_str() {
                    "powerMode" => finding(
                        "crashPower",
                        "crit",
                        &crash.minutes.to_string(),
                        &crash.trigger,
                    ),
                    "powerSource" => {
                        finding("crashPowerSource", "crit", &crash.minutes.to_string(), "")
                    }
                    "sleep" => finding("crashSleep", "crit", &crash.minutes.to_string(), ""),
                    "driver" => finding(
                        "crashDriver",
                        "crit",
                        &crash.minutes.to_string(),
                        &crash.trigger,
                    ),
                    "throttle" => finding("crashThrottle", "crit", "", &when),
                    "hardware" => finding("crashHardware", "crit", "", &when),
                    "forced" => finding("crashForced", "warn", "", &when),
                    _ => finding("crashHang", "crit", "", &when),
                };
                f.cause = format!("crash.{}", crash.verdict);
                if !fresh {
                    f.severity = "past".to_string();
                }
                findings.push(f);
            }
            if crash.repeats >= 2 {
                let mut f = finding(
                    "crashRepeat",
                    "warn",
                    &crash.repeats.to_string(),
                    &crash.total.to_string(),
                );
                f.cause = "crash.pattern".to_string();
                if !fresh {
                    f.severity = "past".to_string();
                }
                findings.push(f);
            }
            checks.push(check("crash", if fresh { "bad" } else { "ok" }));
        }
        None => checks.push(check("crash", "ok")),
    }

    // The machine's own state: disks, autostart entries, a pending reboot
    let (disks, low_disk) = crate::pc::disk_health();
    for disk in &low_disk {
        findings.push(finding("diskFull", "warn", disk, ""));
    }
    checks.push(check(
        "disks",
        if low_disk.is_empty() { "ok" } else { "warn" },
    ));

    let (enabled, leftovers) = crate::startup::health_facts();
    for name in leftovers.iter().take(4) {
        // The same write Task Manager makes: the entry stays, it stops starting
        let mut f = finding("startupLeftover", "info", name, "");
        f.fixable = true;
        f.action = "disableStartup".to_string();
        f.arg = name.clone();
        findings.push(f);
    }
    // How many entries are on is a fact about the machine, not a finding
    if enabled >= 12 {
        let mut f = finding("startupMany", "info", "", &enabled.to_string());
        // Never counted as a finding, the note puts the leftovers in perspective
        f.kind = "startupVolume".to_string();
        findings.push(f);
    }
    checks.push(check(
        "startup",
        if leftovers.is_empty() { "ok" } else { "warn" },
    ));

    // Deep only: the archive names code and module, the log only says a crash happened
    if deep {
        let reports = wer_reports(window, at);
        let mut seen: HashMap<(String, String), (u32, i64)> = HashMap::new();
        for report in &reports {
            let event = report.event.to_ascii_lowercase();
            if event.contains("bugcheck") || event.contains("bluescreen") {
                let Some(code) = wer_field(&report.fields, "bccode")
                    .as_deref()
                    .and_then(bugcheck_code)
                else {
                    continue;
                };
                let slot = seen.entry(("bugcheck".to_string(), code)).or_insert((0, report.at));
                slot.0 += 1;
                slot.1 = slot.1.max(report.at);
            } else if event.contains("appcrash") || event.contains("apphang") {
                // The faulting module, not the application: the app is the victim
                let module = wer_field(&report.fields, "fault module name")
                    .filter(|m| !m.is_empty() && !m.eq_ignore_ascii_case("unknown"));
                if let Some(module) = module {
                    let slot = seen
                        .entry((
                            if event.contains("hang") { "hangModule" } else { "crashModule" }.to_string(),
                            short_subject(&module),
                        ))
                        .or_insert((0, report.at));
                    slot.0 += 1;
                    slot.1 = slot.1.max(report.at);
                }
            }
        }
        // Only a repeated crash inside the window earns a red dot
        let found = seen.iter().any(|((kind, _), (count, newest))| {
            at - *newest <= FRESH_SECS && (kind == "bugcheck" || *count >= APP_REPEAT)
        });
        for ((kind, subject), (count, newest)) in seen {
            if kind != "bugcheck" && count < APP_REPEAT {
                continue;
            }
            let severity = if at - newest > FRESH_SECS { "past" } else { "crit" };
            let mut f = finding(&kind, severity, &subject, &count.to_string());
            f.cause = if kind == "bugcheck" {
                bugcheck_cause(&subject)
            } else {
                // The module name is already in the finding, the cause explains the term
                "module".to_string()
            };
            findings.push(f);
        }
        // This check answers did anything crash, so it must not lie
        checks.push(check("wer", if found { "bad" } else { "ok" }));
    }

    // Deep only: a program running from a temp or downloads folder, a note not proof
    if deep {
        let odd = odd_processes();
        for name in &odd {
            findings.push(finding("oddProcess", "info", name, ""));
        }
        // Amber only when something was found, a colour with nothing behind it is noise
        checks.push(check("origin", if odd.is_empty() { "ok" } else { "warn" }));
    }

    if pending_reboot() {
        findings.push(finding("reboot", "info", "", ""));
        checks.push(check("reboot", "warn"));
    } else {
        checks.push(check("reboot", "ok"));
    }

    let uptime_secs = unsafe { GetTickCount64() } / 1_000;
    if uptime_secs >= 14 * 86_400 {
        findings.push(finding(
            "uptime",
            "info",
            "",
            &(uptime_secs / 86_400).to_string(),
        ));
    }

    // OCZI_HEALTH_SIM=1 adds the three findings a bad week leaves, for checking the card
    if std::env::var("OCZI_HEALTH_SIM").is_ok() {
        let mut bug = finding("bugcheck", "crit", "0x9f", "2");
        bug.cause = bugcheck_cause("0x9f");
        findings.push(bug);
        let mut module = finding("crashModule", "crit", "nvwgf2umx.dll", "3");
        module.cause = "module.nvwgf2umx.dll".to_string();
        findings.push(module);
        findings.push(finding("driverReset", "warn", "nvlddmkm", "4"));
        checks.push(check("wer", "bad"));
    }

    let took = (unsafe { GetTickCount64() } - started) as u32;
    let report = Report {
        score: score(&findings),
        at,
        at_text: crate::reminders::format_local(at),
        took_ms: took,
        samples: load.samples,
        cpu_avg: load.cpu_avg(),
        cpu_max: load.cpu_peak(),
        mem_avg: load.mem_avg(),
        mem_max: load.mem_max,
        cores: load.cores,
        hog: load.hog.clone().map(|(n, _)| n).unwrap_or_default(),
        // Share of the whole machine, 100 % of a core on sixteen cores misleads
        hog_pct: load
            .hog
            .as_ref()
            .map(|(_, p)| p / load.cores.max(1) as f64)
            .unwrap_or(0.0),
        findings,
        checks,
        advice: String::new(),
        net,
    };
    log::line(format!(
        "health scan{}: {} ({} findings, {} ms, {} samples, {} events, {} disks, own {:.0}% core)",
        if deep { " deep" } else { "" },
        report.score,
        report.findings.len(),
        took,
        report.samples,
        events.len(),
        disks,
        load.own_cpu
    ));
    save_last(&report);
    report
}

/// A restart is waiting once Windows has staged one of these
fn pending_reboot() -> bool {
    crate::startup::key_exists(
        "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Component Based Servicing\\RebootPending",
    ) || crate::startup::key_exists(
        "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\WindowsUpdate\\Auto Update\\RebootRequired",
    )
}

// ── The last report ───────────────────────────────────────────────────────────

fn path() -> std::path::PathBuf {
    crate::settings::config_dir().join("health.json")
}

fn save_last(report: &Report) {
    let dir = crate::settings::config_dir();
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    match serde_json::to_vec_pretty(report) {
        Ok(json) => {
            if let Err(e) = std::fs::write(path(), json) {
                log::line(format!("health report not saved: {e}"));
            }
        }
        Err(e) => log::line(format!("health report not encoded: {e}")),
    }
}

/// Hands a finished scan to the island so the card and the window stop disagreeing
pub fn show(report: &Report) {
    let Some(app) = crate::app() else {
        return;
    };
    if let Err(e) = app.emit_to(crate::island::WINDOW_LABEL, "health", report) {
        log::line(format!("health report not sent: {e}"));
    }
}

/// The last verdict as text for the model; it never scans, a tool call must not stall
pub fn describe_last() -> String {
    match last() {
        Some(report) => describe(&report),
        // i18n-ok: model-facing, as above.
        None => "Nie ma jeszcze żadnego skanu zdrowia. Powiedz użytkownikowi, żeby kliknął Health w pigułce PC — wtedy będę wiedzieć, co jest na tej maszynie.".to_string(),
    }
}

/// Last verdict, for the hub's stats line before anything is scanned again
pub fn last() -> Option<Report> {
    let bytes = std::fs::read(path()).ok()?;
    serde_json::from_slice(&bytes).ok()
}

// ── Fixes ─────────────────────────────────────────────────────────────────────

/// The one place that changes the machine, only for an action the user picked
pub fn fix(action: &str, arg: &str) -> Result<String, String> {
    match action {
        // Windows' own switch-off, the one Task Manager flips; the entry stays on disk
        "disableStartup" => {
            let name = arg.trim();
            if name.is_empty() {
                // i18n-ok: model/UI-facing text, translated where it is shown.
                return Err("Nie wiem, który wpis wyłączyć.".to_string());
            }
            log::line(format!("health fix: switch off startup {name}"));
            crate::startup::disable(name)?;
            // i18n-ok: model/UI-facing, as above.
            Ok(format!("Wpis {name} nie będzie już startował razem z Windows."))
        }
        "closeProcess" => {
            let name = arg.trim();
            if name.is_empty() {
                // i18n-ok: model/UI-facing text, translated where it is shown.
                return Err("Nie wiem, który proces zamknąć.".to_string());
            }
            log::line(format!("health fix: close {name}"));
            crate::shell::kill_process(name)
        }
        other => Err(format!("Nieznana naprawa: {other}")),
    }
}

/// The scan as text for the model and for oczi.exe --health
pub fn describe(report: &Report) -> String {
    let mut out = format!(
        "Zdrowie komputera: {}%\nSkan: {} ({} ms, {} próbek)\n",
        report.score, report.at_text, report.took_ms, report.samples
    );
    out.push_str(&format!(
        "CPU średnio {:.0}%, maksymalnie {:.0}%; RAM średnio {:.0}%, maksymalnie {:.0}%\n",
        report.cpu_avg, report.cpu_max, report.mem_avg, report.mem_max
    ));
    if !report.hog.is_empty() {
        out.push_str(&format!(
            "Najwięcej CPU: {} ({:.0}%)\n",
            report.hog, report.hog_pct
        ));
    }
    if report.findings.is_empty() {
        out.push_str("Brak znalezisk.\n");
    } else {
        out.push_str(&format!(
            "Znaleziska: {} krytycznych, {} ostrzeżeń, {} informacyjnych\n",
            report.crit(),
            report.warn(),
            report.findings.len() - report.crit() - report.warn()
        ));
        for f in &report.findings {
            out.push_str(&format!(
                "- [{}] {} {} {}\n",
                f.severity, f.kind, f.subject, f.value
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pings_become_a_median_and_the_spikes_above_it() {
        // Nine steady pings and one bad one: the median stays, the bad packet is the spike
        let mut rtts: Vec<(i64, u32, String)> = (0..9)
            .map(|i| (1_000 + i, 20 + i as u32, "cs2.exe".to_string()))
            .collect();
        rtts.push((1_100, 240, "cs2.exe".to_string()));
        let (min, avg, max, median, spikes) = net_summary(&rtts);
        assert_eq!(min, 20);
        assert_eq!(max, 240);
        assert_eq!(median, 24);
        // One bad packet moves a tenth of the average, which is why the card shows median
        assert!((avg - 45.6).abs() < 0.1, "avg was {avg}");
        assert_eq!(spikes.len(), 1);
        assert_eq!(spikes[0].1, 240);
        assert_eq!(spikes[0].2, "cs2.exe");
    }

    #[test]
    fn a_slow_line_does_not_call_every_packet_a_spike() {
        // Mobile internet: 150 ms is normal, so only far above it is a spike
        let rtts: Vec<(i64, u32, String)> = (0..8)
            .map(|i| (1_000 + i, 150 + i as u32, String::new()))
            .collect();
        let (_, _, _, median, spikes) = net_summary(&rtts);
        assert_eq!(median, 153);
        assert!(spikes.is_empty());
    }

    #[test]
    fn no_answers_is_not_a_division_by_zero() {
        assert_eq!(net_summary(&[]), (0, 0.0, 0, 0, Vec::new()));
        let net = NetWatch::default();
        assert_eq!(net.loss_pct(), 0.0);
        assert_eq!(net.worst_drop(), 0);
        assert!(!net.interesting());
    }

    #[test]
    fn addresses_round_trip_in_network_order() {
        // Four bytes in memory order, reversed would ping a machine nobody asked about
        assert_eq!(ipv4("1.1.1.1"), Some(u32::from_ne_bytes([1, 1, 1, 1])));
        assert_eq!(ipv4_text(ipv4("192.168.1.100").unwrap()), "192.168.1.100");
        assert_eq!(ipv4("1.2.3"), None);
        assert_eq!(ipv4("1.2.3.4.5"), None);
        assert_eq!(ipv4("nonsense"), None);
    }

    #[test]
    fn a_drop_is_worth_reporting_only_when_it_is_long_enough_to_matter() {
        let mut net = NetWatch {
            sent: 40,
            lost: 2,
            ..Default::default()
        };
        assert!((net.loss_pct() - 5.0).abs() < 0.01);
        assert!(net.interesting());
        net.drops.push(NetEvent {
            seconds: 6,
            ..Default::default()
        });
        assert_eq!(net.worst_drop(), 6);
    }

    #[test]
    fn stops_add_up_to_one_name_and_a_rhythm() {
        let mut watch = Watch::default();
        watch.dpc_peak = 2.0;
        let stall = |at: i64, name: &str, pct: f64| Stall {
            at,
            at_text: String::new(),
            ms: 900,
            top: name.to_string(),
            top_pct: pct,
            dpc: 1.0,
            cpu: 60.0,
            tops: Vec::new(),
        };
        watch.stalls = vec![
            stall(0, "Overwatch", 13.0),
            stall(600, "Overwatch", 11.0),
            stall(1_200, "Overwatch", 13.0),
        ];
        settle_stalls(&mut watch);
        assert_eq!(watch.culprits.len(), 1);
        assert_eq!(watch.culprits[0].name, "Overwatch");
        assert_eq!(watch.culprits[0].count, 3);
        assert_eq!(watch.culprits[0].pct, 13.0);
        assert_eq!(watch.gap_minutes, 10);
        assert!(watch.suspects.is_empty());
    }

    #[test]
    fn a_burst_averages_what_it_sampled_and_keeps_the_worst() {
        let mut b = Burst::default();
        fold(&mut b, 10.0, 40.0, None);
        fold(&mut b, 30.0, 55.0, Some(("chrome".to_string(), 12.0)));
        fold(&mut b, 20.0, 45.0, Some(("anticheat".to_string(), 61.0)));
        settle_hog(&mut b);
        assert_eq!(b.samples, 3);
        assert!((b.cpu_avg() - 20.0).abs() < f64::EPSILON);
        assert!((b.cpu_max - 30.0).abs() < f64::EPSILON);
        assert!((b.mem_avg() - 46.666_666_666_666_668).abs() < 1e-9);
        assert!((b.mem_max - 55.0).abs() < f64::EPSILON);
        // The hog averaged most over the window, not the one high sample
        assert_eq!(b.hog.as_ref().map(|(n, _)| n.as_str()), Some("anticheat"));
        assert!((b.hog.as_ref().unwrap().1 - 20.333_333_333_333_332).abs() < 1e-9);
    }

    #[test]
    fn one_short_spike_does_not_make_a_process_the_hog() {
        let mut b = Burst::default();
        // Awake for a quarter second is 10 % of a core over the scan, not a limit
        for _ in 0..9 {
            fold(&mut b, 4.0, 40.0, Some(("python".to_string(), 0.0)));
        }
        fold(&mut b, 30.0, 40.0, Some(("python".to_string(), 100.0)));
        settle_hog(&mut b);
        assert_eq!(b.hog, None);
    }

    #[test]
    fn a_steady_consumer_beats_a_louder_one_off() {
        let mut b = Burst::default();
        // 60 % in four of eight samples averages 30 %, a single 100 % sample does not win
        for step in 0..4 {
            fold(&mut b, 40.0, 40.0, Some(("steady".to_string(), 60.0)));
            let spike = if step == 0 { 100.0 } else { 0.0 };
            fold(&mut b, 40.0, 40.0, Some(("spike".to_string(), spike)));
        }
        settle_hog(&mut b);
        assert_eq!(b.hog.as_ref().map(|(n, _)| n.as_str()), Some("steady"));
    }

    #[test]
    fn windows_own_processes_are_never_named_as_the_hog() {
        let mut b = Burst::default();
        for _ in 0..4 {
            fold(&mut b, 40.0, 40.0, Some(("audiodg".to_string(), 90.0)));
            fold(&mut b, 40.0, 40.0, Some(("msedgewebview2".to_string(), 80.0)));
        }
        settle_hog(&mut b);
        assert_eq!(b.hog, None);
    }

    #[test]
    fn one_critical_finding_weighs_more_than_a_dozen_notes() {
        let mut findings = vec![finding("cpuHigh", "warn", "", "97")];
        assert_eq!(score(&findings), 92);
        findings.push(finding("hardware", "crit", "WHEA", "3"));
        assert_eq!(score(&findings), 70);
        findings.push(finding("uptime", "info", "", "20"));
        assert_eq!(score(&findings), 68);
        // Twenty findings still never read as a dead machine
        let many: Vec<Finding> = (0..20)
            .map(|_| finding("hardware", "crit", "WHEA", "1"))
            .collect();
        assert_eq!(score(&many), 5);
    }

    #[test]
    fn heavy_load_is_a_finding_and_normal_load_is_not() {
        let mut b = Burst::default();
        fold(&mut b, 40.0, 60.0, None);
        assert!(load_findings(&b).is_empty());
        fold(&mut b, 97.0, 93.0, None);
        let findings = load_findings(&b);
        let kinds: Vec<&str> = findings.iter().map(|f| f.kind.as_str()).collect();
        assert_eq!(kinds, vec!["cpuHigh", "memHigh"]);
    }

    #[test]
    fn the_event_xml_is_read_without_a_parser() {
        let xml = r#"<Event xmlns="http://schemas.microsoft.com/win/2004/08/events/event"><System><Provider Name="Microsoft-Windows-Kernel-Power" Guid="{331c3b3a}"/><EventID>41</EventID><Level>1</Level><TimeCreated SystemTime="2026-10-20T18:02:11.0000000Z"/></System><EventData><Data Name="BugcheckCode">0</Data><Data Name="BugcheckParameter1">0x0</Data></EventData></Event>"#;
        let event = parse_event(xml).expect("an event");
        assert_eq!(event.id, 41);
        assert_eq!(event.provider, "Microsoft-Windows-Kernel-Power");
        assert_eq!(classify(&event), Some(("restart", "crit")));
        assert_eq!(data_values(xml), vec!["0".to_string(), "0x0".to_string()]);
        // The entry a machine grows every day that means nothing
        assert_eq!(
            classify(&Event {
                id: 10016,
                provider: "Microsoft-Windows-DistributedCOM".to_string(),
                data: Vec::new(),
                named: HashMap::new(),
                at: 0,
            }),
            None
        );
    }

    #[test]
    fn the_wer_archive_is_read_by_label_with_its_sibling_value() {
        // A real archive file, cut to the lines this module reads
        let text = "\u{feff}Version=1\r\nEventType=Bugcheck\r\nEventTime=133721446115508226\r\n\
                    Sig[0].Name=BCCode\r\nSig[0].Value=159\r\n\
                    Sig[1].Name=Parameter1\r\nSig[1].Value=0xffffd48f9a2c5120\r\n";
        let fields = parse_wer(text);
        // The label is a value, the code is the field beside it
        assert_eq!(wer_field(&fields, "bccode").as_deref(), Some("159"));
        assert_eq!(bugcheck_code("159").as_deref(), Some("0x9f"));
        assert_eq!(bugcheck_cause("0x9f"), "bugcheck.0x9f");
        assert_eq!(bugcheck_cause("0xdead"), "bugcheck.unknown");
        // A zero code is not a bugcheck, and neither is nonsense
        assert_eq!(bugcheck_code("0"), None);
        assert_eq!(bugcheck_code("zzz"), None);
    }

    #[test]
    fn an_app_crash_report_names_the_module_that_took_it_down() {
        let text = "EventType=APPCRASH\r\n\
                    Sig[0].Name=Application Name\r\nSig[0].Value=game.exe\r\n\
                    Sig[3].Name=Fault Module Name\r\nSig[3].Value=nvwgf2umx.dll\r\n";
        let fields = parse_wer(text);
        assert_eq!(
            wer_field(&fields, "fault module name").as_deref(),
            Some("nvwgf2umx.dll")
        );
        // The application is the victim, not the culprit, so it is not reported here
        assert_eq!(
            wer_field(&fields, "application name").as_deref(),
            Some("game.exe")
        );
    }

    #[test]
    fn forty_crashes_of_one_program_are_one_finding_named_after_the_program() {
        // Events from a minute ago are fresh, which the past rule would otherwise take away
        let now = 1_790_000_000;
        let at = now - 60;
        let crash = |app: &str| Event {
            id: 1000,
            provider: "Application Error".to_string(),
            data: vec![app.to_string()],
            named: HashMap::new(),
            at,
        };
        let mut events: Vec<Event> = (0..40).map(|_| crash("C:\\Apps\\Game\\game.exe")).collect();
        events.push(Event {
            id: 1001,
            provider: "Microsoft-Windows-WER-SystemErrorReporting".to_string(),
            data: vec!["0x0000009f".to_string()],
            named: HashMap::new(),
            at,
        });
        let findings = event_findings(&events, now, None);
        assert_eq!(findings.len(), 2);
        // Sorted loudest first, so the critical one leads
        assert_eq!(findings[0].kind, "bugcheck");
        assert_eq!(findings[0].severity, "crit");
        assert_eq!(findings[0].subject, "0x0000009f");
        assert_eq!(findings[1].kind, "appCrash");
        assert_eq!(findings[1].value, "40");
        // A path on a card is its last segment
        assert_eq!(findings[1].subject, "game.exe");
    }
}
