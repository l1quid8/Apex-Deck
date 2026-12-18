import { useLayoutEffect, useRef, useState } from "react";
import type { CSSProperties, ReactNode } from "react";
import type { ReplySteps, StepStatus, TodoItem, TurnTimelineEntry, WorkStep } from "./types.ts";
import { liveWindowTimelineIndex, stepTree, stepsCountLabel } from "./workSteps.ts";
import type { StepNode, TurnSteps } from "./workSteps.ts";

/** How many top-level rows a folded list shows in the window. */
export const MAX_STEPS_SHOWN = 4;

/** The note Rust's cut_output puts where it removed the middle of an output. */
const CUT_NOTE = / lines cut …/;

const STATUS_WORDS: Record<StepStatus, string> = { running: "Working", done: "Done", failed: "Failed", stopped: "Stopped" };
const TODO_MARKS: Record<TodoItem["status"], string> = { completed: "✔", in_progress: "▸", pending: "□", cancelled: "⊘", failed: "✕" };

function isNodeOpen(node: StepNode, open: Record<string, boolean>): boolean {
  if (open[node.step.key] === true) return true;
  return node.children.some((child) => isNodeOpen(child, open));
}

/** "0.4s", "12s", "1m 05s". */
export function formatDuration(ms: number): string {
  if (ms < 9_950) return `${(ms / 1000).toFixed(1).replace(/\.0$/, "")}s`;
  const secs = Math.round(ms / 1000);
  if (secs < 60) return `${secs}s`;
  return `${Math.floor(secs / 60)}m ${String(secs % 60).padStart(2, "0")}s`;
}

interface Props {
  turn: TurnSteps;
  live: boolean;
  /** Grow to maxShown rows on desktop, then glide older steps up as new steps arrive. */
  liveWindow?: boolean;
  /** Desktop companion is visible below, so replace the active-row spinner with a quiet dot. */
  companion?: boolean;
  /** Start with every row shown. Defaults to folded while live. */
  initiallyOpen?: boolean;
  /** Top-level rows a folded list shows; the phone passes more. */
  maxShown?: number;
  /** Render a timeline text segment (for example, as Markdown). */
  renderText?: (text: string) => ReactNode;
}

