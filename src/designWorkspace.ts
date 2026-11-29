import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { openDraftJournal, type Draft } from "./designDraftJournal";
import type { RoomEvent } from "./types";
import {
  readRevisions,
  recordRevision,
  type Revision,
} from "./designRevisions";
import { artboardPath, designFolder, parseCanvas } from "./designCanvas";

export type DesignBackend = {
  onRoomEvent?: (
    cb: (room: string, event: RoomEvent) => void,
  ) => Promise<() => void>;
  supports?: (capability: string) => boolean;
  workspaceRead: (path: string, cwd: string | null) => Promise<string | null>;
  designSave?: (
    path: string,
    cwd: string,
    expected: string | null,
    source: string,
  ) => Promise<string>;
  designRead?: (path: string, cwd: string) => Promise<string | null>;
};

type Files = Record<string, string>;
type Conflict = { file: string; disk: string | null };
export type UndoState = {
  undo: Files[];
  redo: Files[];
  last: { files: string; at: number } | null;
};

export const UNDO_COALESCE_MS = 500;
const UNDO_LIMIT = 40;

function sameFiles(a: Files, b: Files) {
  const keys = Object.keys(a);
  return (
    keys.length === Object.keys(b).length &&
    keys.every((k) => a[k] === b[k])
  );
}

// Coalesce rapid edits to the same files (such as dragging an opacity slider
// or colour picker) into one undo step so continuous drags do not evict earlier
// history or require stepping back notch by notch.
export function recordDesignEdit(
  state: UndoState,
  current: Files,
  updates: Files,
  now = Date.now(),
): Files | null {
  const changed = Object.entries(updates)
    .filter(([file, value]) => current[file] !== value)
    .map(([file]) => file)
    .sort();
  if (!changed.length) return null;
  const next = { ...current, ...updates };
  const signature = changed.join("\0");
  const coalesce =
    state.last !== null &&
    state.last.files === signature &&
    now >= state.last.at &&
    now - state.last.at <= UNDO_COALESCE_MS &&
    state.undo.length > 0;
  if (coalesce) {
    if (sameFiles(next, state.undo[state.undo.length - 1])) {
      state.undo.pop();
      state.last = null;
    } else {
      state.last = { files: signature, at: now };
    }
  } else {
    state.undo = [...state.undo.slice(-(UNDO_LIMIT - 1)), current];
    state.last = { files: signature, at: now };
  }
  state.redo = [];
  return next;
}

export async function sourceHash(source: string) {
  const digest = await crypto.subtle.digest(
    "SHA-256",
    new TextEncoder().encode(source),
  );
  return Array.from(new Uint8Array(digest), (byte) =>
    byte.toString(16).padStart(2, "0"),
  ).join("");
}

