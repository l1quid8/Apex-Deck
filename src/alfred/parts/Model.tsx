// Which model the assistant uses, and how hard it thinks.
import { useEffect, useState } from "react";
import { assistantProviderProfile, assistantRuntimeModels, foundProvider, loadAssistantRuntimeProviders } from "../../assistantRuntime.ts";
import type { Backend } from "../../backend.ts";
import type { ModelChoice, ParticipantConfig } from "../../types.ts";
import { Row, Select } from "../kit.tsx";
import { useAlfred } from "../useAlfred.tsx";
import "./Model.css";

type Runtime = ParticipantConfig["backend"];
export type Offer = { key: string; profile: ParticipantConfig; models: ModelChoice[] };
/** `failed` holds the keys that didn't answer; "" means nothing could be asked. */
export type Lists = { offers: Offer[]; failed: string[]; problems?: Problem[] };
/** A provider with nothing to pick, and why, so it doesn't just go missing from the list. */
export type Problem = { key: string; group: string; why: string };
export type Choice = { value: string; group: string; label: string; offer?: Offer; model?: ModelChoice };

const TOOLS: Record<string, [name: string, address: string]> = { claude_code: ["Claude", "api.anthropic.com"], codex: ["Codex", "api.openai.com"], gemini: ["Gemini", "generativelanguage.googleapis.com"], grok: ["Grok", "api.x.ai"], muse: ["Muse", "api.meta.ai"] };
const APIS: Record<string, string> = { "api.openai.com": "OpenAI", "api.deepseek.com": "DeepSeek", "openrouter.ai": "OpenRouter", "api.venice.ai": "Venice", "api.x.ai": "xAI", "api.groq.com": "Groq" };
const LOCAL = "On your computers";

export const providerKey = ({ backend: b }: ParticipantConfig) => JSON.stringify(b.kind === "agent" ? [b.kind, b.tool] : b.kind === "open_ai_compatible" ? [b.kind, b.base_url, b.api_key_env ?? null] : [b.kind]);
/** Where a model's requests go, worked out the way the host does it (personal_worker.rs `endpoint`). */
export function address(b: Runtime): string {
  if (b.kind === "agent") return TOOLS[b.tool]?.[1] ?? "";
  if (b.kind !== "open_ai_compatible") return "";
  return (b.base_url.split("://")[1] ?? b.base_url).split(/[/?]/)[0].replace(/:\d+$/, "").toLowerCase();
}
const isLocal = (host: string) => /^(localhost|\[::1\]|(127|10)(\.\d+){3}|192\.168(\.\d+){2}|172\.(1[6-9]|2\d|3[01])(\.\d+){2})$/.test(host);
/** Why the host would send nothing to this model, if it would. */
export function blocked(privacy: { localOnly: boolean; allowedEndpoints: string[] } | undefined, b: Runtime): "local" | "list" | null {
  const host = address(b), allowed = privacy?.allowedEndpoints ?? [];
  if (privacy?.localOnly && !isLocal(host)) return "local";
  return allowed.length && !allowed.some((item) => item.trim().toLowerCase() === host) ? "list" : null;
}
export function groupName(b: Runtime): string {
  if (b.kind === "agent") return TOOLS[b.tool]?.[0] ?? b.tool;
  const host = address(b);
  return isLocal(host) ? LOCAL : APIS[host] ?? (host || "Other");
}
export const word = (level: string) => level === "xhigh" ? "Extra high" : level.charAt(0).toUpperCase() + level.slice(1);

export function whyNot(cause: unknown): string {
  const text = cause instanceof Error ? cause.message : String(cause);
  if (/not installed/.test(text)) return "Not installed on this machine";
  if (/credential is missing/.test(text)) return "API key missing on this machine";
  if (/^Update /.test(text)) return "Update Deck on this machine to use it";
  if (/on Windows yet/i.test(text)) return "Not supported on Windows yet";
  return "Couldn't load its models";
}

