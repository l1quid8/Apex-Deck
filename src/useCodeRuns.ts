// Running a code block from a bot's reply, for the life of a chat pane.
//
// Each click starts one short-lived run: its own process, its own id, its own
// box. A host without the code runner gets a hidden PTY instead. The id carries the thread, the block and a counter, so a late chunk
// from a run you replaced can never land in the box that replaced it. The
// rules live in a plain reducer so they can be tested without React; the hook
// only adds the PTY calls and the one event subscription.

import { useCallback, useEffect, useMemo, useReducer, useRef } from "react";
import type { Backend } from "./backend";
import { EMPTY_OUTPUT, appendOutput, shellLine, type RunOutput } from "./codeRun.ts";
import { endProgram, programStarting } from "./terminalEnd.ts";

/** The size of the hidden shell. Wide enough not to wrap `ls` output. */
export const RUN_PTY_COLS = 120;
export const RUN_PTY_ROWS = 24;

export type CodeRunState = "running" | "exited" | "error";

export interface CodeRun {
  ptyId: string;
  command: string;
  out: RunOutput;
  state: CodeRunState;
  code: number | null;
  error?: string;
}

/** Keyed `${messageSeq}:${blockIndex}`. */
export type CodeRuns = Record<string, CodeRun>;

export const NO_RUNS: CodeRuns = {};

/** The PTY id of one click: `run:<scope>:<key>:<n>`. Never reused. */
export function runPtyId(scope: string, key: string, n: number): string {
  return `run:${scope}:${key}:${n}`;
}

export type CodeRunsAction =
  | { type: "start"; key: string; ptyId: string; command: string; direct?: boolean }
  | { type: "output"; ptyId: string; chunk: string }
  | { type: "exit"; ptyId: string; code: number | null }
  | { type: "fail"; ptyId: string; message: string }
  | { type: "dismiss"; key: string }
  | { type: "clear" };

/** The block a PTY belongs to, or null when it belongs to no run of ours. */
function keyOfPty(runs: CodeRuns, ptyId: string): string | null {
  for (const key of Object.keys(runs)) if (runs[key].ptyId === ptyId) return key;
  return null;
}

export function codeRunsReducer(runs: CodeRuns, action: CodeRunsAction): CodeRuns {
  switch (action.type) {
    case "start":
      // A new run replaces the block's old box, whatever state it was in.
      return {
        ...runs,
        [action.key]: {
          ptyId: action.ptyId,
          command: action.command,
          // The runner sends only the command's output: there is no marker to wait for.
          out: action.direct ? { ...EMPTY_OUTPUT, started: true } : EMPTY_OUTPUT,
          state: "running",
          code: null,
        },
      };
    case "output": {
      const key = keyOfPty(runs, action.ptyId);
      if (key === null) return runs;
      const current = runs[key];
      // A shell that failed to start never wrote anything; its box says why.
      if (current.state === "error") return runs;
      const out = appendOutput(current.out, action.chunk);
      if (out.output === current.out.output && out.started === current.out.started
        && out.truncated === current.out.truncated && out.carry === current.out.carry) return runs;
      return { ...runs, [key]: { ...current, out } };
    }
    case "exit": {
      const key = keyOfPty(runs, action.ptyId);
      if (key === null) return runs;
      const current = runs[key];
      // Only the first exit counts, and an exit code is the shell's own word.
      if (current.state !== "running") return runs;
      return { ...runs, [key]: { ...current, state: "exited", code: action.code } };
    }
    case "fail": {
      const key = keyOfPty(runs, action.ptyId);
      if (key === null) return runs;
      const current = runs[key];
      if (current.state !== "running") return runs;
      return { ...runs, [key]: { ...current, state: "error", code: null, error: action.message } };
    }
    case "dismiss": {
      if (!(action.key in runs)) return runs;
      const next = { ...runs };
      delete next[action.key];
      return next;
    }
    case "clear":
      return Object.keys(runs).length === 0 ? runs : {};
    default:
      return runs;
  }
}

function messageOf(error: unknown): string {
  const text = error instanceof Error ? error.message : String(error);
  return text.trim() || "The shell could not be started.";
}

/** A PTY that is already gone ended on its own; `/no terminal with id/` is the daemon's word for it. */
function alreadyGone(error: unknown): boolean {
  return /no terminal with id/i.test(messageOf(error));
}

export interface CodeRunControls {
  runs: CodeRuns;
  /**
   * Start `command` in the thread's workspace. A finished run for this block is
   * replaced. `cwd` may be `""` when the thread has no folder; the shell then
   * starts in the daemon's default instead of failing on an empty path.
   */
  run(key: string, command: string, cwd: string): void;
  /** Kill the shell of a run that is still going. */
  stop(key: string): void;
  /** Kill it if it is still going, and take its box away. */
  dismiss(key: string): void;
}

/**
 * `scope` is the thread id. When it changes, or when the pane unmounts, the
 * runs that are still going are killed: a shell nobody can see is a leak.
 */
