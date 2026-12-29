// entry point: boot the bridge, wire the island, start the greeting

import "./style.css";
import { Bridge, IS_TAURI, onEvent, type PricesOffer, type ReminderEvent, type RoutineEvent, type UpdateProgress } from "./core/bridge";
import { Sound } from "./core/sound";
import { State, routineView, type HealthReport, type Settings } from "./core/state";
import { currentLang, setLang, storedLang, t } from "./core/i18n";
import { newsKey } from "./core/whats-new";
import { Island } from "./island/island";
import { registerIntegrationHandlers, refreshConfigured } from "./island/integrations";

/** How long one reminder may hold the card before the next one takes it */
const REMINDER_TAKEOVER_MS = 60_000;

async function main() {
  const root = document.getElementById("root");
  if (!root) return;

  void Sound.preload();

  const builtWith = currentLang();
  const island = new Island(root);

  const boot = await Bridge.boot();
  if (boot) {
    State.settings = { ...State.settings, ...boot.settings };
    setLang(State.settings.language);
  }

  // the last verdict, so the PC pill's stats line is true the moment the app opens
  State.health = await Bridge.healthLast();
  State.watch = await Bridge.healthLastWatch();
  // the stored language differs from the one the page was built in, so load again
  if (State.settings.language !== builtWith && storedLang() === State.settings.language) {
    location.reload();
    return;
  }
  island.applySettings();
  State.loadIntegrationTasks();

  await onEvent<{ x: number; y: number }>("cursor", ({ x, y }) => island.onCursor(x, y));

  // a fullscreen app on the island's display hides the wake band, the chords still work
  await onEvent<{ on: boolean }>("fullscreen", ({ on }) => island.setFullscreen(on));
  // the poll pushes only a change, so ask once for a game already running
  if (IS_TAURI) island.setFullscreen((await Bridge.islandFullscreen()) === true);

  /** Pause has to reach Rust too, or the pollers keep calling out */
  const setPaused = (on: boolean) => {
    if (State.paused === on) return;
    State.paused = on;
    void Bridge.setPaused(on);
  };

  await onEvent<string>("tray", (what) => {
    switch (what) {
      case "settings":
        setPaused(false);
        island.alert("settings");
        break;
      case "open":
        setPaused(false);
        island.alert(State.defaultView());
        break;
      case "pause":
        setPaused(!State.paused);
        if (State.paused) island.fsm.forceHidden();
        else island.reveal();
        break;
    }
  });

  // A tool call or the test switch: the model asked for the mixer, the island shows it
  await onEvent<string>("open-view", (view) => {
    if (view === "mixer") {
      setPaused(false);
      island.revealOrOpen("mixer");
    }
  });

  await onEvent<null>("screen-changed", () => void Bridge.reposition());

  // the summon chord, registered by Rust, same as clicking the island
  await onEvent<null>("hotkey", () => {
    setPaused(false);
    island.revealOrOpen();
  });

  // the screenshot chord, registered by Rust, same as clicking the eye
  await onEvent<null>("hotkey-snip", () => {
    setPaused(false);
    island.snipStart();
  });

  // the pin chord, the same overlay as the eye but the crop stays on screen
  await onEvent<null>("hotkey-pin", () => {
    setPaused(false);
    void Bridge.beginSnip(true).catch((err) =>
      Bridge.log(`pin  could not start: ${err}`),
    );
  });

  // a pin asked about: the chat opens with that picture, the pin stays where it was
  await onEvent<{ width: number; height: number }>("pin-ask", (info) => {
    setPaused(false);
    island.attachPin(info);
  });

  // a price card, from the Games pill or from the model's game_price tool
  await onEvent<PricesOffer>("prices", (offer) => {
    State.prices = offer;
    State.pricesError = null;
    State.pricesBusy = false;
    State.setFocus("integration_prices");
    island.alert("prices");
  });

  // a click outside: the island is click-through, so Rust watches the mouse and says
  await onEvent<null>("click-outside", () => island.clickOutside());

  // the installer coming down, the card is the only sign of it
  await onEvent<UpdateProgress>("update-progress", (p) => {
    // `received == 0` with `done` means the download failed or was refused
    State.update = p.done && p.received === 0 ? null : p;
    State.notify();
    if (!State.update) {
      if (State.view === "update") island.collapse();
      return;
    }
    // an update card does not fold on a countdown, it waits for Got it or Restart now
    State.isPinned = true;
    island.alert("update");
    if (p.done) island.holdOpen(0);
    void Bridge.log(`update: ${p.version} ${p.received}/${p.total}${p.done ? " ready" : ""}`);
  });

  // the selection overlay answered, with a region or with nothing
  await onEvent<{ width: number; height: number; bytes: number }>("snip-done", (info) =>
    island.snipDone(info),
  );

  // a reminder came due, the card is pinned so it waits instead of counting down
  await onEvent<ReminderEvent>("reminder", (r) => {
    // one card at a time, a second reminder waits its turn
    if (State.reminder && performance.now() - State.reminderShownAt < REMINDER_TAKEOVER_MS) {
      State.queuedReminders.push(r);
      void Bridge.log(`reminder #${r.id} queued (${State.queuedReminders.length})`);
      return;
    }
    // after a minute the reminder that just came due takes the card, the old one queues
    if (State.reminder) {
      const held = Math.round((performance.now() - State.reminderShownAt) / 1000);
      State.queuedReminders.push(State.reminder);
      void Bridge.log(
        `reminder #${State.reminder.id} stepped aside after ${held}s (${State.queuedReminders.length} waiting)`,
      );
    }
    State.reminder = r;
    State.reminderShownAt = performance.now();
    State.isPinned = true;
    island.alert("reminder");
    void Bridge.log(`reminder #${r.id} shown view=${State.view} mode=${State.mode}`);
  });

  // a routine has run, its report is kept in one slot like a reminder
  await onEvent<RoutineEvent>("routine", (r) => {
    if (State.routineReport) {
      State.queuedRoutines.push(r);
      void Bridge.log(`routine #${r.id} report queued (${State.queuedRoutines.length})`);
      return;
    }
    State.routineReport = r;
    State.routineShownAt = performance.now();
    // the slim strip usually, the taller card when there is something to explain
    const view = routineView(r);
    if (r.missed || view === "routineCheck") {
      // A missed routine asks and a check tells: both wait for their own button
      State.isPinned = true;
      island.alert(view);
      island.holdOpen(0);
    } else {
      island.alert(view);
      island.autoFoldIn(view);
    }
    void Bridge.log(`routine #${r.id} report shown ${view} mode=${State.mode}`);
  });

  // a scan that finished anywhere is the number everywhere
  await onEvent<HealthReport>("health", (r) => {
    State.health = r;
    State.healthBusy = false;
    State.notify();
    if (r.advice) void Bridge.log("health advice arrived");
  });

  // settings changed, apply them here without a restart
  await onEvent<Settings>("settings-changed", (s) => {
    const languageChanged = s.language !== State.settings.language;
    State.settings = { ...State.settings, ...s };
    setLang(State.settings.language);
    if (languageChanged) {
      // every view bakes its text at build time, so re-translate by loading again
      location.reload();
      return;
    }
    island.applySettings();
    State.loadIntegrationTasks();
    void refreshConfigured();
  });

  registerIntegrationHandlers(island);

  island.launch();

  /** Once per launch: is there anything to say about this version */
  async function announce() {
    const version = boot?.version ?? "";
    if (!version) return;
    const seen = State.settings.lastSeenVersion;
    if (seen !== version) void Bridge.markVersionSeen(version);
    // a fresh install was never updated, nothing to tell it
    const changed = seen !== "" && seen !== version ? newsKey(version) : null;
    const show = (title: string, body: string, pinned = false) => {
      State.newsMessage = { title, body };
      State.notify();
      // hand over when the greeting folds, else open now unless the user just opened something
      if (island.fsm.state === "greeting") return;
      if (State.mode === "expanded" && State.view !== "whatsnew") return;
      // news about a new version stays until dismissed, a plain what's new may go by
      State.isPinned = pinned;
      island.alert("whatsnew");
      if (pinned) island.holdOpen(0);
    };
    // what this version says goes up before the network check
    if (changed) show(t("news.title", version), t(changed));
    const update = await Bridge.checkUpdate();
    if (!update) return;
    // download at once: the update card shows the loading bar, then the Restart prompt
    void Bridge.checkUpdateNow().catch(() => {
      // no download could start (dev copy, offline): keep the plain notice
      const line = t("news.updateLine", update.version, update.url);
      if (changed) {
        if (!State.newsMessage) return;
        show(State.newsMessage.title, `${State.newsMessage.body}\n${line}`, true);
        return;
      }
      show(t("news.updateTitle"), line, true);
    });
  }
  void announce();

  // the handshake comes last, a card shown before it is painted over by the greeting
  await Bridge.remindersReady();
  // same handshake for routines, a report lost to a crash comes back in the reply
  await Bridge.routinesReady();

  // in a plain browser the whole page wakes the island, for npm run dev
  if (!IS_TAURI) {
    document.addEventListener("click", () => Sound.resume(), { once: true });
  }
}

void main();
