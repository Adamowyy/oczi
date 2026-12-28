// The island: DOM shell, sizing animation, Oczi placement, mouse handling.

import { Tracked, Spring, clamp } from "../core/anim";
import { Bridge, IS_TAURI, onDragDrop } from "../core/bridge";
import {
  EXPANDED_CORNER, EXPANDED_W, NOTCH_H, NOTCH_W, PANEL_H, PANEL_W,
  ROUNDED_CORNER, VIEW_LAYOUTS, botGlowColor, botGlowOpacity, botPosition, chatPromptHeight,
  islandSize,
  type IslandMode, type IslandViewName,
} from "../core/layout";
import { Sound } from "../core/sound";
import { State, routineView, ROUTINE_VIEWS } from "../core/state";
import { BotEngine, hexToRGB } from "../bot/engine";
import { Greeting, GREETING_END } from "../bot/greeting";
import { createMiniBot, miniBotCount, miniBotsBusy, pruneMiniBots, syncMiniBotStates, tickMiniBots } from "../bot/minibots";
import { UploadCanvas } from "../upload/canvas";
import { USC, UploadSeq } from "../upload/sequence";
import { buildHeader, buildViews, REMINDER_FULLSCREEN_HOLD_MS, type ViewActions, type ViewHost } from "../views/views";
import { musicPlaying } from "../views/music";

/** What the selection overlay reports; zeros mean the user cancelled */
type SnipBounds = { width: number; height: number; bytes: number };
import { h } from "../views/dom";
import { IslandStateMachine } from "./fsm";

const BOT_OVERHANG = 40;
/** The mixer with its gear pressed: the island and the panel it is drawn in */
const MIXER_OPEN_H = 520;
const MIXER_OPEN_PANEL_H = 540;
/** Same margin as the Rust hit test in island.rs */
const HIT_MARGIN = 14;

/** A click this soon after the card appears is one already on its way */
const REMINDER_GRACE_MS = 3000;
/** Views the island is worked in: typed in or dragged in, so a game taking the screen must not fold them */
const WORK_VIEWS: ReadonlySet<IslandViewName> = new Set<IslandViewName>(["prompt", "feedback", "mixer"]);
/** Idle rate; the engine is clock-driven, so it looks the same at any rate */
const RESTING_FPS = 15;
/** 15 fps was visibly jerky for an open card */
const OPEN_FPS = 30;
/** A minute of the same picture parks the loop, or the GPU never idles */
const PARK_AFTER_MS = 60_000;

/** The three views the drop sequence owns */
const UPLOAD_VIEWS: ReadonlySet<IslandViewName> = new Set(["upload", "uploading", "choose"]);

/** Seconds between the drop and the progress bar filling */
const PRE_PROGRESS = USC.T_PROG_START - USC.T_DROP;

const modeOrder = (m: IslandMode) => (m === "hidden" ? 0 : m === "compact" ? 1 : 2);

/** False for a NaN or a size out of a bad frame, there is nothing to animate from */
const placed = (v: number, max: number) => Number.isFinite(v) && v >= 0 && v <= max;

export class Island {
  readonly fsm = new IslandStateMachine();

  private root: HTMLElement;
  private islandEl!: HTMLElement;
  private clipEl!: HTMLElement;
  private contentEl!: HTMLElement;
  private viewsEl!: HTMLElement;
  private botCanvas!: HTMLCanvasElement;
  private botGlow!: HTMLElement;
/** Last glow values written; the glow is blurred, so a no-change write is not free */
/** False while the island is not drawn */
  private awake = true;
/** True while the card is growing or shrinking */
  private settling = false;
/** One run per waking: the settle it waits for can happen twice */
  private greetingStarted = false;
  private glowColor = "";
  private glowSize = -1;
  private glowPos = { x: -1, y: -1 };
  private glowOpacity = "";
/** Rounded geometry last written */
  private geometryKey = "";
/** Last canvas position written */
  private botPos = { x: -1, y: -1 };
  private greetingCanvas!: HTMLCanvasElement;
  private miniGrid!: HTMLElement;
  private countdown!: HTMLElement;
  private wakeStrip!: HTMLElement;
  /** A brief tinted compact bar after an agent finishes work */
  private peek: { color: string; label: string } | null = null;
  private peekTimer: number | null = null;
/** Corner grip: a drag stretches the island, and a fold clears the size */
  private gripEl!: HTMLElement;
  private resize: { w: number; h: number } | null = null;
  /** The mixer's gear grew the panel; leaving the view hands the size back */
  private mixerExpanded = false;
  private panelAnim: number | null = null;
  private gripShown = false;

  private header!: ViewHost;
  private views!: Map<IslandViewName, ViewHost>;
  private uploadCanvas!: UploadCanvas;

  private width = new Tracked(NOTCH_W);
  private height = new Tracked(0);
  private radius = new Tracked(ROUNDED_CORNER);
  private botCx = new Spring(46);
  private botCy = new Spring(16);
  private botSize = new Spring(10);

  private engine = new BotEngine();
  private greeting = new Greeting();

  private running = false;
  private lastFrame = 0;
  private dirty = true;
  private canvasPx = 0;
  /** Smallest dt of this waking, a negative one is what the log is for */
  private worstDt = Number.POSITIVE_INFINITY;
  private staleFrameLogged = false;

  // Rust starts the window at full size so the launch greeting has room
  private collapsed = false;
  private collapseTimer: number | null = null;
  private wasInIsland = false;
  /** Last shape handed to Rust for the click-through test */
  private pushedRect = { x: -1, y: -1, w: -1, h: -1 };
  private homeCollapseAt: number | null = null;
  private countdownWake: number | null = null;
  private windowSize = "";

  // Bot hover to love
  private botHovering = false;
  /** True once the character was drawn this frame */
  private botShown = false;
  /** At least one redraw of the character is owed before the loop may rest again */
  private botDirty = true;
  /** Everything about the character that can change how she is drawn */
  private botKeyValue = "";
  /** Cursor is on the island, so full frame rate */
  private hovered = false;
  /** Timer that holds a resting island at RESTING_FPS */
  private restTimer: number | null = null;
  /** When the island last had something to draw */
  private stillSince: number | null = null;
  /** The loop parked itself; a wake comes only when what it shows changes */
  private parked = false;
  /** What the last painted frame showed, so a state change can tell a wake is worth it */
  private paintKey = "";
  /** Last asleep value sent to Rust, so it is one call per change and not per frame */
  private asleepReported: boolean | null = null;
  /** Frames that threw, and when the last one was logged */
  private frameErrors = 0;
  private lastFrameError = 0;
  private botHoverTimer: number | null = null;
  private lastLoveTime = 0;
  private botHoverStart = { x: 0, y: 0 };

  private confusedRecovery: number | null = null;
  private prevViewBeforeConfused: IslandViewName = "overview";
  private lastSyncedView: IslandViewName | null = null;

  /** Drop sequence: last tick played, and whether the tick mark has fired */
  private uploadTens = 0;
  private uploadDone = false;

  constructor(root: HTMLElement) {
    this.root = root;
    this.build();
    this.wireFsm();
    this.wireInput();
    this.engine.onDizzy = () => this.handleDizzy();
    this.greeting.onComplete = () => {
      this.greetingStarted = false;
      void Bridge.log(`ui  greeting animation done mode=${State.mode} view=${State.view} fsm=${this.fsm.status()}`);
      this.fsm.greetComplete();
    };
    State.subscribe(() => {
      this.dirty = true;
      // A park must not be woken by every integration sample, only by a real change
      if (this.running) return;
      if (this.parked && this.paintSignature() === this.paintKey) return;
      this.ensureRunning();
    });
  }

  // ── DOM ─────────────────────────────────────────────────────────────────────

