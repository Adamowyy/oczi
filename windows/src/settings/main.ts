// settings window, where anything that writes to disk is confirmed

import "./settings.css";
import { Bridge, onEvent, type UpdateProgress } from "../core/bridge";
import { DEFAULT_SETTINGS, type Settings } from "../core/state";
import { CHAT_PROVIDERS, chatProvider, chatKeyFor } from "../core/providers";
import { LANGUAGES, isLang, setLang, t, type TextKey } from "../core/i18n";
import { h, clear } from "../views/dom";

let settings: Settings = { ...DEFAULT_SETTINGS };
let version = "";
/** The monitor picker, kept so it can be re-read when the window reopens */
let screenSelect: HTMLSelectElement | null = null;

const root = document.getElementById("settings-root")!;

async function save() {
  await Bridge.saveSettings(settings);
}


function toggle(on: boolean, onChange: (v: boolean) => void): HTMLElement {
  const el = h("button", { class: on ? "switch on" : "switch", "aria-pressed": on });
  el.addEventListener("click", () => {
    const next = !el.classList.contains("on");
    el.classList.toggle("on", next);
    onChange(next);
  });
  return el;
}

function statusDot(ok: boolean): HTMLElement {
  return h("i", { class: "dot", style: `background:${ok ? "#22c55e" : "#f4505e"}` });
}

// two providers behind one switch, everything provider-shaped is redrawn when it moves

function apiSection(present: Record<string, boolean>): HTMLElement {
  const providerSelect = h("select", {}) as HTMLSelectElement;
  for (const provider of CHAT_PROVIDERS) {
    // "(free)" belongs in the picker alone
    const text = provider.note ? `${provider.label} (${t(provider.note)})` : provider.label;
    providerSelect.append(h("option", { value: provider.id, text }));
  }
  providerSelect.value = chatProvider(settings.provider).id;

  const dot = statusDot(present[chatKeyFor(settings.provider)] ?? false);
  const heading = h("span", { text: chatProvider(settings.provider).label });
  const detail = h("div", { style: "display:flex;flex-direction:column;gap:6px" });
  const feedback = h("div", {});

  function draw() {
    const provider = chatProvider(settings.provider);
    const hasKey = present[provider.key] ?? false;
    heading.textContent = provider.label;
    dot.style.background = hasKey ? "#22c55e" : "#f4505e";
    clear(detail);
    clear(feedback);

    const state = h("span", {
      class: "hint",
      text: hasKey ? t("set.keyStored") : t("set.keyMissing"),
    });
    const field = h("input", {
      type: "password",
      placeholder: hasKey ? t("set.keyPlaceholderSaved") : provider.placeholder,
      style: "flex:1 1 auto;min-width:0",
      autocomplete: "off",
      spellcheck: "false",
    }) as HTMLInputElement;
    const saveBtn = h("button", { class: "primary", text: t("set.keySave") });
    const clearBtn = h("button", { class: "danger", text: t("set.keyRemove") });
    clearBtn.style.display = hasKey ? "" : "none";

    saveBtn.addEventListener("click", async () => {
      const value = field.value.trim();
      if (!value) return;
      try {
        await Bridge.secretSet(provider.key, value);
        present[provider.key] = true;
        draw();
        feedback.append(h("div", { class: "notice ok", text: t("set.keySaved") }));
      } catch (err) {
        feedback.append(h("div", { class: "notice err", text: t("set.keySaveFailed", String(err)) }));
      }
    });

    clearBtn.addEventListener("click", async () => {
      try {
        await Bridge.secretClear(provider.key);
        present[provider.key] = false;
        draw();
        feedback.append(h("div", { class: "notice ok", text: t("set.keyRemoved") }));
      } catch (err) {
        feedback.append(h("div", { class: "notice err", text: t("set.keyRemoveFailed", String(err)) }));
      }
    });

    const model = h("select", {}) as HTMLSelectElement;
    for (const [id, label] of provider.models) model.append(h("option", { value: id, text: label }));
    // a model from the other provider is not offered, the field shows what a chat would send
    model.value = provider.models.some(([id]) => id === settings.model)
      ? settings.model
      : provider.models[0][0];
    model.addEventListener("change", () => {
      settings.model = model.value;
      void save();
    });

    // Gemini has no thinking switch, the row would change nothing
    const thinking =
      provider.id === "gemini"
        ? null
        : h("div", { class: "row" },
            h("label", { text: t("set.thinking") }),
            toggle(settings.thinking, (v) => { settings.thinking = v; void save(); }),
            h("span", { class: "hint", text: t("set.thinkingHint") }),
          );

    for (const node of [
      state,
      h("div", { class: "row" }, h("label", { text: t("set.apiKey") }), field, saveBtn, clearBtn),
      h("div", { class: "row" }, h("label", { text: t("set.model") }), model),
      thinking,
      h("div", { class: "row" },
        h("label", { text: t("set.getKey") }),
        h("button", { text: provider.keyUrl, onclick: () => void Bridge.openUrl(provider.keyUrl) }),
      ),
      h("div", { class: "row" }, h("span", { class: "hint", text: t("set.providerHint") })),
    ]) {
      if (node) detail.append(node);
    }
  }

  providerSelect.addEventListener("change", () => {
    const next = chatProvider(providerSelect.value);
    settings.provider = next.id;
    if (!next.models.some(([id]) => id === settings.model)) settings.model = next.models[0][0];
    void save();
    draw();
    syncInternetSection();
  });

  draw();

  return h(
    "section",
    {},
    h("h2", {}, dot, heading),
    h("div", { class: "row" }, h("label", { text: t("set.provider") }), providerSelect),
    detail,
    feedback,
  );
}


