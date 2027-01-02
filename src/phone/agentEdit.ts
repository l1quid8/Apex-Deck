import type { Access, ApiModel, ModelChoice, ParticipantConfig, Speed } from "../types.ts";
import type { ChatProfile } from "../chatCatalog.ts";
import { botIdentity, slug } from "../slug.ts";
import { botGroups, phoneSpeed, reasoningLevels } from "../phoneRules.ts";
import { accessOptions } from "../accessChange.ts";
import { mediaKind, sameAddress } from "../media.ts";
import { cleanRoles, sameRoles, withRoles, type AgentRole } from "../agentRoles.ts";

/**
 * The Agents tab creates, changes and deletes the agents saved on the Mac. Those live in the
 * session's `profiles`, the same list the Mac's Agents page writes, so an agent made here is on the
 * Mac the moment it saves and the other way round.
 *
 * This file is the rules only: what the sheet shows, what a save writes back, and why a name can't
 * be used. The sheet itself is AgentSheet.tsx, and PhoneApp does the reading and saving.
 *
 * A save writes the fields the sheet edits and nothing else. Everything else an agent carries — its
 * voice, its look, its media settings, whether it may read screenshots — is left exactly as the Mac
 * has it, so changing a name on the phone can't quietly reset a setting changed on the Mac.
 */

/** What the sheet edits. The Mac's form has more; these are the ones that pay for themselves on a phone. */
export type AgentDraft = { name: string; brief: string; access: Access; model: string; effort: string; speed: string; roles?: AgentRole[] };

/** Work rooms can use every saved profile, including custom CLIs excluded from talk-only chat. */
export function workDraftRoster(hostId: string, rows: readonly { profile: ParticipantConfig }[]) {
  return { hostId, profiles: rows.map(row => row.profile) };
}

/** A VPS draft waits for its own roster, including when a Mac roster is cached. */
export function resolveDraftRoster(
  hostId: string | null,
  macProfiles: ParticipantConfig[] | undefined,
  roster: { hostId: string; profiles: ParticipantConfig[] } | null,
) {
  if (!hostId || hostId === "local") return { profileHostId: null, profiles: macProfiles ?? [] };
  return { profileHostId: hostId, profiles: roster?.hostId === hostId ? roster.profiles : [] };
}

/** An untouched draft starts with the first saved agent. Explicit picks, including none, stay explicit. */
export function draftAgents(profiles: readonly ParticipantConfig[], picked?: readonly string[]): ParticipantConfig[] {
  if (picked === undefined) return profiles.slice(0, 1);
  return [...new Set(picked)].flatMap(id => {
    const profile = profiles.find(item => item.id === id);
    return profile ? [profile] : [];
  });
}

/** The CLI tool an agent runs, or "" for a scripted or API agent: the phone offers models only for tools. */
export function agentTool(config: ParticipantConfig): string {
  return config.backend.kind === "agent" ? config.backend.tool : "";
}

/**
 * Access a tool can take: the Mac's own list, so Grok and Muse have no Ask on either. The title is
 * the Mac's one-line explanation, kept so the phone can say what a level means in the same words
 * instead of inventing a second description.
 */
export function agentAccessChoices(tool: string): { id: Access; text: string; title: string }[] {
  return accessOptions(tool).map(({ value, text, title }) => ({ id: value, text, title }));
}

const modelOf = (config: ParticipantConfig) => ("model" in config.backend ? config.backend.model ?? "" : "");

/** The agent as the sheet shows it. */
export function agentDraft(config: ParticipantConfig): AgentDraft {
  return {
    name: config.display_name,
    brief: config.persona ?? "",
    access: config.access,
    model: modelOf(config),
    effort: config.effort ?? "",
    speed: config.speed ?? "",
    ...(cleanRoles(config.roles).length ? { roles: cleanRoles(config.roles) } : {}),
  };
}

/** Whether two drafts hold the same thing: closing the sheet asks first when they don't. */
export function sameAgentDraft(a: AgentDraft, b: AgentDraft): boolean {
  return a.name === b.name && a.brief === b.brief && a.access === b.access && a.model === b.model
    && a.effort === b.effort && a.speed === b.speed && sameRoles(a.roles, b.roles);
}

/** A new agent starts from a bot its machine already knows, with the name left blank to fill in and no roles. */
export function agentTemplateDraft(template: ParticipantConfig): AgentDraft {
  const { roles: _, ...draft } = agentDraft(template);
  return { ...draft, name: "" };
}

/**
 * The agents a new one can start from: every agent saved on the machine, at Read only until the
 * person picks more. A machine with none saved offers the tools it found (`templates`). That list is
 * made for talk-only chats, so it can't stand in for the saved agents: it turns picture agents away.
 */
