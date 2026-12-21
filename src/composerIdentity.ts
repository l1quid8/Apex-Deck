/**
 * A mounted textarea can outlive the recipient it belongs to. Retire
 * its accessible DOM identity in React's ref detach, before the next
 * route attaches. No room, host or participant data goes into the ID.
 */
export function composerRef(
  bind: (node: HTMLTextAreaElement | null) => void,
  active: boolean,
) {
  let current: HTMLTextAreaElement | null = null;
  let identity: string | undefined;
  return (node: HTMLTextAreaElement | null) => {
    if (current && identity && current.id === identity) current.removeAttribute("id");
    current = null;
    identity = undefined;
    bind(node);
    if (!node || node.id || !active || !globalThis.crypto?.randomUUID) return;
    current = node;
    identity = globalThis.crypto.randomUUID();
    node.id = identity;
  };
}
