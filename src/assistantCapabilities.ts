import type { PersonalAssistantRecord } from "./personalAssistant.ts";
import type { ParticipantConfig } from "./types.ts";

/** What this assistant can do on the computer, in the host's own terms. The host
 *  decides per reply (personal_worker/computer.rs); this only explains it. */
export function computerSummary(input: { name: string; profile?: ParticipantConfig | null; record: Pick<PersonalAssistantRecord, "modes" | "rules" | "paused">; access?: string; enabled?: boolean; available?: boolean; platform?: string; skipPrompts?: boolean }): { state: string; notes: string[] } {
  const { name, profile, record, enabled, available } = input;
  const access = input.access ?? profile?.access;
  const backend = profile?.backend;
  const tool = backend?.kind === "agent" ? backend.tool : undefined;
  const supported = backend?.kind === "open_ai_compatible" || backend?.kind === "agent";
  if (!supported) return { state: "This model has no computer tools", notes: [`Choose a subscription or API model for ${name} to use apps.`] };
  if (available === false) return { state: input.platform === "windows" ? "Windows helper unavailable" : "Needs the installed Mac app", notes: [] };
  if (!enabled) return { state: "Off for every agent", notes: ["Turn it on in Settings → Machines → Computer use."] };
  const handedOff = access !== "full" && (record.modes?.write === "handOff" || record.rules?.some(rule => rule.class === "write" && rule.mode === "handOff"));
  const notes: string[] = [];
  if (input.platform === "windows") notes.push(`${input.skipPrompts ? "Full-access turns take Windows apps without asking; other agents still ask." : "Windows asks for approval for each app, even with Full access."} Input uses your active window, pointer and keyboard.`);
  if (record.paused) notes.push(`${name} is paused, so it won't use apps until you resume it.`);
  if (handedOff) notes.push("Your rules hand changes to you, so this stays read only.");
  else if (access === "read") notes.push("Assistant access is Read only, and that also keeps apps read only.");
  if (tool === "gemini") notes.push("Gemini through Antigravity uses accessibility text in assistant replies. For screenshots, use a Work thread.");
  if (tool === "muse") notes.push("Muse's screenshot support and tool access in assistant chats aren't confirmed yet.");
  return { state: handedOff || access === "read" ? "On · read only" : "On", notes };
}
