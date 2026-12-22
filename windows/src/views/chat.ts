// chat view, ported from PromptView / ChatBubble / TypingDotsView

import { h, svg, clear } from "./dom";
import { ICONS } from "./icons";
import { Bridge, type ChatContext } from "../core/bridge";
import { Sound } from "../core/sound";
import { State, type ChatMessage } from "../core/state";
import { t, type TextKey } from "../core/i18n";
import type { ViewActions, ViewHost } from "./views";
import { buildFieldActions, buildTopCluster } from "./controls";

let nextId = 1;

/** Longer than any answer worth waiting for, so a hung turn cannot lock the card */
const TURN_DEADLINE_MS = 120_000;

/** The backend sends a code, so the card can say it in its own language */
const BACKEND_ERRORS: Record<string, TextKey> = {
  "oczi:quota": "chat.errQuota",
  "oczi:busy": "chat.errBusy",
  "oczi:noanswer": "chat.errNoAnswer",
  "oczi:search": "chat.errSearch",
};

function errorText(err: unknown): string {
  const raw = String(err).replace(/^Error:\s*/, "").trim();
  const key = BACKEND_ERRORS[raw];
  return key ? t(key) : raw;
}

/** Race a request against a deadline */
function withDeadline<T>(work: Promise<T>, ms: number): Promise<T> {
  return new Promise<T>((resolve, reject) => {
    const timer = window.setTimeout(() => reject(new Error(t("chat.timeout"))), ms);
    work.then(
      (value) => {
        window.clearTimeout(timer);
        resolve(value);
      },
      (err) => {
        window.clearTimeout(timer);
        reject(err);
      },
    );
  });
}

/** A conversation left alone for an hour expires on both sides */
const SESSION_TTL_MS = 60 * 60 * 1000;

/** What an empty chat shows above its bar, one line at a time */
const HINTS: TextKey[] = [
  "hint.reminder",
  "hint.page",
  "hint.snip",
  "hint.today",
  "hint.terminal",
];

/** How long one hint stays up */
const HINT_SWAP_MS = 4000;

/** The little structure the card renders: bold, inline code and lists */
const INLINE = /(\*\*[^*]+\*\*|`[^`]+`|https?:\/\/[^\s<>()\[\]]+)/g;
const BULLET = /^\s*[-*•+]\s+(.*)$/;
const NUMBERED = /^\s*(\d{1,2})[.)]\s+(.*)$/;
/** Things the model still sends despite the system prompt. The card has no room for
 *  them, so they are folded into the few shapes it can show well. */
const HEADING = /^\s{0,3}#{1,6}\s+(.*)$/;
const RULE = /^\s{0,3}(?:[-*_]\s*){3,}$/;
const QUOTE = /^\s{0,3}>\s?(.*)$/;
const FENCE = /^\s{0,3}```/;
/** A table row `| a | b |`, the outer pipes optional */
const TABLE_ROW = /^\s*\|.*\|\s*$/;
const TABLE_SEP = /^\s*\|?[\s:|-]+\|[\s:|-]*$/;

function inlineParts(text: string): DocumentFragment {
  const frag = document.createDocumentFragment();
  let at = 0;
  for (const found of text.matchAll(INLINE)) {
    const raw = found[0];
    const start = found.index ?? 0;
    if (start > at) frag.append(document.createTextNode(text.slice(at, start)));
    if (raw.startsWith("**")) {
      frag.append(h("b", { text: raw.slice(2, -2) }));
    } else if (raw.startsWith("`")) {
      frag.append(h("code", { text: raw.slice(1, -1) }));
    } else {
      // trailing punctuation belongs to the sentence
      const url = raw.replace(/[.,;:!?)\]]+$/, "");
      const link = h("a", { class: "reply-link", text: url });
      link.href = url;
      link.addEventListener("click", (e) => {
        e.preventDefault();
        void Bridge.openUrl(url);
      });
      frag.append(link);
      if (url.length < raw.length) frag.append(document.createTextNode(raw.slice(url.length)));
    }
    at = start + raw.length;
  }
  if (at < text.length) frag.append(document.createTextNode(text.slice(at)));
  return frag;
}

