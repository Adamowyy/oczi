// now-playing card, one pill for whatever Windows reports

import { h, svg, dot } from "./dom";
import { ICONS } from "./icons";
import { Bridge } from "../core/bridge";
import { State } from "../core/state";
import { t } from "../core/i18n";

const ID = "integration_music";

function data(): Record<string, unknown> {
  return (State.integrations[ID]?.data ?? {}) as Record<string, unknown>;
}

/** Only polled when settings switch the pill on */
export function musicEnabled(): boolean {
  return State.settings.activeIntegrations.includes(ID);
}

/** Something is playing right now */
export function musicPlaying(): boolean {
  return musicEnabled() && data().playing === true;
}

/** Everything drawn except the position, so the clock never rebuilds the card */
export function musicKey(): string {
  const d = data();
  return [d.playing, d.status, d.title, d.artist, d.app, d.durationSecs, d.canPrev, d.canNext, d.canToggle].join("|");
}

/** Last volume the slider saw, so a rebuilt card does not jump before the read lands */
let lastVolume: number | null = null;

function fmt(secs: number): string {
  if (!Number.isFinite(secs) || secs <= 0) return "0:00";
  const total = Math.floor(secs);
  return `${Math.floor(total / 60)}:${String(total % 60).padStart(2, "0")}`;
}


interface Live {
  el: HTMLElement;
  /** performance.now() when this card's sample arrived */
  at: number;
  position: number;
  duration: number;
  playing: boolean;
}

const live = new Set<Live>();
let timer: number | null = null;

function paint(entry: Live, position: number) {
  const fill = entry.el.querySelector<HTMLElement>(".music-fill");
  const time = entry.el.querySelector<HTMLElement>(".music-time");
  if (fill) {
    const ratio = entry.duration > 0 ? Math.min(1, position / entry.duration) : 0;
    fill.style.width = `${(ratio * 100).toFixed(1)}%`;
  }
  if (time) {
    time.textContent =
      entry.duration > 0 ? `${fmt(position)} / ${fmt(entry.duration)}` : fmt(position);
  }
}

/** Advances every card twice a second, stops when the last one goes */
function pump() {
  const now = performance.now();
  for (const entry of [...live]) {
    if (!entry.el.isConnected) {
      live.delete(entry);
      continue;
    }
    const elapsed = entry.playing ? (now - entry.at) / 1000 : 0;
    paint(entry, entry.position + elapsed);
  }
  if (live.size === 0 && timer != null) {
    window.clearInterval(timer);
    timer = null;
  }
}

function paintRange(range: HTMLInputElement, value: number) {
  range.style.setProperty("--val", `${Math.max(0, Math.min(100, value))}%`);
}

export function buildMusicCard(): HTMLElement {
  const d = data();
  const playing = d.playing === true;
  const title = String(d.title ?? "") || t("int.nothingPlaying");
  const artist = String(d.artist ?? "");
  const app = String(d.app ?? "");
  const position = Number(d.positionSecs ?? 0);
  const duration = Number(d.durationSecs ?? 0);

  const button = (
    icon: string,
    action: "prev" | "toggle" | "next",
    label: string,
    enabled: boolean,
    size = 13,
  ) => {
    const el = h(
      "button",
      { class: "music-btn", title: label, onclick: () => void Bridge.mediaControl(action) },
      svg(icon, size, { stroke: 2.1 }),
    ) as HTMLButtonElement;
    // disabled not hidden, the row keeps its shape and the player says it cannot skip
    el.disabled = !enabled;
    return el;
  };

  const time = h("span", { class: "music-time" });
  const fill = h("i", { class: "music-fill" });
  const toggle = h(
    "button",
    {
      class: "music-btn primary",
      title: playing ? t("int.pause") : t("int.play"),
      onclick: () => void Bridge.mediaControl("toggle"),
    },
    svg(playing ? ICONS.pause : ICONS.play, 15, { stroke: 2.4 }),
  ) as HTMLButtonElement;
  toggle.disabled = d.canToggle !== true;

  // the playing app's own volume: read once per card, written as the knob moves
  const range = h("input", {
    type: "range",
    class: "music-range",
    min: "0",
    max: "100",
    step: "1",
    title: t("int.volume"),
  }) as HTMLInputElement;
  range.value = String(lastVolume ?? 50);
  paintRange(range, lastVolume ?? 50);
  // The slider manages the app that is playing, nothing else: with nothing playing, or
  // when no running app maps to the player, it stays greyed out and writes nothing —
  // the system master volume is not its business.
  range.disabled = !playing;
  // a drag fires dozens of input events a second, each one a WASAPI pass on the Rust side
  let lastSent = 0;
  let pending: number | null = null;
  let flush: number | null = null;
  function pushVolume(value: number) {
    const now = performance.now();
    if (now - lastSent >= 120) {
      lastSent = now;
      pending = null;
      void Bridge.mediaVolume(value);
      return;
    }
    pending = value;
    if (flush != null) return;
    flush = window.setTimeout(() => {
      flush = null;
      if (pending == null) return;
      lastSent = performance.now();
      void Bridge.mediaVolume(pending);
      pending = null;
    }, 120);
  }
  range.addEventListener("input", () => {
    const value = Number(range.value);
    lastVolume = value;
    paintRange(range, value);
    pushVolume(value);
  });
  void Bridge.mediaVolumeGet()
    .then((value) => {
      if (!playing) {
        range.disabled = true;
        return;
      }
      if (value == null) {
        range.disabled = true;
        return;
      }
      range.disabled = false;
      lastVolume = value;
      if (!range.matches(":active")) {
        range.value = String(value);
        paintRange(range, value);
      }
    })
    .catch(() => {
      range.disabled = true;
    });

  // app and artist share the header line, the title keeps the full width below it
  const now = [app, artist].filter(Boolean).join(" · ");

  const volume = h(
    "div",
    { class: "music-vol" },
    svg(ICONS.speakerOn, 13),
    range,
  );

  const card = h(
    "div",
    { class: playing ? "music-card playing" : "music-card" },
    h(
      "div",
      { class: "music-head" },
      dot("#F472B6", 7),
      h("b", { text: "Music" }),
      now ? h("span", { class: "music-now", text: now }) : null,
      time,
    ),
    h("div", { class: "music-title", text: title }),
    h("div", { class: "music-track" }, fill),
    h(
      "div",
      { class: "music-controls" },
      h(
        "div",
        { class: "music-transport" },
        button(ICONS.prev, "prev", t("int.prev"), d.canPrev === true),
        toggle,
        button(ICONS.next, "next", t("int.next"), d.canNext === true),
      ),
      volume,
    ),
  );

  const entry: Live = { el: card, at: performance.now(), position, duration, playing };
  live.add(entry);
  paint(entry, position);
  if (timer == null) timer = window.setInterval(pump, 500);
  return card;
}