interface SecretField {
  key: string;
  labelKey: TextKey;
  placeholder: string;
  secret: boolean;
}

/** One credential row: input, save button, status dot */
function secretRow(field: SecretField, present: Record<string, boolean>): HTMLElement {
  const stored = present[field.key] ?? false;
  const input = h("input", {
    type: field.secret ? "password" : "text",
    placeholder: field.secret && stored ? t("set.stored") : field.placeholder,
    autocomplete: "off",
    spellcheck: "false",
    style: "flex:1 1 auto;min-width:0",
  }) as HTMLInputElement;
  // a region code or an instance URL is a setting, shown as it is
  if (!field.secret && stored) {
    void Bridge.secretValue(field.key).then((value) => {
      if (value && !input.value) input.value = value;
    });
  }
  const saveBtn = h("button", { text: t("set.save") });
  const clearBtn = h("button", { class: "danger", text: t("set.keyRemove") });
  clearBtn.style.display = stored ? "" : "none";
  const dotEl = statusDot(stored);
  const note = h("span", { class: "hint" });
  saveBtn.addEventListener("click", async () => {
    const value = input.value.trim();
    // An empty field is not a request to delete: only the remove button clears a stored key
    if (!value) return;
    try {
      await Bridge.secretSet(field.key, value);
      present[field.key] = true;
      clearBtn.style.display = "";
      if (field.secret) {
        input.value = "";
        input.placeholder = t("set.stored");
      }
      dotEl.style.background = "#22c55e";
      note.textContent = "";
    } catch (err) {
      dotEl.style.background = "#f5a524";
      note.textContent = String(err);
    }
  });
  clearBtn.addEventListener("click", async () => {
    try {
      await Bridge.secretClear(field.key);
      present[field.key] = false;
      clearBtn.style.display = "none";
      if (field.secret) {
        input.value = "";
        input.placeholder = field.placeholder;
      }
      dotEl.style.background = "#f4505e";
      note.textContent = "";
    } catch (err) {
      note.textContent = String(err);
    }
  });
  return h("div", { class: "row" },
    h("label", { style: "min-width:104px", text: t(field.labelKey) }),
    input, saveBtn, clearBtn, dotEl, note,
  );
}

