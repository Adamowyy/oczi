// DOM ports of the Swift island views: paddings, fonts, colours, wording

import { h, svg, clear, dot } from "./dom";
import { ICONS } from "./icons";
import { Bridge } from "../core/bridge";
import {
  State,
  HEADERLESS_VIEWS,
  routineView,
  type AgentTask,
  type DebloatState,
  type GameBarState,
  type StartupEntry,
  type TweakState,
  type SweepAction,
  type SweepReport,
} from "../core/state";
import { washRGBA, type IslandViewName, type Wash } from "../core/layout";
import { t, type TextKey } from "../core/i18n";
import { chatKeyFor, chatLabel } from "../core/providers";
import { buildPrompt, bubble } from "./chat";
import { buildFieldActions, buildTopCluster } from "./controls";
import { createMiniBot, pruneMiniBots } from "../bot/minibots";
import { buildChoose, buildUpload, buildUploading } from "./upload";
import { renderIntegrationCard, type IntegrationCardHooks } from "./integrations";
import { buildMixer } from "./mixer";
import { buildMusicCard, musicKey, musicPlaying } from "./music";
import { debloatLabel } from "../core/debloat-labels";

export interface ViewActions {
  setView(v: IslandViewName): void;
  collapse(): void;
  setFocus(id: string): void;
  /** The eye: snip a region of the screen and ask about it */
  snip(): void;
  /** Keep the island open for `seconds`, 0 until released, so an answer stays readable */
  holdOpen(seconds: number): void;
  /** The open button: opens whatever the focused pill points at */
  openTarget(): void;
  openUrl(url: string): void;
  setAutoClose(seconds: number): void;
  setNotchHide(seconds: number): void;
  openSettingsWindow(): void;
  /** One health scan on demand; deep takes a minute of samples */
  healthScan(deep: boolean): void;
  /** The watch ended, show it and hold it until acknowledged */
  watchFinished(): void;
  /** The mixer's gear: the island window grows so the app rows have room, and shrinks back */
  mixerExpand(expanded: boolean): void;
  blip(): void;
}

export interface ViewHost {
  el: HTMLElement;
  sync(): void;
  /** Called when the view becomes active, for views with a text field */
  focus?(): void;
  /** Called every frame while the view is on screen */
  tick?(nowMs: number): void;
}

// ── Shared pieces ─────────────────────────────────────────────────────────────

function card(wash: Wash, ...children: (Node | string)[]): HTMLElement {
  const el = h("div", { class: wash ? "card wash" : "card" }, ...children);
  if (wash) el.style.setProperty("--wash", washRGBA(wash));
  return el;
}

function btn(
  label: string,
  kind: "primary" | "secondary",
  onClick: () => void,
  kbd?: string,
): HTMLElement {
  return h(
    "button",
    { class: `btn ${kind}`, onclick: onClick },
    h("span", { text: label }),
    kbd ? h("span", { class: "kbd", text: kbd }) : null,
  );
}

// ── Header: one way back home and the gear, nothing else ───────────────────────

export function buildHeader(actions: ViewActions): ViewHost {
  const homeBtn = h("button", { class: "tab", title: t("tab.home"), onclick: () => go("home") }, svg(ICONS.house, 16));
  const updateBtn = h("button", { title: t("set.checkUpdates") }, svg(ICONS.refresh, 14));
  const gearBtn = h("button", { title: t("int.tip"), onclick: () => go("settings") }, svg(ICONS.gear, 16));
  let checking = false;
  updateBtn.addEventListener("click", async () => {
    if (checking) return;
    checking = true;
    actions.blip();
    updateBtn.classList.add("checking");
    try {
      const out = await Bridge.checkUpdateNow();
      void Bridge.log(`update: check ${out.status}`);
      // A newer release opens the update card by itself; only the plain answer needs a card
      if (out.status === "current") {
        State.noteMessage = t("update.upToDate", out.version);
        actions.setView("note");
        actions.holdOpen(3);
      }
    } catch (e) {
      State.noteMessage = t("update.checkFailed", String(e).replace(/^Error:\s*/, ""));
      actions.setView("note");
      actions.holdOpen(3);
    }
    checking = false;
    updateBtn.classList.remove("checking");
  });

  function go(v: IslandViewName) {
    actions.blip();
    actions.setView(v);
  }

  const el = h(
    "div",
    { id: "header" },
    h("div", { class: "tabs" }, homeBtn),
    h("div", { class: "header-actions" }, updateBtn, gearBtn),
  );

  return {
    el,
    sync() {
      const v = State.view;
      homeBtn.classList.toggle("on", v === "home");
      gearBtn.classList.toggle("on", v === "settings");
      clear(gearBtn);
      gearBtn.append(svg(v === "settings" ? ICONS.gearFill : ICONS.gear, 16));
      el.style.opacity = v === "confused" ? "0" : "1";
      el.style.display = HEADERLESS_VIEWS.has(v) ? "none" : "";
    },
  };
}

// ── Home: the deck, with the capsules, the composer and the dock ──────────────

function buildPill(task: AgentTask, actions: ViewActions): HTMLElement {
  const canvas = createMiniBot(task, 20);
  const pill = h(
    "div",
    {
      class: "pill",
      style: `--c:${task.color}`,
      onclick: () => {
        actions.blip();
        actions.setFocus(task.id);
        if (task.id === "integration_prices") {
          actions.holdOpen(0);
          actions.setView("prices");
          return;
        }
        // The PC capsule opens its own screen, not the detail card
        if (task.id === "integration_pc") {
          actions.setView("pc");
          return;
        }
        State.toolDetail = true;
        actions.setView("overview");
      },
    },
    canvas,
    h("span", { class: "lbl", text: task.name }),
  );

  if (task.pillBadge) {
    const colors = { finished: "#2bb673", error: "#e5484d" } as const;
    const icons = { finished: ICONS.check, error: ICONS.xmark } as const;
    const inner = h(
      "i",
      { style: `background:${colors[task.pillBadge]}` },
      svg(icons[task.pillBadge], 8, { stroke: 2.8 }),
    );
    pill.append(h("div", { class: "pill-badge" }, inner));
  }
  return pill;
}

function buildHome(actions: ViewActions): ViewHost {
  const pills = h("div", { class: "pills" });
  const input = h("input", {
    type: "text",
    class: "a-input",
    placeholder: t("chat.placeholder"),
    spellcheck: "false",
    readonly: true,
  }) as HTMLInputElement;
  const composer = h(
    "div",
    { class: "a-composer" },
    ...buildFieldActions(actions),
    input,
    h("button", { class: "a-send", title: t("chat.send") }, svg(ICONS.arrowUp, 13)),
  );
  // the idle bar is a doorway: a click anywhere in it opens the conversation
  composer.addEventListener("mousedown", () => {
    actions.blip();
    actions.setView("prompt");
  });

  const el = h(
    "div",
    { class: "view deck" },
    h(
      "div",
      { class: "card deck-card" },
      h(
        "div",
        { class: "deck-body" },
        // empty on purpose, Oczi is drawn here by the canvas
        h("div", { class: "deck-left" }),
        h("div", { class: "deck-right" }, buildTopCluster(actions), pills, composer),
      ),
    ),
  );
  (el.querySelector(".card") as HTMLElement).style.setProperty("--wash", "var(--accent-soft)");

  let pillKey = "";
  return {
    el,
    sync() {
      // while something plays the now-playing card takes the capsules' slot, the composer stays
      const player = musicPlaying();
      const shown = State.tasks.slice(0, 4);
      const key = player
        ? `music:${musicKey()}`
        : shown.map((t) => `${t.id}:${t.pillBadge ?? ""}`).join("|");
      if (key !== pillKey) {
        pillKey = key;
        clear(pills);
        pills.classList.toggle("player", player);
        if (player) pills.append(buildMusicCard());
        else for (const t of shown) pills.append(buildPill(t, actions));
        pruneMiniBots();
      }
      pills.style.display = !player && shown.length === 0 ? "none" : "";
    },
  };
}

// ── Tools: a grid of tiles; a tile opens the tool's own card, dragging reorders him ──

function buildOverview(actions: ViewActions): ViewHost {
  const grid = h("div", { class: "tools-grid" });
  const empty = h("div", { class: "tools-empty", text: t("tools.empty") });
  const detail = h("div", { class: "tools-detail" });
  const back = h(
    "button",
    {
      class: "tools-back",
      title: t("tools.title"),
      onclick: () => {
        State.toolDetailOpen = false;
        detailKey = "";
        State.notify();
      },
    },
    svg(ICONS.chevronLeft, 11),
    h("span", { text: t("tools.title") }),
  );
  const close = h(
    "button",
    { class: "tools-close", title: t("tools.close"), onclick: () => actions.setView("home") },
    svg(ICONS.xmark, 10),
  );
  const title = h("span", { class: "tools-title", text: t("tools.title") });

  const listPane = h("div", { class: "tools-pane" }, grid, empty);
  const detailPane = h("div", { class: "tools-pane" }, back, detail);

  const el = h(
    "div",
    { class: "view tools" },
    h(
      "div",
      { class: "card tools-card" },
      h(
        "div",
        { class: "tools-body" },
        h("div", { class: "tools-head" }, title, close),
        listPane,
        detailPane,
      ),
    ),
  );

  let detailKey = "";
  let tileKey = "";
  let dragMoved = false;
  let press: { id: string; el: HTMLElement; x: number; y: number } | null = null;
  let suppressClick = 0;

  const hooks: IntegrationCardHooks = {
    get detailOpen() {
      return true;
    },
    openDetail() {
      State.notify();
    },
    closeDetail() {
      State.toolDetailOpen = false;
      detailKey = "";
      State.notify();
    },
    openSettings: () => actions.openSettingsWindow(),
  };

  /** Drag a tile onto another: the two trade places, and the home takes the first four */
  function reorder(fromId: string, toId: string) {
    const list = State.settings.activeIntegrations.slice();
    const from = list.indexOf(fromId);
    const to = list.indexOf(toId);
    if (from < 0 || to < 0 || from === to) return;
    list[from] = toId;
    list[to] = fromId;
    State.settings.activeIntegrations = list;
    State.loadIntegrationTasks();
    void Bridge.saveSettings(State.settings);
    tileKey = "";
    State.notify();
  }

  function tiles(): HTMLElement[] {
    return Array.from(grid.querySelectorAll(".tile")) as HTMLElement[];
  }

  function clearDragMarks() {
    for (const node of tiles()) node.classList.remove("dragging", "drop");
  }

  /** The tile under the cursor, with a little slack so the gaps between tiles do not break a drag */
  function tileAt(x: number, y: number): HTMLElement | null {
    let best: HTMLElement | null = null;
    let bestDist = Infinity;
    for (const node of tiles()) {
      const r = node.getBoundingClientRect();
      const dx = x < r.left ? r.left - x : x > r.right ? x - r.right : 0;
      const dy = y < r.top ? r.top - y : y > r.bottom ? y - r.bottom : 0;
      const dist = Math.hypot(dx, dy);
      if (dist <= 14 && dist < bestDist) {
        best = node;
        bestDist = dist;
      }
    }
    return best;
  }

  // Pointer events, not HTML5 drag: Tauri's file-drop handler owns dragstart inside the island
  function tilePointerDown(e: PointerEvent, id: string) {
    if (e.button !== 0) return;
    press = { id, el: e.currentTarget as HTMLElement, x: e.clientX, y: e.clientY };
    dragMoved = false;
    window.addEventListener("pointermove", tilePointerMove);
    window.addEventListener("pointerup", tilePointerUp);
    window.addEventListener("pointercancel", tilePointerUp);
  }

  function tilePointerMove(e: PointerEvent) {
    if (!press) return;
    if (!dragMoved) {
      if (Math.hypot(e.clientX - press.x, e.clientY - press.y) < 6) return;
      dragMoved = true;
      press.el.classList.add("dragging");
      document.body.classList.add("tile-dragging");
    }
    e.preventDefault();
    const over = tileAt(e.clientX, e.clientY);
    for (const node of tiles()) {
      node.classList.toggle("drop", node === over && node !== press.el);
    }
  }

  function tilePointerUp(e: PointerEvent) {
    window.removeEventListener("pointermove", tilePointerMove);
    window.removeEventListener("pointerup", tilePointerUp);
    window.removeEventListener("pointercancel", tilePointerUp);
    const from = press?.id ?? null;
    const moved = dragMoved;
    press = null;
    dragMoved = false;
    document.body.classList.remove("tile-dragging");
    if (!moved) {
      clearDragMarks();
      return;
    }
    // a drag ends with a click; it must not open the card under it
    suppressClick = Date.now() + 250;
    const over = tileAt(e.clientX, e.clientY);
    clearDragMarks();
    const targetId = over?.dataset.id;
    if (from && targetId && targetId !== from) reorder(from, targetId);
    else State.notify();
  }

  function buildTile(task: AgentTask): HTMLElement {
    const info = State.integrations[task.id];
    const running = task.state === "working";
    const failed = task.pillBadge === "error" || !!info?.error;
    const configured = info?.configured ?? false;
    const sub = running
      ? task.steps[task.stepIndex] ?? ""
      : failed
        ? t("int.failed")
        : configured
          ? t("tools.ready")
          : t("int.missingKey");
    return h(
      "button",
      {
        class: "tile",
        "data-id": task.id,
        onclick: () => {
          if (Date.now() < suppressClick) return;
          actions.blip();
          actions.setFocus(task.id);
          if (task.id === "integration_prices") {
            actions.holdOpen(0);
            actions.setView("prices");
            return;
          }
          // The PC tile opens its own screen, not the detail card
          if (task.id === "integration_pc") {
            actions.setView("pc");
            return;
          }
          State.toolDetailOpen = true;
          detailKey = "";
          State.notify();
        },
        onpointerdown: (e) => tilePointerDown(e as PointerEvent, task.id),
      },
      h("span", { class: "tile-avatar" }, createMiniBot(task, 24)),
      h(
        "span",
        { class: "tile-text" },
        h("span", { class: "tile-name", text: task.name }),
        h("span", { class: "tile-sub", text: sub }),
      ),
      h("i", { class: failed ? "tile-dot bad" : configured ? "tile-dot ok" : "tile-dot" }),
    );
  }

  return {
    el,
    sync() {
      // a capsule opened this view for one tool: show that tool's card at once
      if (State.toolDetail) {
        State.toolDetail = false;
        State.toolDetailOpen = true;
        detailKey = "";
      }
      const open = State.toolDetailOpen;
      listPane.style.display = open ? "none" : "";
      detailPane.style.display = open ? "" : "none";

      if (open) {
        const task = State.focusTask;
        if (task) {
          const info = State.integrations[task.id];
          const key = [
            task.id,
            task.state,
            task.steps.join("|"),
            info?.loaded,
            info?.error,
            info?.configured,
            JSON.stringify(info?.data ?? {}),
          ].join("~");
          if (key !== detailKey) {
            detailKey = key;
            clear(detail);
            detail.append(renderIntegrationCard(task, hooks));
            pruneMiniBots();
          }
        } else if (detailKey !== "") {
          detailKey = "";
          clear(detail);
        }
        return;
      }

      const tasks = State.tasks;
      empty.style.display = tasks.length === 0 ? "" : "none";
      const key = tasks
        .map((t) =>
          [
            t.id,
            t.state,
            t.steps[t.stepIndex] ?? "",
            t.pillBadge ?? "",
            State.integrations[t.id]?.configured,
            State.integrations[t.id]?.error,
          ].join(":"),
        )
        .join("|");
      if (key !== tileKey) {
        tileKey = key;
        clear(grid);
        for (const t of tasks) grid.append(buildTile(t));
        pruneMiniBots();
      }
    },
  };
}

