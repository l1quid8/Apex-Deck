import type { TelemetryLayerMode } from "./generated/protocol";

export type { TelemetryLayerMode };

/** The Host's saved Emoji Telemetry & Simplification mode. Missing or unknown reads as Off. */
export function telemetryLayerMode(raw: unknown): TelemetryLayerMode {
  const mode = (raw as { telemetryLayerMode?: unknown } | null)?.telemetryLayerMode;
  return mode === "minimal" || mode === "full" ? mode : "off";
}
