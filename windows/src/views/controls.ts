// Shared island controls: the field buttons, the top-right cluster and the composer

import { h, svg } from "./dom";
import { ICONS } from "./icons";
import { t } from "../core/i18n";
import { State } from "../core/state";
import type { ViewActions } from "./views";

/** A quiet chip button for the card's top-right corner */
export function chipButton(icon: string, title: string, onClick: () => void): HTMLElement {
  return h("button", { class: "chip-btn", title, onclick: onClick }, svg(icon, 16));
}

/** The eye and the plus, right beside the text field */
export function buildFieldActions(actions: ViewActions): HTMLElement[] {
  const snip = h(
    "button",
    { class: "field-btn", title: t("chat.snipTip") },
    svg(ICONS.eye, 16),
  );
  // the eye works on the screen, so it must not open the conversation
  snip.addEventListener("mousedown", (e) => {
    e.stopPropagation();
    actions.snip();
  });
  const add = h(
    "button",
    { class: "field-btn", title: t("tab.add") },
    svg(ICONS.plus, 16),
  );
  add.addEventListener("mousedown", (e) => {
    e.stopPropagation();
    actions.blip();
    actions.setView("upload");
  });
  return [snip, add];
}

/** Tools and the gear, kept in the top-right corner; `extra` goes first */
export function buildTopCluster(actions: ViewActions, extra: Node[] = []): HTMLElement {
  return h(
    "div",
    { class: "a-top" },
    ...extra,
    chipButton(ICONS.stack, t("tools.title"), () => {
      actions.blip();
      State.toolDetail = false;
      actions.setView("overview");
    }),
    chipButton(ICONS.gear, t("int.tip"), () => {
      actions.blip();
      actions.setView("settings");
    }),
  );
}
