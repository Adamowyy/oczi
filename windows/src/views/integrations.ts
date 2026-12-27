// integration cards for the overview's left card, ported from IslandViewContent.swift

import { h, svg, clear, dot } from "./dom";
import { ICONS } from "./icons";
import { State, type AgentTask } from "../core/state";
import { Bridge } from "../core/bridge";
import { t } from "../core/i18n";
import { buildMusicCard } from "./music";

/** Same shape as the Swift `timeAgo` computed properties */
export function timeAgo(value: unknown): string {
  const date = typeof value === "number" ? new Date(value) : new Date(String(value));
  const diff = (Date.now() - date.getTime()) / 1000;
  if (!Number.isFinite(diff)) return "";
  if (diff < 60) return t("time.justNow");
  if (diff < 3600) return `${Math.floor(diff / 60)}m`;
  if (diff < 86400) return `${Math.floor(diff / 3600)}h`;
  return `${Math.floor(diff / 86400)}d`;
}

function header(color: string, name: string, kind: string, extra?: Node): HTMLElement {
  const row = h("div", { class: "int-head" }, dot(color, 7), h("b", { text: name }));
  // no kind slot rather than an empty gap beside the name
  if (kind) row.append(h("span", { text: kind }));
  if (extra) row.append(extra);
  return row;
}

/** Highlighted first row plus plain rows, the shape every list card shares */
function listRow(accent: string, first: boolean, ...children: Node[]): HTMLElement {
  const row = h("div", { class: first ? "int-row first" : "int-row" }, dot(accent, 5), ...children);
  if (first) row.style.background = `${accent}14`;
  return row;
}

function get(id: string): Record<string, unknown> {
  return (State.integrations[id]?.data ?? {}) as Record<string, unknown>;
}

function arr(id: string, key: string): Record<string, unknown>[] {
  const v = get(id)[key];
  return Array.isArray(v) ? (v as Record<string, unknown>[]) : [];
}


const OPEN_URLS: Record<string, string> = {
  integration_resend: "https://resend.com/emails",
  integration_vercel: "https://vercel.com/dashboard",
  integration_github: "https://github.com",
  integration_stripe: "https://dashboard.stripe.com/payments",
  integration_notion: "https://notion.so",
  integration_calcom: "https://app.cal.com/bookings",
};

function idleCard(task: AgentTask, openSettings: () => void): HTMLElement {
  const info = State.integrations[task.id];
  const configured = info?.configured ?? false;
  const error = info?.error ?? null;
  const missing = t("int.missingKey");
  const label = error ?? (configured ? t("int.connected") : missing);
  const statusColor = error || !configured ? "#F4505E" : "#22C55E";

  const actions = h("div", { class: "int-actions" });
  if (task.id === "integration_n8n") {
    actions.append(
      h("button", {
        class: "link-btn",
        style: `color:${task.color}d9`,
        text: t("int.openN8n"),
        onclick: () => void Bridge.openN8n(),
      }),
    );
  } else if (OPEN_URLS[task.id]) {
    actions.append(
      h("button", {
        class: "link-btn",
        style: `color:${task.color}d9`,
        text: t("int.open", task.name),
        onclick: () => void Bridge.openUrl(OPEN_URLS[task.id]),
      }),
    );
  }
  if (configured) {
    actions.append(
      h("button", {
        class: "link-btn",
        style: `color:${task.color}d9`,
        text: t("int.refresh"),
        onclick: () => void Bridge.refreshIntegration(task.id),
      }),
    );
  } else {
    actions.append(
      h("button", { class: "link-btn", style: "color:#8e939c", text: t("int.settings"), onclick: openSettings }),
    );
  }

  return h(
    "div",
    { class: "int-card" },
    header(task.color, task.name, t("int.kind")),
    h("div", { class: "int-status" }, dot(statusColor, 5), h("span", { text: label })),
    actions,
  );
}


