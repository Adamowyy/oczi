// App state: mirror of AppState.swift, the parts the island needs

import type { BotEmoteName, BotStateName, IslandMode, IslandViewName } from "./layout";
import type { PricesOffer, UpdateProgress } from "./bridge";
import type { EyeShape } from "../bot/engine";
import type { Lang } from "./i18n";

export type PillBadge = "finished" | "error";

export interface AgentTask {
  id: string;
  name: string;
  color: string;
  state: BotStateName;
  stepIndex: number;
  steps: string[];
  isIntegration: boolean;
  emote?: BotEmoteName | null;
  miniEye?: EyeShape | null;
  pillBadge?: PillBadge | null;
}

export interface ChatMessage {
  id: number;
  role: "user" | "assistant";
  content: string;
}

export type PromptContext =
  | { kind: "window"; appName: string; title: string; url?: string }
  | { kind: "file"; name: string; path?: string };

export interface ResultItem {
  label: string;
  detail: string;
  url?: string;
}

export interface SearchResult {
  title: string;
  items: ResultItem[];
  note?: string;
}

/** A reminder that came due: Rust reminder event, shaped for the card */
export interface DueReminder {
  id: number;
  text: string;
  atText: string;
  lateSeconds: number;
  /** Already due at launch, so it came up while the app was not running */
  missed: boolean;
  /** daily, weekdays, weekly, monthly or every:N; absent for a one-off */
  repeat?: string;
}

/** One step of a routine that just ran; the card translates the verb */
export interface RoutineStep {
  tool: string;
  arg: string;
  ok: boolean;
  /** What a check step found; absent for a machine action */
  found?: string;
}

/** A routine that just ran: Rust routine event, same slot as a reminder */
export interface DueRoutine {
  id: number;
  label: string;
  atText: string;
  lateSeconds: number;
  /** It never ran: due while Oczi was off, or the run was interrupted */
  missed: boolean;
  repeat?: string;
  outcomes: RoutineStep[];
  /** A missed routine opens a program: the card asks about launching it */
  opensApp: boolean;
}

/** One thing a health scan found; kind is a token in the language tables */
export interface HealthFinding {
  kind: string;
  /** past is a fact from before today and does not count against the score */
  severity: "crit" | "warn" | "info" | "past";
  subject: string;
  value: string;
  cause: string;
  /** The app can act on this; the button is only offered, never pressed */
  fixable: boolean;
  action: string;
  arg: string;
}

/** One part of the scan, so the report shows what was looked at too */
export interface HealthCheck {
  id: string;
  state: "ok" | "warn" | "bad" | "skip";
}

/** One scan snapshot, taken when asked; nothing runs in the background */
export interface HealthReport {
  score: number;
  /** Local seconds plus the same moment as text; a stamp cannot be converted here */
  at: number;
  atText: string;
  tookMs: number;
  samples: number;
  cpuAvg: number;
  cpuMax: number;
  memAvg: number;
  memMax: number;
  /** Logical processors: a process share is of the whole machine, never one core */
  cores: number;
  /** Busiest process during the scan and its share of one core */
  hog: string;
  hogPct: number;
  findings: HealthFinding[];
  checks: HealthCheck[];
  /** Model advice from a deep scan, empty without a key */
  advice: string;
  /** Network line, tested beside a deep scan; absent on a normal scan */
  net?: NetReport;
}

/** One moment the machine stopped, as the watch saw it */
export interface Stall {
  at: number;
  atText: string;
  /** How long the machine was gone past the second the sample was due */
  ms: number;
  /** Process on the processor when it came back, the closest thing to a culprit */
  top: string;
  topPct: number;
  /** Driver time around the stop; high means a driver */
  dpc: number;
  /** Total machine load then, percent */
  cpu: number;
  /** The three busiest programs then; a driver helper shows up second */
  tops: { name: string; pct: number }[];
}

