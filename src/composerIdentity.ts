/**
 * A mounted textarea can outlive the recipient it belongs to. Retire
 * its accessible DOM identity in React's ref detach, before the next
 * route attaches. No room, host or participant data goes into the ID.
 */
export function composerRef(
  bind: (node: HTMLTextAreaElement | null) => void,
  active: boolean,
  label: { readonly current: HTMLSpanElement | null },
) {
  let retire: (() => void) | undefined;
  return (node: HTMLTextAreaElement | null) => {
    retire?.();
    retire = undefined;
    bind(node);
    const name = label.current;
    if (!node || node.id || !active || !globalThis.crypto?.randomUUID || !name || name.id
      || !name.hidden || !name.parentElement || name.parentElement !== node.parentElement
      || !name.textContent || name.textContent !== node.getAttribute("aria-label")
      || node.getAttribute("aria-labelledby") !== null) return;

    // Chromium can retain the previous AXDOMIdentifier after an id-only
    // mutation. Rebind the accessible name in the same turn. The visible
    // value, focus, selection and undo stack stay on the mounted control.
    const id = globalThis.crypto.randomUUID();
    const nameID = "label-" + id;
    name.id = nameID;
    node.id = id;
    node.setAttribute("aria-labelledby", nameID);
    retire = () => {
      if (node.id === id) node.removeAttribute("id");
      if (node.getAttribute("aria-labelledby") === nameID) node.removeAttribute("aria-labelledby");
      if (name.id === nameID) name.removeAttribute("id");
    };
  };
}
