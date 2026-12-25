// The words of the replies being written, on their way to the screen.
//
// An agent streams its reply a few words at a time, many times a second. Putting
// each piece in the chat's own state redraws the whole chat, every finished reply
// included, for a few words at the bottom. While a reply does nothing but grow,
// its words wait here instead: LiveReplies draws them, and the chat takes them
// into its state together with the next event that is anything else.

/** The least time between two redraws of a growing reply. */
export const TEXT_REST_MS = 50;

export interface LiveText {
  /** This agent's reply is on screen and growing: from now on `add` takes its words. */
  open(id: string): void;
  /** Hold these words. False when the chat has to handle them itself. */
  add(id: string, text: string): boolean;
  /** The words held for each agent. The same object until something changes. */
  held(): Readonly<Record<string, string>>;
  /** Hand the held words over, and let the next ones go to the chat first. */
  take(): [id: string, text: string][];
  /** Drop everything, for a chat whose replies were replaced. */
  clear(): void;
  subscribe(changed: () => void): () => void;
}

const NOTHING: Readonly<Record<string, string>> = Object.freeze({});

export function createLiveText(now: () => number = Date.now): LiveText {
  const open = new Set<string>();
  const listeners = new Set<() => void>();
  let words = NOTHING;
  let toldAt = -Infinity;
  let timer: ReturnType<typeof setTimeout> | undefined;
  const tell = () => {
    clearTimeout(timer);
    timer = undefined;
    toldAt = now();
    listeners.forEach((changed) => changed());
  };
  const empty = () => {
    clearTimeout(timer);
    timer = undefined;
    open.clear();
    if (words === NOTHING) return false;
    words = NOTHING;
    return true;
  };
  return {
    open: (id) => { open.add(id); },
    add(id, text) {
      if (!open.has(id)) return false;
      words = { ...words, [id]: (words[id] ?? "") + text };
      const wait = toldAt + TEXT_REST_MS - now();
      if (wait <= 0) tell();
      else timer ??= setTimeout(tell, wait);
      return true;
    },
    held: () => words,
    take() {
      const taken = Object.entries(words);
      if (empty()) tell();
      return taken;
    },
    clear() { if (empty()) tell(); },
    subscribe(changed) {
      listeners.add(changed);
      return () => { listeners.delete(changed); };
    },
  };
}