// ── Empty ─────────────────────────────────────────────────────────────────────

function buildEmpty(actions: ViewActions): ViewHost {
  // The button names the provider, refreshed on every sync since the view is built once
  const ask = btn(t("chat.askButton", chatLabel(State.settings.provider)), "primary", () =>
    actions.setView("prompt"),
  );
  const body = h(
    "div",
    { class: "stack", style: "padding:0 18px 0 118px;flex-direction:row;align-items:center;gap:16px" },
    h(
      "div",
      { style: "display:flex;flex-direction:column;gap:5px" },
      h("div", { class: "title", text: t("empty.quiet") }),
      h("div", { class: "sub", text: t("chat.askSub") }),
    ),
    h("div", { class: "grow" }),
    ask,
  );
  return {
    el: h("div", { class: "view" }, card(null, body)),
    sync() {
      const label = ask.querySelector("span");
      if (label) label.textContent = t("chat.askButton", chatLabel(State.settings.provider));
    },
  };
}

// ── Confused ──────────────────────────────────────────────────────────────────

function buildConfused(): ViewHost {
  const body = h(
    "div",
    { class: "stack", style: "padding:0 18px 0 128px" },
    h("div", { class: "title", text: t("empty.tooMuch") }),
    h("div", { class: "sub", text: t("absence.text") }),
  );
  return { el: h("div", { class: "view" }, card("pink", body)), sync() {} };
}

// ── Note ──────────────────────────────────────────────────────────────────────

function buildNote(): ViewHost {
  const title = h("div", { class: "title" });
  const el = h("div", { class: "view" }, card(null, h("div", { class: "stack", style: "padding:0 18px 0 98px" }, title)));
  return {
    el,
    sync() {
      title.textContent = State.noteMessage ?? "";
    },
  };
}

// One line and a bar while the installer comes down; done turns the card into gotowe

function buildUpdate(actions: ViewActions): ViewHost {
  const title = h("div", { class: "title" });
  const pct = h("span", { class: "update-pct" });
  const fill = h("i", { class: "update-fill" });
  const track = h("div", { class: "update-track" }, fill);
  // Once the installer is down the card asks: leave it, or leave now and come back newer
  const later = btn(t("news.dismiss"), "secondary", () => {
    State.update = null;
    State.isPinned = false;
    actions.setView(State.defaultView());
  });
  const restart = btn(t("update.restartNow"), "primary", () => {
    void Bridge.installNow();
  });
  const row = h("div", { class: "row" }, h("div", { class: "grow" }), later, restart);
  const el = h(
    "div",
    { class: "view" },
    card(
      null,
      h(
        "div",
        { class: "stack", style: "padding:0 18px 0 98px" },
        h("div", { class: "update-head" }, title, pct),
        track,
        row,
      ),
    ),
  );
  return {
    el,
    sync() {
      const u = State.update;
      title.textContent = u
        ? u.done
          ? t("update.ready")
          : t("update.downloading", u.version)
        : "";
      const share = u && u.total > 0 ? Math.min(1, u.received / u.total) : 0;
      pct.textContent = !u ? "" : u.done ? "" : u.total > 0 ? `${Math.round(share * 100)}%` : "";
      // An unknown total still fills the bar, the card says the version anyway
      fill.style.width = !u ? "0%" : u.total > 0 ? `${share * 100}%` : "100%";
      el.classList.toggle("unknown", !u || u.total === 0);
      // The buttons only make sense once there is something to install
      row.style.display = u?.done ? "" : "none";
    },
  };
}

// ── Reminder ──────────────────────────────────────────────────────────────────
function answer(actions: ViewActions) {
  if (State.reminder) void Bridge.reminderDone(State.reminder.id);
  const next = State.queuedReminders.shift() ?? null;
  State.reminder = next;
  // Logged because the queue is the only place a second reminder exists by then.
  void Bridge.log(
    next ? `reminder #${next.id} next (${State.queuedReminders.length} more)` : "reminder answered",
  );
  if (next) {
    State.isPinned = true;
    State.reminderShownAt = performance.now();
    actions.setView("reminder");
    return;
  }
  State.isPinned = false;
  actions.collapse();
}

/** The i18n key for each repeat */
const CYCLE: Record<string, TextKey> = {
  daily: "rem.daily",
  weekdays: "rem.weekdays",
  weekly: "rem.weekly",
  monthly: "rem.monthly",
};

/** daily, weekdays, weekly, monthly, or every:<minutes>, where the unit inflects */
function cycleLabel(spec: string): string | null {
  const [kind, arg] = spec.split(":");
  if (kind !== "every") return CYCLE[kind] ? t(CYCLE[kind]) : null;
  const minutes = Number(arg);
  if (!Number.isFinite(minutes) || minutes <= 0) return null;
  if (minutes === 60) return t("rem.hourly");
  if (minutes % 60 === 0) return t(countKey("rem.everyHours", minutes / 60), String(minutes / 60));
  if (minutes === 1) return t("rem.everyMinute");
  return t(countKey("rem.everyMinutes", minutes), String(minutes));
}

/** Polish needs the few form for 2 to 4 and the many form elsewhere; English uses one */
function countKey(base: "rem.everyMinutes" | "rem.everyHours", n: number): TextKey {
  const mod100 = n % 100;
  const mod10 = n % 10;
  const few = mod10 >= 2 && mod10 <= 4 && !(mod100 >= 12 && mod100 <= 14);
  return (few ? `${base}Few` : base) as TextKey;
}

/** How long a reminder stays readable over a fullscreen app before a click may drop it */
export const REMINDER_FULLSCREEN_HOLD_MS = 5000;

function buildReminder(actions: ViewActions): ViewHost {
  const kind = h("div", { class: "eyebrow" });
  const text = h("div", { class: "title" });
  const whenEl = h("div", { class: "sub" });
  const snooze = btn(t("rem.snooze"), "secondary", () => {
    const r = State.reminder;
    if (r) void Bridge.reminderAdd(r.text, "+10m");
    answer(actions);
  });
  const el = h(
    "div",
    { class: "view" },
    card("amber",
      h("div", { class: "stack", style: "padding:0 18px 0 98px" },
        kind,
        text,
        whenEl,
        h("div", { class: "actions", style: "margin-top:8px" },
          h("div", { class: "grow" }),
          snooze,
          btn(t("rem.ok"), "primary", () => answer(actions)),
        ),
      ),
    ),
  );
  // Its own beat, the countdown is the only thing changing without an event
  let ticker = 0;
  const paintWhen = () => {
    const r = State.reminder;
    if (!r) {
      if (ticker) window.clearInterval(ticker);
      ticker = 0;
      return;
    }
    const cycle = r.repeat ? cycleLabel(r.repeat) : null;
    const when = t("rem.at", r.atText);
    let line = cycle ? `${when} · ${cycle}` : when;
    if (State.fullscreen) {
      const left = REMINDER_FULLSCREEN_HOLD_MS - (performance.now() - State.reminderShownAt);
      line += left > 0
        ? ` · ${t("rem.holdIn", String(Math.ceil(left / 1000)))}`
        : ` · ${t("rem.holdDone")}`;
    }
    whenEl.textContent = line;
  };
  return {
    el,
    sync() {
      const r = State.reminder;
      if (!r) return;
      // Only a reminder that came due while Oczi was off is missed
      kind.textContent = r.missed ? t("rem.missedTitle") : t("rem.title");
      kind.classList.toggle("late", r.missed);
      snooze.style.display = r.missed ? "none" : "";
      text.textContent = r.text;
      paintWhen();
      if (State.fullscreen && !ticker) ticker = window.setInterval(paintWhen, 250);
    },
  };
}

// ── Routine report ────────────────────────────────────────────────────────────

/** A failed step is named, never described: routine.stepFailed says what happened */

/** The tick draws itself: this card is gone within seconds */
function doneTick(): SVGSVGElement {
  const ns = "http://www.w3.org/2000/svg";
  const el = document.createElementNS(ns, "svg");
  el.setAttribute("viewBox", "0 0 78 78");
  el.setAttribute("class", "done-tick");
  el.setAttribute("aria-hidden", "true");
  const ring = document.createElementNS(ns, "circle");
  ring.setAttribute("cx", "39");
  ring.setAttribute("cy", "39");
  ring.setAttribute("r", "32");
  const mark = document.createElementNS(ns, "path");
  mark.setAttribute("d", "M23.5 40.5l10.8 10.8 20.5-21.6");
  el.append(ring, mark);
  return el;
}

function buildRoutine(_actions: ViewActions, full: boolean): ViewHost {
  const tick = h("div", { class: full ? "done-tick-wrap" : "done-tick-wrap slim" }, doneTick());
  const kind = h("div", { class: "eyebrow" });
  const title = h("div", { class: "title" });
  const whenEl = h("div", { class: "sub" });
  const note = h("div", { class: "detail" });
  // The slim strip has one line; the taller shape is for something to explain
  const shell = card("green",
    tick,
    h(
      "div",
      { class: "stack", style: full ? "padding:0 156px 0 98px" : "padding:0 116px 0 98px" },
      kind,
      title,
      whenEl,
      note,
    ),
  );
  const el = h("div", { class: "view" }, shell);
  // Replays the tick when a different report takes the card
  let tickId = -1;
  return {
    el,
    sync() {
      const r = State.routineReport;
      if (!r) return;
      const failed = r.outcomes.filter((o) => !o.ok);
      // The slim card says one thing: what ran
      if (!full) {
        kind.style.display = "none";
        whenEl.style.display = "none";
        note.style.display = "none";
      }
      // The wash says how it went before the words do
      shell.style.setProperty("--wash", washRGBA(r.missed ? "red" : failed.length ? "amber" : "green"));
      kind.textContent = r.missed
        ? t("routine.missedTitle")
        : failed.length
          ? t("routine.partialTitle")
          : t("routine.title");
      kind.classList.toggle("late", r.missed || failed.length > 0);
      title.textContent = r.label;
      // A repeating routine has to say so
      const cycle = r.repeat ? cycleLabel(r.repeat) : null;
      const when = t("rem.at", r.atText);
      whenEl.textContent = cycle ? `${when} · ${cycle}` : when;

      // One line, and only when there is something to say
      const wrong = failed[0];
      const line = r.missed
        ? t("routine.missedWhy")
        : wrong
          ? `✗ ${t("routine.stepFailed", wrong.arg)}`
          : "";
      note.textContent = line;
      note.style.display = full && line ? "" : "none";

      // Drawn per appearance: the element is reflowed so the animation replays
      tick.classList.toggle("warn", !r.missed && failed.length > 0);
      tick.classList.toggle("bad", r.missed);
      if (r.id !== tickId) {
        tickId = r.id;
        tick.classList.remove("play");
        void tick.getBoundingClientRect();
        tick.classList.add("play");
      }
    },
  };
}

/** A routine that checked something: the finding is what the card is for */
function buildRoutineCheck(actions: ViewActions): ViewHost {
  const tick = h("div", { class: "done-tick-wrap" }, doneTick());
  const kind = h("div", { class: "eyebrow" });
  const title = h("div", { class: "title" });
  const whenEl = h("div", { class: "sub" });
  const found = h("div", { class: "found" });
  const ok = btn(t("rem.ok"), "primary", () => answerCheck(actions));
  const shell = card(
    "green",
    tick,
    h(
      "div",
      { class: "stack", style: "padding:0 150px 0 98px" },
      kind,
      title,
      whenEl,
      found,
      h("div", { class: "actions", style: "margin-top:4px" }, ok),
    ),
  );
  const el = h("div", { class: "view" }, shell);
  // Replays the tick when a different report takes the card
  let tickId = -1;
  return {
    el,
    sync() {
      const r = State.routineReport;
      if (!r) return;
      const failed = r.outcomes.filter((o) => !o.ok);
      shell.style.setProperty("--wash", washRGBA(failed.length ? "amber" : "green"));
      kind.textContent = failed.length ? t("routine.partialTitle") : t("routine.checkTitle");
      kind.classList.toggle("late", failed.length > 0);
      title.textContent = r.label;
      const cycle = r.repeat ? cycleLabel(r.repeat) : null;
      const when = t("rem.at", r.atText);
      whenEl.textContent = cycle ? `${when} · ${cycle}` : when;
      // Only what a check actually found; a failed step is named instead
      const lines = r.outcomes.map((o) => o.found).filter((f): f is string => Boolean(f));
      const wrong = failed[0];
      const text = wrong
        ? `✗ ${t("routine.stepFailed", wrong.arg)}`
        : lines.join("\n");
      found.textContent = text;
      found.style.display = text ? "" : "none";

      tick.classList.toggle("warn", failed.length > 0);
      if (r.id !== tickId) {
        tickId = r.id;
        tick.classList.remove("play");
        void tick.getBoundingClientRect();
        tick.classList.add("play");
      }
    },
  };
}

