// each canvas owns a BotEngine, the island frame loop ticks every live one

import { BotEngine, hexToRGB } from "./engine";
import type { AgentTask } from "../core/state";

interface MiniBot {
  canvas: HTMLCanvasElement;
  engine: BotEngine;
  cssSize: number;
  taskId: string;
  /** A fresh canvas or a changed state owes one redraw before it can rest */
  dirty: boolean;
  lastState: string;
  lastColor: string;
}

const live = new Map<HTMLCanvasElement, MiniBot>();

/** Body `bodySize` CSS px across, so the canvas is `bodySize / 0.6` */
export function createMiniBot(task: AgentTask, bodySize: number): HTMLElement {
  const slot = document.createElement("span");
  slot.className = "mini";
  slot.style.width = `${bodySize}px`;
  slot.style.height = `${bodySize}px`;

  const canvas = document.createElement("canvas");
  const engineSize = bodySize / 0.6;
  const dpr = Math.min(2, window.devicePixelRatio || 1);
  canvas.width = Math.round(engineSize * dpr);
  canvas.height = Math.round(engineSize * dpr);
  canvas.style.width = `${engineSize}px`;
  canvas.style.height = `${engineSize}px`;
  slot.append(canvas);

  const engine = new BotEngine();
  engine.isMini = true;
  engine.bodyColor = hexToRGB(task.color);
  engine.setState(task.state, true);
  if (task.emote) engine.setPermanentEmote(task.emote);
  if (task.miniEye) {
    engine.permanentEye = task.miniEye;
    engine.eyeOverride = task.miniEye;
    engine.eyeOverrideUntil = Number.POSITIVE_INFINITY;
  }

  engine.animateIdle = false;
  engine.snap();
  live.set(canvas, {
    canvas, engine, cssSize: engineSize, taskId: task.id,
    dirty: true, lastState: task.state, lastColor: task.color,
  });
  return slot;
}

export function releaseMiniBot(canvas: HTMLCanvasElement) {
  live.delete(canvas);
}

/** Drops canvases no longer in the document, views are rebuilt wholesale */
export function pruneMiniBots() {
  for (const [canvas] of live) {
    if (!canvas.isConnected) live.delete(canvas);
  }
}

export function syncMiniBotStates(tasks: AgentTask[], animate: boolean) {
  for (const mb of live.values()) {
    const task = tasks.find((t) => t.id === mb.taskId);
    if (!task) continue;
    if (task.state !== mb.lastState || task.color !== mb.lastColor) {
      mb.lastState = task.state;
      mb.lastColor = task.color;
      mb.dirty = true;
    }
    mb.engine.setState(task.state);
    mb.engine.bodyColor = hexToRGB(task.color);
    // A still mini snaps to the new look; with motion on the state change plays its own tween
    if (!animate) mb.engine.snap();
  }
}

export function tickMiniBots(dt: number, animateIdle: boolean) {
  const dpr = Math.min(2, window.devicePixelRatio || 1);
  for (const mb of live.values()) {
    mb.engine.animateIdle = animateIdle;
    // A settled mini with idle motion off keeps its last frame and costs no draw
    if (!animateIdle && !mb.engine.busy && !mb.dirty) continue;
    const ctx = mb.canvas.getContext("2d");
    if (!ctx) continue;
    mb.engine.update(dt);
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    ctx.clearRect(0, 0, mb.cssSize, mb.cssSize);
    mb.engine.draw(ctx, mb.cssSize, mb.cssSize);
    mb.dirty = false;
  }
}

export function miniBotsBusy(): boolean {
  for (const mb of live.values()) if (mb.engine.busy) return true;
  return false;
}

export const miniBotCount = () => live.size;
