// The words of the replies being written, on their way to the screen.
//
// An agent streams its reply a few words at a time, many times a second. Putting
// each piece in the chat's own state redraws the whole chat, every finished reply
// included, for a few words at the bottom. While a reply does nothing but grow,
// its words wait here instead: LiveReplies draws them, and the chat takes them
// into its state together with the next event that is anything else.

/**
 * How long words wait before they show. Every chat shares the wait, so three
 * busy chats draw their new words in one frame instead of three.
 */
export const TEXT_REST_MS = 80;

const waiting = new Set<() => void>();
let beat: ReturnType<typeof setTimeout> | undefined;

function showOnBeat(tell: () => void): void {
  waiting.add(tell);
  beat ??= setTimeout(() => {
    beat = undefined;
    const due = [...waiting];
    waiting.clear();
    for (const show of due) show();
  }, TEXT_REST_MS);
}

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

export function createLiveText(): LiveText {
  const open = new Set<string>();
  const listeners = new Set<() => void>();
  let words = NOTHING;
  const tell = () => listeners.forEach((changed) => changed());
  const empty = () => {
    open.clear();
    waiting.delete(tell);
    if (words === NOTHING) return;
    words = NOTHING;
    tell();
  };
  return {
    open: (id) => { open.add(id); },
    add(id, text) {
      if (!open.has(id)) return false;
      words = { ...words, [id]: (words[id] ?? "") + text };
      showOnBeat(tell);
      return true;
    },
    held: () => words,
    take() {
      const taken = Object.entries(words);
      empty();
      return taken;
    },
    clear: empty,
    subscribe(changed) {
      listeners.add(changed);
      return () => { listeners.delete(changed); };
    },
  };
}