function webSection(_present: Record<string, boolean>): HTMLElement {
  // The search engine is not a setting: DeepSeek searches on its own server and the
  // keyless DuckDuckGo chain is the fallback, so there is nothing to pick or key here.
  return h(
    "section",
    {},
    h("h2", {}, h("span", { text: t("set.internet") })),
    h("div", { class: "row" },
      h("label", { text: t("set.webSearch") }),
      toggle(settings.webSearch, (v) => { settings.webSearch = v; void save(); }),
      h("span", { class: "hint", text: t("set.webSearchHint") }),
    ),
  );
}

// DeepSeek searches on its own server, so the whole Internet section is hidden there:
// nothing to turn on or off, and a switch nobody understands only invites a bad click.
let internetSection: HTMLElement | null = null;

function syncInternetSection(): void {
  if (internetSection) internetSection.style.display = settings.provider === "deepseek" ? "none" : "";
}


/** Off by default, turning it on takes two clicks, the warning is the gate */
function terminalSection(): HTMLElement {
  const body = h("div", { style: "display:flex;flex-direction:column;gap:8px" });

  const warning = () =>
    h("div", { class: "notice err", style: "padding:10px 12px;line-height:1.45;white-space:normal" },
      h("b", { text: t("set.terminalWarnTitle") }),
      h("div", { style: "margin-top:4px", text: t("set.terminalWarn") }),
      h("div", { style: "margin-top:6px;opacity:.8", text: t("set.terminalLog") }),
    );

  function render(confirming: boolean) {
    clear(body);
    const enabled = settings.terminalEnabled;

    body.append(
      h("div", { class: "row" },
        h("label", { text: t("set.terminal") }),
        toggle(enabled, () => (enabled ? render(false) : render(true))),
        h("span", { class: "hint", text: enabled ? t("set.terminalOn") : t("set.terminalOff") }),
      ),
      h("div", { class: "hint", text: t("set.terminalHint") }),
    );

    if (enabled) {
      body.append(
        warning(),
        h("div", { class: "row" },
          h("button", {
            class: "danger",
            text: t("set.terminalDisable"),
            onclick: () => {
              settings.terminalEnabled = false;
              void save();
              render(false);
            },
          }),
        ),
      );
      return;
    }

    if (confirming) {
      body.append(
        warning(),
        h("div", { class: "row" },
          h("button", {
            class: "danger",
            text: t("set.terminalEnable"),
            onclick: () => {
              settings.terminalEnabled = true;
              void save();
              render(false);
            },
          }),
          h("button", { text: t("set.terminalCancel"), onclick: () => render(false) }),
        ),
      );
    }
  }

  render(false);
  return h("section", {}, h("h2", {}, h("span", { text: t("set.terminal") })), body);
}


interface IntegrationDef {
  id: string;
  name: string;
  color: string;
  /** Credential Manager keys, in the order they are shown */
  fields: SecretField[];
  /** What to show instead of the generic no-key line */
  hintKey?: "set.claudeHint" | "set.hermesHint";
}