  private build() {
    const actions: ViewActions = {
      setView: (v) => this.setView(v),
      snip: () => void this.snipRegion(),
      // Asked for by the chat: hold open while a question is in flight
      holdOpen: (seconds) => this.holdOpen(seconds),
      collapse: () => this.collapse(),
      setFocus: (id) => {
        State.setFocus(id);
        Sound.play("blip");
        // The Games pill leads to its own card, a pill that only lights up is a dead end
        if (id === "integration_prices") {
          this.holdOpen(0);
          this.setView("prices");
        }
        // The PC pill is a page of its own, not a card in the list
        if (id === "integration_pc") {
          this.setView("pc");
        }
      },
      // The open button, same targets as openAgentTarget on macOS
      openTarget: () => {
        const task = State.focusTask;
        if (!task) return;
        const urls: Record<string, string> = {
          integration_resend: "https://resend.com/emails",
          integration_vercel: "https://vercel.com/dashboard",
          integration_github: "https://github.com",
          integration_stripe: "https://dashboard.stripe.com/payments",
          integration_notion: "https://notion.so",
          integration_calcom: "https://app.cal.com/bookings",
        };
        if (task.id === "integration_n8n") void Bridge.openN8n();
        else if (urls[task.id]) void Bridge.openUrl(urls[task.id]);
      },
      openUrl: (url) => {
        if (url) void Bridge.openUrl(url);
      },
      setAutoClose: (s) => {
        State.settings.autoCloseInterval = s;
        this.fsm.homeToPetitDelay = s;
        void Bridge.setIntervals({ autoClose: s });
        State.notify();
      },
      setNotchHide: (s) => {
        State.settings.notchHideInterval = s;
        this.fsm.petitToHiddenDelay = s;
        void Bridge.setIntervals({ notchHide: s });
        State.notify();
      },
      openSettingsWindow: () => void Bridge.openSettingsWindow(),
      healthScan: (deep) => void this.runHealth(deep),
      // A finished watch is a report to read, not a card that folds away
      watchFinished: () => {
        State.isPinned = true;
        // Same road as the chord: by the time a watch ends the island has folded somewhere
        this.revealOrOpen("watch");
        this.holdOpen(0);
      },
      mixerExpand: (expanded) => this.setMixerExpanded(expanded),
      blip: () => Sound.play("blip"),
    };

    this.wakeStrip = h("div", { id: "wake-strip" });
    this.botGlow = h("div", { id: "bot-glow" });
    this.botCanvas = h("canvas", { id: "bot-canvas" });
    this.greetingCanvas = h("canvas", { id: "greeting-canvas" });
    this.miniGrid = h("div", { id: "mini-grid" });
    this.countdown = h("div", { id: "countdown" });

    this.header = buildHeader(actions);
    this.views = buildViews(actions, () => this.animateGeometry(false));
    this.viewsEl = h("div", { id: "views" });
    // home and prompt share one host, so each element is appended once
    const mounted = new Set<HTMLElement>();
    for (const v of this.views.values()) {
      if (mounted.has(v.el)) continue;
      mounted.add(v.el);
      this.viewsEl.append(v.el);
    }
    this.contentEl = h("div", { id: "content" }, this.header.el, this.viewsEl);

    // The sequence draws card, bar and its own Oczi under the header
    this.uploadCanvas = new UploadCanvas({
      ask: () => {
        State.promptContext = State.droppedFile
          ? { kind: "file", name: State.droppedFile.name, path: State.droppedFile.path }
          : null;
        this.setView("prompt");
      },
      cancel: () => this.setView(State.defaultView()),
    });

    this.clipEl = h(
      "div",
      { id: "island-clip" },
      this.greetingCanvas,
      this.uploadCanvas.el,
      this.contentEl,
    );
    this.gripEl = h("div", { id: "resize-grip" });
    // The grip belongs to an open card
    this.gripEl.style.display = "none";
    this.islandEl = h(
      "div",
      { id: "island" },
      this.clipEl,
      this.botGlow,
      this.botCanvas,
      this.miniGrid,
      this.countdown,
      this.gripEl,
    );

    const dpr = Math.min(2, window.devicePixelRatio || 1);
    this.greetingCanvas.width = Math.round(EXPANDED_W * dpr);
    this.greetingCanvas.height = Math.round(150 * dpr);
    this.greetingCanvas.style.width = `${EXPANDED_W}px`;
    this.greetingCanvas.style.height = "150px";

    this.root.append(this.wakeStrip, this.islandEl);
    this.bindDrag();
    this.bindResize();
    this.applyGeometry();
  }

  // ── FSM ─────────────────────────────────────────────────────────────────────

  private wireFsm() {
    this.fsm.homeToPetitDelay = State.settings.autoCloseInterval;
    this.fsm.petitToHiddenDelay = State.settings.notchHideInterval;
    this.fsm.onTransition = (from, to) => {
      switch (to) {
        case "hidden":
          // A view going off screen is a bug, logged so a report comes with evidence
          if (State.mode === "expanded") {
            void Bridge.log(`ui  hidden while ${State.view} was open (fsm from ${from})`);
          }
          this.setMode("hidden");
          break;
        case "petit":
          if (from === "greeting") this.greeting.interrupt();
          else if (from === "hidden") Sound.play("peek");
          this.setMode("compact");
          if (from === "greeting") {
            void Bridge.log("ui  greeting folded");
            State.view = State.defaultView();
          }
          // Rust drops a fired reminder from its list, so a card painted over is gone
          if (from === "greeting" && State.reminder) this.alert("reminder");
          else if (from === "greeting" && State.newsMessage) {
            // The version card has a button, so it waits rather than counting down
            State.isPinned = true;
            this.alert("whatsnew");
          }
          if (!this.wasInIsland) this.fsm.mouseLeft();
          break;
        case "home": {
          // A waiting reminder takes the stage first, then news, then an update
          const view: IslandViewName = State.reminder
            ? "reminder"
            : State.newsMessage
              ? "whatsnew"
              : State.update?.done && State.view !== "update"
                ? "update"
                : State.defaultView();
          this.expand(view);
          // The splash handed over, so nothing may think a greeting is still running
          if (from === "greeting") {
            this.greetingStarted = false;
            void Bridge.log(`ui  greeting handed over to ${view}`);
          }
          // A card coming back is still waiting for an answer, so no countdown
          if (view === "reminder") {
            State.isPinned = true;
            this.fsm.pinned = true;
          }
          if (!this.wasInIsland) this.fsm.mouseLeft();
          break;
        }
        case "greeting":
          this.expand("greeting");
          void Bridge.log("fsm -> greeting");
          this.startGreetingWhenSettled();
          break;
      }
      State.notify();
    };
  }

  launch() {
    this.fsm.launch();
    this.watchGreeting();
    // Rust sizes the window as PANEL_W times scale; a mismatch clips the right column
    const note = () => {
      const size = `${window.innerWidth}x${window.innerHeight}@${window.devicePixelRatio}`;
      if (size === this.windowSize) return;
      this.windowSize = size;
      void Bridge.log(`island window ${size}`);
    };
    // Rust sets the real size after boot, so every resize re-measures
    window.addEventListener("resize", () => {
      note();
      this.animateGeometry(false);
    });
    note();
  }

  /** Hands over even if the splash never ended, a welcome screen stuck is the app stuck */
  private watchGreeting() {
    window.setTimeout(() => {
      if (this.fsm.state !== "greeting") return;
      void Bridge.log("ui  greeting outlived its clock — handing over to the main screen");
      this.greetingStarted = false;
      this.fsm.greetComplete();
    }, (GREETING_END + 1.2) * 1000);
  }

  // ── Mode / view ─────────────────────────────────────────────────────────────

  private setMode(mode: IslandMode) {
    const prev = State.mode;
    if (mode === prev) return;
    State.mode = mode;
    if (mode === "expanded") Sound.play("open");
    if (prev === "expanded") {
      Sound.play("close");
      // A pin left behind here would refuse to arm the fold-away countdown
      State.isPinned = false;
      this.fsm.pinned = false;
      this.sticky = false;
      void Bridge.focusWindow(false);
    }
    if (mode !== "expanded") {
      this.engine.resetMorph();
      // Nothing may believe the greeting is still playing, or the next launch skips it
      this.greetingStarted = false;
      // Left running it keeps the frame loop awake, and a hidden island must cost nothing
      UploadSeq.deactivate();
      // A fold leaves the upload flow, so Rust must stop offering the copy cursor
      this.uploadPin = false;
      void Bridge.setAcceptDrops(false);
      // A stretched island is temporary, the fold hands the panel back
      if (this.mixerExpanded) {
        this.mixerExpanded = false;
        State.mixerExpanded = false;
        if (this.panelAnim != null) {
          window.cancelAnimationFrame(this.panelAnim);
          this.panelAnim = null;
        }
      }
      if (this.resize) {
        this.resize = null;
        void Bridge.resizeIsland(0, 0);
      }
    }
    if (mode !== "compact" && this.peek) {
      this.peek = null;
      if (this.peekTimer !== null) {
        window.clearTimeout(this.peekTimer);
        this.peekTimer = null;
      }
    }
    this.updateWindowCollapsed();
    this.animateGeometry(modeOrder(mode) < modeOrder(prev));
    State.notify();
  }

  /** True while the drop sequence owns the island body. */
  private get uploadActive(): boolean {
    return State.mode === "expanded" && UploadSeq.isActive && UPLOAD_VIEWS.has(State.view);
  }

  /** Navigating out of the drop flow ends the sequence, as on macOS. */
  private stopSequenceIfLeaving(view: IslandViewName) {
    if (UploadSeq.isActive && !UPLOAD_VIEWS.has(view)) UploadSeq.deactivate();
  }

  expand(view: IslandViewName) {
    // A waiting reminder keeps the stage unless the view asked for on purpose
    if (State.reminder && (view === "home" || view === "prompt")) {
      void Bridge.log(`expand ${view} -> reminder #${State.reminder.id}`);
      view = "reminder";
      // The card is back, so it is waiting to be read rather than counted down
      State.isPinned = true;
      this.fsm.pinned = true;
    }
    // A missed routine waiting on its question keeps the stage the same way
    if (State.routineReport?.missed && (view === "home" || view === "prompt")) {
      void Bridge.log(`expand ${view} -> missed routine #${State.routineReport.id}`);
      view = "routineAsk";
      State.isPinned = true;
      this.fsm.pinned = true;
    }
    this.stopSequenceIfLeaving(view);
    // Tell the FSM first, left in petit it keeps the countdown and folds the open view
    if (this.fsm.state === "greeting") this.greeting.interrupt();
    if (this.fsm.settleOpen()) {
      void Bridge.log(`ui  open ${view} — bar hide countdown cancelled`);
    }
    State.view = view;
    if (view !== "mixer") this.dropMixer();
    this.syncDropPin(view);
    if (State.mode !== "expanded") this.setMode("expanded");
    else this.animateGeometry(false);
    State.lastActivity = performance.now();
    this.homeCollapseAt = null;
    this.armCountdownWake();
    State.notify();
  }

