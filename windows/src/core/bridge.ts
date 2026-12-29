// Thin wrapper over the Tauri commands and events; a no-op in a plain browser.

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { HealthReport, Settings, SweepAction, SweepFreed, SweepReport, WatchReport } from "./state";

export const IS_TAURI =
  typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

async function call<T>(cmd: string, args?: Record<string, unknown>): Promise<T | null> {
  if (!IS_TAURI) return null;
  try {
    return await retrying(() => invoke<T>(cmd, args));
  } catch (err) {
    console.error(`[oczi] ${cmd} failed`, err);
    return null;
  }
}

export interface BootInfo {
  settings: Settings;
  /** Logical screen rect of the monitor the island lives on. */
  screen: { x: number; y: number; width: number; height: number; scale: number };
  version: string;
}

/** One display the monitor picker can pin the island to */
export interface MonitorOption {
  /** The value settings.screen stores to pin this display */
  key: string;
  number: number | null;
  /** The raw device name, e.g. \\.\DISPLAY2 */
  name: string | null;
  width: number;
  height: number;
  scale: number;
  primary: boolean;
}

/** A published release newer than the one running */
export interface UpdateInfo {
  version: string;
  url: string;
}

/** One game's prices as Rust reports them; amounts are strings, never converted */
/** One package the debloat window can offer, and how safe it is to take away. */
export interface DebloatItem {
  name: string;
  tier: "safe" | "careful";
}

/** What a removal did, asked of Windows afterwards */
export interface DebloatRemoval {
  removed: string[];
  failed: string[];
  took: number;
}

export interface DebloatRemoved {
  name: string;
  at: number;
}

/** Memory integrity and hardware virtualization as Windows has them now */
export interface SecurityState {
  integrity: boolean;
  virtualization: boolean;
}

/** Game Bar and capture switches read from Windows; policy is null when unset */
export interface GameBarState {
  installed: boolean;
  version: string | null;
  capture: boolean;
  policy: boolean | null;
  needsAdmin: boolean;
}

/** One Windows setting; needsAdmin means the machine level refused the write */
export interface TweakState {
  id: string;
  group: "explorer" | "taskbar" | "privacy";
  on: boolean;
  admin: boolean;
  needsAdmin: boolean;
  restart: boolean;
  /** Empty for a switch; otherwise the segmented control values, in order */
  choices: number[];
  value: number | null;
}

/** One change this app made; was is null when the value did not exist before */
export interface TweakChange {
  id: string;
  at: number;
  was: number | null;
  on: boolean;
}

export interface StartupEntry {
  name: string;
  source: string;
  command: string;
  on: boolean;
  missing: boolean;
  id?: string;
  hint?: string;
}

/** What is sitting in the temp folder and the Recycle Bin. */
export interface CleanSizes {
  temp: number;
  recycle: number;
  recycleItems: number;
}

export interface CleanFreed {
  temp: number;
  recycle: number;
  skipped: number;
}

export interface PricesOffer {
  title: string;
  appId: number;
  image: string | null;
  currency: string;
  best: string | null;
  bestFrom: "retail" | "keyshops" | null;
  retail: string | null;
  keyshops: string | null;
  historicalRetail: string | null;
  historicalKeyshops: string | null;
  url: string | null;
  /** Steam score from the store page: 1..9, 9 being Overwhelmingly positive */
  reviewScore: number | null;
  reviewPositive: number | null;
  reviewNegative: number | null;
}

/** One output the mixer can play an app on */
export interface MixerDevice {
  id: string;
  name: string;
  isDefault: boolean;
  /** The output's own slider, 0-100 */
  volume: number;
}

/** One app with a sound session right now, read from Windows */
export interface MixerApp {
  pid: number;
  exe: string;
  name: string;
  volume: number;
  muted: boolean;
  playing: boolean;
  /** The output its active session sits on */
  deviceId: string;
  /** The output Windows keeps for it, "" when it follows the default */
  routedTo: string;
  /** The program's own icon as a PNG data URL, "" when Windows gave none */
  icon: string;
}

