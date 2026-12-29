// island geometry, logical pixels, same as the Mac build

export type IslandMode = "hidden" | "compact" | "expanded";

export type IslandViewName =
  | "home"
  | "overview"
  | "empty"
  | "confused"
  | "upload"
  | "uploading"
  | "choose"
  | "mail"
  | "prompt"
  | "searching"
  | "result"
  | "note"
  | "reminder"
  | "routine"
  | "routineFull"
  | "routineCheck"
  | "routineAsk"
  | "whatsnew"
  | "update"
  | "settings"
  | "greeting"
  | "prices"
  | "pc"
  | "health"
  | "report"
  | "debloat"
  | "watch"
  | "mixer"
  | "feedback";

export type BotStateName =
  | "idle"
  | "working"
  | "thinking"
  | "searching"
  | "approval"
  | "question"
  | "error"
  | "finished"
  | "ratelimit"
  | "sleeping"
  | "dizzy";

export type BotEmoteName = "love" | "surprised" | "proud" | "wink" | "yawn" | "happy" | "annoyed";

export type AgentLayoutMode = "none" | "grid" | "pills" | "column";

export interface ViewLayout {
  height: number;
  botX: number;
  botY: number | null; // null = auto-centred
  botDiameter: number;
  agentMode: AgentLayoutMode;
  /** The screen is all data: the mascot stays out of the way (PC stats fill the card) */
  botHidden?: boolean;
}

// fixed 720×320 window, the island drawn inside it, glued to the top and centred
export const PANEL_W = 720;
export const PANEL_H = 320;

// no notch on a PC, these are the hidden and compact sizes from docs/SPEC.md
export const NOTCH_W = 184;
export const NOTCH_H = 32;
export const COMPACT_W = 288; // NOTCH_W + 104
export const EXPANDED_W = 640;

export const ROUNDED_CORNER = 12; // hidden / compact
export const EXPANDED_CORNER = 22;

/** Invisible hover strip that wakes the island */
export const WAKE_STRIP_W = 240;
export const WAKE_STRIP_H = 6;

export const VIEW_LAYOUTS: Record<IslandViewName, ViewLayout> = {
  // the default screen: Oczi on the left, the capsules, composer and dock beside her
  home: { height: 252, botX: 74, botY: 126, botDiameter: 70, agentMode: "none" },
  overview: { height: 268, botX: 58, botY: 134, botDiameter: 58, agentMode: "none" },
  // the chat shares the home geometry, only the height follows the conversation
  prompt: { height: 244, botX: 60, botY: 68, botDiameter: 56, agentMode: "none" },
  empty: { height: 160, botX: 70, botY: null, botDiameter: 62, agentMode: "none" },
  confused: { height: 160, botX: 76, botY: null, botDiameter: 66, agentMode: "column" },
  upload: { height: 176, botX: 140, botY: 104, botDiameter: 62, agentMode: "column" },
  // botY 103 = bar top (42 + 58) + 3, so the dot really rides the bar
  uploading: { height: 176, botX: 46, botY: 103, botDiameter: 20, agentMode: "none" },
  choose: { height: 176, botX: 60, botY: 101, botDiameter: 52, agentMode: "column" },
  mail: { height: 240, botX: 56, botY: null, botDiameter: 46, agentMode: "column" },
  searching: { height: 160, botX: 52, botY: null, botDiameter: 44, agentMode: "column" },
  result: { height: 160, botX: 52, botY: null, botDiameter: 44, agentMode: "column" },
  note: { height: 160, botX: 60, botY: null, botDiameter: 50, agentMode: "column" },
  // taller than a note, a reminder carries its kind, the time and its answers
  reminder: { height: 196, botX: 60, botY: null, botDiameter: 50, agentMode: "none" },
  // routine report, `botY` explicit since a hidden header breaks the auto-centring
  routine: { height: 112, botX: 60, botY: 56, botDiameter: 46, agentMode: "none" },
  // the report with something to explain carries kind, time and one line of detail
  routineFull: { height: 176, botX: 60, botY: 88, botDiameter: 50, agentMode: "none" },
  // a routine that checked something; its height follows the finding (routineCheckHeight)
  routineCheck: { height: 216, botX: 60, botY: 108, botDiameter: 50, agentMode: "none" },
  // a missed routine asks for a decision: kind, time, the question and its two buttons
  routineAsk: { height: 236, botX: 60, botY: 118, botDiameter: 50, agentMode: "none" },
  whatsnew: { height: 296, botX: 60, botY: null, botDiameter: 50, agentMode: "none" },
  // the installer coming down, header hidden so `botY` is explicit
  update: { height: 104, botX: 60, botY: 52, botDiameter: 44, agentMode: "none" },
  settings: { height: 160, botX: 54, botY: null, botDiameter: 46, agentMode: "none" },
  greeting: { height: 150, botX: 320, botY: 90, botDiameter: 0, agentMode: "none" },
  // prices: search field, cover, four numbers and two buttons
  prices: { height: 270, botX: 60, botY: null, botDiameter: 52, agentMode: "none" },
  // the PC pill screen, `overview` plus the height the health tiles need
  pc: { height: 300, botX: 68, botY: null, botDiameter: 58, agentMode: "none", botHidden: true },
  // the verdict after a scan, score, loudest findings and two buttons
  // the card hides the header, so the mascot sits in the corner it freed
  health: { height: 232, botX: 30, botY: 30, botDiameter: 26, agentMode: "none" },
  // the full report inside the island, it fills the panel and scrolls
  report: { height: 312, botX: 26, botY: 28, botDiameter: 22, agentMode: "none" },
  // the debloat list, tall enough for the usual handful of packages
  debloat: { height: 312, botX: 26, botY: 28, botDiameter: 22, agentMode: "none" },
  // a watch reports like a scan, same shape
  watch: { height: 312, botX: 26, botY: 28, botDiameter: 22, agentMode: "none" },
  // the sound mixer: outputs as drop targets, apps below; the gear grows the panel past 320
  mixer: { height: 300, botX: 26, botY: 28, botDiameter: 22, agentMode: "none" },
  // the bug / idea form: a few lines of text and a send button
  feedback: { height: 244, botX: 54, botY: null, botDiameter: 46, agentMode: "none" },
};

