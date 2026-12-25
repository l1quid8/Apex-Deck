import { phoneSpeed, type MeterRow } from "../phoneRules.ts";
import type { ParticipantConfig, Speed } from "../types.ts";

/** The old "Plan: Not reported" placeholder isn't a plan window. Real windows are
 * supplied by the host (with any period); don't show stale or fabricated limits. */
export function compactAgentMeters(rows: MeterRow[], nowSeconds: number): MeterRow[] {
  return rows.filter(row => !(row.key === "plan" && row.left === null)
    && (row.resetsAt == null || row.resetsAt > nowSeconds));
}

/** The host exposes tool-level speed capability. Claude Code's fast mode is
 * available on Opus; named non-Opus model families don't get a misleading toggle.
 * Keep the tool's choice for an unresolved/default model. */
export function compactAgentSpeed(config: ParticipantConfig, model: string): boolean {
  if (!phoneSpeed(config)) return false;
  if (config.backend.kind === "agent" && config.backend.tool === "claude_code"
      && /sonnet|haiku|fable/i.test(model)) return false;
  return true;
}

/** An inherited speed stays inherited until tapped. One tap explicitly selects
 * Fast; tapping a selected Fast explicitly selects Standard. */
export function toggleAgentSpeed(speed: Speed | ""): Speed {
  return speed === "fast" ? "standard" : "fast";
}