/** A check card tells the user something, so its own button puts it away and takes the next */
function answerCheck(actions: ViewActions) {
  const r = State.routineReport;
  if (r) {
    void Bridge.routineDone(r.id);
    void Bridge.log(`routine #${r.id} check dismissed`);
  }
  State.routineReport = null;
  State.isPinned = false;
  const next = State.queuedRoutines.shift() ?? null;
  if (next) {
    State.routineReport = next;
    State.routineShownAt = performance.now();
    const view = routineView(next);
    actions.setView(view);
    if (next.missed || view === "routineCheck") actions.holdOpen(0);
    return;
  }
  actions.collapse();
}

/** The missed routine question: do it now, or let this occurrence go for good */
function settleMissedRoutine(actions: ViewActions, runIt: boolean) {
  const r = State.routineReport;
  if (r) {
    if (runIt) {
      // No routineDone here: a one-off would leave the list before it could run
      void Bridge.routineRunNow(r.id).catch((e) =>
        void Bridge.log(`routine #${r.id} run now failed: ${e}`),
      );
      void Bridge.log(`routine #${r.id} missed — running it now`);
    } else {
      void Bridge.routineDone(r.id);
      void Bridge.log(`routine #${r.id} missed — left as it was`);
    }
  }
  State.routineReport = null;
  State.isPinned = false;
  const next = State.queuedRoutines.shift() ?? null;
  if (next) {
    State.routineReport = next;
    State.routineShownAt = performance.now();
    actions.setView(routineView(next));
    if (next.missed) actions.holdOpen(0);
    return;
  }
  actions.collapse();
}

/** A missed routine: the report, the time it should have run, and the question */
function buildRoutineAsk(actions: ViewActions): ViewHost {
  const kind = h("div", { class: "eyebrow late" });
  const title = h("div", { class: "title" });
  const whenEl = h("div", { class: "sub" });
  const ask = h("div", { class: "sub" });
  const no = btn(t("routine.dismiss"), "secondary", () => settleMissedRoutine(actions, false));
  const yes = btn(t("routine.run"), "primary", () => settleMissedRoutine(actions, true));
  const shell = card(
    "red",
    h(
      "div",
      { class: "stack", style: "padding:0 18px 0 98px" },
      kind,
      title,
      whenEl,
      ask,
      h("div", { class: "actions", style: "margin-top:8px" }, h("div", { class: "grow" }), no, yes),
    ),
  );
  const el = h("div", { class: "view" }, shell);
  return {
    el,
    sync() {
      const r = State.routineReport;
      if (!r) return;
      kind.textContent = t("routine.missedTitle");
      title.textContent = r.label;
      const cycle = r.repeat ? cycleLabel(r.repeat) : null;
      const when = t("rem.at", r.atText);
      whenEl.textContent = cycle ? `${when} · ${cycle}` : when;
      ask.textContent = r.opensApp ? t("routine.askApp") : t("routine.ask");
      // The button names what it does: launch the app, or do the task
      const label = yes.firstElementChild;
      if (label) label.textContent = r.opensApp ? t("routine.runApp") : t("routine.run");
    },
  };
}

// ── What's new (once, after an update) ────────────────────────────────────────

function buildWhatsNew(actions: ViewActions): ViewHost {
  const title = h("div", { class: "title" });
  const body = h("div", {});
  const el = h(
    "div",
    { class: "view" },
    card(null,
      h("div", { class: "stack", style: "padding:0 18px 0 98px" },
        title,
        body,
        h("div", { class: "row" },
          h("div", { class: "grow" }),
          btn(t("news.dismiss"), "primary", () => {
            State.newsMessage = null;
            // Dismissing unpins it, which is what restarts the countdown
            State.isPinned = false;
            actions.setView(State.defaultView());
          }),
        ),
      ),
    ),
  );
  /** The stack clips, so content taller than the card loses its top and bottom */
  function measureWhenShown() {
    // The island animates its height, a read now says nothing about the card
    window.setTimeout(() => {
      if (!el.classList.contains("on")) return;
      const stack = el.querySelector(".stack") as HTMLElement | null;
      const room = stack?.parentElement?.clientHeight ?? 0;
      if (!stack || room <= 0) return;
      void Bridge.log(`news  card ${stack.scrollHeight}/${room}`);
      if (stack.scrollHeight > room + 1) {
        void Bridge.log(`news  card overflows: ${stack.scrollHeight} > ${room}`);
      }
    }, 1100);
  }

  let shown: typeof State.newsMessage = null;
  return {
    el,
    sync() {
      const news = State.newsMessage;
      if (news === shown) return;
      shown = news;
      if (!news) return;
      title.textContent = news.title;
      clear(body);
      body.append(bubble({ id: 0, role: "assistant", content: news.body }));
      measureWhenShown();
    },
  };
}

// ── In-island settings ────────────────────────────────────────────────────────

function buildSettings(actions: ViewActions): ViewHost {
  const autoLabel = h("span", {});
  const segButtons = [5, 15, 30].map((s) =>
    h("button", { onclick: () => actions.setAutoClose(s) }, `${s}s`),
  );
  const notchLabel = h("span", {});
  const notchButtons = [5, 30, 60].map((s) =>
    h("button", { onclick: () => actions.setNotchHide(s) }, `${s}s`),
  );
  // The key can only be asked about, never read, so the badge comes from Rust
  const keyBadge = h("span", { class: "status-badge" });
  let hasKey = false;
  let lastKeyCheck = -Infinity;
  async function refreshKey() {
    lastKeyCheck = performance.now();
    hasKey = (await Bridge.secretPresent(chatKeyFor(State.settings.provider))) ?? false;
    State.notify();
  }
  void refreshKey();

  const rows = h(
    "div",
    { class: "settings-rows" },
    h(
      "div",
      { class: "settings-row" },
      svg(ICONS.timer, 12),
      autoLabel,
      h("div", { class: "seg" }, ...segButtons),
    ),
    h(
      "div",
      { class: "settings-row" },
      svg(ICONS.timer, 12),
      notchLabel,
      h("div", { class: "seg" }, ...notchButtons),
    ),
    h(
      "div",
      { class: "settings-row", style: "gap:14px" },
      keyBadge,
      h("div", { class: "grow" }),
      h("button", {
        class: "btn secondary",
        onclick: () => {
          actions.blip();
          actions.holdOpen(0);
          actions.setView("feedback");
        },
      }, svg(ICONS.bubble, 13), document.createTextNode(t("fb.open"))),
      h("button", {
        class: "btn secondary",
        onclick: () => actions.openSettingsWindow(),
      }, svg(ICONS.gear, 13), document.createTextNode(t("int.settings"))),
    ),
  );

  const el = h("div", { class: "view" },
    card(null, h("div", { class: "stack", style: "padding:14px 16px 14px 84px" }, rows)));

  return {
    el,
    sync() {
      const s = State.settings;
      autoLabel.textContent = t("set.autoCloseChip", Math.round(s.autoCloseInterval));
      segButtons.forEach((b, i) => b.classList.toggle("on", s.autoCloseInterval === [5, 15, 30][i]));
      notchLabel.textContent = t("set.notchChip", Math.round(s.notchHideInterval));
      notchButtons.forEach((b, i) => b.classList.toggle("on", s.notchHideInterval === [5, 30, 60][i]));
      // Polled so a key saved in the settings window shows without a restart
      if (performance.now() - lastKeyCheck > 1500) void refreshKey();
      clear(keyBadge);
      keyBadge.append(dot(hasKey ? "#22C55E" : "#F4505E", 6), h("span", { text: chatLabel(State.settings.provider) }));
    },
  };
}

// ── Feedback: the bug / idea form ─────────────────────────────────────────────

function fmtWait(secs: number): string {
  const minutes = Math.max(1, Math.ceil(secs / 60));
  const hours = Math.floor(minutes / 60);
  return hours > 0
    ? t("fb.timeH", String(hours), String(minutes % 60))
    : t("fb.timeM", String(minutes));
}

function buildFeedback(_actions: ViewActions): ViewHost {
  const input = h("textarea", {
    class: "fb-input",
    rows: "3",
    maxlength: "1800",
    placeholder: t("fb.placeholder"),
    spellcheck: "false",
  }) as HTMLTextAreaElement;
  const note = h("span", { class: "fb-note" });
  const label = h("span", { text: t("fb.send") });
  const send = h("button", { class: "btn primary" }, label) as HTMLButtonElement;
  let busy = false;
  let cooldown = 0;
  let flash = "";
  let wasActive = false;

  function paint() {
    note.textContent = flash || (cooldown > 0 ? t("fb.cooldown", fmtWait(cooldown)) : "");
    send.disabled = busy || cooldown > 0;
    label.textContent = busy ? t("fb.sending") : t("fb.send");
  }

  async function submit() {
    if (busy || cooldown > 0) return;
    const text = input.value.trim();
    if (!text) {
      flash = t("fb.empty");
      paint();
      return;
    }
    busy = true;
    flash = "";
    paint();
    try {
      await Bridge.reportSend(text);
      input.value = "";
      flash = t("fb.sent");
      void Bridge.log("feedback sent");
    } catch (err) {
      const raw = String(err).replace(/^Error:\s*/, "");
      const wait = /^cooldown:(\d+)/.exec(raw);
      if (wait) {
        cooldown = Number(wait[1]);
        flash = "";
      } else if (raw === "empty") flash = t("fb.empty");
      else if (raw === "tooLong") flash = t("fb.tooLong");
      else flash = t("fb.failed", raw);
    }
    busy = false;
    paint();
  }

  send.addEventListener("click", () => void submit());

  const el = h(
    "div",
    { class: "view" },
    card(
      null,
      h(
        "div",
        { class: "stack fb-stack", style: "padding:12px 16px 12px 84px" },
        h("div", { class: "title", text: t("fb.title") }),
        h("div", { class: "sub", text: t("fb.sub") }),
        input,
        h("div", { class: "fb-row" }, note, send),
      ),
    ),
  );

  return {
    el,
    sync() {
      const active = State.view === "feedback";
      if (active && !wasActive) {
        flash = "";
        void Bridge.reportCooldown()
          .then((secs) => {
            cooldown = secs ?? 0;
            paint();
          })
          .catch(() => {});
      }
      wasActive = active;
      paint();
    },
    focus() {
      input.focus();
    },
  };
}

// ── Placeholders filled in later stages ───────────────────────────────────────

function buildPlaceholder(title: string, sub: string): ViewHost {
  const body = h(
    "div",
    { class: "stack", style: "padding:0 18px 0 118px" },
    h("div", { class: "title", text: title }),
    h("div", { class: "sub", text: sub }),
  );
  return { el: h("div", { class: "view" }, card(null, body)), sync() {} };
}

// ── Registry ──────────────────────────────────────────────────────────────────

// ── PC: the machine's own screen ──────────────────────────────────────────────

/** A finding as one line; subject and value are the program and its number */
function findingText(f: { kind: string; subject: string; value: string }): string {
  const key = `health.f.${f.kind}` as TextKey;
  return f.subject ? t(key, f.subject, f.value) : t(key, f.value);
}

/** How loud a score is, the colour says it at a glance */
function scoreColor(score: number): string {
  return score >= 90 ? "#22c55e" : score >= 70 ? "#f5a524" : "#f4505e";
}

/** 12 minutes ago, from the seconds Rust counted */
function agoText(seconds: number): string {
  if (seconds < 90) return t("health.justNow");
  const minutes = Math.round(seconds / 60);
  if (minutes < 60) return t("health.agoMin", minutes);
  const hours = Math.round(minutes / 60);
  if (hours < 24) return t("health.agoHour", hours);
  return t("health.agoDay", Math.round(hours / 24));
}

/** The PC screen: two things worth doing with a machine, and what is known about it */
function buildPc(actions: ViewActions): ViewHost {
  const leftBody = h("div", { class: "left-body" });
  const left = card(null, leftBody);

  const healthTile = h(
    "button",
    {
      class: "pc-tile tone-health",
      // Clicking always leads somewhere, even mid-scan, a dead tile feels broken
      onclick: () =>
        State.healthBusy || State.health ? actions.setView("report") : actions.healthScan(false),
    },
    h(
      "span",
      { class: "tile-head" },
      svg(ICONS.heart, 12),
      h("span", { class: "big", text: t("pc.health") }),
    ),
    h("span", { class: "small", text: t("pc.healthSub") }),
  );
  const debloatTile = h(
    "button",
    { class: "pc-tile tone-debloat", onclick: () => actions.setView("debloat") },
    h(
      "span",
      { class: "tile-head" },
      svg(ICONS.trash, 12),
      h("span", { class: "big", text: t("pc.debloat") }),
    ),
    h("span", { class: "small", text: t("pc.debloatSub") }),
  );

  const score = h("button", { class: "pc-score", onclick: () => actions.setView("report") });
  const when = h("div", { class: "pc-when" });
  const note = h("div", { class: "pc-note" });

  // A small button, not a third tile: three tiles pushed the frame out of the island
  const watchBtn = h(
    "button",
    {
      class: "pc-watch tone-watch",
      title: t("pc.watchSub"),
      // Opens the card and arms it, it does not start anything
      onclick: () => {
        // A running watch: this is the way back into its card
        if (State.watching) {
          actions.setView("watch");
          return;
        }
        actions.setView("watch");
        State.watchPending = 15;
        State.notify();
      },
    },
    svg(ICONS.timer, 11),
    h("span", { text: t("pc.watchTitle") }),
  );
  // Under the two tiles, beside the score it read as part of the number
  const right = card(
    null,
    h("div", { class: "pc-actions" }, healthTile, debloatTile),
    h("div", { class: "pc-watch-row" }, watchBtn),
    h("div", { class: "pc-stats" },
      h("div", { class: "pc-meta" }, h("div", { class: "pc-when-row" }, score), when, note),
    ),
  );
  const el = h(
    "div",
    { class: "view overview pc" },
    h("div", { class: "left" }, left),
    h("div", { class: "right pc-right" }, right),
  );

  const hooks: IntegrationCardHooks = {
    get detailOpen() {
      return false;
    },
    openDetail() {},
    closeDetail() {},
    openSettings: () => actions.openSettingsWindow(),
  };
  let cardKey = "";

  return {
    el,
    sync() {
      const task = State.tasks.find((t) => t.id === "integration_pc");
      if (task) {
        const info = State.integrations[task.id];
        const key = [task.state, info?.loaded, info?.error, JSON.stringify(info?.data ?? {})].join("~");
        if (key !== cardKey) {
          cardKey = key;
          clear(leftBody);
          leftBody.append(renderIntegrationCard(task, hooks));
        }
      }

      // Says when a watch is running, a second press would be ignored
      watchBtn.textContent = State.watching ? t("pc.watchRunning") : t("pc.watchTitle");

      // A tile that looks dead for three seconds gets pressed twice
      healthTile.classList.toggle("busy", State.healthBusy);
      (healthTile.querySelector(".small") as HTMLElement).textContent = State.healthBusy
        ? t("pc.healthBusy")
        : t("pc.healthSub");

      const report = State.health;
      score.textContent = report ? `${report.score}%` : "—";
      score.style.color = report ? scoreColor(report.score) : "";
      if (!report) {
        when.textContent = t("pc.never");
        note.textContent = "";
        return;
      }
      score.title = t("pc.openReport");
      const ago = Math.max(0, localNowSeconds() - report.at);
      when.textContent = t("pc.lastScan", agoText(ago));
      // The tile counts only what is wrong now, past findings are history
      const problems = report.findings.filter((f) => f.severity === "crit" || f.severity === "warn").length;
      note.textContent = problems > 0 ? t("pc.problems", problems) : t("pc.allGood");
      note.classList.toggle("bad", problems > 0);
    },
  };
}

