// Who a reply says it is from: the agent, the model it ran on, or both.
//
// A reply carries the model setting it ran on, so changing an agent's model
// never relabels what it already said. Replies saved before that was recorded
// name only the agent, whatever is chosen here.

import { AGENT_MODELS, findModel, type ModelGroup } from "./models.ts";
import type { ParticipantConfig } from "./types";

export type ReplyNames = "name" | "model" | "both";

export const DEFAULT_REPLY_NAMES: ReplyNames = "name";
export const REPLY_NAME_CHOICES: { value: ReplyNames; label: string }[] = [
  { value: "name", label: "Agent name" },
  { value: "model", label: "Model" },
  { value: "both", label: "Both" },
];

export function readReplyNames(raw: unknown): ReplyNames {
  return raw === "name" || raw === "model" || raw === "both" ? raw : DEFAULT_REPLY_NAMES;
}

/** The model an agent is set to, as a reply records it: "" for its tool's own default, null when it has none. */
export function modelSetting(config: Pick<ParticipantConfig, "backend"> | undefined): string | null {
  const backend = config?.backend;
  return backend && "model" in backend ? (backend.model ?? "").trim() : null;
}

/** A recorded model in words. `groups` are the agent's own; a model from a tool it no longer uses is still found. */
export function modelWords(model: string | null | undefined, groups: ModelGroup[] = []): string | null {
  if (model == null) return null;
  if (!model) return "Default model";
  const known = findModel(groups, model) ?? findModel(Object.values(AGENT_MODELS).flat(), model);
  return known?.label ?? model;
}

/** The heading over a reply. Without a model to name, it is always the agent. */
export function replyHeading(shown: ReplyNames, name: string, model: string | null): { title: string; subtitle: string | null } {
  if (shown === "model" && model) return { title: model, subtitle: null };
  return { title: name, subtitle: shown === "both" ? model : null };
}
