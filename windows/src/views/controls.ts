// Shared island controls: the dock under the composer, and the composer itself

import { h, svg } from "./dom";
import { ICONS } from "./icons";
import { t } from "../core/i18n";
import type { ViewActions } from "./views";

export function dockButton(icon: string, title: string, onClick: () => void): HTMLElement {
  return h("button", { class: "dock-btn", title, onclick: onClick }, svg(icon, 15));
}

/** Eye, file, then the tools and the gear on the right */
export function buildDock(actions: ViewActions): HTMLElement {
  return h(
    "div",
    { class: "dock" },
    dockButton(ICONS.eye, t("chat.snipTip"), () => actions.snip()),
    dockButton(ICONS.plus, t("tab.add"), () => {
      actions.blip();
      actions.setView("upload");
    }),
    h("span", { class: "dock-gap" }),
    dockButton(ICONS.stack, t("tools.title"), () => {
      actions.blip();
      actions.setView("overview");
    }),
    dockButton(ICONS.gear, t("int.tip"), () => {
      actions.blip();
      actions.setView("settings");
    }),
  );
}