/** Now in local wall-clock seconds, Date.now() is UTC and the two differ by the zone */
function localNowSeconds(): number {
  return Math.floor(Date.now() / 1000) - new Date().getTimezoneOffset() * 60;
}

/** The findings a check owns, listed in its tooltip so a dot has an answer */
function checkFindings<T extends { kind: string }>(id: string, findings: T[]): T[] {
  const kinds: Record<string, string[]> = {
    events: ["restart", "bugcheck", "hardware", "driverReset", "service", "appCrash", "appHang", "throttle", "diskError"],
    disks: ["diskFull"],
    startup: ["startupLeftover"],
    load: ["cpuHigh", "memHigh", "hog"],
    origin: ["oddProcess"],
    wer: ["bugcheck", "crashModule", "hangModule"],
    reboot: ["reboot"],
  };
  const wanted = kinds[id];
  if (!wanted) return [];
  return findings.filter((f) => wanted.includes(f.kind));
}

/** The verdict after a scan: score, loudest findings and the way to the report */
function buildHealth(actions: ViewActions): ViewHost {
  const eyebrow = h("div", { class: "eyebrow" });
  const title = h("div", { class: "title" });
  const when = h("div", { class: "sub" });
  const lines = h("div", { class: "health-lines" });
  const note = h("div", { class: "detail" });

  const details = btn(t("health.details"), "primary", () => actions.setView("report"));
  const deeper = btn(t("health.deeper"), "secondary", () => actions.healthScan(true));
  const close = btn(t("health.close"), "secondary", () => actions.collapse());
  const buttons = h("div", { class: "health-actions" }, details, deeper, close);

  // No header here, so the text starts where the tabs used to end
  const shell = card(null, h("div", { class: "stack", style: "padding:0 18px 0 66px" },
    eyebrow, title, when, lines, note, buttons));
  const el = h("div", { class: "view" }, shell);

  return {
    el,
    sync() {
      const report = State.health;
      if (!report) {
        eyebrow.textContent = t("health.eyebrow");
        title.textContent = t("health.none");
        when.textContent = "";
        lines.replaceChildren();
        note.textContent = State.healthError ?? "";
        return;
      }
      const loud = report.findings.filter((f) => f.severity !== "info");
      eyebrow.textContent = t("health.eyebrow");
      title.textContent = t("health.score", report.score);
      title.style.color = scoreColor(report.score);
      when.textContent = t("health.took", report.atText, (report.tookMs / 1000).toFixed(1));
      // Three at most, the card is a glance and the window has the list
      lines.replaceChildren(
        ...report.findings.slice(0, 3).map((f) =>
          h("div", { class: `health-line ${f.severity}` },
            h("i", { class: "health-dot" }), findingText(f)),
        ),
      );
      // The model's reading lives in the report, clamping it here cut it mid-word
      note.textContent = loud.length === 0 ? t("health.clean") : "";
      (deeper.querySelector("span") as HTMLElement).textContent = State.healthBusy
        ? t("health.scanning")
        : t("health.deeper");
      (deeper as HTMLButtonElement).disabled = State.healthBusy;
    },
  };
}

// ── Full-panel views: the report and the debloat list ─────────────────────────

/** The whole report in the island; the panel is 640 x 320 so the list scrolls */
function buildReport(actions: ViewActions): ViewHost {
  const head = h("div", { class: "panel-head" });
  const scroll = h("div", { class: "panel-body" });
  const foot = h("div", { class: "panel-foot" });
  const el = h(
    "div",
    { class: "view" },
    card(null, h("div", { class: "panel-view" }, head, scroll, foot)),
  );
  let key = "";

  return {
    el,
    sync() {
      const report = State.health;
      // Repaint only on change, this runs every frame and rebuilding stutters
      const next = report
        ? `${report.at}-${State.healthBusy}-${State.healthDeep}-${report.score}`
        : `none-${State.healthBusy}-${State.healthDeep}`;
      if (next === key) return;
      key = next;

      clear(head);
      clear(scroll);
      clear(foot);

      // A running scan owns the card, old numbers beside it read as the new ones
      if (State.healthBusy) {
        scroll.append(
          h(
            "div",
            { class: "scan-wait" },
            h("div", { class: "scan-dot" }),
            h("div", { class: "scan-title", text: t("health.scanRunning") }),
            h("div", {
              class: "scan-note",
              text: t(State.healthDeep ? "health.scanRunningDeep" : "health.scanRunningShort"),
            }),
          ),
        );
        // Top right, where every other card puts it
        head.append(
          h("div", { class: "grow" }),
          h("button", {
            class: "ghost close",
            text: "×",
            title: t("health.close"),
            onclick: () => actions.collapse(),
          }),
        );
        return;
      }

      head.append(
        h(
          "div",
          { class: "grow" },
          h("div", { class: "eyebrow", text: t("health.eyebrow") }),
          h("div", { class: "title", text: report ? t("health.score", report.score) : t("health.none") }),
          report ? h("div", { class: "sub", text: report.atText }) : null,
        ),
        // The header is hidden here, so leaving is a button
        h("button", { class: "ghost close", text: "×", title: t("debloat.back"), onclick: () => actions.setView("pc") }),
      );

      if (!report) {
        scroll.append(h("div", { class: "panel-advice", text: State.healthError ?? t("health.none") }));
      } else {
        // The model gets its own label, or two verdicts argue
        if (report.advice) {
          scroll.append(
            h("div", { class: "eyebrow", text: t("health.adviceTitle") }),
            h("div", { class: "panel-advice", text: report.advice }),
          );
        }
        const shown = report.findings.slice(0, 4);
        const rest = report.findings.length - shown.length;
        const rows = report.findings.length
          ? shown.map((f) =>
              h(
                "div",
                { class: `panel-row ${f.severity}` },
                h("i", { class: "sev" }),
                h(
                  "span",
                  { class: "text" },
                  findingText(f),
                  // Naming the culprit is the difference between it crashed and this did
                  f.cause
                    ? h("span", {
                        class: "cause",
                        // A peak carries the name of whoever was on the processor then
                        text: f.cause.startsWith("peak.")
                          ? t("health.cause.peak", f.cause.slice(5))
                          : t(("health.cause." + f.cause) as TextKey),
                      })
                    : null,
                ),
                f.fixable
                  ? h("button", {
                      text: t(f.action === "disableStartup" ? "health.fixDisable" : "health.fixClose"),
                      onclick: () => {
                        // The browser's confirm, a fix never runs because a scan said so
                        if (!window.confirm(t("health.fixAsk", f.subject))) return;
                        void Bridge.healthFix(f.action, f.arg).then((message) => {
                          void Bridge.log(`health fix: ${message}`);
                        });
                      },
                    })
                  : null,
              ),
            )
          : [
              // Not repeated under a paragraph that already said it
              report.advice ? "" : h("div", { class: "panel-advice", text: t("health.noFindings") }),
            ];
        scroll.append(...rows);
        // Past the fourth finding is a number, the strip has room for four
        if (rest > 0) scroll.append(h("div", { class: "panel-advice", text: t("health.more", rest) }));
        // Each check names itself and its state, and a dot says how much stands behind it
        scroll.append(
          h(
            "div",
            { class: "panel-checks" },
            ...report.checks.map((c) => {
              const behind = checkFindings(c.id, report.findings).filter(
                (f) => f.severity === "crit" || f.severity === "warn",
              );
              const label = t(("health.check." + c.id) as TextKey);
              return h(
                "span",
                {
                  class: c.state === "ok" ? "on" : c.state === "skip" ? "mute" : "off",
                  // The dot and its number stay, hovering names what was found
                  title: behind.length
                    ? `${label}: ${behind.map((f) => findingText(f)).join("; ")}`
                    : label,
                },
                h("i", { class: "dot" }),
                behind.length > 0 ? `${label} · ${behind.length}` : label,
              );
            }),
          ),
        );
      }

      // One button at a time, there is nothing to press while a scan runs
      const controls: HTMLElement[] = State.healthBusy
        ? [h("button", { class: "primary busy", disabled: "true" as unknown as boolean, text: t("health.scanning") })]
        : [
            h("button", {
              class: "primary",
              text: t("health.rescan"),
              onclick: () => actions.healthScan(false),
            }),
            h("button", {
              class: "ghost",
              text: t("health.rescanDeep"),
              onclick: () => actions.healthScan(true),
            }),
          ];
      // The model already has the machine's tools and asks before changing anything
      if (!State.healthBusy && report && report.findings.some((f) => f.severity !== "info")) {
        controls.push(
          h("button", {
            class: "primary",
            text: t("health.repair"),
            onclick: () => {
              const list = report.findings
                .filter((f) => f.severity !== "info")
                .slice(0, 4)
                .map((f) => findingText(f))
                .join("; ");
              actions.setView("prompt");
              // The seed goes in once the chat field is on screen
              window.setTimeout(() => {
                const field = document.querySelector(".chat-input") as HTMLInputElement | null;
                if (!field) return;
                field.value = t("health.repairAsk", list);
                field.focus();
                field.setSelectionRange(field.value.length, field.value.length);
                State.notify();
              }, 160);
            },
          }),
        );
      }
      foot.append(
        h("span", {
          class: "count",
          text: report
            ? t("health.loadLine", Math.round(report.cpuAvg), Math.round(report.cpuMax), Math.round(report.memMax))
            : "",
        }),
        ...controls,
      );
      // A deep scan tests the line beside its sampling, so it belongs on the card
      if (report?.net && report.net.sent > 0) {
        const net = report.net;
        const loss = Math.round((net.lost / net.sent) * 100);
        foot.append(
          h("span", {
            class: "count",
            text: t("health.netLine", net.medianMs, loss, net.sent, ""),
          }),
        );
      }
    },
  };
}

/** The debloat list; nothing here decides anything without a tick and a confirmation */
async function loadDebloat() {
  const previous = State.debloat;
  State.debloat = {
    items: previous?.items ?? [],
    history: previous?.history ?? [],
    ticked: previous?.ticked ?? [],
    loading: true,
    busy: false,
    pending: [],
    result: previous?.result ?? null,
    tab: previous?.tab ?? "packages",
    game: previous?.game ?? null,
    gameBusy: null,
    gameNote: previous?.gameNote ?? null,
    tweaks: previous?.tweaks ?? null,
    security: previous?.security ?? null,
    securityInfo: null,
    tweakBusy: null,
    tweakNote: previous?.tweakNote ?? null,
    changes: previous?.changes ?? [],
    startup: previous?.startup ?? null,
    startupBusy: null,
    clean: previous?.clean ?? null,
    cleanBusy: false,
    cleanNote: previous?.cleanNote ?? null,
    cleanFreed: previous?.cleanFreed ?? null,
    sweep: previous?.sweep ?? null,
    sweepBusy: null,
    sweepNote: previous?.sweepNote ?? null,
    sweepFreed: previous?.sweepFreed ?? null,
    sweepPicked: previous?.sweepPicked ?? null,
    sweepOpen: previous?.sweepOpen ?? [],
  };
  State.notify();
  // Each reading is its own call and failure, in sequence the window looked dead
  const patch = (part: Partial<DebloatState>) => {
    if (!State.debloat) return;
    State.debloat = { ...State.debloat, ...part };
    State.notify();
  };
  const why = (e: unknown) => (e instanceof Error ? e.message : String(e));

  // Ticks start from a fresh reading: safe packages pre-ticked, careful ones never
  void Bridge.debloatList()
    .then((items) =>
      patch({
        items,
        ticked: items.filter((i) => i.tier === "safe").map((i) => i.name),
        loading: false,
      }),
    )
    .catch((e) => patch({ loading: false, result: { removed: [], failed: [], error: why(e) } }));
  void Bridge.debloatHistory()
    .then((history) => patch({ history: history ?? [] }))
    .catch(() => {});
  void Bridge.gamebarStatus()
    .then((game) => patch({ game }))
    .catch(() => patch({ game: null }));
  void Bridge.tweaksList()
    .then((tweaks) => patch({ tweaks }))
    .catch(() => patch({ tweaks: null }));
  void Bridge.tweaksHistory()
    .then((changes) => patch({ changes: changes ?? [] }))
    .catch(() => {});
  void Bridge.securityStatus()
    .then((security) => patch({ security }))
    .catch(() => patch({ security: null }));
  void Bridge.startupList()
    .then((startup) => patch({ startup }))
    .catch(() => {});
  void Bridge.cleanScan()
    .then((clean) => patch({ clean }))
    .catch(() => {});
  // Its own reading, so a folder Windows will not let us measure takes nothing down
  void Bridge.sweepScan()
    .then((sweep) => patch({ sweep }))
    .catch(() => {});
}

/** One row, one button: a single command keeps the order the halves need */
function gameBarRow(d: DebloatState, g: GameBarState): HTMLElement {
  const busy = d.gameBusy !== null;
  const state = t(g.capture ? "game.dvrOn" : "game.dvrOff");
  const button = g.installed
    ? h("button", {
        class: "ghost",
        text: d.gameBusy === "remove" ? t("game.removing") : t("game.uninstall"),
        disabled: busy,
        onclick: () => void switchGameBar(g),
      })
    : h("button", {
        class: "primary",
        text: d.gameBusy === "install" ? t("game.installing") : t("game.install"),
        disabled: busy,
        onclick: () => void switchGameBar(g),
      });
  return h(
    "div",
    { class: "game-row" },
    h(
      "span",
      { class: "game-name" },
      h("strong", { text: t("game.bar") }),
      h("span", { class: "pkg", text: g.version ? `${g.version} · ${state}` : state }),
    ),
    h("span", {
      class: g.installed ? "game-pill ok" : "game-pill off",
      text: t(g.installed ? "game.present" : "game.absent"),
    }),
    button,
  );
}

