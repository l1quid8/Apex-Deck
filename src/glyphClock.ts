// One shared clock for every particle on screen.
//
// A bare requestAnimationFrame loop per chat keeps the whole window drawing at
// the display's full rate, 120 times a second on a MacBook Pro, for a shape 22
// pixels wide. Here every particle draws in the same frame, about 30 times a
// second, and the window sleeps in between.

/**
 * How long the clock sleeps after a frame. The next display frame is up to one
 * refresh later, so this lands on every second frame at 60 Hz and every third
 * or fourth at 120 Hz.
 */
export const GLYPH_REST_MS = 24;

type Paint = (now: number) => void;

const painters = new Set<Paint>();
let rest: ReturnType<typeof setTimeout> | undefined;
let frame: number | undefined;

function draw(now: number): void {
  frame = undefined;
  for (const paint of [...painters]) paint(now);
  sleep();
}

function sleep(): void {
  if (painters.size === 0 || rest !== undefined || frame !== undefined) return;
  rest = setTimeout(() => {
    rest = undefined;
    // A hidden window gets no frames, so the clock stops here until it shows.
    frame = requestAnimationFrame(draw);
  }, GLYPH_REST_MS);
}

/** Call `paint` on every tick until the returned function is called. */
export function onGlyphFrame(paint: Paint): () => void {
  painters.add(paint);
  sleep();
  return () => {
    painters.delete(paint);
    if (painters.size > 0) return;
    if (rest !== undefined) clearTimeout(rest);
    if (frame !== undefined) cancelAnimationFrame(frame);
    rest = frame = undefined;
  };
}