function replyBody(content: string): HTMLElement {
  const box = h("div", { class: "reply" });
  const lines = content.split("\n");
  let i = 0;

  while (i < lines.length) {
    const raw = lines[i];
    let line = raw;

    // fenced blocks become one monospace block
    if (FENCE.test(line)) {
      const body: string[] = [];
      i++;
      while (i < lines.length && !FENCE.test(lines[i])) body.push(lines[i++]);
      i++; // the closing fence
      const pre = h("pre", { class: "reply-code" });
      pre.append(document.createTextNode(body.join("\n").replace(/^\n+|\n+$/g, "")));
      box.append(pre);
      continue;
    }

    // a run of table rows becomes one line of `cell, cell`, the separator carries nothing
    if (TABLE_ROW.test(line) && !TABLE_SEP.test(line)) {
      const rows: string[] = [];
      while (i < lines.length && TABLE_ROW.test(lines[i])) {
        const raw = lines[i++];
        if (TABLE_SEP.test(raw)) continue;
        rows.push(
          raw
            .replace(/^\s*\|/, "")
            .replace(/\|\s*$/, "")
            .split("|")
            .map((cell) => cell.trim())
            .filter((cell) => cell && !/^-+$/.test(cell))
            .join(" — "),
        );
      }
      for (const row of rows) {
        if (!row) continue;
        const el = h("div", { class: "reply-row" });
        el.append(inlineParts(row));
        box.append(el);
      }
      continue;
    }

    i++;

    // a horizontal rule is decoration the card has no room for
    if (RULE.test(line)) continue;
    // a block quote is just emphasis, dropped with its marker
    const quote = QUOTE.exec(line);
    if (quote) line = quote[1];
    // a heading loses its hashes and reads as bold
    const heading = HEADING.exec(line);
    if (heading) {
      const row = h("div", { class: "reply-row reply-head" });
      row.append(inlineParts(heading[1]));
      box.append(row);
      continue;
    }

    const bullet = BULLET.exec(line);
    const numbered = NUMBERED.exec(line);
    if (bullet || numbered) {
      const row = h("div", { class: "reply-item" });
      row.append(h("span", { class: "reply-marker", text: bullet ? "•" : `${numbered![1]}.` }));
      const text = h("span", { class: "reply-text" });
      text.append(inlineParts(bullet ? bullet[1] : numbered![2]));
      row.append(text);
      box.append(row);
    } else if (line.trim()) {
      const row = h("div", { class: "reply-row" });
      row.append(inlineParts(line));
      box.append(row);
    }
  }
  return box;
}

export function bubble(message: ChatMessage): HTMLElement {
  if (message.role === "user") {
    return h(
      "div",
      { class: "chat-row user" },
      h("div", { class: "bubble", text: message.content }),
    );
  }
  return h("div", { class: "chat-row" }, replyBody(message.content));
}

/** Since when the dots are up: the line under them says how long it is taking */
let thinkStart = 0;

function thinkKey(): TextKey {
  const secs = (Date.now() - thinkStart) / 1000;
  if (secs < 6) return "chat.think1";
  if (secs < 15) return "chat.think2";
  return "chat.think3";
}

export function typingDots(): HTMLElement {
  return h(
    "div",
    { class: "chat-row thinking" },
    h("div", { class: "typing" }, h("i"), h("i"), h("i")),
    h("span", { class: "think-line", text: t(thinkKey()) }),
  );
}

/** Chip for the waiting file or screenshot, with a × that puts it away */
function contextChip(label: string, onRemove: () => void): HTMLElement {
  const chip = h("div", { class: "chip" }, h("i", { class: "chip-dot" }), h("span", { text: label }));
  const remove = h(
    "button",
    { class: "chip-x", title: t("chat.attachmentRemove"), "aria-label": t("chat.attachmentRemove") },
    svg(ICONS.xmark, 8),
  );
  remove.addEventListener("click", (e) => {
    e.preventDefault();
    e.stopPropagation();
    onRemove();
  });
  chip.append(remove);
  requestAnimationFrame(() => chip.classList.add("settled"));
  return chip;
}

