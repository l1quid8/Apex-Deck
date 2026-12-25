// What stays put over the page (a docked browser, an answer card) watches the
// whole page for anything that could move or cover it, and measures it again.

/** The working line's own style attribute holds only its colour and its light. */
const decoration = (change: MutationRecord): boolean =>
  change.type === "attributes" && change.attributeName === "style" && (change.target as Element).classList.contains("lc");

/**
 * Call `changed` for page changes that can move or cover something. The working
 * line changes its colour or its light about 30 times a second, in every busy
 * chat, and that alone never does.
 */
export function pageObserver(changed: () => void): MutationObserver {
  return new MutationObserver((changes) => {
    if (!changes.every(decoration)) changed();
  });
}
