import type { CompanionMode } from "./LiveActivityCompanion.tsx";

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
 * Determine which desktop companion mode applies for a live turn.
 *
 * Precedence:
 * 1. Completed / stopped / failed / historical: null (no companion)
 * 2. Quiet / stalled: null (hide companion, keep warning)
 * 3. Waiting for input/approval: "waiting" (stationary, "Waiting for you")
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