function vercelCard(onDetail: () => void): HTMLElement {
  const deployments = arr("integration_vercel", "deployments");
  const rows = h("div", { class: "int-rows" });
  deployments.slice(0, 3).forEach((d, i) => {
    const accent = d.state === "READY" ? "#22C55E" : "#F4505E";
    const name = h("span", { class: "int-name", text: String(d.projectName ?? "") });
    const ago = h("span", { class: "int-ago", text: timeAgo(d.createdAt) });
    if (i === 0) {
      const more = h(
        "button",
        { class: "int-more", title: t("int.details"), onclick: onDetail },
        svg(ICONS.ellipsis, 8),
      );
      rows.append(listRow(accent, true, name, ago, more));
    } else {
      rows.append(listRow(accent, false, name, ago));
    }
  });
  return h("div", { class: "int-card" }, header("#7C5CFF", "Vercel", t("int.deployments")), rows);
}

function vercelDetail(onBack: () => void): HTMLElement {
  const d = arr("integration_vercel", "deployments")[0] ?? {};
  const success = d.state === "READY";
  const accent = success ? "#22C55E" : "#F4505E";
  const status = success ? t("int.done") : d.state === "CANCELED" ? t("int.cancelled") : t("int.failed");
  const body = h("div", { class: "int-detail-body" });
  if (d.commitMessage) body.append(h("div", { class: "int-commit", text: String(d.commitMessage) }));
  const meta = h("div", { class: "int-meta" });
  if (d.branch) meta.append(h("span", { text: String(d.branch) }));
  meta.append(h("span", { text: t("int.ago", timeAgo(d.createdAt)) }));
  body.append(meta);
  if (d.url) {
    body.append(
      h("button", {
        class: "int-link",
        text: String(d.url),
        onclick: () => void Bridge.openUrl(`https://${d.url}`),
      }),
    );
  }
  return h(
    "div",
    { class: "int-card detail" },
    h(
      "div",
      { class: "int-detail-head" },
      h("button", { class: "int-back", onclick: onBack }, svg(ICONS.chevronLeft, 10, { stroke: 2.4 })),
      dot(accent, 6),
      h("b", { text: String(d.projectName ?? t("int.deployment")) }),
      h("span", { class: "int-badge", style: `color:${accent};background:${accent}24`, text: status }),
    ),
    body,
  );
}


function resendCard(): HTMLElement {
  const emails = arr("integration_resend", "emails");
  const total = get("integration_resend").total;
  const extra =
    total != null
      ? h("span", { class: "int-total" }, h("i", { class: "pulse" }), h("span", { text: String(total) }))
      : undefined;
  const rows = h("div", { class: "int-rows" });
  emails.slice(0, 3).forEach((e, i) => {
    const delivered = e.lastEvent === "delivered";
    const accent = delivered ? "#22C55E" : "#F4505E";
    const to = Array.isArray(e.to) ? String(e.to[0] ?? "?") : "?";
    const short = to.split("@")[0];
    const cells: Node[] = [
      h("span", { class: "int-name", text: short }),
      h("span", { class: "int-ago", text: timeAgo(e.createdAt) }),
    ];
    if (i === 0 && e.subject) cells.push(h("span", { class: "int-sub", text: String(e.subject) }));
    rows.append(listRow(accent, i === 0, ...cells));
  });
  return h("div", { class: "int-card" }, header("#22C55E", "Resend", t("int.emails"), extra), rows);
}


function statRow(icon: string, color: string, label: string, value: string): HTMLElement {
  return h(
    "div",
    { class: "int-stat" },
    h("i", { class: "int-stat-icon", style: `color:${color}` }, svg(icon, 10)),
    h("span", { class: "int-stat-label", text: label }),
    h("span", { class: "int-stat-value", text: value }),
  );
}