// the keyless pills first, then the keyed ones with Games at the top
const INTEGRATIONS: IntegrationDef[] = [
  // no key, no account, this one reads the machine Oczi runs on
  { id: "integration_pc", name: "PC", color: "#4CC2FF", fields: [] },
  // nor this one, Windows reports what is playing
  { id: "integration_music", name: "Music", color: "#F472B6", fields: [] },
  // gg.deals with the user's own key, Steam does the title lookup
  { id: "integration_prices", name: "Games", color: "#E4A11B",
    fields: [
      { key: "ggdeals-api-key", labelKey: "set.ggdealsKey", placeholder: "…", secret: true },
      // the region decides the currency, empty follows the interface language
      { key: "ggdeals-region", labelKey: "set.ggdealsRegion", placeholder: "pl", secret: false },
    ] },
  // no key: hooks in Claude Code's settings.json, installed from the card
  { id: "integration_claude", name: "Claude", color: "#D97757", fields: [], hintKey: "set.claudeHint" },
  // no key: the Hermes plugin written from the card
  { id: "integration_hermes", name: "Hermes", color: "#A3E635", fields: [], hintKey: "set.hermesHint" },
  { id: "integration_stripe", name: "Stripe", color: "#0570DE",
    fields: [{ key: "stripe-api-key", labelKey: "set.secretKey", placeholder: "sk_live_…", secret: true }] },
  { id: "integration_github", name: "GitHub", color: "#F4505E",
    fields: [{ key: "github-token", labelKey: "set.token", placeholder: "ghp_…", secret: true }] },
  { id: "integration_vercel", name: "Vercel", color: "#7C5CFF",
    fields: [{ key: "vercel-token", labelKey: "set.token", placeholder: "…", secret: true }] },
  { id: "integration_n8n", name: "n8n", color: "#F29B38",
    fields: [
      { key: "n8n-url", labelKey: "set.instanceUrl", placeholder: "https://n8n.example.com", secret: false },
      { key: "n8n-api-key", labelKey: "set.apiKey", placeholder: "…", secret: true },
    ] },
  { id: "integration_resend", name: "Resend", color: "#22C55E",
    fields: [{ key: "resend-api-key", labelKey: "set.apiKey", placeholder: "re_…", secret: true }] },
  { id: "integration_notion", name: "Notion", color: "#8C8C8C",
    fields: [{ key: "notion-api-key", labelKey: "set.integrationToken", placeholder: "ntn_…", secret: true }] },
  { id: "integration_calcom", name: "Cal.com", color: "#C9956A",
    fields: [{ key: "calcom-api-key", labelKey: "set.apiKey", placeholder: "cal_…", secret: true }] },
];

const MAX_ACTIVE = 6;

function integrationsSection(present: Record<string, boolean>): HTMLElement {
  const note = h("div", { class: "hint" });
  const list = h("div", { style: "display:flex;flex-direction:column;gap:14px" });

  function updateNote() {
    const used = settings.activeIntegrations.length;
    note.textContent = t("set.integrationsNote", MAX_ACTIVE, used, MAX_ACTIVE);
  }

  for (const def of INTEGRATIONS) {
    const active = settings.activeIntegrations.includes(def.id);
    const sw = h("button", { class: active ? "switch on" : "switch" });
    sw.addEventListener("click", () => {
      const on = settings.activeIntegrations.includes(def.id);
      if (on) {
        settings.activeIntegrations = settings.activeIntegrations.filter((x) => x !== def.id);
      } else {
        if (settings.activeIntegrations.length >= MAX_ACTIVE) return;
        settings.activeIntegrations = [...settings.activeIntegrations, def.id];
      }
      sw.classList.toggle("on", !on);
      updateNote();
      void save();
    });

    const rows = h("div", { style: "display:flex;flex-direction:column;gap:6px;flex:1 1 auto;min-width:0" });
    for (const field of def.fields) rows.append(secretRow(field, present));
    // an integration with nothing to fill in says so
    if (def.fields.length === 0) rows.append(h("div", { class: "hint", text: t(def.hintKey ?? "set.noKeyNeeded") }));

    list.append(
      h("div", { style: "display:flex;gap:12px;align-items:flex-start" },
        h("div", { style: "display:flex;align-items:center;gap:8px;min-width:132px;padding-top:4px" },
          sw,
          h("i", { class: "dot", style: `background:${def.color}` }),
          h("span", { style: "font-size:12.5px", text: def.name }),
        ),
        rows,
      ),
    );
  }

  updateNote();
  return h("section", {}, h("h2", {}, h("span", { text: t("set.integrations") })), note, list);
}


/** The named keys Rust understands, `key_code` is the other half */
const NAMED_KEYS: Record<string, string> = {
  " ": "Space",
  ArrowLeft: "Left",
  ArrowRight: "Right",
  ArrowUp: "Up",
  ArrowDown: "Down",
  Home: "Home",
  End: "End",
  PageUp: "PageUp",
  PageDown: "PageDown",
  Insert: "Insert",
  Delete: "Delete",
  Backspace: "Backspace",
};