/** Drops the waiting attachment, the picture's file goes, a dropped file is forgotten */
function dropAttachment() {
  if (State.snip) {
    State.snip = null;
    void Bridge.snipDrop();
  }
  State.droppedFile = null;
  Sound.play("blip");
  State.notify();
}

/** A pasted clipboard picture as PNG, canvas only when the clipboard carried something else */
async function pastedAsPng(file: File): Promise<string> {
  const url = await new Promise<string>((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(String(reader.result));
    reader.onerror = () => reject(new Error("that clipboard image could not be read"));
    reader.readAsDataURL(file);
  });
  if (file.type === "image/png") return url;
  const img = await new Promise<HTMLImageElement>((resolve, reject) => {
    const el = new Image();
    el.onload = () => resolve(el);
    el.onerror = () => reject(new Error("that clipboard image could not be read"));
    el.src = url;
  });
  const canvas = document.createElement("canvas");
  canvas.width = img.naturalWidth;
  canvas.height = img.naturalHeight;
  const ctx = canvas.getContext("2d");
  if (!ctx) throw new Error("that clipboard image could not be read");
  ctx.drawImage(img, 0, 0);
  return canvas.toDataURL("image/png");
}

export function buildPrompt(actions: ViewActions, onHeightChange: () => void): ViewHost {
  const chipRow = h("div", { class: "chip-row" });
  const log = h("div", { class: "chat-log" });
  const hints = h("div", { class: "a-hints" });
  const input = h("input", {
    type: "text",
    class: "a-input",
    placeholder: t("chat.placeholder"),
    spellcheck: "false",
  }) as HTMLInputElement;
  const send = h("button", { class: "a-send", title: t("chat.send") }, svg(ICONS.arrowUp, 12));
  // a fresh conversation drops it on both sides
  const fresh = h(
    "button",
    { class: "a-new", title: t("chat.newTip") },
    svg(ICONS.plus, 10),
    h("span", { text: t("chat.new") }),
  );
  const composer = h("div", { class: "a-composer" }, ...buildFieldActions(actions), input, send);
  const top = buildTopCluster(actions, [fresh]);

  const el = h(
    "div",
    { class: "view assistant" },
    h(
      "div",
      { class: "card assistant-card" },
      h(
        "div",
        { class: "assistant-body" },
        top,
        h("div", { class: "a-thread" }, chipRow, log, hints),
        composer,
      ),
    ),
  );
  (el.querySelector(".card") as HTMLElement).style.setProperty("--wash", "var(--accent-soft)");

  let sending = false;
  let renderedCount = -1;
  /** Which hint is up, and since when */
  let hint = 0;
  let hintAt = 0;

  async function submit() {
    const query = input.value.trim();
    if (!query || sending) return;
    // typing happens on the prompt state, which keeps the island awake for the answer
    if (State.view === "home") actions.setView("prompt");
    if (State.chatHistory.length > 0 && Date.now() - State.chatLastActivity > SESSION_TTL_MS) {
      State.chatHistory = [];
      State.snip = null;
      State.droppedFile = null;
      await Bridge.chatReset();
    }
    State.chatLastActivity = Date.now();
    input.value = "";
    sending = true;
    Sound.play("send");
    // the pointer is away but the user just typed, so hold the island open
    actions.holdOpen(0);

    State.chatHistory.push({ id: nextId++, role: "user", content: query });
    thinkStart = Date.now();
    State.stateOverride = "thinking";
    State.notify();
    onHeightChange();

    const thinkTimer = window.setInterval(() => {
      const line = log.querySelector<HTMLElement>(".think-line");
      if (line) line.textContent = t(thinkKey());
    }, 1000);

    const file = State.droppedFile;
    const context: ChatContext | null = State.snip
      ? { kind: "image", name: "screenshot.png" }
      : State.chatHistory.length === 1 && file
        ? { kind: "file", name: file.name, path: file.path }
        : null;

    try {
      const reply = await withDeadline(Bridge.chatSend(query, context), TURN_DEADLINE_MS);
      const noticeKey = reply.notice ? BACKEND_ERRORS[reply.notice] : undefined;
      State.chatHistory.push({
        id: nextId++,
        role: "assistant",
        content: noticeKey ? `${reply.text}\n\n${t(noticeKey)}` : reply.text,
      });
      State.snip = null;
      State.stateOverride = null;
      Sound.play("finish");
    } catch (err) {
      State.stateOverride = null;
      State.noteMessage = errorText(err);
      State.view = "note";
      Sound.play("error");
    } finally {
      window.clearInterval(thinkTimer);
      sending = false;
      // re-enable before focusing, the browser blurs a disabled input
      input.disabled = false;
      // hold open until the user closes it
      actions.holdOpen(0);
      State.notify();
      onHeightChange();
      input.focus();
    }
  }

  send.addEventListener("click", () => void submit());
  fresh.addEventListener("click", () => {
    if (sending) return; // never pull the rug out from under a turn in flight
    State.chatHistory = [];
    State.snip = null;
    State.droppedFile = null;
    State.chatLastActivity = Date.now();
    void Bridge.chatReset();
    Sound.play("blip");
    renderedCount = -1;
    State.notify();
    onHeightChange();
    input.focus();
  });
  input.addEventListener("keydown", (e) => {
    if ((e as KeyboardEvent).key === "Enter") {
      e.preventDefault();
      void submit();
    }
    e.stopPropagation(); // Escape closes the island, not the chat
  });

  // Ctrl+V with a screenshot in the clipboard: it becomes the waiting attachment
  async function attachPasted(file: File) {
    try {
      const info = await Bridge.pasteImage(await pastedAsPng(file));
      State.snip = { width: info.width, height: info.height };
      State.droppedFile = null;
      if (State.view === "home") actions.setView("prompt");
      actions.holdOpen(0);
      Sound.play("blip");
      State.notify();
      onHeightChange();
      input.focus();
    } catch (err) {
      void Bridge.log(`snip  paste failed: ${String(err)}`);
      State.noteMessage = String(err).replace(/^Error:\s*/, "");
      actions.setView("note");
      actions.holdOpen(3);
    }
  }
  input.addEventListener("paste", (e) => {
    const items = (e as ClipboardEvent).clipboardData?.items;
    const item = items ? Array.from(items).find((it) => it.type.startsWith("image/")) : null;
    if (!item) return; // plain text pastes the usual way
    e.preventDefault();
    const file = item.getAsFile();
    if (file) void attachPasted(file);
  });

  return {
    el,
    sync() {
      const label = State.snip
        ? t("chat.snipLabel", State.snip.width, State.snip.height)
        : State.droppedFile?.name ?? "";
      if (chipRow.dataset.label !== label) {
        chipRow.dataset.label = label;
        clear(chipRow);
        if (label) chipRow.append(contextChip(label, dropAttachment));
      }

      const thinking = State.stateOverride === "thinking";
      const count = State.chatHistory.length + (thinking ? 0.5 : 0);
      if (count !== renderedCount) {
        renderedCount = count;
        clear(log);
        for (const m of State.chatHistory) log.append(bubble(m));
        if (thinking) log.append(typingDots());
        log.scrollTop = log.scrollHeight;
      }

      input.placeholder = State.snip
        ? t("chat.placeholderSnip")
        : State.chatHistory.length === 0
          ? t("chat.placeholder")
          : t("chat.placeholderContinue");

      const emptyChat = State.chatHistory.length === 0 && !State.snip && !State.droppedFile;
      if (emptyChat) {
        const now = performance.now();
        if (hintAt === 0) hintAt = now;
        else if (now - hintAt >= HINT_SWAP_MS) {
          hintAt = now;
          hint = (hint + 1) % HINTS.length;
        }
        hints.textContent = t(HINTS[hint]);
      } else {
        hintAt = 0;
      }
      hints.style.display = emptyChat ? "" : "none";
      input.disabled = sending;
      // nothing to clear yet, so the button keeps out of the card
      const hasSession =
        State.chatHistory.length > 0 || State.snip != null || State.droppedFile != null;
      fresh.style.display = hasSession ? "" : "none";
    },
    focus() {
      input.focus();
      input.select();
    },
  };
}