function githubCard(): HTMLElement {
  const d = get("integration_github");
  const stars = Number(d.totalStars ?? 0);
  const repos = Number(d.totalRepos ?? 0);
  const fmt = (n: number) => (n >= 1000 ? `${(n / 1000).toFixed(1)}k` : String(n));
  return h(
    "div",
    { class: "int-card" },
    header("#F4505E", "GitHub", t("int.overview")),
    h(
      "div",
      { class: "int-stats" },
      statRow(ICONS.star, "#F5A524", t("int.starsTotal"), fmt(stars)),
      statRow(ICONS.stack, "#6B7079", t("int.repos"), String(repos)),
    ),
  );
}


function stripeCard(): HTMLElement {
  const d = get("integration_stripe");
  const balance = (Number(d.balance ?? 0) / 100).toFixed(2);
  const currency = String(d.currency ?? "eur").toUpperCase();
  const rows = h("div", { class: "int-rows tight" });
  for (const p of arr("integration_stripe", "payments")) {
    const success = p.status === "succeeded";
    const accent = success ? "#22C55E" : "#F4505E";
    rows.append(
      h(
        "div",
        { class: "int-row" },
        dot(accent, 5),
        h("span", { class: "int-name", text: String(p.description ?? t("int.payment")) }),
        h("span", {
          class: "int-amount",
          style: "color:#22c55e",
          text: `+${(Number(p.amount ?? 0) / 100).toFixed(2)}`,
        }),
        h("span", { class: "int-ago", text: timeAgo(p.createdAt) }),
      ),
    );
  }
  return h(
    "div",
    { class: "int-card centered" },
    header("#0570DE", "Stripe", t("int.payments")),
    h("div", { class: "int-balance" }, h("span", { text: balance }), h("i", { text: currency })),
    rows,
  );
}


function notionCard(): HTMLElement {
  const rows = h("div", { class: "int-rows tight" });
  for (const p of arr("integration_notion", "pages").slice(0, 3)) {
    rows.append(
      h(
        "button",
        {
          class: "int-page",
          onclick: () => {
            if (typeof p.url === "string") void Bridge.openUrl(p.url);
          },
        },
        p.emoji
          ? h("span", { class: "int-emoji", text: String(p.emoji) })
          : h("i", { class: "int-emoji" }, svg(ICONS.doc, 9)),
        h("span", { class: "int-name", text: String(p.title ?? t("int.untitled")) }),
        h("span", { class: "int-ago", text: timeAgo(p.lastEditedAt) }),
      ),
    );
  }
  return h("div", { class: "int-card" }, header("#E8E8E8", "Notion", t("int.recent")), rows);
}


function calcomCard(): HTMLElement {
  const bookings = arr("integration_calcom", "bookings")
    .slice()
    .sort((a, b) => new Date(String(a.start)).getTime() - new Date(String(b.start)).getTime());
  const rows = h("div", { class: "int-rows tight" });
  if (bookings.length === 0) {
    rows.append(h("div", { class: "int-empty", text: t("int.noMeetings") }));
  }
  for (const b of bookings.slice(0, 3)) {
    const when = new Date(String(b.start));
    const day = when.toLocaleDateString(undefined, { day: "2-digit", month: "2-digit" });
    const time = when.toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit" });
    rows.append(
      h(
        "div",
        { class: "int-row" },
        dot("#C9956A", 4),
        h("span", { class: "int-time", text: `${day} ${time}` }),
        h("span", { class: "int-name", text: String(b.title ?? t("int.meeting")) }),
      ),
    );
  }
  return h("div", { class: "int-card" }, header("#C9956A", "Cal.com", t("int.schedule")), rows);
}


