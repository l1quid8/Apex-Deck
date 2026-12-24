import { useEffect, useRef } from "react";

/**
 * What Android's Back closes: every open sheet, dialog and viewer, newest last.
 * Each one adds itself while it's on screen, so Back runs that layer's own
 * close and nothing has to list them all. Only the phone app's Back listener
 * reads this; on the iPhone and the desktop it changes nothing.
 */
export type BackLayers = {
  /** Puts a layer on top. The returned function takes it off again. */
  add(close: () => void): () => void;
  readonly open: boolean;
  /** Runs the top layer's close. False when nothing is open. */
  closeTop(): boolean;
};

export function createBackLayers(): BackLayers {
  const layers: { close: () => void }[] = [];
  return {
    add(close) {
      const layer = { close };
      layers.push(layer);
      return () => {
        const at = layers.indexOf(layer);
        if (at >= 0) layers.splice(at, 1);
      };
    },
    get open() { return layers.length > 0; },
    closeTop() {
      const top = layers.at(-1);
      if (!top) return false;
      top.close();
      return true;
    },
  };
}

export const backLayers = createBackLayers();

/**
 * Lets Back close this layer while `open`. A layer that can't close right now
 * passes a `close` that does nothing, so Back doesn't reach what's behind it.
 */
export function useBackLayer(close: () => void, open = true): void {
  const latest = useRef(close);
  latest.current = close;
  useEffect(() => (open ? backLayers.add(() => latest.current()) : undefined), [open]);
}