/** One click, both halves; the reading afterwards decides what the row says */
async function switchGameBar(state: GameBarState) {
  const d = State.debloat;
  if (!d || d.gameBusy) return;
  const removing = state.installed;
  d.gameBusy = removing ? "remove" : "install";
  d.gameNote = null;
  State.notify();
  try {
    if (removing) {
      // Recording off before the package goes, and the answer is a fresh reading
      d.game = await Bridge.gamebarUninstall();
      d.gameNote = { text: t("game.gone") };
    } else {
      await Bridge.gamebarInstall();
      // Installed: the recording comes back with it, as a fresh Windows has it
      d.game = await Bridge.gamebarCapture(true);
      d.gameNote = { text: t("game.back") };
    }
    void Bridge.log(
      `debloat game bar: ${removing ? "removed with dvr off" : "installed with dvr on"}`,
    );
  } catch (e) {
    d.gameNote = { text: t("game.failed", e instanceof Error ? e.message : String(e)), bad: true };
    void Bridge.log(`debloat game bar: ${removing ? "remove" : "install"} failed`);
  }
  d.gameBusy = null;
  await loadDebloat();
}

function gameBlock(d: DebloatState): HTMLElement {
  const g = d.game;
  const block = h(
    "div",
    { class: "game-block" },
    h("div", { class: "game-eyebrow", text: t("debloat.games") }),
  );
  if (!g) {
    block.append(h("div", { class: "game-note", text: t("debloat.loading") }));
    return block;
  }
  block.append(gameBarRow(d, g));
  // Only offered when the user's own switch could not hold on its own
  if (g.needsAdmin) {
    block.append(
      h(
        "div",
        { class: "game-admin" },
        h("span", { text: t("game.needsAdmin") }),
        h("button", {
          class: "ghost",
          text: d.gameBusy === "admin" ? t("game.adminBusy") : t("game.raiseAdmin"),
          disabled: d.gameBusy !== null,
          onclick: () =>
            void gameAction(
              "admin",
              () => Bridge.gamebarPolicyElevated(!g.capture),
              t("game.adminDone"),
            ),
        }),
      ),
    );
  }
  if (d.gameNote && d.gameNote.text) {
    block.append(
      h("div", { class: d.gameNote.bad ? "game-note bad" : "game-note", text: d.gameNote.text }),
    );
  }
  return block;
}

/** Busy flag up, the answer read back, one line about it */
async function gameAction(
  which: "capture" | "install" | "admin",
  run: () => Promise<GameBarState>,
  said: string,
) {
  const d = State.debloat;
  if (!d || d.gameBusy) return;
  d.gameBusy = which;
  d.gameNote = null;
  State.notify();
  try {
    d.game = await run();
    d.gameNote = said ? { text: said } : null;
    void Bridge.log(`debloat game bar ${which}: ok`);
  } catch (e) {
    d.gameNote = { text: t("game.failed", e instanceof Error ? e.message : String(e)), bad: true };
    void Bridge.log(`debloat game bar ${which}: failed`);
  }
  d.gameBusy = null;
  State.notify();
}

// Two facts this app only reads: what Windows has on, and how to turn it off itself
const SECURITY_INFO: Record<
  "integrity" | "virtualization",
  { name: TextKey; what: TextKey; impact: TextKey; how: TextKey }
> = {
  integrity: {
    name: "sec.integrity",
    what: "sec.integrityWhat",
    impact: "sec.integrityImpact",
    how: "sec.integrityHow",
  },
  virtualization: {
    name: "sec.virtualization",
    what: "sec.virtualizationWhat",
    impact: "sec.virtualizationImpact",
    how: "sec.virtualizationHow",
  },
};

function openSecurityInfo(id: "integrity" | "virtualization") {
  const d = State.debloat;
  if (!d) return;
  d.securityInfo = id;
  void Bridge.log(`debloat security info: ${id}`);
  State.notify();
}

function closeSecurityInfo() {
  const d = State.debloat;
  if (!d || d.securityInfo === null) return;
  d.securityInfo = null;
  State.notify();
}

function securityBlock(d: DebloatState): HTMLElement {
  const block = h(
    "div",
    { class: "game-block" },
    h("div", { class: "game-eyebrow", text: t("sec.title") }),
  );
  const s = d.security;
  if (!s) {
    block.append(h("div", { class: "game-note", text: t("debloat.loading") }));
    return block;
  }
  const row = (id: "integrity" | "virtualization", on: boolean) =>
    h(
      "div",
      { class: "game-row" },
      h("span", { class: "game-name" }, h("strong", { text: t(SECURITY_INFO[id].name) })),
      h("span", {
        class: on ? "game-pill ok" : "game-pill off",
        text: t(on ? "sec.on" : "sec.off"),
      }),
      h("button", {
        class: "sweep-more",
        text: t("sec.more"),
        onclick: () => openSecurityInfo(id),
      }),
    );
  block.append(row("integrity", s.integrity), row("virtualization", s.virtualization));
  return block;
}

function securitySheet(d: DebloatState): HTMLElement | null {
  const id = d.securityInfo;
  if (!id || !d.security) return null;
  const info = SECURITY_INFO[id];
  const on = id === "integrity" ? d.security.integrity : d.security.virtualization;
  const section = (label: TextKey, key: TextKey) =>
    h(
      "div",
      { class: "sec-section" },
      h("div", { class: "sec-label", text: t(label) }),
      h("p", { class: "sec-text", text: t(key) }),
    );
  const steps = h(
    "ol",
    { class: "sec-steps" },
    ...t(info.how)
      .split("\n")
      .map((step) => h("li", { text: step })),
  );
  return h(
    "div",
    { class: "sec-sheet", onclick: (e: Event) => e.stopPropagation() },
    h(
      "div",
      { class: "sec-sheet-head" },
      h(
        "span",
        { class: "sec-sheet-title" },
        h("strong", { text: t(info.name) }),
        h("span", {
          class: on ? "game-pill ok" : "game-pill off",
          text: t(on ? "sec.on" : "sec.off"),
        }),
      ),
      h("button", {
        class: "sec-close",
        text: "×",
        title: t("sec.close"),
        onclick: () => closeSecurityInfo(),
      }),
    ),
    section("sec.what", info.what),
    section("sec.impact", info.impact),
    h(
      "div",
      { class: "sec-section" },
      h("div", { class: "sec-label", text: t("sec.how") }),
      steps,
    ),
  );
}

// One table in Rust, three groups here: a new setting is one row and two strings

/** The label key for a tweak id, a record so a missing id is a type error */
const TWEAK_LABELS: Record<string, TextKey> = {
  "explorer.classicmenu": "tweaks.explorerMenu",
  "explorer.recent": "tweaks.explorerRecent",
  "explorer.frequent": "tweaks.explorerFrequent",
  "explorer.ads": "tweaks.explorerAds",
  "taskbar.widgets": "tweaks.taskbarWidgets",
  "taskbar.copilot": "tweaks.taskbarCopilot",
  "taskbar.search": "tweaks.taskbarSearch",
  "privacy.bing": "tweaks.privacyBing",
  "privacy.copilot": "tweaks.privacyCopilot",
  "privacy.silentapps": "tweaks.privacySilentApps",
  "privacy.suggestions": "tweaks.privacySuggestions",
  "privacy.softlanding": "tweaks.privacySoftLanding",
  "privacy.telemetry": "tweaks.privacyTelemetry",
};

const TWEAK_GROUPS: { id: TweakState["group"]; label: TextKey }[] = [
  { id: "explorer", label: "tweaks.groupExplorer" },
  { id: "taskbar", label: "tweaks.groupTaskbar" },
  { id: "privacy", label: "tweaks.groupPrivacy" },
];

function tweakName(id: string): string {
  const key = TWEAK_LABELS[id];
  return key ? t(key) : id;
}

/** Busy by id, the table re-read, one line about what happened */
async function tweakAction(id: string, run: () => Promise<TweakState[]>) {
  const d = State.debloat;
  if (!d || d.tweakBusy) return;
  d.tweakBusy = id;
  d.tweakNote = null;
  State.notify();
  try {
    d.tweaks = await run();
    d.changes = (await Bridge.tweaksHistory()) ?? [];
    void Bridge.log(`tweak ${id}: ok`);
  } catch (e) {
    d.tweakNote = { text: t("game.failed", e instanceof Error ? e.message : String(e)), bad: true };
    void Bridge.log(`tweak ${id}: failed`);
  }
  d.tweakBusy = null;
  State.notify();
}

function tweakRow(d: DebloatState, tweak: TweakState): HTMLElement {
  const busy = d.tweakBusy !== null;
  // The machine level needs one prompt, so the row says so before the click
  const sub = tweak.needsAdmin
    ? t("tweaks.needsAdmin")
    : tweak.admin
      ? t("tweaks.adminRow")
      : tweak.restart
        ? t("tweaks.restartHint")
        : "";
  // More than two states are drawn as the states themselves, a switch would lie
  if (tweak.choices.length > 0) {
    // The words for each state, in the order the table lists them
    const labels: Record<number, string> = {
      0: t("tweaks.taskbar_search_0"),
      1: t("tweaks.taskbar_search_1"),
      2: t("tweaks.taskbar_search_2"),
    };
    const seg = h("div", { class: "tweak-seg" });
    for (const value of tweak.choices) {
      seg.append(
        h("button", {
          class: tweak.value === value ? "seg on" : "seg",
          text: labels[value] ?? String(value),
          "aria-pressed": tweak.value === value,
          disabled: busy,
          onclick: () => {
            if (value === tweak.value || busy) return;
            void tweakAction(tweak.id, () =>
              tweak.admin
                ? Bridge.tweakElevated(tweak.id, value === tweak.choices[0])
                : Bridge.tweakChoose(tweak.id, value),
            );
          },
        }),
      );
    }
    return h(
      "div",
      { class: "game-row" },
      h(
        "span",
        { class: "game-name" },
        h("strong", { text: tweakName(tweak.id) }),
        sub ? h("span", { class: "pkg", text: sub }) : null,
      ),
      seg,
    );
  }
  const sw = h("button", {
    class: tweak.on ? "switch on" : "switch",
    "aria-pressed": tweak.on,
    title: t(tweak.on ? "tweaks.on" : "tweaks.off"),
    disabled: busy,
    onclick: () =>
      void tweakAction(tweak.id, () =>
        tweak.admin
          ? Bridge.tweakElevated(tweak.id, !tweak.on)
          : Bridge.tweakSet(tweak.id, !tweak.on),
      ),
  });
  return h(
    "div",
    { class: "game-row" },
    h(
      "span",
      { class: "game-name" },
      h("strong", { text: tweakName(tweak.id) }),
      sub ? h("span", { class: "pkg", text: sub }) : null,
    ),
    sw,
  );
}

function tweaksBlock(d: DebloatState): HTMLElement {
  const block = h("div", { class: "tweak-group" });
  if (!d.tweaks) {
    block.append(h("div", { class: "game-note", text: t("debloat.loading") }));
    return block;
  }
  const on = d.tweaks.filter((tweak) => tweak.on).length;
  block.append(
    h(
      "div",
      { class: "tweaks-head" },
      h("span", { class: "game-eyebrow", text: t("tweaks.title") }),
      h("span", { class: "count", text: t("tweaks.count", on, d.tweaks.length) }),
      h("button", {
        class: "deb-refresh",
        text: "↻",
        title: t("debloat.refresh"),
        disabled: d.tweakBusy !== null,
        onclick: () => void refreshTweaks(),
      }),
    ),
  );
  for (const group of TWEAK_GROUPS) {
    const rows = d.tweaks.filter((tweak) => tweak.group === group.id);
    if (rows.length === 0) continue;
    block.append(
      h("div", { class: "game-eyebrow group", text: t(group.label) }),
      ...rows.map((tweak) => tweakRow(d, tweak)),
    );
  }
  if (d.tweakNote && d.tweakNote.text) {
    block.append(
      h("div", { class: d.tweakNote.bad ? "game-note bad" : "game-note", text: d.tweakNote.text }),
    );
  }
  // Half of these are read only when Explorer starts, and the restart closes every folder
  block.append(
    h(
      "div",
      { class: "tweaks-actions" },
      h("button", {
        class: "ghost",
        text: t("tweaks.restartExplorer"),
        disabled: d.tweakBusy !== null,
        onclick: () => void restartExplorer(),
      }),
      h("button", {
        class: "ghost",
        text: t("tweaks.resetAll"),
        disabled: d.tweakBusy !== null || d.tweaks.every((tweak) => !tweak.on && !tweak.admin),
        onclick: () => void resetAllTweaks(),
      }),
    ),
  );
  // The last three changes with the value each replaced, so undo is a write not a guess
  const recent = d.changes.slice(0, 3);
  if (recent.length > 0) {
    block.append(
      h("div", { class: "game-eyebrow group", text: t("tweaks.history") }),
      ...recent.map((change) =>
        h(
          "div",
          { class: "game-row history" },
          h(
            "span",
            { class: "game-name" },
            h("strong", { text: tweakName(change.id) }),
            h("span", { class: "pkg", text: t(change.on ? "tweaks.wasOn" : "tweaks.wasOff") }),
          ),
          h("button", {
            class: "ghost",
            text: t("tweaks.undo"),
            disabled: d.tweakBusy !== null,
            onclick: () => void tweakAction(change.id, () => Bridge.tweakUndo(change.id)),
          }),
        ),
      ),
    );
  }
  return block;
}

/** Re-reads the switches, so a value changed elsewhere shows up */
async function refreshTweaks() {
  const d = State.debloat;
  if (!d || d.tweakBusy) return;
  d.tweakBusy = "refresh";
  d.tweakNote = null;
  State.notify();
  try {
    d.tweaks = await Bridge.tweaksList();
    d.changes = (await Bridge.tweaksHistory()) ?? [];
    void Bridge.log("tweaks: refreshed");
  } catch (e) {
    d.tweakNote = { text: t("game.failed", e instanceof Error ? e.message : String(e)), bad: true };
  }
  d.tweakBusy = null;
  State.notify();
}