const MODIFIER_KEYS = ["Control", "Alt", "Shift", "Meta", "AltGraph"];

type ChordResult = { ok: true; chord: string } | { ok: false; why: "modifier" | "key" | "layout" };

/** A keydown as a chord: modifiers first, then the key */
function chordFor(e: KeyboardEvent): ChordResult {
  // a modifier alone is half a chord, wait for the key
  if (MODIFIER_KEYS.includes(e.key)) return { ok: false, why: "key" };
  const mods: string[] = [];
  if (e.ctrlKey) mods.push("Ctrl");
  if (e.altKey) mods.push("Alt");
  if (e.shiftKey) mods.push("Shift");
  if (e.metaKey) mods.push("Win");

  let key = NAMED_KEYS[e.key];
  if (!key && /^[a-z0-9]$/i.test(e.key)) key = e.key.toUpperCase();
  if (!key && /^F([1-9]|1\d|2[0-4])$/i.test(e.key)) key = e.key.toUpperCase();
  if (!key) return { ok: false, why: "key" };
  // a bare key would be swallowed everywhere, so one modifier is the least
  if (mods.length === 0) return { ok: false, why: "modifier" };
  // Alt+Shift alone is the layout switch, Windows hands the presses away
  if (mods.length === 2 && mods.includes("Alt") && mods.includes("Shift")) {
    return { ok: false, why: "layout" };
  }
  return { ok: true, chord: [...mods, key].join("+") };
}

function hotkeyField(
  initial: string,
  onChord: (chord: string) => void,
  onProblem: (why: "modifier" | "key" | "layout") => void,
): HTMLButtonElement {
  const field = h("button", { class: "hotkey-field", text: initial }) as HTMLButtonElement;
  let chord = initial;
  let recording = false;

  const stop = () => {
    recording = false;
    field.classList.remove("recording");
    field.textContent = chord;
  };

  field.addEventListener("click", () => {
    if (recording) return stop();
    recording = true;
    field.classList.add("recording");
    field.textContent = t("set.hotkeyRecording");
  });

  // a click anywhere else is never mind, not a chord
  document.addEventListener("pointerdown", (e) => {
    if (recording && !field.contains(e.target as Node)) stop();
  });

  document.addEventListener(
    "keydown",
    (e) => {
      if (!recording) return;
      e.preventDefault();
      e.stopPropagation();
      if (e.key === "Escape") return stop();
      const result = chordFor(e);
      if (!result.ok) return onProblem(result.why);
      chord = result.chord;
      stop();
      onChord(chord);
    },
    true,
  );

  return field;
}

async function listMonitors(select: HTMLSelectElement) {
  const monitors = (await Bridge.listMonitors()) ?? [];
  // read after the await, a pick made on the way wins
  const wanted = settings.screen;
  // drop what a previous pass added, and the placeholder
  for (const opt of Array.from(select.options)) {
    if (opt.value.startsWith("monitor:")) opt.remove();
  }
  monitors.forEach((m, i) => {
    const parts = [t("set.screenMonitor", m.number ?? i + 1), `${m.width}×${m.height}`];
    if (m.primary) parts.push(t("set.screenMain"));
    const option = h("option", { value: `monitor:${m.key}`, text: parts.join(" · ") });
    if (m.name) option.title = m.name;
    select.append(option);
  });
  if (wanted.startsWith("monitor:") && !monitors.some((m) => `monitor:${m.key}` === wanted)) {
    select.append(h("option", { value: wanted, text: t("set.screenMissing") }));
  }
  select.value = wanted;
}

// ── Check for updates: a modal with the same progress the island card shows ──

let updateModal: HTMLElement | null = null;
let modalTitle: HTMLElement | null = null;
let modalDetail: HTMLElement | null = null;
let modalBar: HTMLElement | null = null;
let modalFill: HTMLElement | null = null;
let modalActions: HTMLElement | null = null;