/** A bot's steps for one reply: a to-do list, then the latest rows, each opening to its command and output. */
export function WorkSteps({ turn, live, liveWindow = false, companion = false, initiallyOpen, maxShown = MAX_STEPS_SHOWN, renderText }: Props) {
  const [expanded, setExpanded] = useState<boolean>(initiallyOpen ?? !live);
  const [open, setOpen] = useState<Record<string, boolean>>({});
  const windowListRef = useRef<HTMLUListElement | null>(null);
  const prevRowTopsRef = useRef<Map<string, number>>(new Map());
  const seenRowKeysRef = useRef<Set<string>>(new Set());
  const glideAnimationsRef = useRef<Animation[]>([]);
  const toggle = (key: string) => setOpen((o) => ({ ...o, [key]: !o[key] }));
  const nodes = stepTree(turn.steps);
  const nodeByKey = new Map(nodes.map((node) => [node.step.key, node]));
  const hidden = expanded ? 0 : Math.max(0, nodes.length - maxShown);
  const shown = nodes.slice(hidden);
  const referenced = new Set(turn.timeline?.flatMap((entry) => entry.kind === "activity" ? entry.keys : []) ?? []);
  const unreferenced = nodes.filter((node) => !referenced.has(node.step.key));

  const useLiveWindow = live && liveWindow;
  const liveActivityIndex = useLiveWindow && turn.timeline ? liveWindowTimelineIndex(turn, nodes) : -1;
  const windowNodes: StepNode[] = !useLiveWindow
    ? []
    : turn.timeline
      ? (liveActivityIndex >= 0 && turn.timeline[liveActivityIndex]?.kind === "activity"
          ? turn.timeline[liveActivityIndex].keys.map((key) => nodeByKey.get(key)).filter((node): node is StepNode => !!node)
          : [])
      : nodes;
  const windowRows = Number.isFinite(maxShown) ? maxShown : MAX_STEPS_SHOWN;
  const windowVisibleNodes = expanded ? windowNodes : windowNodes.slice(-windowRows);
  const windowInspecting = expanded || windowVisibleNodes.some((node) => isNodeOpen(node, open));
  const windowClipped = !windowInspecting && windowNodes.length > windowRows;
  const windowSignature = windowVisibleNodes.map((node) => node.step.key).join("\0");
  const enteringKeys = new Set<string>();
  if (useLiveWindow && seenRowKeysRef.current.size > 0) {
    for (const node of windowVisibleNodes) {
      if (!seenRowKeysRef.current.has(node.step.key)) enteringKeys.add(node.step.key);
    }
  }

  useLayoutEffect(() => {
    for (const animation of glideAnimationsRef.current) animation.cancel();
    glideAnimationsRef.current = [];
    const list = windowListRef.current;
    if (!useLiveWindow || !list || typeof list.children === "undefined") {
      prevRowTopsRef.current.clear();
      return;
    }
    const children = Array.from(list.children) as HTMLElement[];
    const nextTops = new Map<string, number>();
    for (const el of children) {
      const key = el.dataset?.stepKey;
      if (!key) continue;
      // Use layout offsetTop rather than getBoundingClientRect so CSS enter/glide transforms never skew dy.
      const top = el.offsetParent === list ? el.offsetTop : el.offsetTop - list.offsetTop;
      nextTops.set(key, top);
      seenRowKeysRef.current.add(key);
    }
    if (windowInspecting) {
      prevRowTopsRef.current.clear();
      return;
    }
    const reduceMotion = typeof window !== "undefined" && typeof window.matchMedia === "function"
      && window.matchMedia("(prefers-reduced-motion: reduce)").matches;
    const pageHidden = typeof document !== "undefined" && document.hidden === true;
    const prevTops = prevRowTopsRef.current;
    if (!reduceMotion && !pageHidden && prevTops.size > 0) {
      const started: Animation[] = [];
      for (const el of children) {
        const key = el.dataset?.stepKey;
        if (!key || typeof el.animate !== "function") continue;
        const before = prevTops.get(key);
        const after = nextTops.get(key);
        if (before === undefined || after === undefined) continue;
        const dy = before - after;
        if (Math.abs(dy) > 0.5) {
          started.push(el.animate(
            [{ transform: `translateY(${dy}px)` }, { transform: "translateY(0)" }],
            { duration: 340, easing: "cubic-bezier(0.22, 0.61, 0.36, 1)" },
          ));
        }
      }
      glideAnimationsRef.current = started;
    }
    prevRowTopsRef.current = nextTops;
    return () => {
      for (const animation of glideAnimationsRef.current) animation.cancel();
      glideAnimationsRef.current = [];
    };
  }, [useLiveWindow, windowSignature, windowInspecting]);

  const renderDetails = (step: WorkStep) => {
    const cut = step.output_cut === true || (step.output !== null && CUT_NOTE.test(step.output));
    const meta = [
      step.exit_code !== null ? `Exit code ${step.exit_code}` : null,
      step.duration_ms !== null ? formatDuration(step.duration_ms) : null,
    ].filter(Boolean).join(" · ");
    return (
      <div className="work-steps-detail">
        {step.detail && <pre className="work-steps-command">{step.detail}</pre>}
        {step.output && <pre className="work-steps-output" tabIndex={0}>{step.output}</pre>}
        {meta && <div className="work-steps-meta">{meta}</div>}
        {cut && <div className="work-steps-meta">Output was cut to fit</div>}
      </div>
    );
  };

  const renderStep = (step: WorkStep, opts?: { liveWindowItem?: boolean; enter?: boolean }) => {
    const isOpen = open[step.key] === true;
    const itemClass = `work-steps-item${opts?.enter ? " work-steps-item-enter" : ""}`;
    return (
      <li key={step.key} className={itemClass} data-step-key={step.key}>
        <button type="button" className={`work-steps-step work-steps-${step.status}`} data-kind={step.kind} aria-expanded={isOpen} onClick={() => toggle(step.key)}>
          <span className="work-steps-label">{step.label}</span>
          {step.folder && <span className="work-steps-folder">in {step.folder}</span>}
          {step.status === "running" && <span className="work-steps-spinner" role="img" aria-label="Working" />}
          {opts?.liveWindowItem && step.status === "done" && <span className="work-steps-done-mark" aria-hidden="true">✓</span>}
          {step.status === "failed" && <span className="work-steps-fail-mark">✕{step.exit_code !== null ? ` ${step.exit_code}` : ""}</span>}
          {step.status === "stopped" && <span className="work-steps-stop-mark">Stopped</span>}
        </button>
        {isOpen && renderDetails(step)}
      </li>
    );
  };

  const renderNode = (node: StepNode, opts?: { liveWindowItem?: boolean; enter?: boolean }) => {
    if (node.step.kind !== "helper") return renderStep(node.step, opts);
    const { step, children } = node;
    const isOpen = open[step.key] === true;
    const latest = step.status === "running" ? children[children.length - 1]?.step.label : undefined;
    return (
      <li key={step.key} className={`work-steps-helper work-steps-${step.status}${opts?.enter ? " work-steps-item-enter" : ""}`} data-step-key={step.key}>
        <button type="button" className="work-steps-helper-head" aria-expanded={isOpen} onClick={() => toggle(step.key)}>
          <span className="work-steps-helper-title">{step.label}</span>
          <span className="work-steps-helper-state">
            {step.status === "running" && <span className="work-steps-spinner" aria-hidden="true" />}
            {STATUS_WORDS[step.status]}{children.length > 0 && ` · ${stepsCountLabel(children.length)}`}
          </span>
          {latest && <span className="work-steps-helper-latest">{latest}</span>}
        </button>
        {isOpen && (step.detail || step.output || step.exit_code !== null || step.duration_ms !== null) && renderDetails(step)}
        {isOpen && children.length > 0 && <ul className="work-steps-list">{children.map((child) => renderNode(child))}</ul>}
      </li>
    );
  };

  const stepHeadline = (node: StepNode): string => {
    if (node.step.kind === "helper") {
      const runningChild = [...node.children].reverse().find((child) => child.step.status === "running");
      if (runningChild?.step.label) return `${node.step.label}: ${runningChild.step.label}`;
    }
    return node.step.label;
  };

  const activitySummary = (nodesForActivity: StepNode[]): { label: string; running: boolean } => {
    const steps = nodesForActivity.map((node) => node.step);
    if (!steps.length) return { label: "Activity", running: false };
    const failed = steps.filter((step) => step.status === "failed").length;
    const stopped = steps.filter((step) => step.status === "stopped").length;
    const runningNodes = nodesForActivity.filter((node) => node.step.status === "running");

    // While anything in this group is actively working, show what it is doing right now in plain English.
    if (runningNodes.length > 0) {
      const current = stepHeadline(runningNodes[runningNodes.length - 1]);
      const extra = steps.length > 1 ? ` · ${stepsCountLabel(steps.length)}` : "";
      const tail = `${extra}${failed ? ` · ${failed} failed` : ""} · working`;
      return { label: `${current}${tail}`, running: true };
    }

    // Completed activity group: keep summaries concise without repeating every row name or saying "ran N commands".
    const hasCommand = steps.some((step) => step.kind === "command");
    if (live || hasCommand) {
      if (steps.length === 1) {
        const only = stepHeadline(nodesForActivity[0]);
        const suffix = failed ? " · failed" : stopped ? " · stopped" : "";
        return { label: `${only}${suffix}`, running: false };
      }
      if (hasCommand) {
        if (failed || stopped) {
          const suffix = `${failed ? ` · ${failed} failed` : ""}${stopped ? ` · ${stopped} stopped` : ""}`;
          return { label: `${stepsCountLabel(steps.length)}${suffix}`, running: false };
        }
        return { label: `${stepsCountLabel(steps.length)} done`, running: false };
      }
    }

    const groups: { kind: string; count: number; failed: number }[] = [];
    for (const step of steps) {
      const group = groups.find((item) => item.kind === step.kind);
      if (group) { group.count++; if (step.status === "failed") group.failed++; }
      else groups.push({ kind: step.kind, count: 1, failed: step.status === "failed" ? 1 : 0 });
    }
    const names: Record<string, [string, string, string]> = {
      read: ["Read", "file", "files"], command: ["Completed", "task", "tasks"], search: ["Searched", "query", "queries"],
      list: ["Listed", "item", "items"], edit: ["Edited", "file", "files"], web: ["Browsed", "page", "pages"],
      tool: ["Used", "tool", "tools"], thinking: ["Thought through", "step", "steps"], other: ["Performed", "action", "actions"], helper: ["Delegated", "task", "tasks"],
    };
    const summary = groups.map((group) => {
      const [verb, one, many] = names[group.kind] ?? [group.kind, "item", "items"];
      return `${verb} ${group.count} ${group.count === 1 ? one : many}${group.failed ? ` · ${group.failed} failed` : ""}`;
    }).join(", ");
    return { label: `${summary}${stopped ? ` · ${stopped} stopped` : ""}`, running: false };
  };

  const renderLiveWindow = (key: string) => {
    const doneCount = windowNodes.filter((node) => node.step.status === "done").length;
    const failedCount = windowNodes.filter((node) => node.step.status === "failed").length;
    const stoppedCount = windowNodes.filter((node) => node.step.status === "stopped").length;
    const counts = [
      doneCount > 0 ? `${doneCount} done` : null,
      failedCount > 0 ? `${failedCount} failed` : null,
      stoppedCount > 0 ? `${stoppedCount} stopped` : null,
    ].filter(Boolean).join(" · ");
    return (
      <div className="work-steps-activity work-steps-activity-live" key={key}>
        <div className="work-steps-activity-head">
          <span>Activity</span>
          {counts && <span className="work-steps-done-count">{counts}</span>}
          {windowNodes.length > windowRows && (
            <button type="button" className="work-steps-window-toggle" onClick={() => setExpanded((value) => !value)}>
              {expanded ? "Show recent" : "Show all"}
            </button>
          )}
        </div>
        <ul
          ref={windowListRef}
          className={`work-steps-list work-steps-window${windowClipped ? " work-steps-window-clipped" : ""}${windowInspecting ? " work-steps-window-inspecting" : ""}`}
          style={{ "--work-steps-window-rows": windowRows } as CSSProperties}
          aria-label="Live activity"
          data-companion={companion ? "true" : undefined}
        >
          {windowVisibleNodes.map((node) => renderNode(node, { liveWindowItem: true, enter: enteringKeys.has(node.step.key) }))}
        </ul>
      </div>
    );
  };

  const todoList = turn.todo.length > 0 ? (
    <ul className="work-steps-todo" aria-label="To-do">
      {turn.todo.map((item, i) => (
        <li key={i} className={`work-steps-todo-item work-steps-todo-${item.status}`} aria-current={item.status === "in_progress" ? "step" : undefined}>
          <span className="work-steps-todo-mark" aria-hidden="true">{TODO_MARKS[item.status]}</span>
          {item.text}{item.status === "failed" && <span className="work-steps-todo-failed-label"> (failed)</span>}
        </li>
      ))}
    </ul>
  ) : null;

  const renderTimelineEntry = (entry: TurnTimelineEntry, index: number) => {
    if (entry.kind === "text") return <div className="work-steps-timeline-text" key={`text-${index}`}>{renderText ? renderText(entry.text) : entry.text}</div>;
    if (useLiveWindow && index === liveActivityIndex) {
      return windowNodes.length > 0 ? renderLiveWindow(`activity-${index}`) : null;
    }
    const nodesForActivity = entry.keys.map((key) => nodeByKey.get(key)).filter((node): node is StepNode => !!node);
    if (!nodesForActivity.length) return null;
    const { label, running } = activitySummary(nodesForActivity);
    return (
      <details className={`work-steps-activity${running ? " work-steps-activity-live" : ""}`} key={`activity-${index}`}>
        <summary aria-label={label}>
          <span aria-hidden="true">{label}</span>
          {running && <span className="work-steps-spinner" aria-hidden="true" />}
        </summary>
        <ul className="work-steps-list">{nodesForActivity.map((node) => renderNode(node))}</ul>
      </details>
    );
  };

  // On desktop live turns, keep the checklist right above the activity window.
  const placeTodoAboveLiveWindow = useLiveWindow && Boolean(turn.timeline) && liveActivityIndex >= 0 && todoList !== null;

  return (
    <div className="work-steps">
      {turn.outcome && <div className={`work-steps-outcome work-steps-outcome-${turn.outcome}`}>{turn.outcome === "passed" ? "No reply" : turn.outcome === "failed" ? "Failed" : "Stopped"}</div>}
      {turn.timeline_cut && <div className="work-steps-note">Earlier progress was omitted to keep this record small.</div>}
      {turn.timeline ? (
        <div className="work-steps-timeline" aria-label="Reply progress">
          {placeTodoAboveLiveWindow ? (
            <>
              {turn.timeline.slice(0, liveActivityIndex).map((entry, index) => renderTimelineEntry(entry, index))}
              {todoList}
              {turn.timeline.slice(liveActivityIndex).map((entry, offset) => renderTimelineEntry(entry, liveActivityIndex + offset))}
            </>
          ) : turn.timeline.map(renderTimelineEntry)}
          {unreferenced.length > 0 && (() => {
            const extraLabel = `Additional activity · ${stepsCountLabel(unreferenced.length)}`;
            return <details className="work-steps-activity"><summary aria-label={extraLabel}><span aria-hidden="true">{extraLabel}</span></summary><ul className="work-steps-list">{unreferenced.map((node) => renderNode(node))}</ul></details>;
          })()}
        </div>
      ) : null}
      {!placeTodoAboveLiveWindow && todoList}
      {!turn.timeline && useLiveWindow && windowNodes.length > 0 && renderLiveWindow("live-window")}
      {!turn.timeline && !useLiveWindow && hidden > 0 && (
        <button type="button" className="work-steps-more" onClick={() => setExpanded(true)}>
          {hidden === 1 ? "1 earlier step" : `${hidden} earlier steps`}
        </button>
      )}
      {!turn.timeline && !useLiveWindow && expanded && nodes.length > maxShown && (
        <button type="button" className="work-steps-more" onClick={() => setExpanded(false)}>Show fewer</button>
      )}
      {!turn.timeline && !useLiveWindow && shown.length > 0 && <ul className="work-steps-list" aria-label="Steps so far">{shown.map((node) => renderNode(node))}</ul>}
    </div>
  );
}