const cache = new WeakMap<object, Lists>(), pending = new WeakMap<object, Map<string, Promise<Lists>>>();
async function discover(backend: Backend, saved: ParticipantConfig | null): Promise<Lists> {
  let found: ParticipantConfig[];
  try { found = await loadAssistantRuntimeProviders(backend); } catch {
    // Kept like any answer, or the list would say it is loading for good.
    const last = cache.get(backend) ?? { offers: [], failed: [""] };
    cache.set(backend, last);
    return last;
  }
  const all = new Map<string, ParticipantConfig>();
  // The saved one goes first, so its own model and sign-in details are what gets asked.
  for (const profile of saved ? [saved, ...found] : found) if (!all.has(providerKey(profile))) all.set(providerKey(profile), profile);
  // A paired device asks for an API's models by id, and the saved agent's id is the one sure to match.
  const ask = (key: string, profile: ParticipantConfig) => profile.backend.kind === "open_ai_compatible" ? found.find((row) => providerKey(row) === key) ?? profile : profile;
  const rows = await Promise.all([...all].map(([key, profile]) => assistantRuntimeModels(backend, ask(key, profile)).then((models) => ({ key, profile, models, why: "" }), (cause) => ({ key, profile, models: null, why: whyNot(cause) }))));
  // Ollama is only a guess until it answers, so one that isn't running is no problem to report.
  const lists: Lists = { offers: rows.flatMap(({ key, profile, models }) => models ? [{ key, profile, models }] : []), failed: rows.filter((row) => !row.models).map((row) => row.key), problems: rows.filter((row) => !row.models && !(foundProvider(row.profile) && address(row.profile.backend) === "localhost")).map(({ key, profile, why }) => ({ key, group: groupName(profile.backend), why })) };
  cache.set(backend, lists);
  return lists;
}
/** Asks once however many places want it. The last answer stays for the next time, so lists show at once. */
export function loadLists(backend: Backend, saved: ParticipantConfig | null): Promise<Lists> {
  const key = saved ? providerKey(saved) : "", jobs = pending.get(backend) ?? new Map<string, Promise<Lists>>();
  pending.set(backend, jobs);
  let job = jobs.get(key);
  if (!job) { job = discover(backend, saved).finally(() => jobs.delete(key)); jobs.set(key, job); }
  return job;
}

const words = (model: ModelChoice) => model.id ? model.label?.replace(/ \(configured model\)$/, "") || model.id : "Default model";
/** Every model on offer, with the saved one always among them. */
export function choicesFrom(lists: Lists | undefined, saved: ParticipantConfig | null): { choices: Choice[]; value: string } {
  const choices: Choice[] = (lists?.offers ?? []).flatMap((offer) => offer.models.map((model) => ({ value: JSON.stringify([offer.key, model.id]), group: groupName(offer.profile.backend), label: words(model), offer, model })));
  let value = "";
  if (saved && (saved.backend.kind === "agent" || saved.backend.kind === "open_ai_compatible")) {
    const id = saved.backend.model ?? "";
    value = JSON.stringify([providerKey(saved), id]);
    if (!choices.some((choice) => choice.value === value)) choices.unshift({ value, group: groupName(saved.backend), label: id || "Default model" });
  }
  const names = Object.values(TOOLS).map(([name]) => name);
  const rank = (group: string) => group === LOCAL ? names.length + 1 : names.includes(group) ? names.indexOf(group) : names.length;
  return { choices: choices.sort((a, b) => rank(a.group) - rank(b.group) || a.group.localeCompare(b.group)), value };
}
/** The saved profile moved to another model. Sign-in details travel with the model's own provider. */
export function withModel(saved: ParticipantConfig | null, name: string, offer: Offer, id: string): ParticipantConfig {
  const base: ParticipantConfig = saved ?? { ...offer.profile, display_name: name, persona: "", access: "ask", effort: null, speed: null };
  const from = saved && providerKey(saved) === offer.key ? saved : offer.profile;
  return assistantProviderProfile(base, { ...from, backend: { ...from.backend, model: id } as Runtime }, offer.models);
}

function useModels() {
  const { backend, record, offline } = useAlfred(), saved = record.profile;
  const [, redraw] = useState(0), key = saved ? providerKey(saved) : "";
  useEffect(() => {
    if (offline) return;
    let live = true;
    void loadLists(backend, saved).then(() => { if (live) redraw((n) => n + 1); });
    return () => { live = false; };
  }, [backend, key, offline]);
  const lists = cache.get(backend), { choices, value } = choicesFrom(lists, saved);
  const current = choices.find((choice) => choice.value === value);
  /** null while the model's levels aren't known yet. */
  const levels = current?.model ? current.model.efforts ?? [] : null;
  return { lists, choices, value, current, levels, key };
}
/** What the pill by the message box says. */
export function useModelNow() {
  const { record } = useAlfred(), { current, levels } = useModels(), effort = record.profile?.effort;
  return { label: current?.label ?? "Choose a model", level: effort && (!levels || levels.includes(effort)) ? word(effort) : "" };
}

