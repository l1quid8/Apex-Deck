// The working line and the settings preview share one motion lifecycle.
import { useEffect, useRef, type RefObject } from "react";
import { onGlyphFrame } from "./glyphClock";
import { beginThinking, drawShape, fitCanvas, inkAt, suspendThinking, type ThinkingIndicator } from "./thinkingMotion";

/** How often the words pick up a cycling colour. It drifts too slowly for a shorter step to show. */
const INK_STEP_SECONDS = 0.1;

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
    // shape's colour sequence instead of guessing at it with a hue rotation. Each
    // write restyles and repaints the words, so an unchanged colour isn't written.
    let published: string | undefined;
    let publishedAt = 0;
    const paint = (seconds: number) => {
      const ink = cycle ? inkAt(seconds) : hex;
      drawShape(node, selected, seconds, ink, preview);
      if (ink === published || (published !== undefined && Math.abs(seconds - publishedAt) < INK_STEP_SECONDS)) return;
      published = ink;
      publishedAt = seconds;
      shell?.current?.style.setProperty("--lc-ink", ink);
    };
    let stop: (() => void) | undefined;
    let start = 0;
    let onScreen = true;
    const tick = (now: number) => {
      shown.current = (now - start) / 1000;
      paint(shown.current);
    };
    const syncMotion = () => {
      stop?.();
      stop = undefined;
      if (motion?.matches) shown.current = 0;
      start = performance.now() - shown.current * 1000;
      paint(shown.current);
      if (!motion?.matches && !still && onScreen) stop = onGlyphFrame(tick);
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
      observer.disconnect();
      sight?.disconnect();
      motion?.removeEventListener("change", syncMotion);
      stop?.();
      if (!preview) suspendThinking(runKey);
    };
  }, [runKey, shape, random, hex, cycle, still]);

  return <canvas ref={canvas} className={runKey === undefined ? undefined : "thinking-glyph"} aria-hidden="true" />;
}