function closeUpdateModal() {
  updateModal?.remove();
  updateModal = null;
  modalTitle = modalDetail = modalBar = modalFill = modalActions = null;
}

function modalButtons(state: "none" | "close" | "restart") {
  if (!modalActions) return;
  clear(modalActions);
  if (state === "close") {
    modalActions.append(h("button", { class: "primary", text: t("news.dismiss"), onclick: closeUpdateModal }));
  } else if (state === "restart") {
    modalActions.append(
      h("button", { text: t("news.dismiss"), onclick: closeUpdateModal }),
      h("button", { class: "primary", text: t("update.restartNow"), onclick: () => void Bridge.installNow() }),
    );
  }
}

function openUpdateModal() {
  closeUpdateModal();
  const title = h("div", { class: "u-title", text: t("update.checking") });
  const detail = h("div", { class: "u-detail", text: "" });
  const fill = h("i", { class: "u-fill" });
  const bar = h("div", { class: "u-bar unknown" }, fill);
  const actions = h("div", { class: "u-actions" });
  const card = h("div", { class: "modal-card" }, title, detail, bar, actions);
  const back = h("div", { class: "modal-back" }, card);
  back.addEventListener("click", (e) => {
    if (e.target === back) closeUpdateModal();
  });
  modalTitle = title;
  modalDetail = detail;
  modalBar = bar;
  modalFill = fill;
  modalActions = actions;
  updateModal = back;
  document.body.append(back);
}

function showUpdateProgress(p: UpdateProgress) {
  if (!updateModal || !modalTitle || !modalDetail || !modalBar || !modalFill || !modalActions) return;
  if (p.done && p.received > 0) {
    modalTitle.textContent = t("update.ready");
    modalDetail.textContent = p.version;
    modalBar.style.display = "none";
    modalButtons("restart");
    return;
  }
  if (p.done) {
    modalTitle.textContent = t("update.checkFailed", t("update.downloadFailed"));
    modalDetail.textContent = "";
    modalBar.style.display = "none";
    modalButtons("close");
    return;
  }
  modalTitle.textContent = t("update.downloading", p.version);
  const share = p.total > 0 ? Math.min(1, p.received / p.total) : 0;
  modalDetail.textContent =
    p.total > 0
      ? `${Math.round(share * 100)}% · ${(p.received / 1048576).toFixed(1)} / ${(p.total / 1048576).toFixed(1)} MB`
      : "";
  modalBar.style.display = "";
  modalBar.classList.toggle("unknown", p.total === 0);
  modalFill.style.width = p.total > 0 ? `${share * 100}%` : "100%";
  clear(modalActions);
}

async function checkForUpdates() {
  openUpdateModal();
  try {
    const out = await Bridge.checkUpdateNow();
    if (!updateModal) return;
    if (out.status === "current") {
      if (modalTitle) modalTitle.textContent = t("update.upToDate", version);
      if (modalDetail) modalDetail.textContent = "";
      if (modalBar) modalBar.style.display = "none";
      modalButtons("close");
    } else if (out.status === "downloaded") {
      showUpdateProgress({ version: out.version, received: 1, total: 1, done: true });
    }
    // "busy": another download is running; the progress events drive the modal
  } catch (e) {
    if (!updateModal) return;
    if (modalTitle) modalTitle.textContent = t("update.checkFailed", String(e));
    if (modalDetail) modalDetail.textContent = "";
    if (modalBar) modalBar.style.display = "none";
    modalButtons("close");
  }
}