async function restartExplorer() {
  const d = State.debloat;
  if (!d || d.tweakBusy) return;
  d.tweakBusy = "explorer";
  State.notify();
  try {
    await Bridge.restartExplorer();
    d.tweakNote = { text: t("tweaks.restarted") };
  } catch (e) {
    d.tweakNote = { text: t("game.failed", e instanceof Error ? e.message : String(e)), bad: true };
  }
  d.tweakBusy = null;
  State.notify();
}

/** Puts every switch back to Windows' default, one row at a time */
async function resetAllTweaks() {
  const d = State.debloat;
  if (!d || !d.tweaks || d.tweakBusy) return;
  d.tweakBusy = "reset";
  d.tweakNote = null;
  State.notify();
  try {
    for (const tweak of d.tweaks.filter((row) => row.on)) {
      d.tweaks = await Bridge.tweakReset(tweak.id);
    }
    d.changes = (await Bridge.tweaksHistory()) ?? [];
    d.tweakNote = { text: t("tweaks.resetDone") };
    void Bridge.log("tweaks: reset to defaults");
  } catch (e) {
    d.tweakNote = { text: t("game.failed", e instanceof Error ? e.message : String(e)), bad: true };
  }
  d.tweakBusy = null;
  State.notify();
}

// ── The autostart tab ─────────────────────────────────────────────────────────
// Logon entries switched as Task Manager does: the Run value stays, its approval byte moves

async function startupAction(entry: StartupEntry, on: boolean) {
  const d = State.debloat;
  if (!d || d.startupBusy) return;
  // The switch moves with the click, schtasks and the approval byte take a moment
  d.startup = d.startup?.map((x) => (x.name === entry.name ? { ...x, on } : x)) ?? null;
  d.startupBusy = entry.name;
  State.notify();
  try {
    d.startup = await Bridge.startupSet(entry.name, on, entry.id ?? "");
    void Bridge.log(`startup ${on ? "on" : "off"}: ${entry.name}`);
  } catch (e) {
    d.startup = d.startup?.map((x) => (x.name === entry.name ? { ...x, on: !on } : x)) ?? null;
    d.tweakNote = { text: t("game.failed", e instanceof Error ? e.message : String(e)), bad: true };
  }
  d.startupBusy = null;
  State.notify();
}

/** Reads the list again, so a program uninstalled outside Oczi shows as gone */
async function refreshStartup() {
  const d = State.debloat;
  if (!d || d.startupBusy) return;
  d.startupBusy = "refresh";
  State.notify();
  try {
    d.startup = await Bridge.startupList();
    void Bridge.log("startup: refreshed");
  } catch (e) {
    d.tweakNote = { text: t("game.failed", e instanceof Error ? e.message : String(e)), bad: true };
  }
  d.startupBusy = null;
  State.notify();
}

function startupBlock(d: DebloatState): HTMLElement {
  const block = h("div", { class: "tweak-group" });
  if (!d.startup) {
    block.append(h("div", { class: "game-note", text: t("debloat.loading") }));
    return block;
  }
  const on = d.startup.filter((entry) => entry.on).length;
  block.append(
    h(
      "div",
      { class: "tweaks-head" },
      h("span", { class: "game-eyebrow", text: t("startup.title") }),
      h("span", { class: "count", text: t("startup.count", on, d.startup.length) }),
      h("button", {
        class: "deb-refresh",
        text: "↻",
        title: t("debloat.refresh"),
        disabled: d.startupBusy !== null,
        onclick: () => void refreshStartup(),
      }),
    ),
  );
  if (d.startup.length === 0) {
    block.append(h("div", { class: "game-note", text: t("startup.empty") }));
    return block;
  }
  const list = h("div", { class: "panel-list" });
  for (const entry of d.startup) {
    list.append(
      h(
        "div",
        { class: "game-row" },
        h(
          "span",
          { class: "game-name" },
          h("strong", { text: entry.name }),
          h("span", {
            class: "pkg",
            text: entry.missing ? t("startup.missing") : entry.command || entry.source,
          }),
          entry.hint ? h("span", { class: "hint", text: t(entry.hint as TextKey) }) : null,
        ),
        h("button", {
          class: entry.on ? "switch on" : "switch",
          "aria-pressed": entry.on,
          title: t(entry.on ? "startup.on" : "startup.off"),
          disabled: d.startupBusy !== null,
          onclick: () => void startupAction(entry, !entry.on),
        }),
      ),
    );
  }
  block.append(list);
  return block;
}

// ── The cleaning tab ──────────────────────────────────────────────────────────
// Two piles measured before and after; a file another program holds counts as skipped

/** Bytes as a person reads them, one decimal under ten */
function bytes(value: number): string {
  const units = ["B", "KB", "MB", "GB", "TB"];
  let left = value;
  let at = 0;
  while (left >= 1024 && at < units.length - 1) {
    left /= 1024;
    at += 1;
  }
  const shown = at === 0 ? Math.round(left) : left < 10 ? left.toFixed(1) : Math.round(left);
  return `${shown} ${units[at]}`;
}

async function cleanScan() {
  const d = State.debloat;
  if (!d || d.cleanBusy) return;
  d.cleanBusy = true;
  d.cleanNote = null;
  State.notify();
  const started = Date.now();
  try {
    d.clean = await Bridge.cleanScan();
  } catch (e) {
    d.tweakNote = { text: t("game.failed", e instanceof Error ? e.message : String(e)), bad: true };
  }
  // An empty folder measures in milliseconds, so the busy line stays up long enough
  const spent = Date.now() - started;
  if (spent < 450) await new Promise((done) => setTimeout(done, 450 - spent));
  d.cleanBusy = false;
  d.cleanNote = { text: t("clean.measured") };
  State.notify();
}

async function cleanRun() {
  const d = State.debloat;
  if (!d || d.cleanBusy) return;
  d.cleanBusy = true;
  d.cleanFreed = null;
  d.cleanNote = null;
  State.notify();
  try {
    d.cleanFreed = await Bridge.cleanRun();
    d.clean = await Bridge.cleanScan();
    void Bridge.log("clean: swept");
  } catch (e) {
    d.tweakNote = { text: t("game.failed", e instanceof Error ? e.message : String(e)), bad: true };
  }
  d.cleanBusy = false;
  State.notify();
}

// Caches and update leftovers: one row per category, one safe button, manual ones on their own

async function sweepScan() {
  const d = State.debloat;
  if (!d || d.sweepBusy) return;
  d.sweepBusy = "scan";
  d.sweepNote = null;
  State.notify();
  try {
    d.sweep = await Bridge.sweepScan();
    d.sweepNote = { text: t("clean.residueMeasured") };
  } catch (e) {
    d.sweepNote = { text: t("game.failed", e instanceof Error ? e.message : String(e)) };
  }
  d.sweepBusy = null;
  State.notify();
}

async function sweepRun(id: SweepAction, picked?: string[]) {
  const d = State.debloat;
  if (!d || d.sweepBusy) return;
  if (id === "selected" && (!picked || picked.length === 0)) return;
  d.sweepBusy = id;
  d.sweepFreed = null;
  d.sweepNote = null;
  State.notify();
  try {
    d.sweepFreed = id === "selected"
      ? await Bridge.sweepSelected(picked ?? [])
      : await Bridge.sweepRun(id);
    // A fresh reading straight after, so the rows show what is really left
    d.sweep = await Bridge.sweepScan().catch(() => d.sweep);
    void Bridge.log(`clean sweep: ${id} done`);
  } catch (e) {
    // A refused prompt says so, instead of showing zero freed as if it worked
    d.sweepNote = { text: t("game.failed", e instanceof Error ? e.message : String(e)) };
  }
  d.sweepBusy = null;
  State.notify();
}

/** Category ids ticked in the list; null means the default: every safe category, no manual one */
function sweepPicked(d: DebloatState, report: SweepReport): string[] {
  const known = report.categories.map((c) => c.id);
  if (d.sweepPicked === null) {
    return report.categories.filter((c) => c.tier === "safe").map((c) => c.id);
  }
  return d.sweepPicked.filter((id) => known.includes(id));
}

/** One row per category: its name, the short line under it and the detail behind the toggle */
const SWEEP_ROWS: { id: string; label: TextKey; note: TextKey; detail: TextKey }[] = [
  { id: "apps", label: "clean.apps", note: "clean.appsSize", detail: "clean.appsWhat" },
  { id: "browsers", label: "clean.browsers", note: "clean.browsersSize", detail: "clean.browsersWhat" },
  { id: "dev", label: "clean.dev", note: "clean.devSize", detail: "clean.devWhat" },
  { id: "crash", label: "clean.crash", note: "clean.crashSize", detail: "clean.crashWhat" },
  { id: "system", label: "clean.system", note: "clean.systemSize", detail: "clean.systemWhat" },
  { id: "nvidia", label: "clean.nvidia", note: "clean.nvidiaSize", detail: "clean.nvidiaWhat" },
  { id: "update", label: "clean.update", note: "clean.updateSize", detail: "clean.updateWhat" },
  { id: "installer", label: "clean.installer", note: "clean.installerSize", detail: "clean.installerWhat" },
  { id: "msi", label: "clean.msi", note: "clean.msiSize", detail: "clean.msiWhat" },
  { id: "leftovers", label: "clean.leftovers", note: "clean.leftoversSize", detail: "clean.leftoversWhat" },
  { id: "downloads", label: "clean.downloads", note: "clean.downloadsSize", detail: "clean.downloadsWhat" },
];

function sweepBlock(d: DebloatState): HTMLElement {
  const block = h(
    "div",
    { class: "tweak-group" },
    h("div", { class: "game-eyebrow", text: t("clean.sweepTitle") }),
  );
  const report = d.sweep;
  if (!report) {
    block.append(
      h("div", { class: "game-note", text: d.sweepBusy ? t("clean.scanning") : t("debloat.loading") }),
    );
    return block;
  }
  for (const row of SWEEP_ROWS) {
    const found = report.categories.find((c) => c.id === row.id);
    const bytesNow = found?.bytes ?? 0;
    const text = found?.blocked
      ? t("clean.blocked")
      : found && found.running.length > 0
        ? t("clean.runningNow", bytes(bytesNow), found.running.join(", "))
        : t(row.note, bytes(bytesNow));
    const name = h(
      "span",
      { class: "game-name" },
      h("strong", { text: t(row.label) }),
      h("span", { class: "pkg", text }),
    );
    // Every row ticks the same way; the two manual rows start unticked, a tick lets
    // "Clean selected" take them, and "Clean everything" always clears them too
    const chosen = sweepPicked(d, report);
    const box = h("input", { type: "checkbox" }) as HTMLInputElement;
    box.checked = chosen.includes(row.id);
    box.disabled = d.sweepBusy !== null;
    box.addEventListener("change", () => {
      d.sweepPicked = box.checked
        ? report.categories.map((c) => c.id).filter((id) => id === row.id || chosen.includes(id))
        : chosen.filter((id) => id !== row.id);
      State.notify();
    });
    // The row keeps its tick and name; the toggle beside it explains in plain words what
    // cleaning this row really removes, and what it leaves alone
    const open = d.sweepOpen.includes(row.id);
    const more = h("button", {
      class: "sweep-more",
      text: t(open ? "clean.less" : "clean.more"),
      disabled: d.sweepBusy !== null,
      onclick: () => {
        d.sweepOpen = open
          ? d.sweepOpen.filter((id) => id !== row.id)
          : [...d.sweepOpen, row.id];
        State.notify();
      },
    });
    block.append(
      h(
        "div",
        { class: "sweep-head" },
        h("label", { class: "game-row sweep-row" }, box, name),
        more,
      ),
    );
    if (open) {
      block.append(h("div", { class: "sweep-detail", text: t(row.detail) }));
    }
    // A manual row names every folder or file it would delete, with its size, in a list of
    // its own — big enough to read and compare before ticking anything
    if (found && found.items.length > 0) {
      const list = h("div", { class: "sweep-items" });
      for (const item of found.items) {
        list.append(
          h(
            "div",
            { class: "sweep-item" },
            h("span", { class: "sweep-item-name", text: item.name }),
            h("span", { class: "sweep-item-size", text: bytes(item.bytes) }),
          ),
        );
      }
      block.append(list);
      if (row.id === "leftovers") {
        block.append(h("div", { class: "game-note", text: t("clean.leftoversWarn") }));
      }
    }
  }
  if (d.sweepNote) {
    block.append(h("div", { class: "game-note", text: d.sweepNote.text }));
  }
  if (d.sweepFreed) {
    const f = d.sweepFreed;
    if (f.error) block.append(h("div", { class: "game-note", text: f.error }));
    block.append(
      h("div", { class: "game-note", text: t("clean.sweepFreed", bytes(f.freed), bytes(f.left)) }),
    );
    if (f.locked > 0) {
      block.append(h("div", { class: "game-note", text: t("clean.leftInUse", bytes(f.locked)) }));
    }
    if (f.denied > 0) {
      block.append(h("div", { class: "game-note", text: t("clean.leftDenied", bytes(f.denied)) }));
    }
  }
  if (d.sweepBusy === "safe" && !report.elevated) {
    // The one window that will appear is the permission prompt, so say so first
    block.append(h("div", { class: "game-note", text: t("clean.residueAdmin") }));
  }
  const actions = h("div", { class: "tweaks-actions" });
  const picked = sweepPicked(d, report);
  actions.append(
    h("button", {
      class: "primary",
      text: d.sweepBusy === "safe" ? t("clean.residueBusy") : t("clean.sweepAll"),
      disabled: d.sweepBusy !== null,
      onclick: () => void sweepRun("safe"),
    }),
  );
  actions.append(
    h("button", {
      class: "ghost",
      text: d.sweepBusy === "selected" ? t("clean.residueBusy") : t("clean.sweepPicked"),
      disabled: d.sweepBusy !== null || picked.length === 0,
      onclick: () => void sweepRun("selected", picked),
    }),
  );
  actions.append(
    h("button", {
      class: "ghost",
      text: t("clean.rescan"),
      disabled: d.sweepBusy !== null,
      onclick: () => void sweepScan(),
    }),
  );
  block.append(actions);
  // What each button takes, so the unticked rows cannot surprise anybody
  block.append(h("div", { class: "game-note", text: t("clean.buttonsNote") }));
  // The quiet promise at the very bottom of the cleaning section
  block.append(h("div", { class: "game-note", text: t("clean.safeNote") }));
  return block;
}