/** `quick` is the pill's short view, which has no Advanced page to jump to. */
export default function Model({ quick }: { quick?: boolean }) {
  const { record, name, lane, machineName, offline, save, run, go } = useAlfred();
  const { lists, choices, value, levels, key } = useModels(), saved = record.profile, effort = saved?.effort ?? "";

  const pick = (next: string) => {
    if (lane.settingsReadOnly) return;
    const choice = choices.find((item) => item.value === next);
    if (!choice?.offer || !choice.model || next === value) return;
    const profile = withModel(saved, name, choice.offer, choice.model.id);
    const text = `Model is now ${choice.label}${profile.effort && profile.effort !== saved?.effort ? `, thinking is ${word(profile.effort)}` : ""}`;
    if (saved) {
      const speed = profile.speed ?? null;
      void save({ profile: { backend: profile.backend, effort: profile.effort, ...(speed !== (saved.speed ?? null) ? { speed } : {}) } }, text);
    } else void run(async () => {
      if (!lane.configureWorkspace) throw new Error(`Update Deck on ${machineName} to change this.`);
      await lane.configureWorkspace({ expectedRevision: record.revision, profile });
    }, text);
  };

  const stuck = saved ? blocked(record.privacy, saved.backend) : null;
  // The saved provider answered, but its list no longer has the saved model.
  const gone = !!value && !!lists?.offers.some((offer) => offer.key === key) && !choices.find((choice) => choice.value === value)?.model
    && !!saved && "model" in saved.backend && !!saved.backend.model;
  const failed = !offline && lists && (lists.failed.includes("") || !lists.offers.length ? "Couldn't load the list of models. The saved one stays in use."
    : lists.failed.includes(key) && saved ? `Couldn't check ${groupName(saved.backend)}. The saved model stays selected, but it may not answer.`
    : gone ? "The saved model isn't in the list any more. Pick another one if it stops answering." : null);
  const note = stuck ? <>{stuck === "local" ? "Local only is on, so this model can't answer." : "This model isn't on your allowed list, so it can't answer."}{" "}
    {lane.settingsReadOnly ? null : quick ? "Pick another one or open All settings." : <>Pick another one or <button type="button" className="al-inline-link al-model-link" onClick={() => go("advanced")}>open Advanced</button>.</>}</>
    : failed || undefined;
  // The saved provider's own trouble is in the note below the list.
  const problems = offline ? [] : (lists?.problems ?? []).filter((problem) => problem.key !== key);
  const groups = [...new Set([...choices, ...problems].map((row) => row.group))];

  return <>
    {quick && lane.settingsReadOnly && <p className="al-group-note">{lane.settingsReadOnly}</p>}
    <Row label="Model" note={note && <span role="status">{note}</span>}>
      <Select label="Model" disabled={!!lane.settingsReadOnly} value={value} onChange={pick}>
        {!value && <option value="" disabled>Choose a model</option>}
        {groups.map((group) => <optgroup key={group} label={group}>
          {choices.filter((choice) => choice.group === group).map((choice) => <option key={choice.value} value={choice.value}>{choice.label}</option>)}
          {problems.filter((problem) => problem.group === group).map((problem) => <option key={problem.key} value={`problem:${problem.key}`} disabled>{problem.why}</option>)}
        </optgroup>)}
        {!lists && !offline && <option value="loading" disabled>Loading other models</option>}
      </Select>
    </Row>
    {(levels ? levels.length > 0 : !!effort) && <Row label="Thinking" note="Higher takes longer and uses more of your plan.">
      <Select label="Thinking" disabled={!!lane.settingsReadOnly || !levels} value={!levels || levels.includes(effort) ? effort : ""} onChange={(level) => { if (level && level !== effort) void save({ profile: { effort: level } }, `Thinking is now ${word(level)}`); }}>
        {!levels ? <option value={effort}>{word(effort)}</option> : <>
          {!levels.includes(effort) && <option value="" disabled>Default</option>}
          {levels.map((level) => <option key={level} value={level}>{word(level)}</option>)}
        </>}
      </Select>
    </Row>}
  </>;
}