function generalSection(): HTMLElement {
  const language = h("select", {}) as HTMLSelectElement;
  for (const { tag, label } of LANGUAGES) language.append(h("option", { value: tag, text: label }));
  language.value = settings.language;
  language.addEventListener("change", () => {
    if (!isLang(language.value)) return;
    settings.language = language.value;
    void save();
    // the texts live in the widgets, so a language change rebuilds the window
    location.reload();
  });

  const autoClose = h("input", {
    type: "number", min: "5", max: "120", step: "1",
    value: String(Math.round(settings.autoCloseInterval)),
    style: "width:72px",
  }) as HTMLInputElement;
  autoClose.addEventListener("change", () => {
    settings.autoCloseInterval = Math.max(5, Math.min(120, Number(autoClose.value) || 5));
    autoClose.value = String(settings.autoCloseInterval);
    void save();
  });

  const notchHide = h("input", {
    type: "number", min: "5", max: "600", step: "5",
    value: String(Math.round(settings.notchHideInterval)),
    style: "width:72px",
  }) as HTMLInputElement;
  notchHide.addEventListener("change", () => {
    settings.notchHideInterval = Math.max(5, Math.min(600, Number(notchHide.value) || 5));
    notchHide.value = String(settings.notchHideInterval);
    void save();
  });

  const screen = h("select", {}) as HTMLSelectElement;
  screen.append(
    h("option", { value: "primary", text: t("set.screenPrimary") }),
    h("option", { value: "cursor", text: t("set.screenCursor") }),
  );
  // `listMonitors` settles a pinned display once it knows the monitors
  screen.value = settings.screen;
  screen.addEventListener("change", () => {
    if (!screen.value) return;
    settings.screen = screen.value;
    void save();
  });
  screenSelect = screen;
  void listMonitors(screen);

  // both chords are recorded the same way, the note says what the pair costs
  const hotkeyNote = h("div", { class: "hint" });
  const message = h("div", { class: "hint strongly" });
  let messageTimer = 0;

  function refreshNote() {
    const chords = [settings.hotkey, settings.snipHotkey, settings.pinHotkey];
    const same = new Set(chords).size !== chords.length;
    // Ctrl+Alt is AltGr, a chord on it steals a diacritic from the focused app
    const altGr = chords.some((c) => c.includes("Ctrl+Alt"));
    hotkeyNote.textContent = same
      ? t("set.hotkeyConflict")
      : altGr
        ? t("set.hotkeyAltGr")
        : t("set.hotkeyHint");
    hotkeyNote.className = same ? "hint strongly" : "hint";
  }

  /** The recorder's own refusal, shown where the chord is */
  function showProblem(why: "modifier" | "key" | "layout") {
      const text =
        why === "modifier"
          ? "set.hotkeyNeedsMod"
          : why === "layout"
            ? "set.hotkeyLayout"
            : "set.hotkeyUnknownKey";
      message.textContent = t(text);
    window.clearTimeout(messageTimer);
    messageTimer = window.setTimeout(() => {
      message.textContent = "";
    }, 4000);
  }

  const hotkey = hotkeyField(
    settings.hotkey,
    (chord) => {
      settings.hotkey = chord;
      void save();
      refreshNote();
    },
    showProblem,
  );
  const snipHotkey = hotkeyField(
    settings.snipHotkey,
    (chord) => {
      settings.snipHotkey = chord;
      void save();
      refreshNote();
    },
    showProblem,
  );
  // the pin chord, the same recorder with its own field
  const pinHotkey = hotkeyField(
    settings.pinHotkey,
    (chord) => {
      settings.pinHotkey = chord;
      void save();
      refreshNote();
    },
    showProblem,
  );
  refreshNote();

  return h(
    "section",
    {},
    h("h2", {}, h("span", { text: t("set.general") })),
    h("div", { class: "row" }, h("label", { text: t("set.language") }), language),
    h("div", { class: "row" },
      h("label", { text: t("set.autoClose") }),
      autoClose,
      h("span", { class: "hint", text: t("set.autoCloseHint") }),
    ),
    h("div", { class: "row" },
      h("label", { text: t("set.notchHide") }),
      notchHide,
      h("span", { class: "hint", text: t("set.notchHideHint") }),
    ),
    h("div", { class: "row" }, h("label", { text: t("set.islandScreen") }), screen),
    h("div", { class: "row" }, h("label", { text: t("set.hotkey") }), hotkey),
    h("div", { class: "row" }, h("label", { text: t("set.hotkeySnip") }), snipHotkey),
    h("div", { class: "row" }, h("label", { text: t("set.hotkeyPin") }), pinHotkey),
    hotkeyNote,
    message,
    h("div", { class: "row" },
      h("label", { text: t("set.updates") }),
      h("button", { class: "primary", text: t("set.checkUpdates"), onclick: () => void checkForUpdates() }),
      h("span", { class: "hint", text: `Oczi ${version}` }),
    ),
    h("div", { class: "row" },
      h("label", { text: t("set.autostart") }),
      toggle(settings.autostart, (v) => { settings.autostart = v; void save(); }),
    ),
    h("div", { class: "row" },
      h("label", { text: t("set.gameMode") }),
      toggle(settings.gameMode, (v) => { settings.gameMode = v; void save(); }),
      h("span", { class: "hint", text: t("set.gameModeHint") }),
    ),
    h("div", { class: "row" },
      h("label", { text: t("set.wakeBand") }),
      toggle(settings.wakeBand, (v) => { settings.wakeBand = v; void save(); }),
      h("span", { class: "hint", text: t("set.wakeBandHint") }),
    ),
  );
}


