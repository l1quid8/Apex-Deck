// The active editor owns its snapshot. Capturing before the send freezes edits,
// selection and source location together, including unsaved source.
export type DesignContext = {
  host: string;
  cwd: string | null;
  designPath: string;
  pageId: string;
  artboardId: string | null;
  selection: Record<string, unknown> | null;
  dirty: boolean;
  files: Record<string, string>;
};

let active: DesignContext | null = null;
const listeners = new Set<(value: DesignContext | null) => void>();

export function publishDesignContext(value: DesignContext): () => void {
  active = value;
  listeners.forEach(listener => listener(value));
  return () => {
    if (active !== value) return;
    active = null;
    listeners.forEach(listener => listener(null));
  };
}

export function observeDesignContext(listener: (value: DesignContext | null) => void) {
  listeners.add(listener);
  listener(active);
  return () => { listeners.delete(listener); };
}

export function captureDesignContext(route: string, hostId: string) {
  if (!active || active.host !== route || !active.cwd) return undefined;
  return { ...structuredClone(active), cwd: active.cwd, host: hostId };
}

export type CapturedDesign = NonNullable<ReturnType<typeof captureDesignContext>>;

/** Keep a bounded inline preview and pin the remaining bytes as real assistant
 * attachments. The worker receives its own readable copy of every pinned file. */
export async function stageDesignContext(design: CapturedDesign, save: (name: string, bytes: Uint8Array) => Promise<string>) {
  const encoder = new TextEncoder();
  if (encoder.encode(JSON.stringify(design)).length < 96 * 1024) return design;
  const files: Record<string, string> = Object.create(null);
  const attachments: Record<string, { name: string; sha256: string }> = Object.create(null);
  for (const [path, source] of Object.entries(design.files)) {
    const bytes = encoder.encode(source);
    const hash = await crypto.subtle.digest("SHA-256", bytes);
    const sha256 = Array.from(new Uint8Array(hash), byte => byte.toString(16).padStart(2, "0")).join("");
    const saved = await save(`design-${sha256}.txt`, bytes);
    attachments[path] = { name: saved.split(/[\\/]/).pop()!, sha256 };
    // The host reads the exact pinned source for its selected-board preview.
    files[path] = "";
  }
  return { ...design, files, attachments };
}