/** Result of one watch: a bounded pass looking for a freeze while it happens */
export interface WatchReport {
  minutes: number;
  started: number;
  startedText: string;
  samples: number;
  cores: number;
  stalls: Stall[];
  cpuAvg: number;
  cpuPeak: number;
  memPeak: number;
  busiest: string;
  busiestPct: number;
  /** Typical spacing between stops, in minutes; zero when there is only one */
  gapMinutes: number;
  /** Driver suites seen, named only when driver time was high */
  suspects: string[];
  /** Peaks of driver and interrupt time: the trace of a driver stutter */
  dpcPeak: number;
  interruptPeak: number;
  cancelled: boolean;
  /** Each name once with its stop count, not one line per stop */
  culprits: { name: string; count: number; pct: number }[];
  /** Stops where driver time, not a program, was the story. */
  driverStalls: number;
  /** Stops where nothing could be named */
  blindStalls: number;
  net: NetReport;
}

/** One bad network moment: a spike or a drop, with what was running then */
export interface NetEventReport {
  at: number;
  atText: string;
  /** How long the bad patch lasted, seconds; zero for a spike */
  seconds: number;
  /** Worst round trip, ms; zero for a drop */
  ms: number;
  /** Busiest program then, the game a session went down with */
  top: string;
}

/** Pings from a watch: gateway for the router half, target for the provider */
export interface NetReport {
  target: string;
  gateway: string;
  sent: number;
  lost: number;
  minMs: number;
  avgMs: number;
  maxMs: number;
  medianMs: number;
  spikes: NetEventReport[];
  drops: NetEventReport[];
  gatewaySent: number;
  gatewayLost: number;
  gatewayMaxMs: number;
}

/** One package the debloat view can offer */
export interface DebloatItem {
  name: string;
  tier: "safe" | "careful";
}

/** Debloat view state, kept here so a repaint cannot lose a tick */
export interface DebloatState {
  items: DebloatItem[];
  history: { name: string; at: number }[];
  ticked: string[];
  loading: boolean;
  busy: boolean;
  /** Names waiting for confirmation, and the outcome of the last run */
  pending: string[];
  result: { removed: string[]; failed: string[]; error?: string } | null;
  /** Which tab is open; packages and settings do not share one strip */
  tab: DebloatTab;
  /** Game Bar state, re-read after every change; mirrors gamebar.rs */
  game: GameBarState | null;
  /** Which control is running, so the others do not race it */
  gameBusy: "capture" | "install" | "remove" | "admin" | null;
  gameNote: { text: string; bad?: boolean } | null;
  /** Windows settings table, read with the list; null until it lands */
  tweaks: TweakState[] | null;
  /** Memory integrity and virtualization, read with the settings */
  security: SecurityState | null;
  /** Which security info panel is open */
  securityInfo: "integrity" | "virtualization" | null;
  tweakBusy: string | null;
  tweakNote: { text: string; bad?: boolean } | null;
  /** Changes this app made, newest first: the undo stack */
  changes: TweakChange[];
  /** Everything Windows would start at logon, and the entry mid-flip. */
  startup: StartupEntry[] | null;
  startupBusy: string | null;
  /** Cleaning tab: what is there now, and what the last sweep freed */
  clean: CleanSizes | null;
  cleanBusy: boolean;
  /** A line under the sizes, so a fast scan still shows it ran */
  cleanNote: { text: string } | null;
  cleanFreed: CleanFreed | null;
  /** Caches and leftovers, measured apart from temp; null until the first scan lands */
  sweep: SweepReport | null;
  sweepBusy: SweepAction | "scan" | null;
  sweepNote: { text: string } | null;
  sweepFreed: SweepFreed | null;
  /** Category ids ticked in the sweep list; null means every safe category is ticked */
  sweepPicked: string[] | null;
  /** Category ids whose "what it removes" line is open */
  sweepOpen: string[];
}

/** Memory integrity and hardware virtualization as Windows reports them */
export interface SecurityState {
  integrity: boolean;
  virtualization: boolean;
}

/** Game Bar as Windows reports it; policy is null when nobody set one */
export interface GameBarState {
  installed: boolean;
  version: string | null;
  capture: boolean;
  policy: boolean | null;
  needsAdmin: boolean;
}