/** The list gives way to one bar while a sweep runs, the tabs above stay where they are */
function sweepLoadingBlock(d: DebloatState): HTMLElement {
  const block = h(
    "div",
    { class: "tweak-group sweep-loading" },
    h("div", { class: "game-eyebrow", text: t("clean.sweepTitle") }),
  );
  const body = h(
    "div",
    { class: "sweep-loading-body" },
    h("div", { class: "sweep-loading-label", text: t("clean.residueBusy") }),
    h(
      "div",
      { class: "sweep-bar", role: "progressbar", "aria-label": t("clean.residueBusy") },
      h("span", { class: "sweep-bar-fill" }),
    ),
  );
  if (d.sweepBusy === "safe" && d.sweep && !d.sweep.elevated) {
    // The one window that will appear is the permission prompt, so say so here too
    body.append(h("div", { class: "game-note", text: t("clean.residueAdmin") }));
  }
  block.append(body);
  return block;
}

function cleanBlock(d: DebloatState): HTMLElement {
  const block = h("div", { class: "tweak-group" });
  const sizes = d.clean;
  if (!sizes) {
    block.append(
      h("div", { class: "game-note", text: d.cleanBusy ? t("clean.scanning") : t("debloat.loading") }),
    );
    return block;
  }
  block.append(
    h(
      "div",
      { class: "game-row" },
      h(
        "span",
        { class: "game-name" },
        h("strong", { text: t("clean.temp") }),
        h("span", { class: "pkg", text: bytes(sizes.temp) }),
      ),
    ),
    h(
      "div",
      { class: "game-row" },
      h(
        "span",
        { class: "game-name" },
        h("strong", { text: t("clean.recycle") }),
        h("span", {
          class: "pkg",
          text: t("clean.recycleItems", bytes(sizes.recycle), sizes.recycleItems),
        }),
      ),
    ),
  );
  if (d.cleanNote) {
    block.append(h("div", { class: "game-note", text: d.cleanNote.text }));
  }
  if (d.cleanFreed) {
    block.append(
      h("div", {
        class: "game-note",
        text: t(
          "clean.freed",
          bytes(d.cleanFreed.temp + d.cleanFreed.recycle),
          bytes(d.cleanFreed.skipped),
        ),
      }),
    );
  }
  block.append(
    h(
      "div",
      { class: "tweaks-actions" },
      h("button", {
        class: "primary",
        text: d.cleanBusy ? t("clean.busy") : t("clean.run"),
        disabled: d.cleanBusy || sizes.temp + sizes.recycle === 0,
        onclick: () => void cleanRun(),
      }),
      h("button", {
        class: "ghost",
        text: t("clean.rescan"),
        disabled: d.cleanBusy,
        onclick: () => void cleanScan(),
      }),
    ),
  );
  return block;
}

async function removeDebloat() {
  const d = State.debloat;
  if (!d || d.busy || d.pending.length === 0) return;
  d.busy = true;
  State.notify();
  try {
    const outcome = await Bridge.debloatRemove(d.pending);
    d.result = { removed: outcome.removed, failed: outcome.failed };
    d.pending = [];
    void Bridge.log(`debloat: ${outcome.removed.length} removed, ${outcome.failed.length} kept`);
  } catch (e) {
    d.result = { removed: [], failed: [], error: e instanceof Error ? e.message : String(e) };
  }
  d.busy = false;
  await loadDebloat();
}

function buildDebloat(actions: ViewActions): ViewHost {
  const head = h("div", { class: "panel-head" });
  const scroll = h("div", { class: "panel-body" });
  const foot = h("div", { class: "panel-foot" });
  const dialog = h("div", { class: "sec-modal" });
  const el = h(
    "div",
    { class: "view" },
    card(null, h("div", { class: "panel-view" }, head, scroll, foot)),
    dialog,
  );
  let key = "";
  let asked = false;

  return {
    el,
    sync() {
      // Read once, then cached until a removal
      if (!State.debloat && !asked) {
        asked = true;
        void loadDebloat();
      }
      const d = State.debloat;
      const extra = d
        ? [
            d.tab,
            d.game ? `${d.game.installed}:${d.game.capture}:${d.game.needsAdmin}:${d.gameBusy}:${d.gameNote?.text}` : "none",
            d.tweaks ? d.tweaks.map((tweak) => `${tweak.id}:${tweak.on}:${tweak.needsAdmin}`).join(",") : "none",
            d.security ? `${d.security.integrity}:${d.security.virtualization}` : "none",
            d.securityInfo ?? "none",
            d.tweakBusy,
            d.tweakNote?.text,
            d.changes.length,
            d.startup ? d.startup.map((entry) => `${entry.name}:${entry.on}`).join(",") : "none",
            d.startupBusy,
            d.clean ? `${d.clean.temp}:${d.clean.recycle}` : "none",
            d.cleanBusy,
            d.cleanNote?.text ?? null,
            d.cleanFreed ? d.cleanFreed.temp + d.cleanFreed.recycle : "none",
            d.sweep ? JSON.stringify(d.sweep) : "none",
            d.sweepBusy,
            d.sweepNote?.text ?? null,
            d.sweepFreed ? JSON.stringify(d.sweepFreed) : "none",
            d.sweepPicked ? d.sweepPicked.join("+") : "all",
            d.sweepOpen.join("+"),
          ].join(",")
        : "none";
      const next = d
        ? [d.loading, d.busy, d.items.length, d.ticked.join(","), d.pending.length, JSON.stringify(d.result), extra].join("|")
        : "none";
      if (next === key) return;
      key = next;
      clear(head);
      clear(scroll);
      clear(foot);
      clear(dialog);
      const sheet = d ? securitySheet(d) : null;
      dialog.className = sheet ? "sec-modal on" : "sec-modal";
      if (sheet) dialog.append(sheet);

      head.append(
        h(
          "div",
          { class: "grow" },
          h("div", { class: "eyebrow", text: t("debloat.title") }),
          h("div", { class: "sub", text: t("debloat.sub") }),
        ),
        h("button", { class: "ghost close", text: "×", title: t("debloat.back"), onclick: () => actions.setView("pc") }),
      );

      // One strip of four tabs, drawn before any of them so a tab looks the same
      const tabButton = (which: DebloatState["tab"], text: string) =>
        h("button", {
          class: State.debloat?.tab === which ? "deb-tab on" : "deb-tab",
          text,
          onclick: () => {
            const open = State.debloat;
            if (!open || open.tab === which) return;
            // A confirmation belongs to the list it names, so opening it keeps the tab
            open.tab = which;
            State.notify();
          },
        });
      const tabs = h(
        "div",
        { class: "deb-tabs" },
        tabButton("packages", t("debloat.tabPackages")),
        tabButton("tweaks", t("debloat.tabTweaks")),
        tabButton("startup", t("debloat.tabStartup")),
        tabButton("clean", t("debloat.tabClean")),
      );

      if (!d || d.loading) {
        scroll.append(tabs, h("div", { class: "panel-advice", text: t("debloat.loading") }));
        return;
      }

      scroll.append(tabs);

      if (d.pending.length > 0) {
        scroll.append(
          h("div", { class: "panel-advice", text: t("debloat.confirm", d.pending.length) }),
          h("div", { class: "panel-advice", text: d.pending.map(debloatLabel).join(", ") }),
        );
        foot.append(
          h("span", { class: "count", text: t("debloat.ticked", d.ticked.length) }),
          h("button", { class: "primary", text: d.busy ? t("debloat.busy") : t("debloat.confirmYes"), onclick: () => void removeDebloat() }),
          h("button", {
            text: t("debloat.cancel"),
            onclick: () => {
              d.pending = [];
              State.notify();
            },
          }),
        );
        return;
      }

      // The extra settings nobody removes and many people turn off
      if (d.tab === "tweaks") {
        scroll.append(gameBlock(d), securityBlock(d), tweaksBlock(d));
        return;
      }

      if (d.tab === "startup") {
        scroll.append(startupBlock(d));
        return;
      }

      if (d.tab === "clean") {
        // While a sweep clears, the bar takes the list's place; the tabs stay on top and usable
        if (d.sweepBusy === "safe" || d.sweepBusy === "selected") {
          scroll.append(sweepLoadingBlock(d));
        } else {
          scroll.append(cleanBlock(d), sweepBlock(d));
        }
        return;
      }

      if (d.items.length === 0) {
        scroll.append(h("div", { class: "panel-advice", text: t("debloat.empty") }));
      }
      // One column: two clipped the long package ids, and the list is usually long
      const grid = h("div", { class: "panel-list" });
      scroll.append(grid);
      for (const item of d.items) {
        const box = h("input", { type: "checkbox" }) as HTMLInputElement;
        box.checked = d.ticked.includes(item.name);
        box.addEventListener("change", () => {
          d.ticked = box.checked
            ? [...d.ticked, item.name]
            : d.ticked.filter((n) => n !== item.name);
          State.notify();
        });
        grid.append(
          h(
            "label",
            { class: "deb-row" },
            box,
            h(
              "span",
              { class: "name" },
              h("strong", { text: debloatLabel(item.name) }),
              h("span", { class: "pkg", text: item.name }),
            ),
            // Only the careful tier needs saying, the rest are consumer apps
            item.tier === "careful" ? h("span", { class: "tier", text: t("debloat.careful") }) : null,
          ),
        );
      }

      if (d.result) {
        scroll.append(
          h("div", {
            class: "panel-advice",
            text: [
              d.result.removed.length ? t("debloat.done", d.result.removed.map(debloatLabel).join(", ")) : "",
              d.result.failed.length ? t("debloat.failed", d.result.failed.map(debloatLabel).join(", ")) : "",
              d.result.error ?? "",
            ]
              .filter(Boolean)
              .join(" · "),
          }),
        );
      }

      foot.append(
        h("span", { class: "count", text: t("debloat.ticked", d.ticked.length) }),
        h("button", {
          class: "primary",
          text: d.busy ? t("debloat.busy") : t("debloat.remove", d.ticked.length),
          onclick: () => {
            if (d.ticked.length === 0) return;
            d.pending = [...d.ticked];
            State.notify();
          },
        }),
      );
    },
  };
}

/** One watch on demand, ending by itself; there is no timer left behind */
async function runWatch(minutes: number, actions: ViewActions) {
  if (State.watching) return;
  // Spent the moment the run starts, or the start screen covers the finished report
  State.watchPending = null;
  State.watching = true;
  State.watchMinutes = minutes;
  State.watchStartAt = Date.now();
  State.notify();
  const deadline = new Promise<null>((resolve) => {
    window.setTimeout(() => resolve(null), (minutes * 60 + 45) * 1000);
  });
  try {
    const result = await Promise.race([Bridge.healthWatch(minutes), deadline]);
    if (result === null) {
      void Bridge.log(`watch ${minutes} min: no answer past its deadline`);
    } else {
      State.watch = result;
      const longest = result.stalls.reduce((max, s) => Math.max(max, s.ms), 0);
      void Bridge.log(
        `watch ${minutes} min: ${result.stalls.length} stalls, longest ${longest} ms${result.cancelled ? ", cancelled" : ""}, net ${result.net?.sent ?? 0} pings ${Math.round(((result.net?.lost ?? 0) / Math.max(1, result.net?.sent ?? 1)) * 100)}% loss, router ${result.net?.gateway || "-"}`,
      );
    }
  } catch (e) {
    void Bridge.log(`watch failed: ${e instanceof Error ? e.message : String(e)}`);
  } finally {
    State.watching = false;
    State.watchPending = null;
    State.notify();
    // A watch runs for minutes, so its result must come to the user
    if (State.watch) actions.watchFinished();
  }
}

