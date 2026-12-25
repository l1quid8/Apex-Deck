// The working line and the settings preview share one motion lifecycle.
import { useEffect, useRef, type RefObject } from "react";
import { beginThinking, drawShape, fitCanvas, inkAt, suspendThinking, type ThinkingIndicator } from "./thinkingMotion";

export function ThinkingGlyph({ runKey, prefs, shell, still = false }: {
  runKey?: string; prefs: ThinkingIndicator; shell?: RefObject<HTMLElement | null>;
  /** Hold the current frame, as while the turn waits on a person. */
  still?: boolean;
}) {
  const canvas = useRef<HTMLCanvasElement | null>(null);
  /** Seconds already shown, so holding and moving again never jumps. */
  const shown = useRef(0);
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
    const paint = (seconds: number) => {
      const ink = cycle ? inkAt(seconds) : hex;
      drawShape(node, selected, seconds, ink, preview);
      shell?.current?.style.setProperty("--lc-ink", ink);
    };
    let frame: number | undefined;
    let start = 0;
    const tick = (now: number) => {
      shown.current = (now - start) / 1000;
      paint(shown.current);
      frame = requestAnimationFrame(tick);
    };
    const syncMotion = () => {
      if (frame !== undefined) cancelAnimationFrame(frame);
      frame = undefined;
      if (motion?.matches) shown.current = 0;
      start = performance.now() - shown.current * 1000;
      paint(shown.current);
      if (!motion?.matches && !still) frame = requestAnimationFrame(tick);
    };
    let size = node.getBoundingClientRect().width;
    fitCanvas(node, size);
    const observer = new ResizeObserver(([entry]) => {
      const width = entry.contentRect.width;
      if (!width || width === size) return;
      size = width;
      fitCanvas(node, size);
      paint(shown.current);
    });
    observer.observe(node);
    syncMotion();
    motion?.addEventListener("change", syncMotion);
    return () => {
      observer.disconnect();
      motion?.removeEventListener("change", syncMotion);
      if (frame !== undefined) cancelAnimationFrame(frame);
      if (!preview) suspendThinking(runKey);
    };
  }, [runKey, shape, random, hex, cycle, still]);

  return <canvas ref={canvas} className={runKey === undefined ? undefined : "thinking-glyph"} aria-hidden="true" />;
}
