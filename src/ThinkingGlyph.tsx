// The moving particle shape that stands where the three pulsing dots used to sit.
// It draws one shape for the turn it belongs to, chosen when the turn begins.

import { useEffect, useRef, useState } from "react";

import { beginThinking, drawShape, endThinking, fitCanvas, inkAt, type ThinkingIndicator, type ThinkingShape } from "./thinkingMotion";

const SIZE = 22;
const REDUCED_MOTION_QUERY = "(prefers-reduced-motion: reduce)";

const reducedMotion = () =>
  typeof window !== "undefined" && typeof window.matchMedia === "function"
    ? window.matchMedia(REDUCED_MOTION_QUERY).matches
    : false;

/**
 * `runKey` is one turn. The shape is drawn once for it and kept until the turn
 * ends, so a re-render never swaps the picture mid-turn. Without preferences the
 * caller shows the plain dots instead.
 */
export function ThinkingGlyph({ runKey, prefs, size = SIZE }: { runKey: string; prefs: ThinkingIndicator; size?: number }) {
  const canvas = useRef<HTMLCanvasElement | null>(null);
  const [shape] = useState<ThinkingShape>(() => beginThinking(runKey, prefs));
  const [reduced, setReduced] = useState(reducedMotion);

  useEffect(() => () => endThinking(runKey), [runKey]);

  useEffect(() => {
    if (typeof window === "undefined" || typeof window.matchMedia !== "function") return;
    const query = window.matchMedia(REDUCED_MOTION_QUERY);
    const onChange = () => setReduced(query.matches);
    query.addEventListener("change", onChange);
    return () => query.removeEventListener("change", onChange);
  }, []);

  useEffect(() => {
    const node = canvas.current;
    if (!node) return;
    fitCanvas(node, size);
    const paint = (seconds: number) => drawShape(node, shape, seconds, prefs.cycle ? inkAt(seconds) : prefs.hex);
    if (reduced) {
      paint(0);
      return;
    }
    let frame = 0;
    let stopped = false;
    const start = performance.now();
    const tick = (now: number) => {
      if (stopped) return;
      paint((now - start) / 1000);
      frame = requestAnimationFrame(tick);
    };
    frame = requestAnimationFrame(tick);
    return () => { stopped = true; cancelAnimationFrame(frame); };
  }, [shape, prefs.cycle, prefs.hex, size, reduced]);

  return <canvas ref={canvas} className="thinking-glyph" style={{ width: size, height: size }} aria-hidden="true" />;
}