  setView(view: IslandViewName) {
    this.stopSequenceIfLeaving(view);
    if (State.mode !== "expanded") {
      this.fsm.forceHome();
      State.view = view;
      this.syncDropPin(view);
      this.animateGeometry(false);
      State.notify();
      return;
    }
    const grew = VIEW_LAYOUTS[view].height >= VIEW_LAYOUTS[State.view].height;
    State.view = view;
    if (view !== "mixer") this.dropMixer();
    this.syncDropPin(view);
    State.lastActivity = performance.now();
    this.animateGeometry(!grew);
    State.notify();
  }

  /** Folds a transient card away by itself; four seconds is enough to see the tick */
  autoFoldIn(view: IslandViewName, seconds = 4) {
    window.setTimeout(() => {
      if (State.view !== view || State.mode !== "expanded") return;
      void Bridge.log(`ui  ${view} card folded after ${seconds}s`);
      this.collapse();
    }, seconds * 1000);
  }

  /** A queued report takes the card now; Rust has already removed it from its list */
  private showQueuedRoutine() {
    if (State.routineReport || State.reminder) return;
    const next = State.queuedRoutines.shift();
    if (!next) return;
    State.routineReport = next;
    State.routineShownAt = performance.now();
    const view = routineView(next);
    void Bridge.log(`routine #${next.id} report shown ${view} (${State.queuedRoutines.length} more)`);
    if (next.missed) {
      // It waits for the answer to its question, like a reminder does
      State.isPinned = true;
      this.alert(view);
      this.holdOpen(0);
      return;
    }
    this.alert(view);
    this.autoFoldIn(view);
  }

  /** One health scan on demand, never on a timer, nothing survives it */
  private async runHealth(deep: boolean) {
    if (State.healthBusy) return;
    State.healthBusy = true;
    State.healthDeep = deep;
    State.healthError = null;
    State.notify();
    try {
      const report = await Bridge.healthScan(deep);
      State.health = report;
      State.healthBusy = false;
      void Bridge.log(
        `health scan${deep ? " deep" : ""}: ${report.score}% ${report.findings.length} findings`,
      );
      // Started from the report, the scan ends in the report
      if (State.view === "report") {
        State.isPinned = true;
        this.holdOpen(0);
        return;
      }
      // Its own buttons close it, so it waits instead of folding away
      State.isPinned = true;
      this.alert("health");
      this.holdOpen(0);
    } catch (e) {
      State.healthBusy = false;
      State.healthError = e instanceof Error ? e.message : String(e);
      State.notify();
      void Bridge.log(`health scan failed: ${State.healthError}`);
    }
  }

  collapse() {
    // The update card is not dismissed by a click or Esc, its two buttons are the way out
    if (State.view === "update" && State.update) return;
    if (State.view === "whatsnew" && State.isPinned) return;
    // A note is a message, once folded it is read, and Esc has to be able to drop it
    if (State.view === "note") {
      State.noteMessage = null;
      State.view = State.defaultView();
    }
    // The version card has been read once the island folds, it must not come back
    if (State.view === "whatsnew") {
      State.newsMessage = null;
      State.view = State.defaultView();
    }
    // Only its buttons end a reminder; a fullscreen game may swipe it after the countdown
    if (State.view === "reminder") {
      if (State.reminder) {
        if (!this.reminderMayGo()) return;
        this.answerReminder("put away with a click in a fullscreen app");
        // A second reminder that waited takes the card now
        if (State.reminder) return;
      }
      State.view = State.defaultView();
    }
    // Folding is how a routine report is read, and Rust closes the record right there
    if (ROUTINE_VIEWS.has(State.view)) {
      if (State.routineReport) {
        // A missed routine asks a question only its two buttons answer
        if (State.routineReport.missed) return;
        if (performance.now() - State.routineShownAt < REMINDER_GRACE_MS) return;
        void Bridge.routineDone(State.routineReport.id);
        void Bridge.log(`routine #${State.routineReport.id} report folded away`);
        State.routineReport = null;
      }
      State.view = State.defaultView();
    }
    State.isPinned = false;
    this.fsm.pinned = false;
    // Drive the FSM, or it keeps believing the island is open and clicks do nothing
    this.fsm.forcePetit();
    // Then trust the mode: a transition to the state it is already in is a no-op
    if (State.mode !== "compact") this.setMode("compact");
    // The window is taken back by hand, the geometry animation only starts on request
    this.animateGeometry(true);
    // Whatever report waited behind the card that just went takes it now
    this.showQueuedRoutine();
  }

  /** A click in the game counts only once the card has been readable for a moment */
  private reminderMayGo(): boolean {
    if (!State.fullscreen || !State.reminder) return false;
    return performance.now() - State.reminderShownAt >= REMINDER_FULLSCREEN_HOLD_MS;
  }

  /** Ends the reminder the way Jasne does, then the next queued one takes the stage */
  private answerReminder(reason: string) {
    const done = State.reminder;
    if (done) void Bridge.reminderDone(done.id);
    const next = State.queuedReminders.shift() ?? null;
    State.reminder = next;
    State.reminderShownAt = performance.now();
    // Logged: this card is the only thing that can lose a reminder the file still holds
    void Bridge.log(
      `reminder ${done ? `#${done.id}` : "card"} ${reason}${next ? ` — #${next.id} next` : ""}`,
    );
    if (!next) return;
    this.holdOpen(0);
    State.notify();
  }

  /** Holds the island open, 0 means indefinitely, so a question is not folded away */
  holdOpen(seconds: number) {
    State.isPinned = true;
    this.fsm.pinned = true;
    if (this.holdTimer !== null) {
      window.clearTimeout(this.holdTimer);
      this.holdTimer = null;
    }
    if (seconds <= 0) return;
    this.holdTimer = window.setTimeout(() => {
      this.holdTimer = null;
      State.isPinned = false;
      this.fsm.pinned = false;
      // Armed only if the cursor really left, one parked inside means still reading
      const away = !this.hovered;
      this.homeCollapseAt = away
        ? performance.now() + State.settings.autoCloseInterval * 1000
        : null;
      this.armCountdownWake();
      if (this.fsm.state === "home" && away) this.fsm.mouseLeft();
      State.notify();
    }, seconds * 1000);
  }

  /** Alert from the hook server; pinned alerts never auto-close */
  alert(view: IslandViewName) {
    this.fsm.pinned = State.isPinned;
    this.fsm.forceHome();
    this.expand(view);
  }

  reveal() {
    this.fsm.reveal();
  }

  /** A finished agent: the compact island in its pill colour for a moment, unless the card is up */
  peekAgent(color: string, label: string, seconds = 4) {
    if (State.mode === "expanded") return;
    if (this.peekTimer !== null) window.clearTimeout(this.peekTimer);
    this.peek = { color, label };
    this.peekTimer = window.setTimeout(() => {
      this.peekTimer = null;
      this.peek = null;
      State.notify();
    }, seconds * 1000);
    this.fsm.reveal(seconds);
    State.notify();
  }

  /** Summon from anywhere; the hotkey asks for the chat, a click lands on home */
  revealOrOpen(view: IslandViewName = "prompt") {
    if (State.mode === "expanded") {
      // Settle the FSM out of greeting, whose timer would fold the island mid-question
      this.fsm.forceHome();
      this.expand(view);
    } else {
      // A transition into the state it already believes is ignored, so take the long way
      this.fsm.forceHidden();
      this.fsm.forceHome();
      this.expand(view);
    }
    if (view === "prompt") this.focusChat();
  }

  /** Clearing lastSyncedView makes the sync path take focus again */
  private focusChat() {
    this.lastSyncedView = null;
    this.takeKeyboardFocus();
  }

  /** Activates the window (WS_EX_NOACTIVATE is off in a typed view) and focuses the input */
  private takeKeyboardFocus(view: IslandViewName = "prompt") {
    void Bridge.focusWindow(true);
    window.setTimeout(() => this.views.get(view)?.focus?.(), 120);
  }

  private snipping = false;
  private snipWaiter: ((info: SnipBounds) => void) | null = null;
  private holdTimer: number | null = null;
  private uploadPin = false;
  /** True while the view on screen is one the user works in rather than looks at */
  private sticky = false;

  /** Freezes the screen and attaches the region to the chat; Rust hides the island */
  private async snipRegion() {
    if (this.snipping) return;
    this.snipping = true;
    // A capture that never answers must not take the chord with it
    const guard = window.setTimeout(() => {
      if (!this.snipping) return;
      void Bridge.log("snip  no answer from the overlay — releasing the chord after 120 s");
      this.snipping = false;
      this.snipWaiter = null;
    }, 120_000);
    try {
      // The overlay answers with an event, the user drags as long as they take
      const answered = new Promise<SnipBounds>((resolve) => {
        this.snipWaiter = resolve;
      });
      await Bridge.beginSnip();
      const info = await answered;
      if (info.width === 0) return; // they backed out — nothing to say
      // Pinned, not sent: the input takes the caret and the picture waits there
      State.snip = { width: info.width, height: info.height };
      this.setView("prompt");
      window.setTimeout(() => this.views.get("prompt")?.focus?.(), 140);
    } catch (err) {
      State.noteMessage = String(err).replace(/^Error:\s*/, "");
      State.stateOverride = null;
      this.setView("note");
      Sound.play("error");
    } finally {
      window.clearTimeout(guard);
      this.snipping = false;
      this.snipWaiter = null;
    }
  }