export function agentSources(saved: readonly ParticipantConfig[], templates: readonly ChatProfile[] | null): ParticipantConfig[] {
  if (saved.length > 0) return saved.map((agent) => ({ ...agent, access: "read" }));
  return (templates ?? []).filter((item) => item.ok).map((item) => item.profile);
}

/**
 * What a new agent starts from. `listed` is the row the person tapped. It may lack
 * what the machine keeps to itself, so the new agent is built from the saved one when there is one. Access still opens at the
 * level the row showed, and counts as chosen, so a new agent never takes a higher level unseen.
 */
export function agentStart(listed: ParticipantConfig, saved: readonly ParticipantConfig[]): { template: ParticipantConfig; initial: AgentDraft; draft: AgentDraft } {
  const template = saved.find((item) => item.id === listed.id) ?? listed;
  const initial = agentTemplateDraft(template);
  return { template, initial, draft: { ...initial, access: listed.access } };
}

/**
 * Model choices for the agent: for a coding agent, what its machine says the account is offered
 * (`reported`, from `agent_models`), then the phone's built-in names; for an API agent, what its
 * server lists (`apiModels`, from `agent_bot_models`). No thread or room is needed.
 */
export const agentModels = (config: ParticipantConfig, reported: ModelChoice[] = [], apiModels: ApiModel[] = []) => botGroups(config, reported, sameKind(config, apiModels));

/** An API agent keeps to its kind: a text agent is offered text models, a picture agent picture ones. */
function sameKind(config: ParticipantConfig, apiModels: ApiModel[]): ApiModel[] {
  const kind = mediaKind(apiModels.find((model) => model.id === modelOf(config)));
  return apiModels.filter((model) => mediaKind(model) === kind);
}

/** Whether the sheet can offer a model at all. */
export const agentPicksModel = (config: ParticipantConfig, reported: ModelChoice[] = [], apiModels: ApiModel[] = []) => agentModels(config, reported, apiModels).length > 0;

/** Reasoning levels the chosen model takes; empty when it takes none, and then the row is hidden. */
export const agentReasoning = (config: ParticipantConfig, model: string, reported: ModelChoice[] = [], apiModels: ApiModel[] = []) => reasoningLevels(config, agentModels(config, reported, apiModels), model);

/** Whether the agent's tool has a Speed setting to offer. */
export const agentPicksSpeed = (config: ParticipantConfig) => phoneSpeed(config);

const identityOf = (draft: AgentDraft, others: readonly ParticipantConfig[], editing: string | null) => {
  const name = draft.name.trim();
  // Edits keep their identity; creation receives a fresh opaque identity.
  return botIdentity({ id: editing ?? slug(name), display_name: name }, { editing, others, agents: [], place: "agents" });
};

/** Why the draft can't be saved — a missing name, a name another agent already answers to. "" when it can. */
export function agentProblem(draft: AgentDraft, others: readonly ParticipantConfig[], editing: string | null): string {
  if (!draft.name.trim()) return "Give the agent a name.";
  const identity = identityOf(draft, others, editing);
  return "error" in identity ? identity.error : "";
}

/** What the sheet hands back to be saved: the agent it opened, what it opened with, and what it holds now. */
export type AgentSave = {
  /** The agent being changed, or null for a new one. */
  id: string | null;
  /** The bot a new agent starts from. */
  template: ParticipantConfig;
  /** The draft as the sheet opened: a field still equal to this one was never touched. */
  initial: AgentDraft;
  draft: AgentDraft;
  /** The look a new agent gets, so two made in a row don't come out the same. */
  appearance: { seed: string; color: string } | null;
  /** The models the machine said the tool offers, so reasoning is checked against the model's own levels. */
  reported?: ModelChoice[];
  /** The models an API agent's server listed, for the same check. */
  apiModels?: ApiModel[];
};

/**
 * `base` with the fields the person touched written over it, everything else kept as `base` has it.
 *
 * Only fields that differ from `initial` are written. That is what stops the sheet's copy — taken
 * when it opened — from putting back a brief, a model or an access level that was changed on the Mac
 * while it was open. Omit `initial` and every draft field is written, which is what a new agent needs.
 */