/** The panel tabs: packages, settings, startup and the two piles */
export type DebloatTab = "packages" | "tweaks" | "startup" | "clean";

/** One Windows setting; needsAdmin means the machine level refused the write */
export interface TweakState {
  id: string;
  group: "explorer" | "taskbar" | "privacy";
  on: boolean;
  admin: boolean;
  needsAdmin: boolean;
  restart: boolean;
  /** Empty for a switch; otherwise the values of a segmented control, in order */
  choices: number[];
  value: number | null;
}

/** One change this app made, with the value it replaced (null when absent) */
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

/** One folder or file a manual row would delete, with its own weight */
export interface SweepItem {
  name: string;
  bytes: number;
}

/** Caches and leftovers the cleaning sweep knows, one entry per category. */
export interface SweepCategory {
  id: string;
  bytes: number;
  files: number;
  /** `safe` runs under the safe button, `manual` only by its own button */
  tier: "safe" | "manual";
  /** Clearing it asks Windows for an administrator once */
  admin: boolean;
  /** Could not be measured at all without an administrator */
  blocked: boolean;
  /** Apps holding this cache open right now */
  running: string[];
  /** Folders or files a manual category would delete, biggest first */
  items: SweepItem[];
}

export interface SweepReport {
  categories: SweepCategory[];
  safeBytes: number;
  manualBytes: number;
  elevated: boolean;
}

/** A sweep id: `safe` clears every row on the tab, `selected` only the ticked ones, and the
 *  rest clear a single category by name. */
export type SweepAction = "safe" | "selected" | "leftovers" | "downloads";

/** What one category's pass did, and why the rest stayed. */
export interface SweepPart {
  id: string;
  freed: number;
  files: number;
  locked: number;
  lockedFiles: number;
  denied: number;
  deniedFiles: number;
  /** What the category still weighs afterwards */
  left: number;
}

export interface SweepFreed {
  parts: SweepPart[];
  freed: number;
  files: number;
  left: number;
  locked: number;
  denied: number;
  /** A refused administrator prompt; the plain part still ran */
  error: string | null;
}

/** Both routine report views; the island hides its header for either */
export const ROUTINE_VIEWS: ReadonlySet<IslandViewName> = new Set(["routine", "routineFull", "routineCheck", "routineAsk"]);

/** Views that draw over the whole island and hide the header */
export const HEADERLESS_VIEWS: ReadonlySet<IslandViewName> = new Set([
  "home",
  "prompt",
  "overview",
  "routine",
  "routineFull",
  "routineCheck",
  "routineAsk",
  "update",
  "report",
  "debloat",
  "watch",
  "health",
  "mixer",
]);

/** Slim card unless a step failed, the run was missed or there are 3+ steps */
export function routineView(r: DueRoutine): IslandViewName {
  // A missed routine asks whether to do it now, with its buttons, before anything else
  if (r.missed) return "routineAsk";
  // A check has a finding to read: its own card, taller for the sentence it carries
  if (r.outcomes.some((o) => o.found)) return "routineCheck";
  const failed = r.outcomes.some((o) => !o.ok);
  return failed || r.outcomes.length >= 3 ? "routineFull" : "routine";
}

const task = (
  id: string, name: string, color: string,
): AgentTask => ({
  id, name, color, state: "idle", stepIndex: 0, steps: [], isIntegration: true,
});

/** Same ids, names and colours as macOS */
export const INTEGRATION_AGENTS: AgentTask[] = [
  // The machine itself: no account, no key, no request, so it leads the list
  task("integration_pc", "PC", "#4CC2FF"),
  // One pill for whatever player Windows says is playing; see media.rs
  task("integration_music", "Music", "#F472B6"),
  // Game prices through gg.deals, with the user key, found by title through Steam
  task("integration_prices", "Games", "#E4A11B"),
  // Live Claude Code sessions from its hooks, see agents.rs
  task("integration_claude", "Claude", "#D97757"),
  // Hermes Agent sessions from the plugin the card writes, see agents.rs
  task("integration_hermes", "Hermes", "#A3E635"),
  task("integration_stripe", "Stripe", "#0570DE"),
  task("integration_github", "GitHub", "#F4505E"),
  task("integration_vercel", "Vercel", "#7C5CFF"),
  task("integration_n8n", "n8n", "#F29B38"),
  task("integration_resend", "Resend", "#22C55E"),
  task("integration_notion", "Notion", "#8C8C8C"),
  task("integration_calcom", "Cal.com", "#C9956A"),
];