async function main() {
  const boot = await Bridge.boot();
  if (boot) {
    settings = { ...settings, ...boot.settings };
    version = boot.version;
  }

  setLang(settings.language);
  document.title = t("set.title");

  // read from the tables that build the rows, a hand-kept copy missed the Games keys
  const keys = [
    ...CHAT_PROVIDERS.map((provider) => provider.key),
    ...INTEGRATIONS.flatMap((def) => def.fields.map((f) => f.key)),
  ];
  const present: Record<string, boolean> = {};
  for (const k of keys) present[k] = (await Bridge.secretPresent(k)) ?? false;

  clear(root);
  internetSection = webSection(present);
  syncInternetSection();
  const sections: { id: string; label: string; el: HTMLElement }[] = [
    { id: "set-chat", label: t("set.tabChat"), el: apiSection(present) },
    { id: "set-internet", label: t("set.internet"), el: internetSection },
    { id: "set-terminal", label: t("set.terminal"), el: terminalSection() },
    { id: "set-integrations", label: t("set.integrations"), el: integrationsSection(present) },
    { id: "set-general", label: t("set.general"), el: generalSection() },
  ];
  const nav = h("nav", { class: "set-nav" });
  const links: HTMLElement[] = [];
  const mainCol = h("div", { class: "set-main" });
  for (const s of sections) {
    s.el.id = s.id;
    const link = h("button", {
      class: "set-link",
      text: s.label,
      onclick: () => s.el.scrollIntoView({ behavior: "smooth", block: "start" }),
    });
    links.push(link);
    nav.append(link);
    mainCol.append(s.el);
  }
  // the link for the section nearest the top stays lit while the page scrolls
  const lightNav = () => {
    const at = window.scrollY + 96;
    let active = 0;
    sections.forEach((s, i) => {
      if (s.el.offsetTop <= at) active = i;
    });
    links.forEach((l, i) => l.classList.toggle("on", i === active));
  };
  window.addEventListener("scroll", lightNav, { passive: true });
  root.append(
    h(
      "div",
      { class: "set-top" },
      h("h1", {}, h("span", { text: "Oczi" }), h("span", { class: "version", text: version })),
    ),
    h("div", { class: "set-shell" }, nav, mainCol),
    h("div", { class: "hint set-privacy", text: t("set.privacy") }),
  );
  requestAnimationFrame(lightNav);

  void onEvent<Settings>("settings-changed", (s) => {
    settings = { ...settings, ...s };
    syncInternetSection();
  });

  void onEvent<UpdateProgress>("update-progress", (p) => showUpdateProgress(p));

  // the page outlives a visit, so the monitor list is re-read when it comes back
  void onEvent<null>("settings-shown", () => {
    if (screenSelect) void listMonitors(screenSelect);
  });
}

void main();
