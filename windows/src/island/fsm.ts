// open/close FSM, no DOM and no Tauri, it only reports transitions

export type FsmState = "hidden" | "petit" | "home" | "greeting";

export class IslandStateMachine {
  state: FsmState = "hidden";

  onTransition: ((from: FsmState, to: FsmState) => void) | null = null;

  homeToPetitDelay = 15;
  petitToHiddenDelay = 60;
  /** An alert waiting for an answer stays open, even when the mouse leaves */
  pinned = false;

  private petitHide: number | null = null;
  private homeCollapse: number | null = null;
  /** The pointer is over the island, so a countdown means waiting for it to leave */
  private hovering = false;


  launch() {
    this.cancelTimers();
    this.transition("greeting");
  }

  mouseEntered() {
    this.hovering = true;
    switch (this.state) {
      case "hidden":
        this.cancelTimers();
        this.transition("petit");
        break;
      case "petit":
        this.clear("petitHide");
        break;
      case "home":
        this.clear("homeCollapse");
        break;
      case "greeting":
        // the splash has its own clock, the pointer cannot stretch it
        break;
    }
  }

  mouseLeft() {
    this.hovering = false;
    switch (this.state) {
      case "hidden":
        break;
      case "petit":
        this.schedulePetitHide();
        break;
      case "home":
        this.scheduleHomeCollapse();
        break;
      case "greeting":
        break;
    }
  }

  click() {
    if (this.state !== "petit") return;
    this.cancelTimers();
    this.transition("home");
  }

  /** Greeting animation finished, hand straight over to the main screen */
  greetComplete() {
    if (this.state !== "greeting") return;
    this.transition("home");
  }

  /** Show the compact island from hidden */
  reveal(seconds?: number) {
    if (this.state === "hidden") {
      this.cancelTimers();
      this.transition("petit");
    } else if (this.state === "petit") {
      this.clear("petitHide");
    } else {
      return;
    }
    this.schedulePetitHide(seconds);
  }

  /** Alert or explicit request, open straight to expanded */
  forceHome() {
    this.cancelTimers();
    this.transition("home");
  }

  // explicit close: OK, Escape or an answered alert
  forcePetit() {
    this.cancelTimers();
    this.transition("petit");
  }

  /** Lines the machine up with a bar-opened island, true if a timer would hide it */
  settleOpen(): boolean {
    const wasFolding = this.petitHide != null && this.state !== "hidden";
    this.cancelTimers();
    // never claim `home` during the greeting, `greetComplete` would become a no-op
    if (this.state !== "home" && this.state !== "greeting") this.state = "home";
    return wasFolding;
  }

  forceHidden() {
    this.cancelTimers();
    this.transition("hidden");
  }


  private schedulePetitHide(seconds = this.petitToHiddenDelay) {
    this.clear("petitHide");
    this.petitHide = window.setTimeout(() => {
      this.petitHide = null;
      if (this.state === "petit") this.transition("hidden");
    }, seconds * 1000);
  }

  private scheduleHomeCollapse() {
    this.clear("homeCollapse");
    if (this.pinned) return;
    this.homeCollapse = window.setTimeout(() => {
      this.homeCollapse = null;
      // re-checked when it fires, a chat turn can pin the island meanwhile
      if (this.state === "home" && !this.pinned) this.transition("petit");
    }, this.homeToPetitDelay * 1000);
  }

  private clear(which: "petitHide" | "homeCollapse") {
    const id = this[which];
    if (id != null) window.clearTimeout(id);
    this[which] = null;
  }

  cancelTimers() {
    this.clear("petitHide");
    this.clear("homeCollapse");
  }

  status(): string {
    return `${this.state} hover=${this.hovering}`;
  }

  private transition(next: FsmState) {
    if (next === this.state) return;
    const from = this.state;
    this.state = next;
    this.onTransition?.(from, next);
  }
}