export const INTEGRATION_IDS = INTEGRATION_AGENTS.map((t) => t.id);

export interface IntegrationInfo {
  data: Record<string, unknown>;
  error: string | null;
  loaded: boolean;
  configured: boolean;
}

export interface Settings {
  soundEnabled: boolean;
  soundVolume: number;
  autoCloseInterval: number;
  /** Seconds the small bar waits before hiding once the cursor leaves */
  notchHideInterval: number;
  /** Where the island sits: 0 left, 0.5 centre, 1 right */
  islandAnchor: number;
  absenceInterval: number;
  activeIntegrations: string[];
  /** primary, cursor, or monitor:<key> for a pinned display */
  screen: string;
  autostart: boolean;
  /** Which provider answers the chat */
  provider: string;
  model: string;
  thinking: boolean;
  hotkey: string;
  snipHotkey: string;
  pinHotkey: string;
  webSearch: boolean;
  /** Quiet over a fullscreen app on the island display only */
  gameMode: boolean;
  /** Top edge wakes the island; off means only the chords get in */
  wakeBand: boolean;
  /** She follows the pointer and her stars orbit; off rests her drawing */
  avatarMotion: boolean;
  searchProvider: string;
  language: Lang;
  terminalEnabled: boolean;
  /** Version whose card was shown; empty on a fresh install. Owned by Rust */
  lastSeenVersion: string;
}

export const DEFAULT_SETTINGS: Settings = {
  soundEnabled: true,
  soundVolume: 0.12,
  autoCloseInterval: 5,
  notchHideInterval: 5,
  islandAnchor: 0.5,
  absenceInterval: 180,
  // Fresh install gets only the two that need no key; the rest are opt-in
  activeIntegrations: ["integration_pc", "integration_music"],
  screen: "primary",
  autostart: false,
  provider: "deepseek",
  model: "deepseek-flash",
  thinking: false,
  hotkey: "Alt+R",
  snipHotkey: "Ctrl+Shift+S",
  pinHotkey: "Ctrl+Shift+P",
  webSearch: true,
  gameMode: true,
  wakeBand: true,
  avatarMotion: true,
  searchProvider: "duckduckgo",
  language: "en",
  terminalEnabled: false,
  lastSeenVersion: "",
};

type Listener = () => void;

class AppState {
  mode: IslandMode = "hidden";
  view: IslandViewName = "overview";

  tasks: AgentTask[] = [];
  focusId: string | null = null;

  stateOverride: BotStateName | null = null;

  /** Cursor in logical screen pixels, origin top-left */
  mouse = { x: 0, y: 0 };
  mouseInIsland = { x: 0, y: 0 };

  isPinned = false;
  paused = false;
  /** The mixer's gear grew the island; the view reads it to label the button */
  mixerExpanded = false;
  /** Fullscreen app on the island display: no wake band, no hover, chord only */
  fullscreen = false;

  uploadProgress = 0;
  uploadDuration = 2.4;
  fileDragOver = false;

  promptContext: PromptContext | null = null;
  droppedFile: { name: string; path: string } | null = null;
  snip: { width: number; height: number } | null = null;
  /** One-off card about this version; set at boot, shown once, then cleared */
  newsMessage: { title: string; body: string } | null = null;
  /** The update downloading now; one slot, since only one installer comes */
  update: UpdateProgress | null = null;
  /** Reminder on the card now; set from the Rust event, cleared when answered */
  reminder: DueReminder | null = null;
  /** Reminders that came due while another card was up; Rust no longer has them */
  queuedReminders: DueReminder[] = [];
  /** Routine report on the card now; only its own button ends it */
  routineReport: DueRoutine | null = null;
  queuedRoutines: DueRoutine[] = [];
  routineShownAt = 0;
  /** When the card appeared; it ignores hiding clicks for a few seconds */
  reminderShownAt = 0;
  noteMessage: string | null = null;