export function mergeAgentDraft(
  base: ParticipantConfig,
  draft: AgentDraft,
  { editing, others, appearance, initial, reported = [], apiModels = [] }: { editing: string | null; others: readonly ParticipantConfig[]; appearance?: { seed: string; color: string } | null; initial?: AgentDraft; reported?: ModelChoice[]; apiModels?: ApiModel[] },
): ParticipantConfig | string {
  const problem = agentProblem(draft, others, editing);
  if (problem) return problem;
  const identity = identityOf(draft, others, editing);
  if ("error" in identity) return identity.error;
  const touched = (field: Exclude<keyof AgentDraft, "roles">) => !initial || draft[field] !== initial[field];
  let config: ParticipantConfig = { ...base, id: identity.id };
  // A new agent takes only the roles ticked for it, never those of the bot it started from.
  if (editing === null || !initial || !sameRoles(draft.roles, initial.roles)) config = withRoles(config, draft.roles);
  if (touched("name")) config.display_name = draft.name.trim();
  if (touched("brief")) config.persona = draft.brief.trim();
  if (touched("access")) config.access = draft.access;
  if (touched("model") && base.backend.kind === "agent") config.backend = { ...base.backend, model: draft.model || null };
  // An API agent always names its model, so a blank pick keeps the saved one.
  if (touched("model") && base.backend.kind === "open_ai_compatible" && draft.model.trim()) config.backend = { ...base.backend, model: draft.model.trim() };
  // A model can take reasoning levels its neighbour doesn't, so changing either one re-checks the level.
  if (touched("model") || touched("effort")) {
    const model = "model" in config.backend ? config.backend.model ?? "" : "";
    const levels = agentReasoning(base, model, reported, apiModels);
    const wanted = touched("effort") ? draft.effort : config.effort ?? "";
    // A model that takes no reasoning level must not be sent one.
    config.effort = levels.length > 0 && wanted && levels.includes(wanted) ? wanted : null;
  }
  if (touched("speed") && phoneSpeed(base)) config.speed = (draft.speed || null) as Speed | null;
  // A new agent never inherits the look of the bot it started from: two made in a row would match.
  if (editing === null) config.appearance = appearance ?? null;
  return config;
}

/** The agent as it saves from a draft where every field counts as touched: a brand new agent. */
export const agentFromDraft = (
  template: ParticipantConfig,
  draft: AgentDraft,
  options: { editing: string | null; others: readonly ParticipantConfig[]; appearance?: { seed: string; color: string } | null; reported?: ModelChoice[]; apiModels?: ApiModel[] },
) => mergeAgentDraft(template, draft, options);

/**
 * Whether a copy may still use the key named in `template`: the agent it was copied from still sends
 * that key to that address. A key keeps its name when it is replaced, so if the agent has moved, the
 * name may now hold the new provider's key, and the copy would send it to the old one.
 */
function sameKeyHome(template: ParticipantConfig, now: ParticipantConfig | undefined): boolean {
  const then = template.backend;
  if (then.kind !== "open_ai_compatible" || !then.api_key_env) return true;
  return now?.backend.kind === "open_ai_compatible" && now.backend.api_key_env === then.api_key_env && sameAddress(now.backend.base_url, then.base_url);
}

/**
 * The agent list to save: the sheet's changes merged into the machine's own copy of the agent.
 *
 * `fresh` is the list as the Mac has it this moment, read immediately before saving. An agent
 * changed there while the sheet was open keeps those changes — the phone writes only what it was
 * asked to change. Returns the reason as a string when it can't be saved.
 */
export function saveAgentDraft(fresh: readonly ParticipantConfig[], change: AgentSave): ParticipantConfig[] | string {
  const source = change.id === null ? fresh.find((item) => item.id === change.template.id) : undefined;
  if (change.id === null && !sameKeyHome(change.template, source))
    return source ? "The agent this one starts from now uses another provider or key. Close this and start again." : "The agent this one starts from was deleted. Close this and start again.";
  const base = change.id === null ? change.template : fresh.find((item) => item.id === change.id);
  if (!base) return "That agent was deleted on your Mac while this was open. Close this and start again.";
  const merged = mergeAgentDraft(base, change.draft, {
    editing: change.id,
    others: fresh.filter((item) => item.id !== change.id),
    appearance: change.appearance,
    initial: change.initial,
    reported: change.reported,
    apiModels: change.apiModels,
  });
  if (typeof merged === "string") return merged;
  return upsertAgent(fresh, merged);
}

/** The saved agents with this one added or replaced where it already was: the list the Mac reads too. */
export function upsertAgent(list: readonly ParticipantConfig[], config: ParticipantConfig): ParticipantConfig[] {
  const at = list.findIndex((item) => item.id === config.id);
  return at < 0 ? [...list, config] : list.map((item, index) => (index === at ? config : item));
}

/** The saved agents without this one. Its conversations stay: only the agent goes. */
export const removeAgent = (list: readonly ParticipantConfig[], id: string) => list.filter((item) => item.id !== id);