  /** The overlay finished, with a region or with nothing at all */
  snipDone(info: SnipBounds) {
    const waiter = this.snipWaiter;
    this.snipWaiter = null;
    waiter?.(info);
  }

  /** A pin asked about: the picture waits in the chat, the pin stays on screen */
  attachPin(info: { width: number; height: number }) {
    State.snip = { width: info.width, height: info.height };
    this.setView("prompt");
    window.setTimeout(() => this.views.get("prompt")?.focus?.(), 140);
  }

  /** The screenshot chord, and the eye in the chat bar */
  snipStart() {
    void this.snipRegion();
  }

  /** Waits for the bar to arrive, or the shape fills it as a flat panel of colour */
  private startGreetingWhenSettled() {
    const started = performance.now();
    const tick = window.setInterval(() => {
      // Not just settled: the greeting view has to be up as well
      const ready = this.greetingViewUp() && this.height.value > NOTCH_H * 1.25;
      if (!ready && performance.now() - started < 1500) return;
      window.clearInterval(tick);
      // Someone answered already, the greeting is not worth interrupting them for
      if (this.greetingViewUp() && !this.greetingStarted) {
        this.greetingStarted = true;
        this.greeting.start();
        void Bridge.log(`greeting start @${Math.round(performance.now() - started)}ms`);
      } else {
        void Bridge.log(`greeting skipped view=${State.view} mode=${State.mode} started=${this.greetingStarted}`);
      }
    }, 30);
  }

  /** True while the greeting has the island, its canvas is only drawn then */
  private greetingViewUp(): boolean {
    return State.mode === "expanded" && State.view === "greeting";
  }

  /** A click elsewhere in Windows, the island takes the hint */
  clickOutside() {
    // Not while asking for a file, picking it starts with a click outside
    if (UPLOAD_VIEWS.has(State.view)) return;
    // Not during the splash, it is the app starting and not a card to dismiss
    if (this.fsm.state === "greeting") return;
    // An answer being written is no reason to stay open, it lands in the conversation
    if (State.mode === "expanded") {
      this.collapse();
      // Said after the fact, the update card refuses to fold and the log has to match
      void Bridge.log(`ui  click outside — ${State.mode === "expanded" ? "held" : "folding"}`);
    }
  }

  /** The drop prompt holds the island open and makes it a drop target */
  private syncDropPin(view: IslandViewName) {
    const wanted = UPLOAD_VIEWS.has(view);
    void Bridge.setAcceptDrops(wanted);
    if (wanted !== this.uploadPin) {
      this.uploadPin = wanted;
      this.holdOpen(wanted ? 0 : State.settings.autoCloseInterval);
    }

    // The chat is typed in, the mixer dragged in and the report form filled in: all stay
    const sticky = WORK_VIEWS.has(view);
    if (sticky === this.sticky) return;
    this.sticky = sticky;
    if (sticky) {
      this.holdOpen(0);
    } else {
      // Only if the cursor really left, a click leaves the pointer on the island
      State.isPinned = false;
      this.fsm.pinned = false;
      if (this.hovered) {
        this.homeCollapseAt = null;
        this.armCountdownWake();
      } else {
        this.homeCollapseAt = performance.now() + State.settings.autoCloseInterval * 1000;
        this.fsm.mouseLeft();
        this.armCountdownWake();
      }
    }
  }

  /** Let the island auto-close again */
  dropPin() {
    this.fsm.pinned = false;
  }

  // ── File drop ───────────────────────────────────────────────────────────────

  private onDragDrop(e: { type: string; paths?: string[] }) {
    if (e.type !== "over") void Bridge.log(`drag ${e.type} ${e.paths?.length ?? 0} file(s)`);
    if (State.paused) return;
    // Files are only taken in the plus tab flow, a stray drag must not flip views
    const inFlow = State.mode === "expanded" && UPLOAD_VIEWS.has(State.view);
    switch (e.type) {
      case "enter":
      case "over": {
        if (!inFlow || State.fileDragOver) return;
        State.fileDragOver = true;
        this.engine.animateMorph(1);
        UploadSeq.enterZone(State.mouseInIsland.x, State.mouseInIsland.y);
        break;
      }
      case "leave": {
        if (!State.fileDragOver) return;
        State.fileDragOver = false;
        this.engine.animateMorph(0);
        // The island stays open, the drag session is still alive
        UploadSeq.exitZone();
        State.notify();
        break;
      }
      case "drop": {
        if (!inFlow) return;
        State.fileDragOver = false;
        const path = e.paths?.[0];
        if (!path) {
          this.engine.animateMorph(0);
          this.setView(State.defaultView());
          return;
        }
        this.swallow(path);
        break;
      }
    }
  }

  /** Oczi eats the file; the inbox copy runs in the background so nothing stalls */
  private swallow(path: string) {
    const name = path.split(/[\\/]/).pop() || "file";
    State.droppedFile = { name, path };
    State.promptContext = { kind: "file", name, path };
    State.chatHistory = [];
    void Bridge.chatReset();

    // OLE can deliver a drop with no enter first, 0 % for ever is worse than a late start
    if (!UploadSeq.isActive) {
      UploadSeq.enterZone(State.mouseInIsland.x, State.mouseInIsland.y);
    }
    UploadSeq.performDrop(State.uploadDuration);
    this.uploadTens = 0;
    this.uploadDone = false;

    this.engine.gulp();
    Sound.play("approve");
    this.engine.triggerEmote("happy");
    this.engine.animateMorph(0);

    State.uploadProgress = 0;
    this.setView("uploading");
    this.ensureRunning();

    void Bridge.ingestFile(path)
      .then((file) => {
        State.droppedFile = { name: file.name, path: file.path };
        State.promptContext = { kind: "file", name: file.name, path: file.path };
        State.notify();
      })
      .catch((err) => {
        UploadSeq.deactivate();
        State.noteMessage = String(err).replace(/^Error:\s*/, "");
        this.engine.animateMorph(0);
        this.setView("note");
        Sound.play("error");
        window.setTimeout(() => this.setView(State.defaultView()), 2400);
      });
  }

  /** A tick every 10 %, then the choose card once Oczi has grown back */
  private stepSequence() {
    const since = UploadSeq.sinceDrop();
    if (since == null) return;
    const dur = State.uploadDuration;
    const p = Math.max(0, Math.min(1, (since - PRE_PROGRESS) / dur));

    const tens = Math.floor(p * 10);
    if (tens > this.uploadTens && tens < 10) {
      this.uploadTens = tens;
      Sound.play("tick");
    }

    // The DOM uploading view reads this, the canvas draws its own copy
    State.uploadProgress = Math.max(0, Math.min(1, p));

    if (!this.uploadDone && since >= PRE_PROGRESS + dur) {
      this.uploadDone = true;
      Sound.play("approve");
      this.engine.triggerEmote("happy");
    }
    // The extra second is the grow-back, after which the choose card is up
    if (since >= PRE_PROGRESS + dur + 1 && State.view === "uploading") {
      this.setView("choose");
    }
  }

  // ── Geometry ────────────────────────────────────────────────────────────────

  private targetSize(): { w: number; h: number; r: number } {
    // A dragged size wins, and is not clamped by the window that follows a call behind
    if (State.mode === "expanded" && this.resize) {
      // the island can be pulled bigger for a moment, never smaller than its own size
      const floor = islandSize("expanded", State.view, State.chatHistory.length);
      const maxW = Math.max(floor.w, EXPANDED_W, window.screen.availWidth - 24);
      const maxH = Math.max(floor.h + 40, window.screen.availHeight - 80);
      const w = clamp(this.resize.w, floor.w, maxW);
      const h = clamp(this.resize.h, floor.h, maxH);
      return { w, h, r: EXPANDED_CORNER };
    }
    const { w, h } = islandSize(State.mode, State.view, State.chatHistory.length);
    const r = State.mode === "expanded" ? EXPANDED_CORNER : ROUNDED_CORNER;
    return { w, h, r };
  }

  private animateGeometry(shrinking: boolean) {
    const { w, h, r } = this.targetSize();
    if (shrinking) {
      this.width.curveTowards(w, 250);
      this.height.curveTowards(h, 250);
      this.radius.curveTowards(r, 250);
    } else {
      this.width.springTo(w, 0.42, 0.62);
      this.height.springTo(h, 0.42, 0.62);
      this.radius.springTo(r, 0.42, 0.62);
    }
    this.ensureRunning();
  }