  /** Last watch, read back from disk at boot */
  watch: WatchReport | null = null;
  watching = false;
  /** Watch start time and length live here so a repaint cannot restart the count */
  watchStartAt = 0;
  watchMinutes = 15;
  /** A length picked but not started; the explanation waits for go */
  watchPending: number | null = null;

  debloat: DebloatState | null = null;

  /** Last health scan, from this session or read back from disk */
  health: HealthReport | null = null;
  healthBusy = false;
  healthDeep = false;
  healthError: string | null = null;

  prices: PricesOffer | null = null;
  pricesBusy = false;
  pricesError: string | null = null;
  searchResult: SearchResult | null = null;
  chatHistory: ChatMessage[] = [];
  /** Wall-clock ms of the last chat turn; drives the one-hour session timeout */
  chatLastActivity = 0;
  /** A capsule asked for one tool: the tools view opens its card straight away */
  toolDetail = false;
  /** The Tools card's detail pane is open (a tile or a capsule opened one) */
  toolDetailOpen = false;

  integrations: Record<string, IntegrationInfo> = {};

  lastActivity = performance.now();

  settings: Settings = { ...DEFAULT_SETTINGS };

  private listeners = new Set<Listener>();

  subscribe(fn: Listener): () => void {
    this.listeners.add(fn);
    return () => this.listeners.delete(fn);
  }

  /** Marks the UI dirty; the island re-renders on the next frame. */
  notify() {
    for (const fn of this.listeners) fn();
  }

  get focusTask(): AgentTask | null {
    return this.tasks.find((t) => t.id === this.focusId) ?? this.tasks[0] ?? null;
  }

  get effectiveState(): BotStateName {
    return this.stateOverride ?? this.focusTask?.state ?? "idle";
  }

  get otherTasks(): AgentTask[] {
    return this.tasks.filter((t) => t.id !== this.focusId);
  }

  setFocus(id: string) {
    const t = this.tasks.find((x) => x.id === id);
    if (!t) return;
    this.focusId = id;
    t.pillBadge = null;
    this.notify();
  }

  updateTask(id: string, state: BotStateName) {
    const t = this.tasks.find((x) => x.id === id);
    if (!t) return;
    t.state = state;
    this.notify();
  }

  appendStep(id: string, step: string) {
    const t = this.tasks.find((x) => x.id === id);
    if (!t) return;
    t.steps.push(step);
    if (t.steps.length > 20) t.steps.shift();
    t.stepIndex = t.steps.length - 1;
    this.notify();
  }

  setPillBadge(id: string, badge: PillBadge | null) {
    const t = this.tasks.find((x) => x.id === id);
    if (!t) return;
    t.pillBadge = badge;
    this.notify();
  }

  /** Only the pills switched on in settings, in the order the user arranged them */
  loadIntegrationTasks() {
    const next: AgentTask[] = [];
    for (const id of this.settings.activeIntegrations) {
      const proto = INTEGRATION_AGENTS.find((a) => a.id === id);
      if (!proto) continue;
      const existing = this.tasks.find((t) => t.id === id);
      next.push(existing ?? { ...proto, steps: [] });
    }
    // Same array instance, reordered in place: the tools drag and the home capsules read it
    this.tasks.splice(0, this.tasks.length, ...next);
    if (!this.focusId || !this.tasks.some((t) => t.id === this.focusId)) {
      this.focusId = this.tasks[0]?.id ?? null;
    }
    this.notify();
  }

  toggleIntegration(id: string) {
    const active = this.settings.activeIntegrations;
    if (active.includes(id)) {
      this.settings.activeIntegrations = active.filter((x) => x !== id);
    } else {
      if (active.length >= 6) return;
      this.settings.activeIntegrations = [...active, id];
    }
    this.loadIntegrationTasks();
  }

  defaultView(): IslandViewName {
    return "home";
  }
}

export const State = new AppState();
