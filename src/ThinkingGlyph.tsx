// The working line and the settings preview share one motion lifecycle.
import { useEffect, useRef, type RefObject } from "react";
import { onGlyphFrame } from "./glyphClock";
import { beginThinking, drawShape, fitCanvas, inkAt, suspendThinking, type ThinkingIndicator } from "./thinkingMotion";

/** One pass of the light over the words, from just left of them to just right. */
const SWEEP_MS = 3400;

export function ThinkingGlyph({ runKey, prefs, shell, still = false }: {
  runKey?: string; prefs: ThinkingIndicator; shell?: RefObject<HTMLElement | null>;
  /** Hold the current frame, as while the turn waits on a person. */
  still?: boolean;
}) {
  const canvas = useRef<HTMLCanvasElement | null>(null);
  /** Seconds already shown, so holding and moving again never jumps. */
  const shown = useRef(0);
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
      drawShape(node, selected, seconds, ink, preview);
      if (ink === published) return;
      published = ink;
      shell?.current?.style.setProperty("--lc-ink", ink);
    };
    let stop: (() => void) | undefined;
    let start = 0;
    let onScreen = true;
    let gone = false;
    const words = shell?.current;
    const tick = (now: number) => {
      // The light keeps moving over the words while the shape waits on a person.
      sweepFrom.current ??= now;
      words?.style.setProperty("--lc-sweep", `${(100 - ((now - sweepFrom.current) % SWEEP_MS) / SWEEP_MS * 100).toFixed(2)}%`);
      if (still) return;
      shown.current = (now - start) / 1000;
      paint(shown.current);
    };
    const syncMotion = () => {
      // An observer can still report once after it is disconnected.
      if (gone) return;
      stop?.();
      stop = undefined;
      if (motion?.matches) shown.current = 0;
      start = performance.now() - shown.current * 1000;
      paint(shown.current);
      if (!motion?.matches && onScreen && (!still || words)) stop = onGlyphFrame(tick);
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
      gone = true;
      observer.disconnect();
      sight?.disconnect();
      motion?.removeEventListener("change", syncMotion);
      stop?.();
      if (!preview) suspendThinking(runKey);
    };
  }, [runKey, shape, random, hex, cycle, still]);

  return <canvas ref={canvas} className={runKey === undefined ? undefined : "thinking-glyph"} aria-hidden="true" />;
}