  private applyGeometry() {
    const w = this.width.value;
    const hh = this.height.value;
    const r = this.radius.value;
    // Written only when the rounded values move, a style write is never free
    const key = `${Math.round(w * 2)}|${Math.round(hh * 2)}|${Math.round(r * 2)}`;
    if (key !== this.geometryKey) {
      this.geometryKey = key;
      this.islandEl.style.width = `${w}px`;
      this.islandEl.style.height = `${hh}px`;
      this.islandEl.style.borderRadius = `0 0 ${r}px ${r}px`;
      this.islandEl.style.transform = `translateX(-50%)`;
      // These follow the resize, so they belong here and not in the state sync
      this.miniGrid.style.right = "14px";
      this.miniGrid.style.top = `${hh / 2}px`;
      this.greetingCanvas.style.left = `${(w - EXPANDED_W) / 2}px`;
      this.uploadCanvas.el.style.left = `${(w - EXPANDED_W) / 2}px`;
    }

    // Rust accepts the mouse in the settled shape, or a click on a button reads as outside
    const settled = this.targetSize();
    // She overhangs the bar, so during a grow she is held inside the silhouette
    const settling = this.width.animating || this.height.animating;
    if (settling !== this.settling) {
      this.settling = settling;
      this.islandEl.classList.toggle("settling", settling);
    }

    // The window is the panel, so centring by PANEL_W breaks after a corner drag
    const panelW = window.innerWidth || PANEL_W;
    const rect = { x: (panelW - settled.w) / 2, y: 0, w: settled.w, h: settled.h };
    const p = this.pushedRect;
    if (Math.abs(p.x - rect.x) > 0.5 || Math.abs(p.w - rect.w) > 0.5 || Math.abs(p.h - rect.h) > 0.5) {
      this.pushedRect = rect;
      void Bridge.setIslandRect(rect.x, rect.y, rect.w, rect.h);
    }

    // The grip belongs to an open card only
    const gripping = State.mode === "expanded";
    if (gripping !== this.gripShown) {
      this.gripShown = gripping;
      this.gripEl.style.display = gripping ? "" : "none";
    }
  }

  /** Island rect in window coordinates (origin top-left of the panel). */
  private islandRect(): { x: number; y: number; w: number; h: number } {
    const w = this.width.value;
    const hh = this.height.value;
    return { x: ((window.innerWidth || PANEL_W) - w) / 2, y: 0, w, h: hh };
  }

  // ── Window collapse (hidden → tiny wake strip, zero polling) ────────────────

  private updateWindowCollapsed() {
    if (this.collapseTimer != null) {
      window.clearTimeout(this.collapseTimer);
      this.collapseTimer = null;
    }
    if (State.mode === "hidden") {
      // Drop the window to the wake strip once retracted: no cursor events, nothing polls
      this.collapseTimer = window.setTimeout(() => {
        this.collapseTimer = null;
        if (State.mode !== "hidden") return;
        this.collapsed = true;
        void Bridge.setCollapsed(true);
      }, 420);
    } else if (this.collapsed) {
      // Grow the window back before the island animates open
      this.collapsed = false;
      void Bridge.setCollapsed(false);
    }
  }

  // ── Input ───────────────────────────────────────────────────────────────────

  private wireInput() {
    // The wake strip is the only thing the OS can hit while the island is hidden
    this.wakeStrip.addEventListener("mouseenter", () => {
      Sound.resume();
      // The top edge is a way in only while the switch says so
      if (!State.settings.wakeBand) return;
      // A fullscreen app owns the top edge, so the band is no way in; the chord is
      if (State.fullscreen) return;
      if (State.mode === "hidden") this.fsm.mouseEntered();
    });

    this.islandEl.addEventListener("mousedown", (e) => {
      Sound.resume();
      State.lastActivity = performance.now();
      if (State.mode !== "expanded") {
        // A click on the compact island opens what is worth looking at: with music on
        // that is home, where the now-playing card sits beside the chat field
        const player = musicPlaying();
        if (player) State.setFocus("integration_music");
        this.revealOrOpen(player ? "home" : State.defaultView());
        return;
      }
      if (this.isBotHit(e.clientX, e.clientY)) {
        this.cancelBotHover();
        this.engine.slap();
      }
    });

    window.addEventListener("keydown", (e) => {
      // Escape always closes, even mid-question, and collapse() unpins on the way out
      if (e.key === "Escape" && State.mode === "expanded") this.collapse();
      State.lastActivity = performance.now();
    });

    void onDragDrop((e) => this.onDragDrop(e));

    // Outside Tauri drive the cursor from DOM events, so npm run dev can inspect it
    if (!IS_TAURI) {
      window.addEventListener("mousemove", (e) => this.onCursor(e.clientX, e.clientY));
    }
  }

  /** Cursor in window-logical coordinates. */
  onCursor(x: number, y: number) {
    State.mouse = { x, y };
    const rect = this.islandRect();
    State.mouseInIsland = { x: x - rect.x, y: y - rect.y };

    // OLE drags carry no cursor position, so the sequence is fed from the Win32 poll
    if (UploadSeq.isActive && !UploadSeq.dropped) {
      UploadSeq.updateCursor(State.mouseInIsland.x, State.mouseInIsland.y);
    }

    // A fullscreen app owns the top edge, so nothing of the band may wake the island
    const margin = State.fullscreen ? 0 : HIT_MARGIN;
    // Top edge off: a hidden island is not under the cursor at all
    const bandOff = !State.settings.wakeBand && State.mode === "hidden";
    const inIsland =
      !bandOff &&
      x >= rect.x - margin && x <= rect.x + rect.w + margin &&
      y >= rect.y - margin && y <= rect.y + rect.h + margin &&
      !(State.fullscreen && this.fsm.state === "hidden");

    const wasHovered = this.hovered;
    this.hovered = inIsland;
    const entered = inIsland && !this.wasInIsland;
    const left = !inIsland && this.wasInIsland;
    if (wasHovered !== this.hovered) this.syncAsleep();
    if (entered) {
      if (this.fsm.state === "greeting") this.greeting.hover();
      this.fsm.mouseEntered();
      this.homeCollapseAt = null;
      this.armCountdownWake();
    }
    if (left) {
      this.fsm.mouseLeft();
      if (this.fsm.state === "home" && !State.isPinned) {
        this.homeCollapseAt = performance.now() + State.settings.autoCloseInterval * 1000;
        this.armCountdownWake();
      }
    }
    this.wasInIsland = inIsland;

    // Bot hover to love
    const overBot = State.mode === "expanded" && State.stateOverride == null && this.isBotHit(x, y);
    if (overBot && !this.botHovering) this.botHoverIn(x, y);
    if (!overBot && this.botHovering) this.cancelBotHover();
    this.botHovering = overBot;
    if (this.botHovering) {
      const d = Math.hypot(x - this.botHoverStart.x, y - this.botHoverStart.y);
      if (d > 40) {
        this.botHoverStart = { x, y };
        this.scheduleLove();
      }
    }

    // Only arriving, leaving or a followed cursor is news, not a cursor out on the desktop;
    // over an open card she stays still, so cursor moves there need no frame
    const follows = State.mode === "expanded" ? this.botHovering : inIsland;
    if (follows || entered || left || UploadSeq.isActive) {
      this.ensureRunning();
    }
  }

  private isBotHit(x: number, y: number): boolean {
    const rect = this.islandRect();
    const cx = rect.x + this.botCx.value;
    const cy = rect.y + this.botCy.value;
    const radius = this.botSize.value / 2;
    return (x - cx) ** 2 + (y - cy) ** 2 <= radius * radius;
  }

  private botHoverIn(x: number, y: number) {
    if (performance.now() / 1000 - this.lastLoveTime < 6) return;
    this.botHoverStart = { x, y };
    this.engine.blink();
    this.engine.tgEs = 1.08;
    Sound.play("hover");
    this.scheduleLove();
  }

  private scheduleLove() {
    if (this.botHoverTimer != null) window.clearTimeout(this.botHoverTimer);
    this.botHoverTimer = window.setTimeout(() => {
      this.botHoverTimer = null;
      if (!this.botHovering || State.stateOverride != null) return;
      if (performance.now() / 1000 - this.lastLoveTime < 6) return;
      this.lastLoveTime = performance.now() / 1000;
      this.engine.triggerEmote("love");
      Sound.play("love");
    }, 1900);
  }

  private cancelBotHover() {
    if (this.botHoverTimer != null) window.clearTimeout(this.botHoverTimer);
    this.botHoverTimer = null;
    this.engine.tgEs = 1;
  }

  /** Three slaps, dizzy and confused for 3.3 s, then back */
  private handleDizzy() {
    this.prevViewBeforeConfused = State.view;
    State.stateOverride = "dizzy";
    this.engine.setState("dizzy");
    Sound.play("dizzy");
    this.alert("confused");
    if (this.confusedRecovery != null) window.clearTimeout(this.confusedRecovery);
    this.confusedRecovery = window.setTimeout(() => {
      this.confusedRecovery = null;
      State.stateOverride = null;
      this.engine.setState(State.effectiveState);
      this.ensureRunning();
      if (State.view === "confused") {
        const fallback = State.defaultView();
        this.setView(this.prevViewBeforeConfused === "confused" ? fallback : this.prevViewBeforeConfused);
      }
      this.engine.triggerEmote("happy");
    }, 3300);
  }

  // ── Frame loop ──────────────────────────────────────────────────────────────

