// the sound mixer inside the island: outputs on top as drop targets, apps below as rows
//
// The window is the panel the island is drawn in, so the gear grows the panel downward
// through `actions.mixerExpand` and hands it back when the mixer is left.

import { Bridge, type MixerApp, type MixerDevice, type MixerSnapshot } from "../core/bridge";
import { State } from "../core/state";
import { t } from "../core/i18n";
import { h, svg, clear } from "./dom";
import { ICONS } from "./icons";
import type { ViewActions, ViewHost } from "./views";

/** How often the sessions are read while the mixer is the view on screen */
const POLL_MS = 1300;
/** Pause after a move so the row's own poll lands on the new state */
const NOTICE_MS = 2800;

const PALETTE = ["#4CC2FF", "#F472B6", "#E4A11B", "#A3E635", "#7C5CFF", "#F29B38", "#22C55E", "#D97757", "#5AD1E6", "#C9956A"];

function colorFor(name: string): string {
  let hash = 0;
  for (const ch of name) hash = (hash * 31 + (ch.codePointAt(0) ?? 0)) >>> 0;
  return PALETTE[hash % PALETTE.length];
}

function glyph(paths: string[], size = 15, filled = false): SVGSVGElement {
  const el = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  el.setAttribute("viewBox", "0 0 24 24");
  el.setAttribute("width", String(size));
  el.setAttribute("height", String(size));
  el.setAttribute("aria-hidden", "true");
  for (const d of paths) {
    const p = document.createElementNS("http://www.w3.org/2000/svg", "path");
    p.setAttribute("d", d);
    p.setAttribute("fill", filled ? "currentColor" : "none");
    p.setAttribute("stroke", "currentColor");
    p.setAttribute("stroke-width", "1.8");
    p.setAttribute("stroke-linecap", "round");
    p.setAttribute("stroke-linejoin", "round");
    el.append(p);
  }
  return el;
}

const SPEAKER = ["M4 9v6h4l5 4V5L8 9H4z"];
const WAVE_ON = [...SPEAKER, "M16.5 8.8a4.5 4.5 0 0 1 0 6.4", "M19 6.2a8 8 0 0 1 0 11.6"];
const WAVE_OFF = [...SPEAKER, "M17 9.5l4 5", "M21 9.5l-4 5"];

