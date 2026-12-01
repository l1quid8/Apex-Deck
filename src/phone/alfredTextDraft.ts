const STORAGE_PREFIX = 'apex-deck.phone.alfred-text.v1:';
const SAVE_DELAY_MS = 250;

// A send may finish after the tab unmounts. Keep revisions shared by the
// Host-qualified lane so its acknowledgement cannot erase a subsequent edit.
const drafts = new Map<string, AlfredTextDraft>();

class AlfredTextDraft {
  text = '';
  private revision = 0;
  private timer: ReturnType<typeof setTimeout> | undefined;

  constructor(private readonly key: string) {
    try { this.text = localStorage.getItem(key) ?? ''; } catch { /* Storage can be unavailable. */ }
  }

  change(text: string): void {
    this.text = text;
    this.revision += 1;
    clearTimeout(this.timer);
    this.timer = setTimeout(this.flush, SAVE_DELAY_MS);
  }

  flush = (): void => {
    if (this.timer === undefined) return;
    clearTimeout(this.timer);
    this.timer = undefined;
    try {
      if (this.text) localStorage.setItem(this.key, this.text);
      else localStorage.removeItem(this.key);
    } catch { /* The in-memory composer still works with storage disabled. */ }
  };

  beginSend(text: string) {
    if (text !== this.text) this.change(text);
    this.flush();
    const revision = this.revision;
    const isCurrent = () => this.revision === revision;
    return {
      isCurrent,
      acknowledge: () => {
        if (!isCurrent()) return;
        this.change('');
        this.flush();
      },
    };
  }
}

export function alfredTextDraftFor(draftKey: string): AlfredTextDraft {
  let draft = drafts.get(draftKey);
  if (!draft) {
    draft = new AlfredTextDraft(STORAGE_PREFIX + draftKey);
    drafts.set(draftKey, draft);
  }
  return draft;
}