const manifest = "canvas.json";
export function useDesignWorkspace(
  path: string,
  cwd: string | null,
  host: string,
  backend?: DesignBackend | null,
) {
  const capable = !backend?.supports || backend.supports("design_files_v1");
  const key = JSON.stringify(["deck-design-draft", host, cwd, path]);
  const [files, setFiles] = useState<Files>({});
  const [status, setStatus] = useState("Reading design…");
  const [otherDrafts, setOtherDrafts] = useState(false);
  const [ready, setReady] = useState(false);
  const [saving, setSaving] = useState(false);
  const [conflict, setConflict] = useState<Conflict | null>(null);
  const [revisions, setRevisions] = useState<Revision[]>([]);
  const [reloadVersion, reload] = useState(0);
  const channel = useRef<BroadcastChannel | null>(null);
  const [changed, setChanged] = useState(0);
  const working = useRef<Files>({});
  const base = useRef<Record<string, string | null>>({});
  const history = useRef<UndoState>({
    undo: [],
    redo: [],
    last: null,
  });
  const generation = useRef(0);
  const busy = useRef(false);
  const externalChanges = useMemo(() => new Map<string, symbol>(), [key]);
  const [refreshVersion, requestRefresh] = useState(0);
  const journal =
    useRef<Awaited<ReturnType<typeof openDraftJournal>>>(undefined);

  const location = useCallback(
    (file: string) =>
      file === manifest ? path : artboardPath(designFolder(path), file),
    [path],
  );
  const read = useCallback(
    async (file: string) => {
      if (!backend)
        throw new Error("This window has no connection to the room's host.");
      return capable && backend.designRead && cwd
        ? backend.designRead(location(file), cwd)
        : backend.workspaceRead(location(file), cwd);
    },
    [backend, capable, cwd, location],
  );

  const persist = useCallback(() => {
    const delta: Draft = { files: {}, base: {} };
    for (const [file, source] of Object.entries(working.current)) {
      if (base.current[file] === source) continue;
      delta.files[file] = source;
      delta.base[file] = base.current[file] ?? null;
    }
    const id = generation.current;
    if (!journal.current) {
      setStatus(
        "Local draft storage unavailable. Keep this panel open until saved.",
      );
      return;
    }
    void journal.current.write(delta).catch(() => {
      if (id === generation.current)
        setStatus(
          "Local draft storage is full. Keep this panel open until saved.",
        );
    });
  }, []);

  useEffect(() => {
    const id = ++generation.current;
    setReady(false);
    setOtherDrafts(false);
    setSaving(false);
    setConflict(null);
    busy.current = false;
    history.current = { undo: [], redo: [], last: null };
    setFiles({});
    setStatus("Reading design…");
    async function load() {
      const raw = await read(manifest);
      if (raw === null)
        throw new Error(path + " is missing from this worktree.");
      const disk: Files = { [manifest]: raw };
      const current = await openDraftJournal(
        key,
        () => id !== generation.current,
      ).catch(() => undefined);
      if (id !== generation.current) {
        current?.release();
        return;
      }
      journal.current = current;
      let draft = current?.draft;
      // Upgrade the previous window-only draft after copying it durably.
      if (!draft) {
        try {
          const candidate = JSON.parse(sessionStorage.getItem(key) ?? "null");
          if (candidate?.files && candidate.base) {
            draft = candidate;
            if (current) {
              await current.write(candidate);
              sessionStorage.removeItem(key);
            }
          }
        } catch {
          /* Leave unreadable legacy drafts intact. */
        }
      }
      const parsed = parseCanvas(raw);
      // A previous save may already have published new artboards before its manifest.
      // Recover those sources even when the disk manifest does not reference them yet.
      const pendingBoards =
        typeof draft?.files[manifest] === "string"
          ? parseCanvas(draft.files[manifest]).artboards
          : [];
      const names = [
        ...new Set(
          [...parsed.artboards, ...pendingBoards]
            .map((b) => b.file)
            .filter(safeBoardFile),
        ),
      ];
      if (names.length > 64)
        throw new Error("This design exceeds the 64-artboard limit.");
      const failures: string[] = [];
      for (let i = 0; i < names.length; i += 8) {
        await Promise.all(
          names.slice(i, i + 8).map(async (file) => {
            try {
              const value = await read(file);
              if (value !== null) disk[file] = value;
            } catch {
              failures.push(file);
            }
          }),
        );
        if (id !== generation.current) return;
      }
      if (id !== generation.current) return;
      const restored = { ...disk };
      base.current = { ...disk };
      let restoredCount = 0;
      if (draft) {
        for (const [file, value] of Object.entries(draft.files)) {
          if (
            !(file === manifest || safeBoardFile(file)) ||
            typeof value !== "string" ||
            value === disk[file]
          )
            continue;
          restored[file] = value;
          base.current[file] =
            typeof draft.base[file] === "string" ? draft.base[file] : null;
          restoredCount++;
        }
      }
      if (!failures.length) {
        try {
          await recordRevision(key, disk);
          const history = await readRevisions(key);
          if (id === generation.current) setRevisions(history);
        } catch {
          /* The editor can still save to the worktree if history storage is unavailable. */
        }
      }
      if (id !== generation.current) return;
      working.current = restored;
      if (draft) persist();
      setFiles(restored);
      setReady(true);
      setStatus(
        failures.length
          ? "Could not read " + failures.join(", ")
          : restoredCount
            ? "Recovered unsaved edits"
            : current
              ? "Saved"
              : "Local draft storage unavailable.",
      );
    }
    void load().catch((e) => {
      if (generation.current === id)
        setStatus(String(e instanceof Error ? e.message : e));
    });
    return () => {
      generation.current++;
      journal.current?.release();
      journal.current = undefined;
    };
  }, [path, read, key, reloadVersion, persist]);

  function replace(next: Files) {
    working.current = next;
    setFiles(next);
    setChanged((n) => n + 1);
    setStatus(
      Object.keys(next).some((f) => next[f] !== base.current[f])
        ? "Unsaved edits"
        : "Saved",
    );
    persist();
  }
  function edit(updates: Files) {
    if (!ready) return;
    const next = recordDesignEdit(history.current, working.current, updates);
    if (!next) return;
    replace(next);
  }
  function travel(direction: "undo" | "redo") {
    const next = history.current[direction].pop();
    if (!next) return;
    history.current.last = null;
    history.current[direction === "undo" ? "redo" : "undo"].push(
      working.current,
    );
    replace(next);
  }

  // Leave a notification queued if a local edit or save interrupts the disk read.
  const needsRefresh = useCallback(async (interrupted: () => boolean) => {
    for (const [file, notification] of externalChanges) {
      if (interrupted()) return false;
      const disk = await read(file);
      if (interrupted()) return false;
      if (disk !== (base.current[file] ?? null)) return true;
      if (externalChanges.get(file) !== notification) return true;
      externalChanges.delete(file);
    }
    return false;
  }, [externalChanges, read]);

  const save = useCallback(async () => {
    if (
      !capable ||
      !cwd ||
      !backend?.designSave ||
      busy.current ||
      !ready ||
      conflict
    )
      return;
    busy.current = true;
    setSaving(true);
    const id = generation.current;
    const snapshot = working.current;
    // Create/update sources first. A manifest never points at a half-created board.
    const pending = Object.keys(snapshot)
      .filter((file) => snapshot[file] !== base.current[file])
      .sort((a, b) => Number(a === manifest) - Number(b === manifest));
    try {
      for (const file of pending) {
        const before = base.current[file] ?? null;
        const expected = before === null ? null : await sourceHash(before);
        try {
          await backend.designSave(
            location(file),
            cwd,
            expected,
            snapshot[file],
          );
        } catch (error) {
          if (id !== generation.current) return;
          const disk = await read(file);
          if (id !== generation.current) return;
          if (disk !== snapshot[file]) {
            if (disk !== before) setConflict({ file, disk });
            throw error;
          }
        }
        if (id !== generation.current) return;
        base.current[file] = snapshot[file];
        persist();
      }
      let historyAvailable = true;
      if (pending.length) {
        history.current.last = null;
        channel.current?.postMessage({ key, files: pending });
        // A reload reads the complete manifest and boards before recording history.
        // If typing continued during this save, finish those edits first.
        if (await needsRefresh(() => id !== generation.current)) {
          if (Object.keys(working.current).some(file => working.current[file] !== base.current[file])) {
            setStatus("Unsaved edits");
            setChanged(n => n + 1);
          } else {
            externalChanges.clear();
            setReady(false);
            reload(n => n + 1);
          }
          return;
        }
        if (id !== generation.current) return;
        try {
          await recordRevision(key, snapshot);
          const rows = await readRevisions(key);
          if (id === generation.current) setRevisions(rows);
        } catch {
          historyAvailable = false;
        }
        if (id !== generation.current) return;
      }
      const remaining = Object.keys(working.current).some(
        (file) => working.current[file] !== base.current[file],
      );
      setStatus(
        remaining
          ? "Unsaved edits"
          : historyAvailable
            ? "Saved"
            : "Saved to worktree. Device history unavailable.",
      );
      if (remaining) setChanged((n) => n + 1);
    } catch (error) {
      if (id === generation.current)
        setStatus(String(error instanceof Error ? error.message : error));
    } finally {
      if (id === generation.current) {
        busy.current = false;
        setSaving(false);
      }
    }
  }, [backend, capable, conflict, cwd, externalChanges, key, location, needsRefresh, persist, read, ready]);

  const dirty = Object.keys(files).some(
    (file) => base.current[file] !== files[file],
  );
  useEffect(() => {
    if (!dirty || conflict) return;
    const timer = setTimeout(() => void save(), 900);
    return () => clearTimeout(timer);
  }, [changed, conflict, dirty, save]);

  useEffect(() => {
    if (!ready || dirty || saving || !externalChanges.size) return;
    let cancelled = false;
    const timer = setTimeout(async () => {
      const snapshot = working.current;
      const interrupted = () => cancelled || busy.current || working.current !== snapshot;
      try {
        if (await needsRefresh(interrupted) && !interrupted()) {
          externalChanges.clear();
          setReady(false);
          reload(n => n + 1);
        }
      } catch {
        /* Keep the files queued until the host reconnects and the next refresh runs. */
      }
    }, 200);
    return () => {
      cancelled = true;
      clearTimeout(timer);
    };
  }, [dirty, externalChanges, needsRefresh, ready, refreshVersion, saving]);

  useEffect(() => {
    let closed = false;
    let off: (() => void) | undefined;
    const refresh = (names: string[]) => {
      if (closed || !names.length) return;
      names.forEach(file => externalChanges.set(file, Symbol()));
      requestRefresh(n => n + 1);
    };
    const checkDrafts = () => {
      void journal.current
        ?.hasOtherDrafts()
        .then((available) => {
          if (!closed) setOtherDrafts(available);
        })
        .catch(() => {});
    };
    const onFocus = () => {
      refresh(Object.keys(working.current));
      checkDrafts();
    };
    if (ready) checkDrafts();
    const bus = new BroadcastChannel("apex-design-saves");
    channel.current = bus;
    bus.onmessage = (event) => {
      if (event.data?.key === key && Array.isArray(event.data.files))
        refresh(
          event.data.files.filter(
            (f: unknown) =>
              typeof f === "string" && (f === manifest || safeBoardFile(f)),
          ),
        );
    };
    const subscription = backend?.onRoomEvent?.((_room, event) => {
      if (event.type === "changed") {
        const changed = event.change.path.replaceAll("\\", "/");
        const matches = Object.keys(working.current).filter(file => {
          const path = location(file).replaceAll("\\", "/");
          return changed === file || changed === path || changed.endsWith("/" + path);
        });
        if (matches.length) refresh(matches);
      }
    });
    void subscription
      ?.then((fn) => {
        if (closed) fn();
        else off = fn;
      })
      .catch(() => {});
    window.addEventListener("focus", onFocus);
    return () => {
      closed = true;
      off?.();
      window.removeEventListener("focus", onFocus);
      bus.close();
      if (channel.current === bus) channel.current = null;
    };
  }, [backend, externalChanges, key, location, ready]);

  async function resolve(keep: boolean) {
    if (!conflict || busy.current) return;
    const id = generation.current;
    const sources: Files = {};
    if (!keep && conflict.file === manifest && conflict.disk !== null) {
      const names = [
        ...new Set(
          parseCanvas(conflict.disk)
            .artboards.map((board) => board.file)
            .filter(safeBoardFile),
        ),
      ];
      if (names.length > 64) {
        setStatus("This design exceeds the 64-artboard limit.");
        return;
      }
      busy.current = true;
      setSaving(true);
      try {
        for (const file of names) {
          if (file in working.current) continue;
          const source = await read(file);
          if (id !== generation.current) return;
          if (source !== null) sources[file] = source;
        }
      } catch (error) {
        if (id === generation.current) setStatus(String(error));
        return;
      } finally {
        if (id === generation.current) {
          busy.current = false;
          setSaving(false);
        }
      }
    }
    if (id !== generation.current) return;
    const next = { ...working.current };
    for (const [file, source] of Object.entries(sources)) {
      if (file in next) continue;
      next[file] = source;
      base.current[file] = source;
    }
    base.current[conflict.file] = conflict.disk;
    if (!keep) {
      if (conflict.disk === null) delete next[conflict.file];
      else next[conflict.file] = conflict.disk;
    }
    history.current.last = null;
    setConflict(null);
    replace(next);
  }
  return {
    files,
    otherDrafts,
    revisions,
    reload: () => reload((n) => n + 1),
    ready,
    capable,
    status,
    saving,
    dirty,
    conflict,
    resolve,
    edit,
    travel,
    save,
    canUndo: !!history.current.undo.length,
    canRedo: !!history.current.redo.length,
  };
}

export function safeBoardFile(file: string) {
  return (
    /\.dc\.html$/i.test(file) &&
    file
      .split(/[\\/]/)
      .every(
        (part) =>
          part.length > 0 &&
          !part.startsWith(".") &&
          !/[:\x00-\x1f]/.test(part) &&
          !/[ .]$/.test(part),
      )
  );
}