function buildWatch(actions: ViewActions): ViewHost {
  const head = h("div", { class: "panel-head" });
  const body = h("div", { class: "panel-body" });
  const foot = h("div", { class: "panel-foot" });
  // While a watch runs the clock is the whole screen
  const clock = h("div", { class: "watch-clock" });
  const clockHint = h("div", { class: "watch-clock-hint" });
  const el = h(
    "div",
    { class: "view" },
    card(null, h("div", { class: "panel-view" }, head, body, foot)),
  );
  let key = "";

  return {
    el,
    tick() {
      // Past zero the samples are still coming back, so the line says that
      if (!State.watching) {
        // A finished watch keeps its last countdown unless it is taken away
        if (clock.textContent !== "") clock.textContent = "";
        return;
      }
      const total = State.watchMinutes * 60;
      const done = Math.floor((Date.now() - State.watchStartAt) / 1000);
      const left = Math.max(0, total - done);
      if (left === 0) {
        clock.textContent = "0:00";
        clockHint.textContent = t("watch.finishing");
        return;
      }
      clock.textContent = `${Math.floor(left / 60)}:${String(left % 60).padStart(2, "0")}`;
      clockHint.textContent = t("watch.keepWorking");
    },
    sync() {
      const watch = State.watch;
      const next = [
        State.watching,
        State.watchPending ?? 0,
        watch?.started ?? 0,
        watch?.stalls.length ?? -1,
        watch?.minutes ?? 0,
        watch?.net?.drops.length ?? -1,
      ].join("|");
      if (next === key) return;
      key = next;
      clear(head);
      clear(body);
      clear(foot);

      head.append(
        h(
          "div",
          { class: "grow" },
          h("div", { class: "eyebrow", text: t("watch.eyebrow") }),
          h("div", {
            class: "title",
            text: State.watching
              ? ""
              : watch
                ? t("watch.stalls", watch.stalls.length, watch.stalls.reduce((max, s) => Math.max(max, s.ms), 0))
                : t("watch.title"),
          }),
        ),
        h("button", { class: "ghost close", text: "×", title: t("debloat.back"), onclick: () => actions.setView("pc") }),
      );

      // What a watch does and that the machine stays usable, two sentences two buttons
      if (State.watchPending !== null && !State.watching) {
        body.append(
          h("div", { class: "panel-advice tall", text: t("watch.intro") }),
        );
        // The two lengths are the confirmation
        foot.append(
          h("button", {
            class: "primary watch-start",
            text: t("watch.minutes", 15),
            onclick: () => {
              State.watchPending = null;
              void runWatch(15, actions);
            },
          }),
          h("button", {
            class: "primary watch-start",
            text: t("watch.minutes", 30),
            onclick: () => {
              State.watchPending = null;
              void runWatch(30, actions);
            },
          }),
          h("button", {
            class: "ghost",
            text: t("health.cancel"),
            onclick: () => {
              State.watchPending = null;
              State.notify();
            },
          }),
        );
        return;
      }

      if (State.watching) {
        // Centred in the room the head and the footer leave
        clockHint.textContent = t("watch.keepWorking");
        body.append(h("div", { class: "watch-live" }, clock, clockHint));
      } else if (!watch) {
        body.append(h("div", { class: "panel-advice", text: t("watch.none") }));
      } else {
        if (watch.stalls.length === 0) {
          body.append(h("div", { class: "panel-advice", text: t("watch.clean") }));
        }
        // What the stops had in common, in one line
        const parts: string[] = [];
        for (const c of watch.culprits ?? []) {
          parts.push(t("watch.part", c.name, c.count, Math.round(c.pct)));
        }
        if (watch.driverStalls) parts.push(t("watch.partDriver", watch.driverStalls));
        if (watch.blindStalls) parts.push(t("watch.partBlind", watch.blindStalls));
        // The stops, who was on the processor, and the rhythm, in one line
        if (parts.length) {
          const rhythm =
            watch.stalls.length >= 3 && watch.gapMinutes > 0 ? t("watch.cadenceShort", watch.gapMinutes) : "";
          body.append(
            h("div", {
              class: "panel-advice",
              text: t("watch.summary", watch.stalls.length, parts.join(" · ")) + rhythm,
            }),
          );
        }

        // The three longest stops; repeating the leading name under each is noise
        const lead = watch.culprits?.[0]?.name ?? "";
        const shownStalls = [...watch.stalls].sort((a, b) => b.ms - a.ms).slice(0, 2);
        shownStalls.forEach((stall) => {
          body.append(
            h(
              "div",
              { class: "panel-row warn" },
              h("i", { class: "sev" }),
              h(
                "span",
                { class: "text" },
                t("watch.stallLine", stall.atText, stall.ms),
                // Heavy driver time means a driver; audiodg at 4 % holds nothing for 3 s
                stall.dpc >= 8
                  ? h("span", { class: "cause", text: t("watch.dpc", Math.round(stall.dpc)) })
                  : stall.top && stall.top !== lead
                    ? h("span", {
                        class: "cause",
                        text:
                          t("watch.culprit", stall.top, Math.round(stall.topPct)) +
                          // The second name is where an audio suite or an overlay shows up
                          (stall.tops?.length > 1 && stall.tops[1].pct >= 5 && stall.tops[1].name !== lead
                            ? t("watch.also", stall.tops[1].name, Math.round(stall.tops[1].pct))
                            : ""),
                      })
                    : h("span", { class: "cause", text: t("watch.stallUnknown") }),
              ),
            ),
          );
        });
        if (watch.stalls.length > shownStalls.length) {
          body.append(
            h("div", {
              class: "panel-advice",
              text: t("watch.more", watch.stalls.length - shownStalls.length),
            }),
          );
        }
        if (watch.dpcPeak >= 8) {
          body.append(
            h("div", { class: "panel-advice", text: t("watch.dpcPeak", Math.round(watch.dpcPeak)) }),
          );
          // Driver suites installed here, and one of them was added recently
          if (watch.suspects?.length) {
            body.append(
              h("div", {
                class: "panel-advice",
                text: t("watch.suspects", watch.suspects.join(", ")),
              }),
            );
          }
        } else if ((watch.culprits?.length ?? 0) === 1 && (watch.culprits[0].count ?? 0) >= 2) {
          body.append(
            h("div", {
              class: "panel-advice",
              text: t("watch.sameCulprit", watch.culprits[0].name),
            }),
          );
        } else if (watch.busiest && !(watch.culprits?.length ?? 0)) {
          body.append(
            h("div", {
              class: "panel-advice",
              text: t(
                "watch.busiest",
                watch.busiest,
                Math.round(watch.busiestPct),
                watch.cores ?? 1,
                Math.round(watch.cpuAvg),
              ),
            }),
          );
        }

        // The network half: was it me or the line, with the router's own numbers
        const net = watch.net;
        if (net && net.sent > 0) {
          const loss = Math.round((net.lost / net.sent) * 100);
          const bad = loss > 0 || net.spikes.length > 0;
          const headline = t("watch.netTitle", loss, net.medianMs, net.maxMs);
          body.append(
            bad
              ? h(
                  "div",
                  { class: "panel-row warn" },
                  h("i", { class: "sev" }),
                  h("span", { class: "text", text: headline }),
                )
              : h("div", { class: "panel-advice", text: headline }),
          );
          if (net.gatewaySent > 0 && net.gatewayLost >= net.gatewaySent) {
            body.append(
              h("div", {
                class: "panel-advice",
                text: t("watch.netRouterSilent", net.gateway),
              }),
            );
          } else if (net.gatewaySent > 0) {
            const gwLoss = Math.round((net.gatewayLost / net.gatewaySent) * 100);
            body.append(
              h("div", {
                class: "panel-advice",
                text:
                  t(
                    "watch.netRouter",
                    net.gateway,
                    gwLoss,
                    net.gatewayMaxMs === 0 ? "<1" : net.gatewayMaxMs,
                  ) +
                  (gwLoss > 0 ? " — " + t("watch.netLocal") : net.lost > 0 ? " — " + t("watch.netProvider") : ""),
              }),
            );
          }
          // Two moments, not five, the repeats made the report look like a log file
          const on = (name?: string) => (name && name !== lead ? t("watch.netOn", name) : "");
          const netEvents = [
            ...net.drops.map((d) => t("watch.netDrop", d.atText, d.seconds) + on(d.top)),
            ...net.spikes.map((s) => t("watch.netSpike", s.atText, s.ms) + on(s.top)),
          ];
          for (const line of netEvents.slice(0, 2)) {
            body.append(h("div", { class: "panel-advice", text: line }));
          }
          if (loss === 0 && net.spikes.length === 0) {
            body.append(h("div", { class: "panel-advice", text: t("watch.netClean", net.maxMs) }));
          }
        } else if (net) {
          body.append(h("div", { class: "panel-advice", text: t("watch.netNone") }));
        }
      }

      // While it runs the only useful button stops it; done, the report waits for Jasne
      const controls: HTMLElement[] = State.watching
        ? [
            h("button", {
              class: "ghost",
              text: t("watch.cancel"),
              onclick: () => void Bridge.healthWatchCancel(),
            }),
          ]
        : [
            // Two lengths, because a freeze can be hours apart
            h("button", {
              class: "ghost",
              text: t("watch.start"),
              onclick: () => {
                State.watchPending = 15;
                State.notify();
              },
            }),
          ];
      if (!State.watching && watch && watch.stalls.length > 0) {
        controls.push(
          h("button", {
            class: "primary",
            text: t("health.repair"),
            onclick: () => {
              const list = watch.stalls
                .slice(0, 3)
                .map((stall) => t("watch.stallLine", stall.atText, stall.ms))
                .join("; ");
              actions.setView("prompt");
              window.setTimeout(() => {
                const field = document.querySelector(".chat-input") as HTMLInputElement | null;
                if (!field) return;
                field.value = t("watch.repairAsk", list);
                field.focus();
                field.setSelectionRange(field.value.length, field.value.length);
                State.notify();
              }, 160);
            },
          }),
        );
      }
      if (!State.watching) {
        controls.push(
          h("button", { class: "primary", text: t("watch.ok"), onclick: () => actions.collapse() }),
        );
      }
      foot.append(
        h("span", { class: "count", text: watch ? watch.startedText : "" }),
        ...controls,
      );
    },
  };
}

// ── Prices ────────────────────────────────────────────────────────────────────

/** Price card: title in, gg.deals numbers out, cover from Steam for the settled App ID */
function buildPrices(actions: ViewActions): ViewHost {
  const input = h("input", {
    class: "pr-input",
    type: "text",
    placeholder: t("prices.placeholder"),
    spellcheck: "false",
  }) as HTMLInputElement;
  const go = h("button", { class: "pr-go" }, t("prices.go"));

  const cover = h("img", { class: "pr-cover", alt: "" }) as HTMLImageElement;
  cover.style.display = "none";
  cover.addEventListener("load", () => {
    cover.style.display = "";
  });
  cover.addEventListener("error", () => {
    cover.style.display = "none";
  });

  const title = h("div", { class: "title" });
  // Side by side, because the point is key price against Steam price
  const keyNow = h("div", { class: "pr-big" });
  const steamNow = h("div", { class: "pr-big" });
  const keyLow = h("div", { class: "pr-low" });
  const steamLow = h("div", { class: "pr-low" });
  // Steam's own verdict and the two counts behind it
  const reviews = h("div", { class: "pr-reviews" });
  const note = h("div", { class: "pr-note" });
  const body = h(
    "div",
    { class: "pr-body" },
    cover,
    h(
      "div",
      { class: "pr-main" },
      title,
      h(
        "div",
        { class: "pr-bigs" },
        h("div", { class: "pr-bigwrap" }, keyNow, h("div", { class: "pr-cap" }, t("prices.keyshops"))),
        h("div", { class: "pr-bigwrap" }, steamNow, h("div", { class: "pr-cap" }, t("prices.shops"))),
      ),
      h("div", { class: "pr-lows" }, keyLow, steamLow),
    ),
  );
  const openPage = btn(t("prices.open"), "primary", () => {
    const url = State.prices?.url;
    if (url) actions.openUrl(url);
  });
  const openSteam = btn(t("prices.steam"), "secondary", () => {
    const id = State.prices?.appId;
    if (id) actions.openUrl(`https://store.steampowered.com/app/${id}/`);
  });
  const actionsRow = h("div", { class: "pr-actions" }, openPage, openSteam);

  /** A price with the currency the key reports, never a converted one */
  const money = (value: string | null | undefined): string =>
    value ? `${value.replace(".", ",")} ${State.prices?.currency ?? ""}`.trim() : "—";

  async function search() {
    const text = input.value.trim();
    void Bridge.log(`prices search: „${text}”`);
    if (!text) {
      State.pricesError = t("prices.empty");
      paint();
      return;
    }
    if (State.pricesBusy) return;
    State.pricesBusy = true;
    State.pricesError = null;
    // The island has to stay out while the lookup runs, or the answer lands unseen
    actions.holdOpen(0);
    paint();
    try {
      State.prices = await Bridge.pricesLookup(text);
    } catch (e) {
      State.pricesError = e instanceof Error ? e.message : String(e);
    } finally {
      State.pricesBusy = false;
      paint();
      // Long enough to read four numbers, not long enough to squat
      actions.holdOpen(45);
    }
  }

  function paint() {
    const offer = State.prices;
    const has = Boolean(offer);
    body.style.display = has ? "" : "none";
    actionsRow.style.display = has ? "" : "none";
    go.disabled = State.pricesBusy;

    // Loudest line wins: an error, then the lookup running, then what the card is for
    note.textContent = State.pricesError
      ? State.pricesError
      : State.pricesBusy
        ? t("prices.busy")
        : has
          ? ""
          : t("prices.hint");
    note.classList.toggle("bad", Boolean(State.pricesError));
    note.style.display = note.textContent ? "" : "none";

    if (!offer) return;
    title.textContent = offer.title;
    keyNow.textContent = money(offer.keyshops);
    steamNow.textContent = money(offer.retail);
    keyLow.textContent = `${t("prices.lowKeyshops")} ${money(offer.historicalKeyshops)}`;
    steamLow.textContent = `${t("prices.lowShops")} ${money(offer.historicalRetail)}`;
    if (offer.image) {
      if (cover.dataset.for !== offer.image) {
        cover.dataset.for = offer.image;
        cover.style.display = "none";
        cover.src = offer.image;
      }
    } else {
      cover.style.display = "none";
    }

    // Steam's own verdict, so the card never argues with the store page
    const counts = (n: number) => n.toLocaleString(State.settings.language === "pl" ? "pl-PL" : "en-US");
    if (offer.reviewScore && offer.reviewPositive !== null && offer.reviewNegative !== null) {
      reviews.style.display = "";
      reviews.dataset.tone = offer.reviewScore >= 7 ? "good" : offer.reviewScore >= 5 ? "mixed" : "bad";
      reviews.textContent = `${t(`prices.review.${offer.reviewScore}` as TextKey)} · ${t(
        "prices.reviewVotes",
        counts(offer.reviewPositive),
        counts(offer.reviewNegative),
      )}`;
    } else {
      reviews.style.display = "none";
    }
  }

  go.addEventListener("click", () => void search());
  input.addEventListener("keydown", (e) => {
    if ((e as KeyboardEvent).key === "Enter") void search();
  });

  const el = h("div", { class: "view" }, card("amber", h("div", { class: "pr" },
    h("div", { class: "pr-top" }, input, go), body, reviews, note, actionsRow)));

  return {
    el,
    sync: paint,
    focus() {
      input.focus();
      input.select();
    },
  };
}

export function buildViews(
  actions: ViewActions,
  onChatHeightChange: () => void,
): Map<IslandViewName, ViewHost> {
  const map = new Map<IslandViewName, ViewHost>();
  map.set("home", buildHome(actions));
  map.set("overview", buildOverview(actions));
  map.set("empty", buildEmpty(actions));
  map.set("confused", buildConfused());
  map.set("note", buildNote());
  map.set("update", buildUpdate(actions));
  map.set("reminder", buildReminder(actions));
  map.set("routine", buildRoutine(actions, false));
  map.set("routineFull", buildRoutine(actions, true));
  map.set("routineCheck", buildRoutineCheck(actions));
  map.set("routineAsk", buildRoutineAsk(actions));
  map.set("whatsnew", buildWhatsNew(actions));
  map.set("settings", buildSettings(actions));
  map.set("prompt", buildPrompt(actions, onChatHeightChange));
  map.set("upload", buildUpload());
  map.set("uploading", buildUploading());
  map.set("choose", buildChoose(actions));
  map.set("prices", buildPrices(actions));
  map.set("pc", buildPc(actions));
  map.set("health", buildHealth(actions));
  map.set("report", buildReport(actions));
  map.set("debloat", buildDebloat(actions));
  map.set("watch", buildWatch(actions));
  map.set("mixer", buildMixer(actions));
  map.set("feedback", buildFeedback(actions));
  // Not in the Windows v1: sending a file by email
  map.set("mail", buildPlaceholder(t("empty.noEmail"), ""));
  map.set("searching", buildPlaceholder(t("view.searching"), ""));
  map.set("result", buildPlaceholder(t("view.result"), ""));
  return map;
}

