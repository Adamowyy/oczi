// integration events into island state, as in the Swift pollers

import { onEvent, Bridge, type IntegrationUpdate } from "../core/bridge";
import { Sound } from "../core/sound";
import { State } from "../core/state";
import type { Island } from "./island";

/** Credential Manager key behind each pill */
const KEY_FOR: Record<string, string> = {
  integration_stripe: "stripe-api-key",
  integration_github: "github-token",
  integration_vercel: "vercel-token",
  integration_n8n: "n8n-api-key",
  integration_resend: "resend-api-key",
  integration_notion: "notion-api-key",
  integration_calcom: "calcom-api-key",
  integration_prices: "ggdeals-api-key",
};

const clearTimers = new Map<string, number>();

/** How long a finished or error look holds */
const BADGE_MS = 60_000;
/** A track is a moment of joy, not a task to celebrate for long */
const CELEBRATION_MS: Record<string, number> = { integration_music: 12_000 };

export function registerIntegrationHandlers(island: Island) {
  void onEvent<IntegrationUpdate>("integration", (update) => handle(island, update));
  void refreshConfigured();
}

/** Asks Rust which keys exist so idle cards can say so */
export async function refreshConfigured() {
  for (const [id, key] of Object.entries(KEY_FOR)) {
    const present = (await Bridge.secretPresent(key)) ?? false;
    const info = State.integrations[id] ?? { data: {}, error: null, loaded: false, configured: false };
    State.integrations[id] = { ...info, configured: present };
  }
  for (const id of ["integration_pc", "integration_music", "integration_claude", "integration_hermes"]) {
    const info = State.integrations[id] ?? { data: {}, error: null, loaded: false, configured: false };
    State.integrations[id] = { ...info, configured: true };
  }
  State.notify();
}

function handle(island: Island, update: IntegrationUpdate) {
  if (State.paused) return;

  const previous = State.integrations[update.id];
  State.integrations[update.id] = {
    data: update.error ? (previous?.data ?? {}) : update.data,
    error: update.error,
    loaded: update.error ? (previous?.loaded ?? false) : true,
    configured: previous?.configured ?? true,
  };

  const event = update.event;
  if (event) {
    // the player is why the island opens, so it takes the focus — unless the
    // user is reading a tool card in Tools, which must not flip to Music
    if (
      update.id === "integration_music" &&
      !(State.view === "overview" && State.toolDetailOpen)
    ) {
      State.setFocus(update.id);
    }
    const task = State.tasks.find((t) => t.id === update.id);
    if (task) {
      task.state = event.success ? "finished" : "error";
      task.steps = event.detail ? [event.label, event.detail] : [event.label];
      task.stepIndex = task.steps.length - 1;
      if (State.focusId !== update.id) {
        task.pillBadge = event.success ? "finished" : "error";
      }
      if (update.id === "integration_hermes") {
        // A finished Hermes turn only peeks as a compact bar in the pill's colour
        Sound.play(event.success ? "finish" : "error");
        island.peekAgent(task.color, task.name, 4);
      } else if (update.id !== "integration_music") {
        Sound.play(event.success ? "finish" : "error");
        // reveal the compact island so the badge is seen, never steal the screen
        island.reveal();
      }
      // a new track does not interrupt the island

      const existing = clearTimers.get(update.id);
      if (existing != null) window.clearTimeout(existing);
      clearTimers.set(
        update.id,
        window.setTimeout(() => {
          clearTimers.delete(update.id);
          const t = State.tasks.find((x) => x.id === update.id);
          if (!t || (t.state !== "finished" && t.state !== "error")) return;
          t.state = "idle";
          t.steps = [];
          t.stepIndex = 0;
          t.pillBadge = null;
          State.notify();
        }, CELEBRATION_MS[update.id] ?? BADGE_MS),
      );
    }
  }

  State.notify();
}