  /** What is on screen, changing only when a frame would look different */
  private paintSignature(): string {
    const tasks = State.tasks
      .map((t) => `${t.state}:${t.pillBadge ?? ""}:${t.steps.length}`)
      .join(",");
    return [
      State.mode,
      State.view,
      State.chatHistory.length,
      tasks,
      State.isPinned ? "pin" : "",
      State.stateOverride ?? "",
      State.droppedFile?.name ?? "",
    ].join("|");
  }

  ensureRunning() {
    if (this.running) return;
    // A real wake: the minute of stillness starts over
    this.parked = false;
    this.stillSince = null;
    this.running = true;
    this.lastFrame = performance.now();
    requestAnimationFrame(this.frame);
  }

  private drawFrame(): number {
    // One clock: a frame stamp can be stale after sleep, and a negative dt runs springs back
    const nowMs = performance.now();
    const raw = (nowMs - this.lastFrame) / 1000;
    if (raw < this.worstDt) this.worstDt = raw;
    if (raw < 0) this.reportStaleFrame(raw);
    const dt = clamp(raw, 0, 0.05);
    this.lastFrame = nowMs;

    this.width.step(dt, nowMs);
    this.height.step(dt, nowMs);
    this.radius.step(dt, nowMs);
    this.applyGeometry();

    if (this.dirty) {
      this.dirty = false;
      this.syncDom();
      this.paintKey = this.paintSignature();
    }

    const key = this.botKey();
    if (key !== this.botKeyValue) {
      this.botKeyValue = key;
      this.botDirty = true;
    }

    this.updateBotTargets();
    this.botCx.step(dt);
    this.botCy.step(dt);
    this.botSize.step(dt);

    const greetingActive = this.greetingViewUp() && this.greetingStarted;
    const settling =
      this.width.animating || this.height.animating || this.radius.animating;
    const hasMascots = this.botShown || miniBotCount() > 0;
    // Idle motion only while the pointer is on her or on the folded bar; a card is just read
    const interacting =
      State.mode === "expanded" ? this.botHovering : this.hovered || this.botHovering;
    const animateIdle = hasMascots && interacting;
    this.engine.animateIdle = animateIdle;

    if (greetingActive) {
      const gctx = this.greetingCanvas.getContext("2d");
      if (gctx) {
        const dpr = Math.min(2, window.devicePixelRatio || 1);
        gctx.setTransform(dpr, 0, 0, dpr, 0, 0);
        this.greeting.draw(gctx);
      }
    } else if (
      this.botShown &&
      (this.botDirty || animateIdle || this.engine.busy || settling ||
        !this.botCx.settled || !this.botCy.settled || !this.botSize.settled)
    ) {
      this.botDirty = false;
      // Kept running under the drop canvas, so her place is right when it fades out
      this.drawBot(dt);
    }

    const uploadActive = this.uploadActive;
    if (uploadActive) this.uploadCanvas.draw(UploadSeq.frame(), nowMs / 1000);
    this.uploadCanvas.el.classList.toggle("on", uploadActive);
    this.viewsEl.classList.toggle("hidden-by-upload", uploadActive);

    tickMiniBots(dt, animateIdle);
    this.views.get(State.view)?.tick?.(nowMs);
    if (UploadSeq.isActive) this.stepSequence();
    this.updateCountdown(nowMs);

    const countdownUp = this.countdownRunning(nowMs);
    const busy = State.mode === "hidden"
      ? settling
      : settling ||
        !this.botCx.settled || !this.botCy.settled || !this.botSize.settled ||
        greetingActive || uploadActive || UploadSeq.isActive ||
        animateIdle || countdownUp ||
        (State.mode === "expanded" && State.view === "reminder") ||
        (this.botShown && this.engine.busy) ||
        (miniBotCount() > 0 && miniBotsBusy());

    if (!busy) {
      this.running = false;
      // A folded island ignores repeats of the same picture; a card on screen still redraws
      this.parked = State.mode !== "expanded";
      Sound.idle();
      // The loop stops on purpose, ensureRunning starts it again on the next wake
      return -1;
    }

    // Everything else drops to RESTING_FPS, and the wait is scheduled so the browser sleeps
    const still =
      !settling &&
      !this.hovered &&
      !greetingActive &&
      !this.uploadActive &&
      !UploadSeq.isActive &&
      !(State.mode === "expanded" && State.view === "prompt");

    // A minute of the same picture: the loop parks and the card is finally allowed to idle
    if (still && State.mode !== "expanded") {
      if (this.stillSince == null) this.stillSince = nowMs;
      if (nowMs - this.stillSince >= PARK_AFTER_MS) {
        this.running = false;
        this.parked = true;
        Sound.idle();
        void Bridge.log(
          `ui  parked after ${Math.round((nowMs - this.stillSince) / 1000)}s still`,
        );
        return -1;
      }
    } else {
      this.stillSince = null;
    }


    // Full speed only for geometry and the drop, the rest keeps a fixed 30 fps ceiling
    const fullRate = settling || greetingActive || uploadActive || UploadSeq.isActive;
    if (fullRate) return 0;
    return still ? (State.mode === "expanded" ? OPEN_FPS : RESTING_FPS) : OPEN_FPS;
  };

  /** One frame, and the next one scheduled whatever happened inside it */
  private frame = () => {
    let fps = 0;
    try {
      fps = this.drawFrame();
    } catch (err) {
      this.reportFrameError(err);
      // At the resting rate, a view that throws every frame must not spin the processor
      fps = RESTING_FPS;
    }
    if (fps < 0) return;
    if (fps > 0) {
      if (this.restTimer !== null) window.clearTimeout(this.restTimer);
      this.restTimer = window.setTimeout(() => {
        this.restTimer = null;
        requestAnimationFrame(this.frame);
      }, 1000 / fps - 4);
    } else {
      if (this.restTimer !== null) {
        window.clearTimeout(this.restTimer);
        this.restTimer = null;
      }
      requestAnimationFrame(this.frame);
    }
  };

  /** Once loud, then at most every five seconds */
  private reportFrameError(err: unknown) {
    this.frameErrors += 1;
    const now = performance.now();
    if (this.frameErrors === 1 || now - this.lastFrameError > 5000) {
      this.lastFrameError = now;
      void Bridge.log(`ui  frame threw (#${this.frameErrors}): ${String(err)}`);
    }
  }

  /** Decorative animations only run while the card is up or the cursor is here */
  private syncAsleep() {
    const awake = State.mode === "expanded" || this.hovered;
    // After a sleep the caches hold old sizes, so the glow showed as a stretched square
    if (!awake) this.awake = false;
    else if (!this.awake) {
      this.awake = true;
      this.worstDt = Number.POSITIVE_INFINITY;
      this.staleFrameLogged = false;
      this.forgetLaidOutSizes();
      this.reportWake();
    }
    document.documentElement.classList.toggle("asleep", !awake);
    // Rust slows the pollers that only feed a card on screen; one call per change
    if (this.asleepReported !== !awake) {
      this.asleepReported = !awake;
      void Bridge.setAsleep(!awake);
    }
  }

  /** One line per wake, sizes and visibility only, so a flash can be read back */
  private reportWake() {
    const shot = (tag: string) => {
      const canvas = (id: string) => {
        const el = document.getElementById(id) as HTMLCanvasElement | null;
        if (!el) return `${id}=none`;
        const r = el.getBoundingClientRect();
        const off = getComputedStyle(el).display === "none" ? "!" : "";
        return `${id}=${Math.round(r.width)}x${Math.round(r.height)}/${el.width}x${el.height}${off}`;
      };
      const glow = `glow=${this.botGlow.style.display || "-"} ${this.botGlow.style.width || "-"} op=${this.botGlow.style.opacity || "-"}`;
      const dt = this.worstDt === Number.POSITIVE_INFINITY ? "-" : `${this.worstDt.toFixed(3)}s`;
      return `${tag} mode=${State.mode} view=${State.view} asleep=${document.documentElement.classList.contains("asleep")} upload=${this.uploadActive} dt=${dt} ${canvas("bot-canvas")} ${canvas("greeting-canvas")} ${canvas("upload-canvas")} ${glow}`;
    };
    for (const delay of [120, 600]) {
      window.setTimeout(() => void Bridge.log(shot(`wake@${delay}`)), delay);
    }
  }

  /** A frame older than the previous one, which is the first frame after a sleep */
  private reportStaleFrame(raw: number) {
    if (this.staleFrameLogged) return;
    this.staleFrameLogged = true;
    void Bridge.log(`ui  frame dt ${(raw * 1000).toFixed(1)}ms (stale frame clock) clamped to 0`);
  }

  /** The style cache must go after a sleep, the DOM still holds the last frame's sizes */
  private forgetLaidOutSizes() {
    this.glowSize = -1;
    this.glowPos = { x: -1, y: -1 };
    this.glowColor = "";
    this.glowOpacity = "";
    this.canvasPx = 0;
    this.botPos = { x: -1, y: -1 };
    this.geometryKey = "";
  }