function n8nCard(task: AgentTask, onDetail: () => void, openSettings: () => void): HTMLElement {
  const hasActivity = task.steps.length > 0 && (task.state === "finished" || task.state === "error");
  if (!hasActivity) return idleCard(task, openSettings);
  const success = task.state === "finished";
  const accent = success ? "#22C55E" : "#F4505E";
  return h(
    "div",
    { class: "int-card" },
    header("#F29B38", "n8n", t("int.workflow")),
    h(
      "div",
      { class: "int-actions" },
      h(
        "button",
        {
          class: "int-pill",
          style: `background:${accent}1a;border-color:${accent}38`,
          onclick: onDetail,
        },
        dot(accent, 5),
        h("span", { class: "int-name", text: task.steps[0] ?? t("int.workflow") }),
        svg(ICONS.ellipsis, 8),
      ),
    ),
  );
}

function n8nDetail(task: AgentTask, onBack: () => void): HTMLElement {
  const success = task.state === "finished";
  const accent = success ? "#22C55E" : "#F4505E";
  const detail = task.steps[1];
  return h(
    "div",
    { class: "int-card detail" },
    h(
      "div",
      { class: "int-detail-head" },
      h("button", { class: "int-back", onclick: onBack }, svg(ICONS.chevronLeft, 10, { stroke: 2.4 })),
      dot(accent, 6),
      h("b", { text: task.steps[0] ?? t("int.workflow") }),
      h("span", {
        class: "int-badge",
        style: `color:${accent};background:${accent}24`,
        text: success ? t("int.success") : t("int.failure"),
      }),
    ),
    detail
      ? h("pre", { class: "int-detail-text", text: detail })
      : h("div", {
          class: "int-status",
          text: success ? t("int.finishedOk") : t("int.noDetails"),
        }),
  );
}


/** A 0 to 100 number read as a colour */
function loadColor(percent: number): string {
  if (percent >= 85) return "#F4505E";
  if (percent >= 60) return "#F5A524";
  return "#22C55E";
}

const gb = (bytes: unknown) => `${(Number(bytes ?? 0) / 1024 ** 3).toFixed(1)} GB`;

// ── PC stats: load and temperature tiles, the top three processes below ───────

function clampUnit(value: number): number {
  return Math.max(0, Math.min(100, Number.isFinite(value) ? value : 0));
}

/** A temperature chip on a tile; a hot chip turns amber and a very hot one red */
function tempChip(value: unknown): HTMLElement | null {
  if (value == null) return null;
  const celsius = Number(value);
  if (!Number.isFinite(celsius)) return null;
  const rounded = Math.round(celsius);
  const tone = rounded >= 85 ? " hot" : rounded >= 70 ? " warm" : "";
  return h("span", { class: `pc-stat-temp${tone}`, text: `${rounded}°C` });
}

function statTile(
  name: string,
  percent: number,
  opts: { unknown?: boolean; temp?: unknown; sub?: string } = {},
): HTMLElement {
  const value = clampUnit(percent);
  const fill = h("i");
  fill.style.width = `${Math.max(3, value)}%`;
  fill.style.background = loadColor(value);
  const head = h("div", { class: "pc-stat-head" }, h("span", { class: "pc-stat-name", text: name }));
  const chip = tempChip(opts.temp);
  if (chip) head.append(chip);
  const mid = h("div", { class: "pc-stat-mid" }, h("b", { class: "pc-stat-value", text: opts.unknown ? "…" : `${Math.round(value)}%` }));
  if (opts.sub) mid.append(h("span", { class: "pc-stat-sub", text: opts.sub }));
  return h("div", { class: "pc-stat" }, head, mid, h("span", { class: "pc-stat-track" }, fill));
}

function procList(procs: Record<string, unknown>[]): HTMLElement {
  const list = h("div", { class: "pc-procs" }, h("span", { class: "pc-procs-title", text: t("int.pcTop") }));
  const max = Math.max(1, ...procs.map((p) => Number(p.bytes ?? 0)));
  procs.forEach((p) => {
    const name = String(p.name ?? "");
    const bytes = Number(p.bytes ?? 0);
    const fill = h("i");
    fill.style.width = `${Math.max(4, (bytes / max) * 100)}%`;
    list.append(
      h(
        "div",
        { class: "pc-proc" },
        h(
          "div",
          { class: "pc-proc-row" },
          h("b", { text: name.length > 17 ? `${name.slice(0, 16)}…` : name }),
          h("span", { text: gb(bytes) }),
        ),
        h("span", { class: "pc-proc-track" }, fill),
      ),
    );
  });
  return list;
}

