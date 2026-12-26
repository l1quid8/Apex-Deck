/**
 * What the words beside the particle do. The particle itself stays the same one
 * for the whole turn.
 * - `full`: thinking, working, running tools in the live window, or between steps.
 *   Rotating phrases.
 * - `gentle`: writing, planning, curating, or a named tool outside the live window.
 *   The real status.
 * - `waiting`: waiting on an answer or approval. The real status, with a slow pulse.
 */
export type CompanionMode = "full" | "gentle" | "waiting";

export interface CompanionStateInput {
  /** A turn is still running for this bot. */
  running: boolean;
  /** The turn is stalled and showing a quiet warning. */
  quiet: boolean;
  /** An approval or question is waiting on the person. */
  asking: boolean;
  /** The agent is curating context. */
  curating: boolean;
  /** Plan mode is active. */
  planning: boolean;
  /** The turn is streaming its written reply. */
  writing: boolean;
  /** A specific tool status is shown outside the desktop live activity window. */
  toolOutsideWindow: boolean;
}

export interface CompanionStatusLabels {
  quiet: string | null;
  curatingText: string;
  toolText: string | null;
  phaseText: string;
}

/**
 * Determine which mode the working line shows for a live turn.
 *
 * Precedence:
 * 1. Completed / stopped / failed / historical: null (three dots)
 * 2. Quiet / stalled: null (three dots beside the warning)
 * 3. Waiting for input/approval: "waiting" (pulses slowly, "Waiting for you")
 * 4. Curating / Writing / Planning / tool outside live window: "gentle"
 * 5. Thinking / working / live activity window / between steps: "full"
 */
export function companionModeFor(input: CompanionStateInput): CompanionMode | null {
  if (!input.running) return null;
  if (input.quiet) return null;
  if (input.asking) return "waiting";
  if (input.curating) return "gentle";
  if (input.writing || input.planning) return "gentle";
  if (input.toolOutsideWindow) return "gentle";
  return "full";
}

/**
 * Resolve the truthful non-novelty footer label using the same precedence as
 * `companionModeFor`, so Writing/Planning never get shadowed by a live-window
 * tool description.
 */
export function companionStatusFor(input: CompanionStateInput, labels: CompanionStatusLabels): string {
  if (input.asking) return "Waiting for you";
  if (input.quiet && labels.quiet) return labels.quiet;
  if (input.curating) return labels.curatingText;
  if (input.writing) return labels.phaseText;
  if (input.planning) return "Planning";
  if (input.toolOutsideWindow && labels.toolText) return labels.toolText;
  return labels.phaseText;
}