  /** Press the island itself and it slides; where it is left goes into the settings */
  private bindDrag() {
    let dragging = false;
    let moved = false;
    let grabX = 0;
    let startAnchor = 0.5;

    const isControl = (target: EventTarget | null) =>
      target instanceof Element &&
      !!target.closest("button, input, select, textarea, a, .mini, .pill, .upload-hit");

    /** A press on selectable text belongs to the browser, not to the window drag */
    const isSelectableText = (target: EventTarget | null) => {
      if (!(target instanceof Element)) return false;
      if (target.closest("pre, code, textarea, [contenteditable='true']")) return true;
      const style = getComputedStyle(target);
      return style.userSelect === "text" || style.webkitUserSelect === "text";
    };

    const down = (e: PointerEvent) => {
      if (e.button !== 0 || isControl(e.target)) return;
      // The drop card is a place where a press means something else
      if (UPLOAD_VIEWS.has(State.view)) return;
      if (isSelectableText(e.target)) {
        // Ctrl+C only reaches the island when it holds the keyboard
        void Bridge.focusWindow(true);
        return;
      }
      dragging = true;
      grabX = e.screenX;
      startAnchor = State.settings.islandAnchor;
      // Capture keeps the moves coming past the window edge, not worth failing the drag
      try {
        (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
      } catch {
        /* no capture: the drag still works while the cursor stays over us */
      }
    };

    const move = (e: PointerEvent) => {
      if (!dragging) return;
      // A click with a wobble is still a click
      if (!moved && Math.abs(e.screenX - grabX) < 4) return;
      // A fraction of the room to slide, so the same number is the same place
      const span = Math.max(1, window.screen.availWidth - this.panelSize.w);
      const anchor = clamp(startAnchor + (e.screenX - grabX) / span, 0, 1);
      State.settings.islandAnchor = anchor;
      moved = true;
      void Bridge.setIslandAnchor(anchor, false);
    };

    const up = () => {
      if (!dragging) return;
      dragging = false;
      // A plain click is not a drag, no reason to write the settings
      if (moved) void Bridge.setIslandAnchor(State.settings.islandAnchor, true);
      moved = false;
    };

    for (const el of [this.islandEl, this.wakeStrip]) {
      el.addEventListener("pointerdown", down);
      el.addEventListener("pointermove", move);
      el.addEventListener("pointerup", up);
      el.addEventListener("pointercancel", up);
    }
  }

  /** The mixer's gear: the panel grows downward so the app rows have room, then hands it back */
  private setMixerExpanded(expanded: boolean) {
    if (expanded === this.mixerExpanded) return;
    this.mixerExpanded = expanded;
    State.mixerExpanded = expanded;
    if (expanded) {
      const floor = islandSize("expanded", State.view, State.chatHistory.length);
      // the window is the panel, so it has to lead: the island cannot outgrow its window
      this.resize = { w: floor.w, h: MIXER_OPEN_H };
      this.animateGeometry(false);
      this.animatePanel(MIXER_OPEN_PANEL_H);
    } else {
      this.resize = null;
      this.animateGeometry(false);
      this.animatePanel(PANEL_H, true);
    }
    State.notify();
  }

  /** Leaving the mixer for another view, or folding, gives the window its own size back */
  private dropMixer() {
    if (!this.mixerExpanded) return;
    this.mixerExpanded = false;
    State.mixerExpanded = false;
    this.resize = null;
    this.animatePanel(PANEL_H, true);
    this.animateGeometry(false);
  }

  /** The panel slides to its new height in steps; `reset` hands the size back to the plain panel */
  private animatePanel(toH: number, reset = false) {
    if (this.panelAnim != null) {
      window.cancelAnimationFrame(this.panelAnim);
      this.panelAnim = null;
    }
    const fromH = window.innerHeight || PANEL_H;
    if (Math.abs(fromH - toH) < 2) {
      if (reset) void Bridge.resizeIsland(0, 0);
      else void Bridge.resizeIsland(PANEL_W, toH);
      return;
    }
    const startedAt = performance.now();
    const ms = 240;
    const step = (now: number) => {
      const k = Math.min(1, (now - startedAt) / ms);
      const eased = 1 - Math.pow(1 - k, 3);
      const h = Math.round(fromH + (toH - fromH) * eased);
      void Bridge.resizeIsland(PANEL_W, h);
      if (k < 1) {
        this.panelAnim = requestAnimationFrame(step);
      } else {
        this.panelAnim = null;
        if (reset) void Bridge.resizeIsland(0, 0);
      }
    };
    this.panelAnim = requestAnimationFrame(step);
  }

  /** Bottom-right corner: hold it and the island takes the size the pointer asks for */
  private bindResize() {
    let dragging = false;
    let startW = 0;
    let startH = 0;
    let fromX = 0;
    let fromY = 0;

    const down = (e: PointerEvent) => {
      if (e.button !== 0 || State.mode !== "expanded") return;
      // The move-drag listens on the same element, a press on the grip is a resize
      e.preventDefault();
      e.stopPropagation();
      dragging = true;
      startW = this.width.value;
      startH = this.height.value;
      fromX = e.screenX;
      fromY = e.screenY;
      try {
        this.gripEl.setPointerCapture(e.pointerId);
      } catch {
        /* no capture: the drag still works while the cursor stays over us */
      }
    };

    const move = (e: PointerEvent) => {
      if (!dragging) return;
      // The island is centred, so twice the pointer's travel keeps the corner under it
      const wantedW = startW + (e.screenX - fromX) * 2;
      const wantedH = startH + (e.screenY - fromY);
      // shrinking is locked at the island's own size; growing stays free
      const floor = islandSize("expanded", State.view, State.chatHistory.length);
      const maxW = Math.max(floor.w, EXPANDED_W, window.screen.availWidth - 24);
      const maxH = Math.max(floor.h + 40, window.screen.availHeight - 80);
      const w = Math.round(clamp(wantedW, floor.w, maxW));
      const h = Math.round(clamp(wantedH, floor.h, maxH));
      if (this.resize && this.resize.w === w && this.resize.h === h) return;
      this.resize = { w, h };
      this.animateGeometry(false);
      // The window is the panel, without resizing it too everything past it is clipped
      void Bridge.resizeIsland(w, h);
    };

    const up = () => {
      if (!dragging) return;
      dragging = false;
      if (this.resize) {
        void Bridge.log(`ui  island resized to ${this.resize.w}x${this.resize.h}`);
      }
    };

    this.gripEl.addEventListener("pointerdown", down);
    this.gripEl.addEventListener("pointermove", move);
    this.gripEl.addEventListener("pointerup", up);
    this.gripEl.addEventListener("pointercancel", up);
  }

  private updateBotTargets() {
    const p = botPosition(State.mode, State.view, this.height.value, State.uploadProgress);
    // A value that is not a size cannot be eased into one, so she is placed this frame
    if (
      !placed(this.botCx.value, PANEL_W) ||
      !placed(this.botCy.value, PANEL_H) ||
      !placed(this.botSize.value, PANEL_W)
    ) {
      this.botCx.set(p.cx);
      this.botCy.set(p.cy);
      this.botSize.set(p.diameter / 0.6);
    }
    this.botCx.target = p.cx;
    this.botCy.target = p.cy;
    this.botSize.target = p.diameter / 0.6;

    const greetingActive = State.mode === "expanded" && State.view === "greeting";
    // She may not be on screen before the bar, coming back from the wake strip
    const grown = clamp(this.height.value / NOTCH_H, 0, 1);
    // She waits until the bar is a third out, so the order is bar then her
    const shown = clamp((grown - 0.35) / 0.65, 0, 1);
    // The drop canvas draws its own Oczi, two of them would overlap
    const visible = p.opacity > 0 && shown > 0.01 && !greetingActive && !this.uploadActive;
    this.botShown = visible;
    this.botCanvas.style.opacity = visible ? String(shown) : "0";

    if (State.mode === "expanded" && State.view !== "uploading" && !greetingActive && !this.uploadActive && p.opacity > 0) {
      // Only once the card arrived, the glow is 2.2x her and drawn outside the clip
      if (this.width.animating || this.height.animating) {
        this.botGlow.style.display = "none";
        return;
      }
      const d = p.diameter;
      const color = botGlowColor(State.effectiveState);
      if (this.botGlow.style.display !== "block") this.botGlow.style.display = "block";
      // Re-writing the same gradient re-rasterises the blurred square, the costliest op
      if (this.glowColor !== color) {
        this.glowColor = color;
        this.botGlow.style.background = `radial-gradient(circle, ${color} 0%, transparent 62%)`;
      }
      const size = d * 2.2;
      if (Math.abs(this.glowSize - size) > 0.5) {
        this.glowSize = size;
        this.botGlow.style.width = `${size}px`;
        this.botGlow.style.height = `${size}px`;
      }
      const left = this.botCx.value - d * 1.1;
      const top = this.botCy.value - d * 1.1;
      if (Math.abs(this.glowPos.x - left) > 0.5 || Math.abs(this.glowPos.y - top) > 0.5) {
        this.glowPos = { x: left, y: top };
        this.botGlow.style.transform = `translate3d(${left}px, ${top}px, 0)`;
      }
      const opacity = String(botGlowOpacity(State.effectiveState));
      if (this.glowOpacity !== opacity) {
        this.glowOpacity = opacity;
        this.botGlow.style.opacity = opacity;
      }
    } else if (this.botGlow.style.display !== "none") {
      this.botGlow.style.display = "none";
      this.glowColor = "";
    }
  }

  private drawBot(dt: number) {
    // 0 is invisible, NaNpx is a dropped declaration, huge is a flat slab of colour
    const size = this.botSize.value;
    const w = clamp(Number.isFinite(size) ? Math.round(size) : 1, 1, PANEL_W);
    const hCss = w + BOT_OVERHANG;
    const dpr = Math.min(2, window.devicePixelRatio || 1);
    if (this.canvasPx !== w) {
      this.canvasPx = w;
      this.botCanvas.width = Math.round(w * dpr);
      this.botCanvas.height = Math.round(hCss * dpr);
      this.botCanvas.style.width = `${w}px`;
      this.botCanvas.style.height = `${hCss}px`;
    }
    // transform, not left/top: a layout move would invalidate the card every frame
    const bcx = this.botCx.value - w / 2;
    const bcy = this.botCy.value - BOT_OVERHANG / 2 - hCss / 2;
    if (Math.abs(this.botPos.x - bcx) > 0.5 || Math.abs(this.botPos.y - bcy) > 0.5) {
      this.botPos = { x: bcx, y: bcy };
      this.botCanvas.style.transform = `translate3d(${bcx}px, ${bcy}px, 0)`;
    }

    const ctx = this.botCanvas.getContext("2d");
    if (!ctx) return;

    const focus = State.focusTask;
    // A tint says this colour belongs to the service in front, so only on Services
    const tinted = State.view === "overview" && focus?.isIntegration === true;
    // The music card takes the capsules' slot on home while something plays: Oczi wears its pink
    const musicCard = State.view === "home" && State.mode === "expanded" && musicPlaying();
    this.engine.bodyColor = musicCard ? hexToRGB("#F472B6") : tinted && focus ? hexToRGB(focus.color) : null;
    this.engine.particleOverhang = BOT_OVERHANG;
    this.engine.lookX = this.lookX();
    this.engine.lookY = this.lookY();
    if (this.engine.morph > 0.3) {
      this.engine.slotHTarget = State.fileDragOver ? 0.2 : 0;
    } else {
      this.engine.slotHTarget = 0;
      if (this.engine.morph < 0.05) {
        this.engine.slotH = 0;
        this.engine.slotHVel = 0;
      }
    }
    this.engine.update(dt);
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, w, hCss);
    this.engine.draw(ctx, w, hCss);
  }