function pcCard(): HTMLElement {
  const d = get("integration_pc");
  const cpuUnknown = d.cpu == null;
  const cpu = Number(d.cpu ?? 0);
  const memPercent = Number(d.memPercent ?? 0);
  const disks = Array.isArray(d.disks) ? (d.disks as Record<string, unknown>[]) : [];
  const disk = disks[0];
  const battery = d.battery == null ? null : Number(d.battery);

  const kind =
    battery == null
      ? ""
      : `${t("int.battery")} ${battery}%${d.plugged === true ? " · ⚡" : ""}`;

  // Only a machine whose driver exposes GPU Engine counters gets the GPU tile,
  // and a temperature chip appears only where Windows or the driver reports one.
  const tiles: HTMLElement[] = [];
  tiles.push(statTile(t("int.cpu"), cpu, { unknown: cpuUnknown, temp: d.cpuTempC }));
  if (d.gpuSupported === true || d.gpuPercent != null) {
    tiles.push(
      statTile("GPU", Number(d.gpuPercent ?? 0), { unknown: d.gpuPercent == null, temp: d.gpuTempC }),
    );
  }
  tiles.push(
    statTile(t("int.memory"), memPercent, {
      sub: Number(d.memTotalBytes ?? 0) > 0 ? `${gb(d.memUsedBytes)} / ${gb(d.memTotalBytes)}` : undefined,
    }),
  );
  if (disk) {
    tiles.push(statTile(String(disk.mount ?? "C:"), Number(disk.usedPercent ?? 0), { sub: t("int.diskFree", gb(disk.freeBytes)) }));
  }
  if (tiles.length % 2 === 1) tiles[tiles.length - 1].classList.add("wide");
  const body = h("div", { class: "pc-dash-body" }, h("div", { class: "pc-grid" }, ...tiles));

  const procs = Array.isArray(d.procs) ? (d.procs as Record<string, unknown>[]) : [];
  if (procs.length > 0) body.append(procList(procs));
  return h("div", { class: "int-card pc-dash" }, header("#4CC2FF", "PC", kind), body);
}



// ── coding agents: Claude Code and Hermes sessions, fed by agents.rs ──────

const STATE_COLOR: Record<string, string> = {
  thinking: "#F5A524",
  working: "#5AD1E6",
  waiting: "#FB923C",
  done: "#22C55E",
  error: "#F4505E",
  idle: "#6B7079",
};

type StateKey =
  | "int.state.thinking"
  | "int.state.working"
  | "int.state.waiting"
  | "int.state.done"
  | "int.state.error"
  | "int.state.idle";

const STATE_KEY: Record<string, StateKey> = {
  thinking: "int.state.thinking",
  working: "int.state.working",
  waiting: "int.state.waiting",
  done: "int.state.done",
  error: "int.state.error",
  idle: "int.state.idle",
};

/** How long a running turn has been going, e.g. `45s`, `3m` */
function elapsed(value: unknown): string {
  const since = typeof value === "number" ? value : Number(value);
  if (!Number.isFinite(since) || since <= 0) return "";
  const secs = Math.max(0, Math.floor((Date.now() - since) / 1000));
  if (secs < 60) return `${secs}s`;
  if (secs < 3600) return `${Math.floor(secs / 60)}m`;
  return `${Math.floor(secs / 3600)}h`;
}