export function buildMixer(actions: ViewActions): ViewHost {
  let snap: MixerSnapshot | null = null;
  let lastKey = "";
  let notice = "";
  let noticeTimer: number | null = null;
  let dragging = false;
  let pointerHeld = false;
  let fetching = false;
  let lastAt = 0;

  const head = h("div", { class: "panel-head mx-head" });
  const devicesEl = h("div", { class: "mx-devices" });
  const appsEl = h("div", { class: "mx-apps" });
  const noteEl = h("div", { class: "mx-note" });
  const el = h(
    "div",
    { class: "view" },
    h("div", { class: "card" }, h("div", { class: "panel-view mixer-view" }, head, devicesEl, appsEl, noteEl)),
  );

  function deviceName(id: string): string {
    return snap?.devices.find((d) => d.id === id)?.name ?? "";
  }

  function flash(text: string) {
    notice = text;
    if (noticeTimer != null) window.clearTimeout(noticeTimer);
    noticeTimer = window.setTimeout(() => {
      notice = "";
      paintIfChanged();
    }, NOTICE_MS);
    paintIfChanged();
  }

  async function refresh() {
    if (fetching || State.view !== "mixer" || State.mode !== "expanded") return;
    const now = Date.now();
    if (now - lastAt < POLL_MS) return;
    lastAt = now;
    fetching = true;
    try {
      const next = await Bridge.mixerSnapshot();
      if (next) snap = next;
      // a failed read still draws the frame, so the view never looks frozen on nothing
      else if (!snap) snap = { canRoute: false, devices: [], apps: [], error: "unavailable" };
      paintIfChanged();
    } finally {
      fetching = false;
    }
  }

  function paintIfChanged() {
    if (!snap) return;
    // never rebuild a row under the pointer or while a slider holds the keyboard
    if (pointerHeld || dragging) return;
    if (document.activeElement instanceof HTMLInputElement) return;
    const key = `${JSON.stringify(snap)}|${notice}|${State.mixerExpanded}`;
    if (key === lastKey) return;
    lastKey = key;
    paint();
  }

  function avatar(app: MixerApp): HTMLElement {
    if (app.icon) {
      return h("img", { class: "mx-avatar", src: app.icon, alt: "", draggable: "false" }) as HTMLElement;
    }
    const color = colorFor(app.name);
    const letter = (app.name.trim()[0] ?? "?").toUpperCase();
    return h("span", {
      class: "mx-avatar letter",
      style: `background:${color}22;color:${color};border-color:${color}44`,
      text: letter,
    });
  }

  function deviceCard(device: MixerDevice): HTMLElement {
    return h(
      "div",
      {
        class: device.isDefault ? "mx-dev default" : "mx-dev",
        "data-id": device.id,
        "data-default": device.isDefault ? "1" : "0",
      },
      glyph(SPEAKER, 14, true),
      h("span", { class: "mx-dev-name", text: device.name }),
      device.isDefault ? h("span", { class: "mx-dev-tag", text: t("mx.default") }) : null,
      h("span", { class: "mx-dev-drop", text: t("mx.dropHere") }),
    );
  }

  function appRow(app: MixerApp): HTMLElement {
    const here = deviceName(app.deviceId);
    const sub = h("span", { class: "mx-sub" });
    if (here) sub.append(document.createTextNode(`${here} · `));
    sub.append(h("span", { class: app.playing ? "playing" : "", text: app.playing ? t("mx.playing") : t("mx.idle") }));
    if (app.routedTo && app.routedTo !== app.deviceId) {
      const target = deviceName(app.routedTo);
      if (target) sub.append(document.createTextNode(` · ${t("mx.pending", target)}`));
    }

    const row = h(
      "div",
      { class: "mx-app", "data-pid": app.pid },
      h("span", { class: "mx-grip" }),
      avatar(app),
      h("div", { class: "mx-meta" }, h("span", { class: "mx-name", text: app.name }), sub),
    );

    const mute = h(
      "button",
      { class: app.muted ? "mx-act muted" : "mx-act", title: app.muted ? t("mx.unmute") : t("mx.mute") },
      glyph(app.muted ? WAVE_OFF : WAVE_ON, 14),
    );
    mute.addEventListener("pointerdown", (e) => e.stopPropagation());
    mute.addEventListener("click", async (e) => {
      e.stopPropagation();
      await Bridge.mixerMute(app.pid, !app.muted);
      await refresh();
    });

    const vol = h("input", {
      class: "mx-vol",
      type: "range",
      min: "0",
      max: "100",
      step: "1",
      value: String(app.volume),
      title: t("mx.volume"),
    }) as HTMLInputElement;
    vol.addEventListener("change", () => {
      void Bridge.mixerVolume(app.pid, Number(vol.value));
    });

    row.append(mute, vol);
    row.addEventListener("pointerdown", (e) => startDrag(e, app, row));
    return row;
  }

  function startDrag(e: PointerEvent, app: MixerApp, row: HTMLElement) {
    if (e.button !== 0) return;
    const target = e.target as HTMLElement | null;
    if (target?.closest("input, button")) return;
    // the island moves on an ordinary press over it; a row press belongs to the row
    e.stopPropagation();
    const current = snap;
    if (!current?.canRoute || current.devices.length < 2) return;
    e.preventDefault();

    const startX = e.clientX;
    const startY = e.clientY;
    let active = false;
    const ghost = h("div", { class: "mx-ghost" }, avatar(app), h("span", { text: app.name }));
    ghost.style.display = "none";

    const devUnder = (x: number, y: number): HTMLElement | null => {
      const hit = document.elementFromPoint(x, y);
      return hit instanceof Element ? hit.closest<HTMLElement>(".mx-dev") : null;
    };

    const move = (ev: PointerEvent) => {
      if (!active && Math.hypot(ev.clientX - startX, ev.clientY - startY) < 6) return;
      if (!active) {
        active = true;
        dragging = true;
        document.body.append(ghost);
        ghost.style.display = "";
        document.body.classList.add("mx-dragging");
        row.classList.add("source");
      }
      ghost.style.left = `${ev.clientX + 12}px`;
      ghost.style.top = `${ev.clientY - 14}px`;
      const under = devUnder(ev.clientX, ev.clientY);
      for (const card of Array.from(el.querySelectorAll<HTMLElement>(".mx-dev"))) {
        card.classList.toggle("over", card === under);
      }
    };

    const finish = (ev: PointerEvent, cancelled: boolean) => {
      window.removeEventListener("pointermove", move);
      window.removeEventListener("pointerup", up);
      window.removeEventListener("pointercancel", cancel);
      const under = active && !cancelled ? devUnder(ev.clientX, ev.clientY) : null;
      ghost.remove();
      document.body.classList.remove("mx-dragging");
      row.classList.remove("source");
      for (const card of Array.from(el.querySelectorAll<HTMLElement>(".mx-dev"))) {
        card.classList.remove("over");
      }
      dragging = false;
      if (!under) return;
      const id = under.dataset.default === "1" ? "" : under.dataset.id ?? "";
      void moveApp(app, id, deviceName(under.dataset.id ?? ""));
    };

    const up = (ev: PointerEvent) => finish(ev, false);
    const cancel = (ev: PointerEvent) => finish(ev, true);

    window.addEventListener("pointermove", move);
    window.addEventListener("pointerup", up);
    window.addEventListener("pointercancel", cancel);
  }

  async function moveApp(app: MixerApp, device: string, name: string) {
    try {
      await Bridge.mixerRoute(app.pid, device);
      flash(t("mx.moved", app.name, name));
    } catch (err) {
      flash(t("mx.moveFailed", app.name, String(err).replace(/^Error:\s*/, "")));
    }
    await refresh();
  }

  function paint() {
    const current = snap;
    if (!current) return;
    const expanded = State.mixerExpanded;

    clear(head);
    head.append(
      h(
        "div",
        { class: "grow mx-title" },
        h("div", { class: "title", text: t("mx.title") }),
        h("div", { class: "sub", text: t("mx.hint") }),
      ),
      h(
        "button",
        {
          class: expanded ? "mx-tool on" : "mx-tool",
          title: expanded ? t("mx.shrink") : t("mx.expand"),
          onclick: () => {
            actions.blip();
            actions.mixerExpand(!State.mixerExpanded);
            paintIfChanged();
          },
        },
        svg(ICONS.gear, 15),
      ),
      h("button", { class: "ghost close", title: t("mx.close"), text: "×", onclick: () => actions.collapse() }),
    );

    clear(devicesEl);
    for (const device of current.devices) devicesEl.append(deviceCard(device));

    clear(appsEl);
    if (current.apps.length === 0) {
      appsEl.append(h("div", { class: "mx-empty", text: t("mx.empty") }));
    }
    for (const app of current.apps) appsEl.append(appRow(app));

    if (current.error) noteEl.textContent = `${t("mx.loadFailed")} ${current.error}`;
    else if (!current.canRoute) noteEl.textContent = t("mx.noRoute");
    else noteEl.textContent = notice;
    noteEl.style.display = noteEl.textContent ? "" : "none";
  }

  // The whole island is one window: while the mixer is on screen the sessions are read
  // on a clock, and the moment another view opens the tick costs nothing more than a test
  window.setInterval(() => void refresh(), POLL_MS);
  window.addEventListener("pointerdown", () => {
    pointerHeld = true;
  });
  window.addEventListener("pointerup", () => {
    pointerHeld = false;
  });
  window.addEventListener("pointercancel", () => {
    pointerHeld = false;
  });

  return {
    el,
    sync() {
      // opening the mixer shows what Windows reports right now, not the last visit
      if (State.view === "mixer" && State.mode === "expanded") void refresh();
    },
  };
}
