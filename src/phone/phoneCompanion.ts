import type { CompanionMode } from "../LiveActivityCompanion.tsx";
import { companionModeFor } from "../liveCompanionState.ts";

export interface PhoneCompanionInput {
  /** Waiting on an approval or question from the person. */
  asking: boolean;
  /** Plan mode is on for this thread. */
  planning: boolean;
  phase: "thinking" | "tool" | "writing";
  /** The assistant lane is offline, so there is no live turn to animate. */
  offline?: boolean;
}

/**
 * Which live activity companion mode the phone working line shows.
 *
 * Waiting for an answer holds still, writing and planning keep the quiet
 * relaxed moves, and thinking or running tools gets the full bouncy companion.
 * Offline turns return null so the working line keeps its three-dot fallback.
 */
export function phoneCompanionMode(input: PhoneCompanionInput): CompanionMode | null {
  if (input.offline) return null;
  return companionModeFor({
    running: true,
    quiet: false,
    asking: input.asking,
    curating: false,
    planning: input.planning,
    writing: input.phase === "writing",
    toolOutsideWindow: false,
  });
}