function agentSessionsCard(id: string, task: AgentTask): HTMLElement {
  const sessions = arr(id, "sessions");
  const busy = sessions.some((s) => {
    const state = String(s.state ?? "");
    return state === "thinking" || state === "working" || state === "waiting";
  });
  const rows = h("div", { class: "int-rows agent-rows" });
  if (sessions.length === 0) rows.append(h("div", { class: "int-empty", text: t("int.noSessions") }));
  sessions.slice(0, 3).forEach((s, i) => {
    const state = String(s.state ?? "idle");
    const accent = STATE_COLOR[state] ?? "#6B7079";
    const rawName = String(s.project ?? "");
    const title = rawName && rawName !== task.name ? rawName : `${t("int.session")} #${String(s.id ?? "").slice(-4)}`;
    const action = String(s.action ?? "");
    const prompt = String(s.prompt ?? "");
    const answer = String(s.answer ?? "");
    const running = state === "thinking" || state === "working" || state === "waiting";
    const detail =
      state === "working" || state === "error" || state === "waiting"
        ? action
        : state === "thinking"
          ? prompt
          : state === "done"
            ? answer || prompt
            : "";
    const edits = Number(s.edits ?? 0);
    const row = h("div", { class: i === 0 ? "agent-row first" : "agent-row" });
    row.style.setProperty("--accent", accent);
    if (i === 0) row.style.background = `${accent}12`;
    const clock = running && s.turnStarted ? elapsed(s.turnStarted) || timeAgo(s.updated) : timeAgo(s.updated);
    const top = h(
      "div",
      { class: "agent-top" },
      dot(accent, 6),
      h("b", { class: "agent-title", text: title }),
      h("span", { class: "agent-ago", text: clock }),
    );
    const meta = h(
      "div",
      { class: "agent-meta" },
      h("span", { class: "agent-state", text: t(STATE_KEY[state] ?? "int.state.idle") }),
    );
    if (detail) {
      meta.append(
        state === "working" || state === "error" || state === "waiting"
          ? h("code", { class: "agent-tool", text: detail })
          : h("span", { class: "agent-prompt", text: detail }),
      );
    }
    if (i === 0 && edits > 0) meta.append(h("span", { class: "agent-edits", text: t("int.edits", String(edits)) }));
    row.append(top, meta);
    rows.append(row);
  });
  const live = busy ? h("i", { class: "pulse agent-live", style: `background:${task.color}` }) : undefined;
  return h("div", { class: "int-card agent-card" }, header(task.color, task.name, t("int.sessions"), live), rows);
}

/** The last install/remove result, shown under the card until the next click */
const agentMessages: Record<string, string> = {};

async function claudeHooks(install: boolean) {
  try {
    if (install) {
      const r = await Bridge.claudeHooksInstall();
      agentMessages["integration_claude"] = t("int.hooksAdded", String(r.added));
    } else {
      const r = await Bridge.claudeHooksRemove();
      agentMessages["integration_claude"] = t("int.hooksRemoved", String(r.removed));
    }
  } catch (e) {
    agentMessages["integration_claude"] = String(e);
  }
  State.notify();
}

function claudeCard(task: AgentTask): HTMLElement {
  const card = agentSessionsCard("integration_claude", task);
  const installed = get("integration_claude").installed === true;
  const foot = h("div", { class: "int-install" });
  if (installed) {
    foot.append(
      h(
        "div",
        { class: "int-actions" },
        h("span", { class: "int-msg", text: t("int.hooksInstalled") }),
        h("button", {
          class: "link-btn",
          style: `color:${task.color}d9`,
          text: t("int.removeHooks"),
          onclick: () => void claudeHooks(false),
        }),
      ),
    );
  } else {
    foot.append(
      h("span", { class: "int-msg", text: t("int.hooksMissing") }),
      h(
        "div",
        { class: "int-actions" },
        h("button", {
          class: "link-btn",
          style: `color:${task.color}d9`,
          text: t("int.installHooks"),
          onclick: () => void claudeHooks(true),
        }),
      ),
    );
  }
  const msg = agentMessages["integration_claude"];
  if (msg) foot.append(h("span", { class: "int-msg", text: msg }));
  card.append(foot);
  return card;
}

