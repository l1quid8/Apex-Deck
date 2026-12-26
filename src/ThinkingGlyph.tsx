import { activity, type Stage } from "./particleShapes";
// The working line and the settings preview share one motion lifecycle.
import { useEffect, useRef, type RefObject } from "react";
import { onGlyphFrame } from "./glyphClock";
import { beginThinking, drawShape, fitCanvas, inkAt, suspendThinking, type ThinkingIndicator } from "./thinkingMotion";

/** One pass of the light over the words, from just left of them to just right. */
const SWEEP_MS = 3400;

export function ThinkingGlyph({ runKey, prefs, shell, stage = "Thinking" }: {
  runKey?: string; prefs: ThinkingIndicator; shell?: RefObject<HTMLElement | null>;
  stage?: Stage;
}) {
  const canvas = useRef<HTMLCanvasElement | null>(null);
  // Keep simulation time separate from colour time. A stage change should
  // neither redraw a new random shape nor jump to another point in its orbit.
  const state = useRef({ clock: 0, phase: 0, age: 0, stage, style: activity(stage, 0) });
  useEffect(() => {
    state.current.stage = stage;
    state.current.age = 0;
  }, [stage]);
  /** When the light began its passes, so a change of colour or state never restarts one. */
  const sweepFrom = useRef<number | undefined>(undefined);
  const { shape, random, hex, cycle } = prefs;
  useEffect(() => {
    const node = canvas.current;
    if (!node) return;
    // Settings previews the selected shape without drawing from the turn bag.
    const preview = runKey === undefined;
    const selected = preview ? shape : beginThinking(runKey, { shape, random });
    const motion = window.matchMedia?.("(prefers-reduced-motion: reduce)");
    // Cycling publishes the same ink the canvas draws, so the words can ride the
    // shape's colour sequence instead of guessing at it with a hue rotation.
    let published: string | undefined;
    const paint = (seconds: number) => {
      const ink = cycle ? inkAt(seconds) : hex;
      const { phase, style } = state.current;
      drawShape(node, selected, phase, ink, preview, style, seconds);
      if (ink === published) return;
      published = ink;
      shell?.current?.style.setProperty("--lc-ink", ink);
    };
    let stop: (() => void) | undefined;
    let previous = 0;
    let onScreen = true;
    let gone = false;
    const words = shell?.current;
    const tick = (now: number) => {
      // The light keeps moving over the words while the shape waits on a person.
      sweepFrom.current ??= now;
      words?.style.setProperty("--lc-sweep", `${(100 - ((now - sweepFrom.current) % SWEEP_MS) / SWEEP_MS * 100).toFixed(2)}%`);
      const dt = Math.min(0.1, Math.max(0, now - previous) / 1000);
      previous = now;
      const frame = state.current;
      frame.clock += dt;
      frame.age += dt;
      // Replay the completion flourish in Settings. Live rows leave on finish.
      const age = preview && frame.stage === "Done" ? frame.age % 2 : frame.age;
      const target = activity(frame.stage, age);
      const blend = 1 - Math.exp(-10 * dt);
      for (const key of ["rate", "scale", "light", "opacity", "scan"] as const) {
        frame.style[key] += (target[key] - frame.style[key]) * blend;
      }
      frame.phase += dt * frame.style.rate;
      paint(frame.clock);
    };
    const syncMotion = () => {
      // An observer can still report once after it is disconnected.
      if (gone) return;
      stop?.();
      stop = undefined;
      previous = performance.now();
      if (motion?.matches) {
        const frame = state.current;
        frame.clock = frame.phase = frame.age = 0;
        frame.style = activity("Thinking", 0);
      }
      paint(state.current.clock);
      if (!motion?.matches && onScreen) stop = onGlyphFrame(tick);
    };
    let size = node.getBoundingClientRect().width;
    fitCanvas(node, size);
    const observer = new ResizeObserver(([entry]) => {
      const width = entry.contentRect.width;
      if (!width || width === size) return;
      size = width;
      fitCanvas(node, size);
      paint(state.current.clock);
    });
    observer.observe(node);
    // A chat scrolled away, or kept in the background, draws nothing.
    const sight = typeof IntersectionObserver === "undefined" ? undefined : new IntersectionObserver((entries) => {
      const now = entries[entries.length - 1].isIntersecting;
      if (now === onScreen) return;
      onScreen = now;
      syncMotion();
    });
    sight?.observe(node);
    syncMotion();
    motion?.addEventListener("change", syncMotion);
    return () => {
      gone = true;
      observer.disconnect();
      sight?.disconnect();
      motion?.removeEventListener("change", syncMotion);
      stop?.();
      if (!preview) suspendThinking(runKey);
    };
  }, [runKey, shape, random, hex, cycle, shell]);

  return <canvas ref={canvas} className={runKey === undefined ? undefined : "thinking-glyph"} aria-hidden="true" />;
}