export interface MixerSnapshot {
  canRoute: boolean;
  devices: MixerDevice[];
  apps: MixerApp[];
  error: string | null;
}

export const Bridge = {
  boot: () => call<BootInfo>("boot"),

  /** Prices for a title: Steam finds it, gg.deals prices it. Throws the reason */
  pricesLookup: (title: string) => callOrThrow<PricesOffer>("prices_lookup", { title }),

  healthScan: (deep: boolean) => callOrThrow<HealthReport>("health_scan", { deep }),

  /** One freeze watch: samples once a second for minutes and reports the gaps */
  healthWatch: (minutes: number) => callOrThrow<WatchReport>("health_watch", { minutes }),

  /** Stops the running watch; it returns what it saw so far */
  healthWatchCancel: () => call<void>("health_watch_cancel"),

  healthLastWatch: () => call<WatchReport>("health_last_watch"),

  /** Verdict of the last scan, what the PC pill shows first */
  healthLast: () => call<HealthReport>("health_last"),

  /** The one repair the report can offer, after the user pressed its button */
  healthFix: (action: string, arg: string) => callOrThrow<string>("health_fix", { action, arg }),

  /** Packages Windows ships that the catalogue offers, as installed now */
  debloatList: () => callOrThrow<DebloatItem[]>("debloat_list"),

  /** Removes the ticked packages and reports what Windows says is gone */
  debloatRemove: (names: string[]) => callOrThrow<DebloatRemoval>("debloat_remove", { names }),

  debloatHistory: () => call<DebloatRemoved[]>("debloat_history"),

  /** Game Bar and capture switches as Windows has them now */
  gamebarStatus: () => callOrThrow<GameBarState>("gamebar_status"),

  /** Capture on or off at both levels; the answer is a fresh reading */
  gamebarCapture: (on: boolean) => callOrThrow<GameBarState>("gamebar_capture", { on }),

  gamebarPolicyElevated: (on: boolean) =>
    callOrThrow<GameBarState>("gamebar_policy_elevated", { on }),

  /** Reinstalls Game Bar from the Store, the only honest undo */
  gamebarInstall: () => callOrThrow<GameBarState>("gamebar_install"),

  /** Recording off, then the package; the list refuses this name on purpose */
  gamebarUninstall: () => callOrThrow<GameBarState>("gamebar_uninstall"),

  tweaksList: () => callOrThrow<TweakState[]>("tweaks_list"),

  /** Memory integrity and virtualization as Windows has them now */
  securityStatus: () => callOrThrow<SecurityState>("security_status"),

  /** One switch, both directions; the answer is the whole table re-read. */
  tweakSet: (id: string, on: boolean) => callOrThrow<TweakState[]>("tweak_set", { id, on }),
  tweakChoose: (id: string, value: number) => callOrThrow<TweakState[]>("tweak_choose", { id, value }),

  tweakReset: (id: string) => callOrThrow<TweakState[]>("tweak_reset", { id }),

  /** The same write through one UAC prompt, for a machine-level row. */
  tweakElevated: (id: string, on: boolean) =>
    callOrThrow<TweakState[]>("tweak_elevated", { id, on }),

  tweakUndo: (id: string) => callOrThrow<TweakState[]>("tweak_undo", { id }),

  tweaksHistory: () => call<TweakChange[]>("tweaks_history"),

  tweaksElevatedProbe: () => call<boolean>("tweaks_elevated_probe"),

  /** Restarts Explorer; half of these settings only read at startup */
  restartExplorer: () => callOrThrow<void>("restart_explorer"),

  startupList: () => callOrThrow<StartupEntry[]>("startup_list"),

  /** Flips one entry the way Task Manager does, then re-reads the list. */
  startupSet: (name: string, on: boolean, id = "") =>
    callOrThrow<StartupEntry[]>("startup_set", { id, name, on }),

  cleanScan: () => callOrThrow<CleanSizes>("clean_scan"),

  /** Empties both and reports the measured difference */
  cleanRun: () => callOrThrow<CleanFreed>("clean_run"),

  /** Caches and update leftovers, category by category, apart from the two piles above */
  sweepScan: () => callOrThrow<SweepReport>("sweep_scan"),

  /** Sweeps one category, or `safe` for all of them under one prompt; reports what stayed too */
  sweepRun: (id: SweepAction) => callOrThrow<SweepFreed>("sweep_run", { id }),

  /** Sweeps exactly the ticked safe categories under one prompt */
  sweepSelected: (ids: string[]) => callOrThrow<SweepFreed>("sweep_selected", { ids }),

  openPcWindow: (which: "health" | "debloat") => call<void>("open_pc_window", { which }),

  /** Outputs and apps right now; where an app plays lives in Windows, not in Oczi */
  mixerSnapshot: () => call<MixerSnapshot>("mixer_snapshot"),

  /** Moves an app to an output, "" puts it back on the system default */
  mixerRoute: (pid: number, device: string) => callOrThrow<void>("mixer_route", { pid, device }),

  mixerVolume: (pid: number, percent: number) => call<void>("mixer_volume", { pid, percent }),

  mixerMute: (pid: number, muted: boolean) => call<void>("mixer_mute", { pid, muted }),

  /** An output's own loudness */
  mixerDeviceVolume: (id: string, percent: number) =>
    call<void>("mixer_device_volume", { id, percent }),

  /** Makes an output the one Windows plays to by default */
  mixerSetDefault: (id: string) => callOrThrow<void>("mixer_set_default", { id }),

  /** Remembers which output sits where after the default one */
  mixerSetOrder: (ids: string[]) => callOrThrow<void>("mixer_set_order", { ids }),

  /** Seconds left before another bug report may be sent */
  reportCooldown: () => call<number>("report_cooldown"),

  /** Sends a bug report or an idea; rejects with a token the form turns into words */
  reportSend: (text: string) => callOrThrow<void>("report_send", { text }),


  listMonitors: () => call<MonitorOption[]>("list_monitors"),

  /** A newer release than the running one, or null; checked once per launch */
  checkUpdate: () => call<UpdateInfo>("check_update"),

  /** Checks and downloads right away; progress arrives as update-progress events */
  checkUpdateNow: () =>
    callOrThrow<{ status: string; version: string }>("check_update_now"),

  /** Records that this version's card has been shown, so it appears once. */
  markVersionSeen: (version: string) => call<void>("mark_version_seen", { version }),

  saveSettings: (settings: Settings) => call<void>("save_settings", { settings }),

  /** Only the two countdowns: a stale page cannot write its defaults over the file */
  setIntervals: (intervals: { autoClose?: number; notchHide?: number }) =>
    call<void>("set_intervals", { autoClose: intervals.autoClose, notchHide: intervals.notchHide }),

  /** Shrink to the invisible wake strip, or back to full */
  setCollapsed: (collapsed: boolean) => call<void>("set_collapsed", { collapsed }),

  /** Folded with nothing near it; slows card-only pollers, never a click or chord */
  setAsleep: (asleep: boolean) => call<void>("set_asleep", { asleep }),

  /** The PC card is on screen, its sampler is the only one that runs this often */
  setPcWatch: (on: boolean) => call<void>("set_pc_watch", { on }),

  /** Whether a fullscreen app owns the island display, asked at boot */
  islandFullscreen: () => call<boolean>("island_fullscreen"),

  /** Slides the island along the top; persist writes it down */
  setIslandAnchor: (anchor: number, persist: boolean) =>
    call<void>("set_island_anchor", { anchor, persist }),

  /** Island rect in window coords; click-through comes from the Rust cursor poll */
  setIslandRect: (x: number, y: number, width: number, height: number) =>
    call<void>("set_island_rect", { x, y, width, height }),

  /** Files are taken only while the plus tab is on screen */
  setAcceptDrops: (accept: boolean) => call<void>("set_accept_drops", { accept }),

  focusWindow: (focused: boolean) => call<void>("focus_window", { focused }),

  reposition: () => call<void>("reposition"),

  openUrl: (url: string) => call<void>("open_url", { url }),

  quit: () => call<void>("quit_app"),

  /** Closes Oczi so the installer can run; Rust brings back the new build */
  installNow: () => call<void>("install_now"),

  openSettingsWindow: () => call<void>("open_settings_window"),

  /** Writes to %LOCALAPPDATA%\Oczi\oczi.log, next to the Rust lines. */
  log: (message: string) => call<void>("log_line", { message }),

  // ── Chat, files, secrets ──────────────────────────────────────────────────
  /** One chat turn; the API key and file bytes never leave Rust */
  chatSend: (query: string, context: ChatContext | null) =>
    callOrThrow<{ text: string; notice?: string | null }>("chat_send", { query, context }),
  chatReset: () => call<void>("chat_reset"),
  /** Freezes the desktop and shows the selection overlay; snip-done carries the result */
  /** pinMode keeps the crop on screen instead of handing it to the chat */
  beginSnip: (pinMode?: boolean) =>
    callOrThrow<void>("begin_snip", { pinMode: pinMode ?? false }),
  /** Drops an unsent screenshot; the chip button takes the file with it */
  snipDrop: () => call<boolean>("drop_snip"),
  /** A PNG data URL pasted with Ctrl+V; becomes the waiting screenshot */
  pasteImage: (data: string) =>
    callOrThrow<{ width: number; height: number }>("paste_image", { data }),
  /** Corner drag: a temporary window size, and 0,0 back to the panel */
  resizeIsland: (width: number, height: number) =>
    call<void>("resize_island", { width, height }),
  ingestFile: (path: string) => callOrThrow<DroppedFile>("ingest_file", { path }),
  /** Only ever tells you whether a key exists, never its value. */
  secretPresent: (key: string) => call<boolean>("secret_present", { key }),
  /** A non-secret setting, read back for display */
  secretValue: (key: string) => call<string | null>("secret_value", { key }),
  secretSet: (key: string, value: string) => callOrThrow<void>("secret_set", { key, value }),
  secretClear: (key: string) => callOrThrow<void>("secret_clear", { key }),

  // ── Integrations ──────────────────────────────────────────────────────────
  refreshIntegration: (id: string) => call<void>("refresh_integration", { id }),

  /** Writes Oczi's hooks into ~/.claude/settings.json (backup taken, user's hooks untouched) */
  claudeHooksInstall: () =>
    callOrThrow<{ added: number; backup: string | null; settingsPath: string }>("claude_hooks_install"),

  /** Removes only Oczi's hook entries again */
  claudeHooksRemove: () =>
    callOrThrow<{ removed: number; settingsPath: string }>("claude_hooks_remove"),

  /** Writes the small Hermes plugin that reports sessions to Oczi */
  hermesPluginInstall: () =>
    callOrThrow<{ path: string; enableCommand: string }>("hermes_plugin_install"),
  /** Opens the configured n8n instance in the browser. */
  openN8n: () => call<void>("open_n8n"),

  /** Transport buttons: toggle, next or prev */
  mediaControl: (action: "toggle" | "next" | "prev") =>
    call<void>("media_control", { action }),

  /** The playing app's own volume, 0–100, for the music card's slider */
  mediaVolumeGet: () => call<number | null>("media_volume_get"),
  mediaVolume: (percent: number) => call<void>("media_volume", { percent }),

  /** Stops the integration pollers, not just the island */
  setPaused: (paused: boolean) => call<void>("set_paused", { paused }),

  reminderAdd: (text: string, at: string, repeat: string | null = null) =>
    callOrThrow<{ id: number; text: string; at: number }>("reminder_add", { text, at, repeat }),

  /** Called once the reminder listener is wired; nothing shows before this */
  remindersReady: () => call<void>("reminders_ready"),

  reminderDone: (id: number) => call<number | null>("reminder_done", { id }),

  /** Called once the routine listener is wired, before any card is emitted */
  routinesReady: () => call<void>("routines_ready"),

  /** Report read: a one-off is done, a repeat only loses the report */
  routineDone: (id: number) => call<boolean>("routine_done", { id }),

  /** Runs one now; the card reports it like any other run */
  routineRunNow: (id: number) => callOrThrow<void>("routine_run_now", { id }),
};