async function hermesPlugin() {
  try {
    await Bridge.hermesPluginInstall();
    agentMessages["integration_hermes"] = "";
  } catch (e) {
    agentMessages["integration_hermes"] = String(e);
  }
  State.notify();
}

function hermesCard(task: AgentTask): HTMLElement {
  const card = agentSessionsCard("integration_hermes", task);
  const data = get("integration_hermes");
  const installed = data.installed === true;
  const foot = h("div", { class: "int-install" });
  if (installed) {
    if (data.enabled === true) {
      foot.append(
        h("div", { class: "agent-ready" }, dot("#22C55E", 6), h("span", { text: t("int.pluginEnabled") })),
      );
    } else {
      foot.append(
        h("span", { class: "int-msg", text: t("int.enablePlugin") }),
        h("code", { class: "int-cmd", text: String(data.enableCommand ?? "hermes plugins enable oczi") }),
      );
    }
  } else {
    foot.append(
      h("span", { class: "int-msg", text: t("int.pluginMissing") }),
      h(
        "div",
        { class: "int-actions" },
        h("button", {
          class: "link-btn",
          style: `color:${task.color}d9`,
          text: t("int.installPlugin"),
          onclick: () => void hermesPlugin(),
        }),
      ),
    );
  }
  const msg = agentMessages["integration_hermes"];
  if (msg) foot.append(h("span", { class: "int-msg", text: msg }));
  card.append(foot);
  return card;
}


export interface IntegrationCardHooks {
  detailOpen: boolean;
  openDetail(): void;
  closeDetail(): void;
  openSettings(): void;
}

/** True when this integration has data worth showing instead of the idle card */
export function hasIntegrationData(id: string): boolean {
  const info = State.integrations[id];
  if (!info || info.error) return false;
  switch (id) {
    case "integration_vercel":
      return arr(id, "deployments").length > 0;
    case "integration_resend":
      return arr(id, "emails").length > 0;
    case "integration_github":
      return get(id).totalRepos != null;
    case "integration_stripe":
      return info.loaded;
    case "integration_notion":
      return arr(id, "pages").length > 0;
    case "integration_calcom":
      return info.loaded;
    case "integration_pc":
      // always loaded once the first sample lands, nothing to configure
      return info.loaded;
    case "integration_music":
      // anything the OS reports is worth a card, including nothing playing
      return info.loaded;
    case "integration_claude":
    case "integration_hermes":
      // empty is still a card: it carries the install button
      return info.loaded;
    default:
      return false;
  }
}

export function renderIntegrationCard(task: AgentTask, hooks: IntegrationCardHooks): HTMLElement {
  if (task.id === "integration_n8n") {
    const hasActivity = task.steps.length > 0 && (task.state === "finished" || task.state === "error");
    return hooks.detailOpen && hasActivity
      ? n8nDetail(task, hooks.closeDetail)
      : n8nCard(task, hooks.openDetail, hooks.openSettings);
  }
  if (task.id === "integration_vercel" && hasIntegrationData(task.id)) {
    return hooks.detailOpen ? vercelDetail(hooks.closeDetail) : vercelCard(hooks.openDetail);
  }
  if (!hasIntegrationData(task.id)) return idleCard(task, hooks.openSettings);

  switch (task.id) {
    case "integration_resend":
      return resendCard();
    case "integration_github":
      return githubCard();
    case "integration_stripe":
      return stripeCard();
    case "integration_notion":
      return notionCard();
    case "integration_calcom":
      return calcomCard();
    case "integration_pc":
      return pcCard();
    case "integration_music": {
      // inside the overview it keeps the integration padding, on home it takes the pills' slot
      return h("div", { class: "int-card" }, buildMusicCard());
    }
    case "integration_claude":
      return claudeCard(task);
    case "integration_hermes":
      return hermesCard(task);
    default:
      return idleCard(task, hooks.openSettings);
  }
}

export { clear };