  /** The character and the cards around her, without the data samples that only feed a view */
  private botKey(): string {
    const focus = State.focusTask;
    const music = State.view === "home" && State.mode === "expanded" && musicPlaying();
    return [
      State.mode,
      State.view,
      State.effectiveState,
      State.stateOverride ?? "",
      focus ? `${focus.id}:${focus.state}:${focus.color ?? ""}:${focus.isIntegration ? 1 : 0}` : "",
      music ? "music" : "",
      State.fileDragOver ? "drag" : "",
    ].join("|");
  }

  /** The home card closes on a clock, the bar under the header has to move with it */
  private countdownRunning(nowMs: number): boolean {
    if (State.mode !== "expanded" || State.isPinned || this.homeCollapseAt == null) return false;
    const windowS = Math.min(10, State.settings.autoCloseInterval * 0.6);
    return (this.homeCollapseAt - nowMs) / 1000 < windowS;
  }

  /** Wakes the loop when the closing bar comes into view, it is the only moving part left */
  private armCountdownWake() {
    if (this.countdownWake != null) window.clearTimeout(this.countdownWake);
    this.countdownWake = null;
    const at = this.homeCollapseAt;
    if (at == null) return;
    const windowS = Math.min(10, State.settings.autoCloseInterval * 0.6);
    const ms = Math.max(0, at - performance.now() - windowS * 1000);
    this.countdownWake = window.setTimeout(() => {
      this.countdownWake = null;
      if (State.view === "prompt" || State.view === "mixer" || State.view === "feedback") return;
      this.ensureRunning();
    }, ms + 20);
  }

  /** tanh of the distance to the bot */
  private lookX(): number {
    const rect = this.islandRect();
    const botScreenX = rect.x + this.botCx.value;
    return Math.tanh((State.mouse.x - botScreenX) / 260);
  }

  private lookY(): number {
    return -Math.tanh((State.mouse.y - this.botCy.value) / 200);
  }

  private updateCountdown(nowMs: number) {
    if (State.mode !== "expanded" || State.isPinned || this.homeCollapseAt == null) {
      this.countdown.style.width = "0px";
      return;
    }
    const autoClose = State.settings.autoCloseInterval;
    const windowS = Math.min(10, autoClose * 0.6);
    const remaining = (this.homeCollapseAt - nowMs) / 1000;
    this.countdown.style.width =
      remaining < windowS ? `${Math.max(0, clamp(remaining / windowS, 0, 1) * 160)}px` : "0px";
  }

  // ── DOM sync ────────────────────────────────────────────────────────────────

  private syncDom() {
    const expanded = State.mode === "expanded";
    this.syncAsleep();
    const greetingActive = expanded && State.view === "greeting";

    this.contentEl.style.opacity = expanded && !greetingActive ? "1" : "0";
    // The sequence's layer sits underneath, so the content must not eat its clicks
    this.contentEl.style.pointerEvents =
      expanded && !greetingActive && !this.uploadActive ? "auto" : "none";
    this.greetingCanvas.style.display = greetingActive ? "block" : "none";

    this.header.sync();
    for (const [name, view] of this.views) {
      // an alias of the active view shares its element and must not toggle it off
      if (name !== State.view && this.views.get(State.view) === view) continue;
      const on = name === State.view;
      view.el.classList.toggle("on", on);
      if (on) view.sync();
    }

    // The chat and the report form are the views with a text field, so only they take focus
    if (this.lastSyncedView !== State.view) {
      const wasTyped =
        this.lastSyncedView === "prompt" || this.lastSyncedView === "home" || this.lastSyncedView === "feedback";
      this.lastSyncedView = State.view;
      if (State.view === "prompt" || State.view === "feedback") {
        this.takeKeyboardFocus(State.view);
      } else if (wasTyped) {
        void Bridge.focusWindow(false);
      }
    }

    // Compact: the summon chord with a mini character per service the user switched on
    const showGrid = State.mode === "compact";
    this.miniGrid.style.opacity = showGrid ? "1" : "0";
    const peek = showGrid ? this.peek : null;
    this.islandEl.classList.toggle("peek", peek !== null);
    if (peek) {
      this.islandEl.style.setProperty("--peek", peek.color);
      this.islandEl.style.setProperty("--peek-soft", `${peek.color}26`);
      this.islandEl.style.setProperty("--peek-glow", `${peek.color}88`);
    }
    if (showGrid) {
      const hotkey = State.settings.hotkey || "Alt+R";
      const shown = State.tasks.slice(0, 4);
      const key = `${hotkey}|${shown.map((t) => t.id).join("|")}`;
      if (this.miniGrid.dataset.key !== key) {
        this.miniGrid.dataset.key = key;
        this.miniGrid.replaceChildren();
        this.miniGrid.append(h("div", { class: "hotkey-hint", text: hotkey }));
        const grid = h("div", { class: "mini-grid-cells" });
        for (const t of shown) grid.append(createMiniBot(t, 13));
        this.miniGrid.append(grid);
        pruneMiniBots();
      }
      const hint = this.miniGrid.querySelector(".hotkey-hint");
      if (hint) hint.textContent = peek ? peek.label : hotkey;
    }

    syncMiniBotStates(State.tasks);
    this.engine.setState(State.effectiveState);
  }

  /** Settings coming from Rust at boot */
  applySettings() {
    Sound.setEnabled(State.settings.soundEnabled);
    Sound.setVolume(State.settings.soundVolume);
    this.fsm.homeToPetitDelay = State.settings.autoCloseInterval;
    this.fsm.petitToHiddenDelay = State.settings.notchHideInterval;
    State.notify();
  }

  /** Rust already made the top edge click-through, this keeps the island away */
  setFullscreen(on: boolean) {
    if (State.fullscreen === on) return;
    State.fullscreen = on;
    void Bridge.log(`ui  fullscreen ${on ? "on — wake band off" : "off"}`);
    if (!on) {
      State.notify();
      return;
    }
    // A reminder is the one thing a game may not take away, it keeps its countdown
    if (State.reminder && State.view === "reminder" && State.mode === "expanded") {
      void Bridge.log("ui  fullscreen on — the reminder card stays up");
      State.notify();
      return;
    }
    // The chord opens the chat over a game and the game takes its foreground back at once:
    // folding here would pull the island out from under the click that was meant for her
    if (State.mode === "expanded" && WORK_VIEWS.has(State.view)) {
      void Bridge.log(`ui  fullscreen on — ${State.view} stays up`);
      State.notify();
      return;
    }
    // Down and away: a game took the screen, a chord brings her back
    this.hovered = false;
    this.wasInIsland = false;
    // The fold moves the state and not the window, so take the mode too
    this.fsm.forceHidden();
    this.setMode("hidden");
    State.notify();
  }

  get panelSize() {
    return { w: PANEL_W, h: PANEL_H };
  }

  get chatHeight() {
    return chatPromptHeight(State.chatHistory.length);
  }
}