// the upload views above are the fallback geometry

/** Chat view grows with the conversation */
export function chatPromptHeight(messageCount: number): number {
  return Math.min(312, 244 + messageCount * 40);
}

/** A check card grows with its finding: ~58 characters a line, capped by the panel */
export function routineCheckHeight(textChars: number): number {
  const lines = Math.max(1, Math.ceil(textChars / 58));
  // three lines is the height the card was measured at; every line after adds a row
  return Math.min(312, Math.max(184, 216 + (lines - 3) * 17));
}

export function islandSize(
  mode: IslandMode,
  view: IslandViewName,
  chatCount = 0,
  checkChars = 0,
): { w: number; h: number } {
  switch (mode) {
    case "hidden":
      // no notch to hide in, the island retracts to zero height at the top edge
      return { w: NOTCH_W, h: 0 };
    case "compact":
      return { w: COMPACT_W, h: NOTCH_H };
    case "expanded": {
      const wanted =
        view === "prompt"
          ? chatPromptHeight(chatCount)
          : view === "routineCheck"
            ? routineCheckHeight(checkChars)
            : VIEW_LAYOUTS[view].height;
      // scaling can make the card taller than the screen, so the height is capped
      const room = Math.max(200, window.innerHeight - 20);
      const width = Math.max(340, Math.min(EXPANDED_W, window.innerWidth - 16));
      return { w: width, h: Math.min(wanted, room) };
    }
  }
}

export interface BotPlacement {
  cx: number;
  cy: number;
  diameter: number;
  opacity: number;
}

/** cy is measured from the island's top edge */
export function botPosition(
  mode: IslandMode,
  view: IslandViewName,
  islandH: number,
  uploadProgress = 0,
): BotPlacement {
  switch (mode) {
    case "hidden":
      return { cx: 46, cy: 16, diameter: 6, opacity: 0 };
    case "compact":
      return { cx: 40, cy: 16, diameter: 20, opacity: 1 };
    case "expanded": {
      const layout = VIEW_LAYOUTS[view];
      if (layout.botHidden) {
        return { cx: layout.botX, cy: 0, diameter: 0, opacity: 0 };
      }
      if (view === "uploading") {
        return {
          cx: 36 + uploadProgress * 526,
          cy: layout.botY ?? 103,
          diameter: layout.botDiameter,
          opacity: 1,
        };
      }
      if (layout.botY != null) {
        return { cx: layout.botX, cy: layout.botY, diameter: layout.botDiameter, opacity: 1 };
      }
      // centre of the fixed 84 pt card, the header ends at y = 42
      const headerBottom = 42;
      const cardH = 84;
      const cy = headerBottom + (islandH - headerBottom - cardH) / 2 + cardH / 2;
      return { cx: layout.botX, cy, diameter: layout.botDiameter, opacity: 1 };
    }
  }
}

export function botGlowColor(s: BotStateName): string {
  switch (s) {
    case "working":
      return "#3B9EFF";
    case "thinking":
      return "#A78BFA";
    case "searching":
      return "#6366F1";
    case "approval":
      return "#F5A524";
    case "error":
      return "#F4505E";
    case "finished":
      return "#34D399";
    case "ratelimit":
      return "#F59E0B";
    default:
      return "#FFFFFF";
  }
}

export function botGlowOpacity(s: BotStateName): number {
  switch (s) {
    case "idle":
    case "sleeping":
      return 0.15;
    case "dizzy":
      return 0;
    default:
      return 0.65;
  }
}

// card wash colours
export type Wash = "red" | "green" | "pink" | "amber" | "cyan" | "indigo" | "soft" | null;

export function washRGBA(wash: Wash): string {
  switch (wash) {
    case "red":
      return "rgba(229,72,77,0.26)";
    case "green":
      return "rgba(43,182,115,0.24)";
    case "pink":
      return "rgba(244,114,182,0.24)";
    case "amber":
      return "rgba(224,161,38,0.22)";
    case "cyan":
      return "rgba(90,209,230,0.20)";
    case "indigo":
      return "rgba(99,102,241,0.22)";
    case "soft":
      return "rgba(255,255,255,0.05)";
    default:
      return "rgba(0,0,0,0)";
  }
}