interface SavedProps {
  /** Step count from the index, helpers' steps included. */
  count: number;
  /** Steps this pane already loaded for the reply. */
  cached?: ReplySteps | null;
  /** Fetch the reply's saved steps; null or a rejection means they can't be shown. */
  load: () => Promise<ReplySteps | null>;
  unavailableText?: string;
  renderText?: (text: string) => ReactNode;
  renderFinalText?: (text: string) => ReactNode;
  /** Final message text, shown immediately and deduplicated from a loaded ordered timeline. */
  finalText?: string;
  todoCount?: number;
  todoCompleted?: number;
  /** Replaces the step count, e.g. with the actions the reply took. */
  label?: string;
}

type Saved = { open: boolean; status: "idle" | "loading" | "ready" | "failed"; reply: ReplySteps | null };

/** The quiet "83 steps" line under a finished reply; opens that reply's saved steps. */
export function SavedSteps({ label: named, count, cached, load, unavailableText = "Steps aren't available for this reply.", renderText, renderFinalText, finalText, todoCount, todoCompleted }: SavedProps) {
  const [saved, setSaved] = useState<Saved>(() => ({ open: false, status: cached ? "ready" : "idle", reply: cached ?? null }));
  const click = () => {
    if (saved.open) { setSaved((s) => ({ ...s, open: false })); return; }
    if (saved.status === "ready") { setSaved((s) => ({ ...s, open: true })); return; }
    if (saved.status === "loading") return;
    setSaved((s) => ({ ...s, open: true, status: "loading" }));
    load().then(
      (reply) => setSaved((s) => ({ ...s, status: reply ? "ready" : "failed", reply })),
      () => setSaved((s) => ({ ...s, status: "failed", reply: null })),
    );
  };
  const reply = saved.open && saved.status === "ready" ? saved.reply : null;
  const textEntries = reply?.timeline?.filter((entry): entry is Extract<TurnTimelineEntry, { kind: "text" }> => entry.kind === "text") ?? [];
  const timelineText = textEntries.map((entry) => entry.text).join("");
  let timelineForDisplay = reply?.timeline;
  let displayFinal = finalText;
  if (timelineForDisplay && finalText !== undefined) {
    if (textEntries.length && textEntries[textEntries.length - 1].text === finalText) {
      let skipped = false;
      timelineForDisplay = timelineForDisplay.filter((entry) => {
        if (!skipped && entry.kind === "text" && entry.text === finalText) { skipped = true; return false; }
        return true;
      });
    } else if (timelineText === finalText && textEntries.length && !renderFinalText) {
      let lastTextIndex = -1;
      timelineForDisplay.forEach((entry, index) => { if (entry.kind === "text") lastTextIndex = index; });
      displayFinal = textEntries[textEntries.length - 1].text;
      timelineForDisplay = timelineForDisplay.filter((_, index) => index !== lastTextIndex);
    } else {
      // Keep rich final replies intact when timeline chunks split a card.
      // Also keep the complete final answer for mismatched timeline snapshots.
      timelineForDisplay = timelineForDisplay.filter((entry) => entry.kind !== "text");
    }
  }
  const label = named ? named : todoCount !== undefined && todoCount > 0
    ? `${todoCompleted ?? 0} of ${todoCount} steps completed`
    : stepsCountLabel(count);
  return (
    <div className="work-steps-saved">
      {finalText !== undefined && <div className="work-steps-saved-final">{(renderFinalText ?? renderText)?.(displayFinal ?? finalText) ?? displayFinal}</div>}
      <button type="button" className="work-steps-toggle" aria-expanded={saved.open} onClick={click}>{label}</button>
      {saved.open && saved.status === "loading" && <p className="work-steps-note">Loading steps…</p>}
      {saved.open && saved.status === "failed" && <p className="work-steps-note">{unavailableText}</p>}
      {reply && (reply.todo.length > 0 || reply.steps.length > 0 || reply.timeline?.length) && <WorkSteps turn={{ steps: reply.steps, todo: reply.todo, structured: true, ...(timelineForDisplay ? { timeline: timelineForDisplay } : {}), ...(reply.timeline_cut ? { timeline_cut: true } : {}), ...(reply.outcome ? { outcome: reply.outcome } : {}) }} live={false} initiallyOpen maxShown={Infinity} renderText={renderText} />}
      {reply && reply.dropped > 0 && <p className="work-steps-note">{reply.dropped} more steps weren't kept</p>}
    </div>
  );
}

/** A turn that ended without a final reply keeps its actual progress available. */
export function InterruptedSteps({ turn, name, renderText }: { turn: TurnSteps; name: string; renderText?: (text: string) => ReactNode }) {
  if (!turn.outcome || (!turn.todo.length && !turn.steps.length && !turn.timeline?.length)) return null;
  const completed = turn.todo.filter(item => item.status === 'completed').length;
  const status = turn.outcome === 'failed' ? 'Failed' : turn.outcome === 'passed' ? 'No reply' : 'Stopped';
  const label = `${name} · ${status}${turn.todo.length ? ` · ${completed} of ${turn.todo.length} steps completed` : ''}`;
  return <details className="work-steps-interrupted"><summary aria-label={label}><span aria-hidden="true">{label}</span></summary><WorkSteps turn={turn} live={false} renderText={renderText} /></details>;
}