export interface IntegrationUpdate {
  id: string;
  data: Record<string, unknown>;
  error: string | null;
  event: { success: boolean; label: string; detail: string | null } | null;
}

export type ChatContext =
  | { kind: "file"; name: string; path: string }
  | { kind: "window"; appName: string; title: string; url?: string }
  | { kind: "image"; name: string };

/** Snip dimensions only; the pixels stay in Rust */
export interface SnipInfo {
  width: number;
  height: number;
  bytes: number;
}

export interface DroppedFile {
  name: string;
  path: string;
  size: number;
}

/** A reminder that has come due: Rust kept the time, the island shows the card. */
export interface ReminderEvent {
  id: number;
  text: string;
  at: number;
  atText: string;
  lateSeconds: number;
  /** Already due at launch, so it came up while the app could not show it */
  missed: boolean;
  /** `daily`, `weekdays`, `weekly` or `monthly` when it comes back; absent for a one-off. */
  repeat?: "daily" | "weekdays" | "weekly" | "monthly";
}

/** A routine that has just run or checked something: Rust did the work, the island reports it */
export interface RoutineEvent {
  id: number;
  label: string;
  atText: string;
  lateSeconds: number;
  /** It never ran: due while Oczi was off, or a run was interrupted */
  missed: boolean;
  repeat?: string;
  /** One per step, in run order; arg is the name it acted on, found what a check learned */
  outcomes: { tool: string; arg: string; ok: boolean; found?: string }[];
  /** A missed routine opens a program: the card asks about launching it */
  opensApp: boolean;
}