export function useCodeRuns(backend: Backend, scope: string): CodeRunControls {
  const [runs, dispatch] = useReducer(codeRunsReducer, NO_RUNS);
  const latest = useRef(runs);
  latest.current = runs;
  const counter = useRef(0);
  const scopeNow = useRef(scope);
  scopeNow.current = scope;
  /** Runs of the code runner, and of those the ones still being started. */
  const direct = useRef(new Set<string>());
  const starting = useRef(new Set<string>());
  /** Ended while still starting: the order may have arrived first, so it is sent again. */
  const unwanted = useRef(new Set<string>());

  /** End a run for good, or once its machine is connected again. */
  const end = useCallback((id: string) => {
    if (!direct.current.has(id)) { endProgram(backend, id); return; }
    if (starting.current.has(id)) unwanted.current.add(id);
    endProgram(backend, id, () => backend.codeRunStop!(id));
  }, [backend]);

  // One subscription per backend, not one per run. Events for ids we never
  // started are ignored by the reducer, so the terminal panes' own PTYs and
  // the phone's are none of our business.
  useEffect(() => {
    let live = true;
    const offs: (() => void)[] = [];
    const keep = (off: () => void) => { if (live) offs.push(off); else off(); };
    void (async () => {
      try { keep(await backend.onPtyData((id, data) => dispatch({ type: "output", ptyId: id, chunk: data }))); }
      catch { /* no event stream: the box still gets the exit code, just no output */ }
      try { keep(await backend.onPtyExit((id, code) => dispatch({ type: "exit", ptyId: id, code }))); }
      catch { /* same */ }
      try { if (backend.onCodeRunOutput) keep(await backend.onCodeRunOutput((id, data) => dispatch({ type: "output", ptyId: id, chunk: data }))); }
      catch { /* same */ }
      try { if (backend.onCodeRunExit) keep(await backend.onCodeRunExit((id, code) => dispatch({ type: "exit", ptyId: id, code }))); }
      catch { /* same */ }
    })();
    return () => { live = false; for (const off of offs) off(); offs.length = 0; };
  }, [backend]);

  // A thread switch or a pane going away kills what is still running.
  useEffect(() => () => {
    for (const current of Object.values(latest.current)) {
      if (current.state === "running") end(current.ptyId);
    }
    dispatch({ type: "clear" });
  }, [backend, scope, end]);

  const run = useCallback((key: string, command: string, cwd: string) => {
    const previous = latest.current[key];
    // Running the block again while it is still going starts over, and the
    // shell it replaces is killed rather than left behind.
    if (previous?.state === "running") end(previous.ptyId);
    counter.current += 1;
    const ptyId = runPtyId(scopeNow.current, key, counter.current);
    const runner = !backend.demo && backend.supports?.("code_run_v1") === true;
    if (runner) direct.current.add(ptyId);
    else direct.current.delete(ptyId);
    unwanted.current.delete(ptyId);
    dispatch({ type: "start", key, ptyId, command, direct: runner });
    // The browser preview has no shell behind it; say so instead of pretending.
    if (backend.demo) {
      dispatch({ type: "fail", ptyId, message: "Running a code block needs the desktop app." });
      return;
    }
    void (async () => {
      try {
        // "" is a thread with no folder, not a directory: leave it unset so the
        // daemon picks the default, the same as TerminalPane does.
        const older = programStarting(backend, ptyId);
        if (older && !await older) return;
        if (runner) {
          starting.current.add(ptyId);
          try {
            await backend.codeRunStart!({ id: ptyId, command, cwd: cwd || undefined });
          } finally {
            starting.current.delete(ptyId);
          }
          if (unwanted.current.delete(ptyId)) end(ptyId);
          return;
        }
        await backend.ptySpawn({ id: ptyId, cwd: cwd || undefined, cols: RUN_PTY_COLS, rows: RUN_PTY_ROWS });
        // One line: print a hidden marker, run the command from base64, exit
        // with its code. Everything before the marker is rc noise.
        await backend.ptyWrite(ptyId, shellLine(command));
      } catch (error) {
        dispatch({ type: "fail", ptyId, message: messageOf(error) });
        // Its shell may have started before the connection dropped.
        end(ptyId);
      }
    })();
  }, [backend, end]);

  const stop = useCallback((key: string) => {
    const current = latest.current[key];
    if (!current || current.state !== "running") return;
    if (direct.current.has(current.ptyId)) {
      // Not there yet: it is stopped as soon as it has started.
      if (starting.current.has(current.ptyId)) { unwanted.current.add(current.ptyId); return; }
      backend.codeRunStop!(current.ptyId).then((running) => {
        if (!running) dispatch({ type: "exit", ptyId: current.ptyId, code: null });
      }, () => { /* still running as far as we know; Stop can be pressed again */ });
      return;
    }
    // The shell exits on its own and reports the code; killing it is the request.
    backend.ptyKill(current.ptyId).catch((error) => {
      if (alreadyGone(error)) dispatch({ type: "exit", ptyId: current.ptyId, code: null });
    });
  }, [backend]);

  const dismiss = useCallback((key: string) => {
    const current = latest.current[key];
    if (current?.state === "running") end(current.ptyId);
    dispatch({ type: "dismiss", key });
  }, [end]);

  return useMemo(() => ({ runs, run, stop, dismiss }), [runs, run, stop, dismiss]);
}
