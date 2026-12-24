import type { ReactNode } from "react";
import type { PullState, ThreadPull } from "./pullRequest";
import "./pullMark.css";

// Lucide's shapes, one per state as on GitHub, so the state never rests on colour alone.
const SHAPES: Record<PullState, ReactNode> = {
  open: <><circle cx="5" cy="6" r="3" /><path d="M5 9v12" /><circle cx="19" cy="18" r="3" /><path d="m15 9-3-3 3-3" /><path d="M12 6h5a2 2 0 0 1 2 2v7" /></>,
  draft: <><circle cx="18" cy="18" r="3" /><circle cx="6" cy="6" r="3" /><path d="M18 6V5" /><path d="M18 11v-1" /><path d="M6 9v12" /></>,
  merged: <><circle cx="18" cy="18" r="3" /><circle cx="6" cy="6" r="3" /><path d="M6 21V9a9 9 0 0 0 9 9" /></>,
  closed: <><circle cx="6" cy="6" r="3" /><path d="M6 9v12" /><path d="m21 3-6 6" /><path d="m21 9-6-6" /><path d="M18 11.5V15" /><circle cx="18" cy="18" r="3" /></>,
};

/** A pull request's icon in GitHub's colour for its state, and its number. The same on every platform. */
export function PullMark({ pull }: { pull: ThreadPull }) {
  return (
    <span className={`pull-mark ${pull.state ?? "unknown"}`} aria-hidden="true">
      <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.2" strokeLinecap="round" strokeLinejoin="round">{SHAPES[pull.state ?? "open"]}</svg>
      #{pull.number}
    </span>
  );
}