/** Like call, but surfaces the error so the UI can show it */
async function callOrThrow<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  if (!IS_TAURI) throw new Error("not running inside Oczi");
  return retrying(() => invoke<T>(cmd, args));
}

/** Tauri rejects this while the window is rebuilt; one retry, then the caller sees it */
const WEBVIEW_GONE = "failed to acquire webview reference";

async function retrying<T>(run: () => Promise<T>): Promise<T> {
  try {
    return await run();
  } catch (err) {
    if (!String(err).includes(WEBVIEW_GONE)) throw err;
    console.warn("[oczi] webview was mid-rebuild, asking again");
    await new Promise((done) => setTimeout(done, 150));
    return run();
  }
}

export type BridgeEvent =
  | { name: "cursor"; payload: { x: number; y: number } }
  | { name: "tray"; payload: string }
  | { name: "hotkey"; payload: null }
  | { name: "hotkey-snip"; payload: null }
  | { name: "hotkey-pin"; payload: null }
  | { name: "pin-ask"; payload: { width: number; height: number } }
  | { name: "click-outside"; payload: null }
  | { name: "snip-done"; payload: SnipInfo }
  | { name: "reminder"; payload: ReminderEvent }
  | { name: "routine"; payload: RoutineEvent }
  | { name: "health"; payload: HealthReport }
  | { name: "screen-changed"; payload: null }
  /** A fullscreen app took or gave back the island display */
  | { name: "fullscreen"; payload: { on: boolean } }
  /** Installer progress in bytes; done once the file is checked */
  | { name: "update-progress"; payload: UpdateProgress };

/** Update progress; total 0 means the size is unknown */
export interface UpdateProgress {
  version: string;
  received: number;
  total: number;
  done: boolean;
}

export interface DragDropPayload {
  type: "enter" | "over" | "drop" | "leave";
  paths?: string[];
}

/** Files dropped on the island, raised by Rust from WM_DROPFILES; see own_file_drops */
export async function onDragDrop(handler: (e: DragDropPayload) => void) {
  if (!IS_TAURI) return () => {};
  return listen<DragDropPayload>("drag", (event) => handler(event.payload));
}

export async function onEvent<T>(name: string, handler: (payload: T) => void) {
  if (!IS_TAURI) return () => {};
  return listen<T>(name, (e) => handler(e.payload));
}
