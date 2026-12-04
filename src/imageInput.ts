import type { ApiModel, ParticipantConfig } from "./types.ts";

type ApiBackend = Extract<ParticipantConfig["backend"], { kind: "open_ai_compatible" }>;

export const checkingImages = { blocked: true, text: "Checking image support…" };

export function imageInputNotice(targets: string[], roster: ParticipantConfig[], lookup: (backend: ApiBackend) => ApiModel | undefined | null) {
  const unsupported: string[] = [];
  for (const agent of roster.filter(p => targets.includes(p.id))) {
    const backend = agent.backend;
    if (backend.kind === "agent") {
      if (backend.tool === "codex" && ["o1-mini", "o1-mini-2024-09-12", "o3-mini"].includes(backend.model ?? "")) {
        unsupported.push(agent.display_name);
      }
      continue;
    }
    if (backend.kind !== "open_ai_compatible") {
      unsupported.push(agent.display_name);
      continue;
    }
    const model = lookup(backend);
    if (model === null) return checkingImages;
    const supported = model?.kind === "image" ? Boolean(model.media?.edit_model)
      : model?.kind === "video" ? Boolean(model.media?.image_model || model.media?.needs_image)
      : model?.image_input;
    if (supported === false) unsupported.push(agent.display_name);
  }
  if (unsupported.length) return { blocked: true, text: `${unsupported.join(", ")} can’t receive images. Remove the image or choose another model.` };
  return null;
}
