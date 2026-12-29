import type { Backend } from './backend.ts';
import type { AgentTool, ModelChoice, ParticipantConfig } from './types.ts';
import type { PersonalAssistantRecord, PersonalLane } from './personalAssistant.ts';
import { KNOWN_APIS, OLLAMA_BASE_URL } from './providers.ts';
import { supportsSpeed } from './speed.ts';
import './paths.ts';

export function assistantRuntimeUsage(record: Pick<PersonalAssistantRecord, 'costs' | 'contextBudgetChars'>) {
  const costs = record.costs ?? [];
  const reported = costs.filter(entry => entry.inputTokens != null || entry.outputTokens != null);
  const sum = (key: 'inputTokens' | 'outputTokens') => reported.some(entry => entry[key] != null) ? reported.reduce((total, entry) => total + (entry[key] ?? 0), 0).toLocaleString('en-US') : 'unavailable';
  const incomplete = costs.some(entry => entry.inputTokens == null || entry.outputTokens == null);
  return {
    tokens: reported.length ? `Saved assistant history across providers (partial): ${sum('inputTokens')} in · ${sum('outputTokens')} out${incomplete ? ' · other usage unavailable' : ''}` : 'Saved assistant history: token usage unavailable',
    context: `Context usage unavailable${record.contextBudgetChars != null ? ` · ${record.contextBudgetChars.toLocaleString('en-US')} character budget` : ''}`,
    resets: 'Provider usage and reset times unavailable',
  };
}

export function assistantProviderProfile(current: ParticipantConfig, selected: ParticipantConfig, offered: ModelChoice[]): ParticipantConfig {
  if (selected.backend.kind !== 'agent' && selected.backend.kind !== 'open_ai_compatible') throw new Error('Choose a configured text provider.');
  const backend = { ...selected.backend };
  const model = offered.find(item => item.id === backend.model) ?? offered[0];
  if (!model) throw new Error('No offered text models are available.');
  if (backend.kind === 'agent') backend.model = model.id || null; else backend.model = model.id;
  const effort = model.efforts?.includes(current.effort ?? '') ? current.effort : model.efforts?.[0] ?? null;
  return { ...current, backend, effort, speed: supportsSpeed(backend) ? current.speed : null };
}

/** One opened popover owns a saved assistant revision. A conflict never silently rebases it. */
export function createAssistantRuntimeSession(lane: PersonalLane, backend: Pick<Backend, 'call'>) {
  if (!lane.assistant?.profile) throw new Error('Open Settings to configure a text runtime.');
  let snapshot = structuredClone(lane.assistant);
  const owner = { hostId: lane.assistant.hostId, assistantId: lane.assistant.id };
  let busy = false;
  let needsRefresh = false;
  const loadCurrent = async () => {
    if (needsRefresh) throw new Error('Runtime saved, but its revision could not be verified. Close and reopen this control before making another change.');
    return structuredClone(snapshot.profile!);
  };
  const save = async (next: ParticipantConfig, base: ParticipantConfig) => {
    if (lane.offline) throw new Error('Reconnect this assistant’s machine before changing its runtime.');
    if (!lane.configureWorkspace) throw new Error('Update this host to change assistant runtime settings.');
    if (busy) throw new Error('Wait for the current runtime change to finish.');
    if (needsRefresh) await loadCurrent();
    if (base.id !== snapshot.profile!.id || next.id !== base.id || JSON.stringify(base) !== JSON.stringify(snapshot.profile)) throw new Error('The assistant runtime changed. Close and reopen this control before saving.');
    const profile = { ...structuredClone(next), id: snapshot.profile!.id, display_name: snapshot.name };
    busy = true;
    try {
      await lane.configureWorkspace({ expectedRevision: snapshot.revision, profile });
      // Until read-back succeeds the old revision must never be reused for another save.
      needsRefresh = true;
      const current = await backend.call<PersonalAssistantRecord>('personal_get', { assistantId: owner.assistantId });
      if (current.id !== owner.assistantId || current.hostId !== owner.hostId) throw new Error('The host returned a different assistant while verifying the runtime.');
      if (!current.profile || current.revision <= snapshot.revision) throw new Error('The saved runtime revision could not be verified. Close and reopen this control.');
      snapshot = structuredClone(current);
      needsRefresh = false;
      return structuredClone(snapshot.profile!);
    } finally { busy = false; }
  };
  return { loadCurrent, save };
}

/** The machine runs Antigravity for assistants, and takes a known API with only its key saved. */
const ALL_PROVIDERS = 'assistant_all_providers_v1';
/** Marks a provider found on the machine rather than saved as an agent. */
const FOUND = 'assistant-provider-';
export const foundProvider = (profile: ParticipantConfig) => profile.id.startsWith(FOUND);

/** A phone or another computer may not name an address or a key, so it asks for a provider the host already knows, by id. */
async function apiModelsOf(backend: Pick<Backend, 'apiKeyStatus' | 'apiModels'> & Partial<Pick<Backend, 'agentBotModels'>>, id: string, baseUrl: string, keyEnv: string | null) {
  const known = (cause: unknown) => { if (!backend.agentBotModels) throw cause; return backend.agentBotModels(id); };
  if (!keyEnv) return backend.apiModels(baseUrl, null).catch(known);
  let status;
  try { [status] = await backend.apiKeyStatus([keyEnv]); } catch (cause) { return known(cause); }
  if (!status || status === 'missing') throw new Error('This provider’s credential is missing on this host. Open Settings to connect it.');
  return backend.apiModels(baseUrl, keyEnv);
}

/** Capability discovery stays on the owning machine. It does not verify a CLI's sign-in. */
export async function assistantRuntimeModels(backend: Pick<Backend, 'detectAgents' | 'agentModels' | 'apiKeyStatus' | 'apiModels'> & Partial<Pick<Backend,'supports'|'agentBotModels'>>, profile: ParticipantConfig): Promise<ModelChoice[]> {
  const provider = profile.backend;
  let models: ModelChoice[];
  if (provider.kind === 'agent') {
    if (provider.tool !== 'claude_code' && backend.supports?.('assistant_provider_conversations_v1') === false) throw new Error('Update this assistant’s machine to use its other connected providers.');
    const installed=(await backend.detectAgents()).find(agent => agent.key === provider.tool || (provider.tool === 'claude_code' && agent.key === 'claude'));
    if (!installed?.found) throw new Error(`${provider.tool} is not installed on this machine. Connect it in Settings or choose another provider.`);
    if (installed.assistantUnsupported) throw new Error(installed.assistantUnsupported);
    if (provider.tool === 'gemini' && (installed.assistantProgram ?? installed.program ?? 'gemini') !== 'gemini' && backend.supports?.(ALL_PROVIDERS) === false) throw new Error('Update Deck on this assistant’s machine to use Antigravity here.');
    const nativeGemini = provider.tool === 'gemini' && installed.assistantProgram === 'gemini' && installed.program !== 'gemini';
    models = nativeGemini ? [] : await backend.agentModels(provider.tool);
    if (!models.length) {
      if (provider.model && !nativeGemini) return [{id:provider.model,label:`${provider.model} (configured model)`,efforts:profile.effort?[profile.effort]:[],note:'This CLI does not expose a model catalog. Account availability is checked when it replies.'},{id:'',label:'Provider default',efforts:[]}];
      return [{id:'',label:'Provider default',efforts:[]}];
    }
  } else if (provider.kind === 'open_ai_compatible') {
    models = (await apiModelsOf(backend, profile.id, provider.base_url, provider.api_key_env ?? null)).filter(model => !model.kind || model.kind === 'text');
  } else throw new Error('Open Settings to choose a compatible text provider.');
  if (!models.length) throw new Error('No offered text models are available. Check the provider connection in Settings.');
  return models;
}

/** Provider credentials/configurations belong to the assistant's machine, not
 * the currently selected desktop project or local reusable agent catalog. */
export const ASSISTANT_AGENT_TOOLS: readonly AgentTool[] = ['claude_code','codex','gemini','grok','muse'];
export function assistantTextProvider(profile: ParticipantConfig): boolean {
 return !profile.media && (profile.backend.kind==='open_ai_compatible'||profile.backend.kind==='agent'&&ASSISTANT_AGENT_TOOLS.includes(profile.backend.tool));
}
export async function loadAssistantRuntimeProviders(backend: Pick<Backend,'sessionLoad'> & Partial<Pick<Backend,'detectAgents'|'supports'|'apiKeyStatus'|'apiModels'|'agentBotModels'>>): Promise<ParticipantConfig[]> {
 const [session, detected, apis]=await Promise.all([backend.sessionLoad(),backend.detectAgents?.().catch(()=>[])??Promise.resolve([]),foundApis(backend)]);
 const profiles=(session?.profiles??[]).filter(assistantTextProvider);
 for(const agent of detected){
  const tool=(agent.key==='claude'?'claude_code':agent.key) as AgentTool;
  if(!ASSISTANT_AGENT_TOOLS.includes(tool)||profiles.some(p=>p.backend.kind==='agent'&&p.backend.tool===tool))continue;
  // Same host discovery/model adapters as Threads; never copy an unrelated room's credentials.
  profiles.push({id:`${FOUND}${tool}`,display_name:agent.label,persona:'',access:'ask',effort:null,backend:{kind:'agent',tool,model:null}});
 }
 const at=(profile:ParticipantConfig)=>{const b=profile.backend;if(b.kind!=='open_ai_compatible')return '';try{return JSON.stringify([new URL(b.base_url.trim()).host.replace('127.0.0.1','localhost'),b.api_key_env||null]);}catch{return '';}};
 const saved=new Set(profiles.map(at));
 return [...profiles,...apis.filter(api=>!saved.has(at(api)))];
}
/** Known APIs whose key is saved on the machine, and Ollama while it is running there with a text model. */
async function foundApis(backend: Partial<Pick<Backend,'supports'|'apiKeyStatus'|'apiModels'|'agentBotModels'>>): Promise<ParticipantConfig[]> {
 if(backend.supports?.(ALL_PROVIDERS)!==true)return [];
 const row=(label:string,baseUrl:string,keyEnv:string|null):ParticipantConfig=>({id:`${FOUND}${keyEnv??'ollama'}`,display_name:label,persona:'',access:'ask',effort:null,backend:{kind:'open_ai_compatible',base_url:baseUrl,model:'',api_key_env:keyEnv}});
 const rows=KNOWN_APIS.map(api=>row(api.label,api.baseUrl,api.keyEnv));
 const ollama=row('Ollama',OLLAMA_BASE_URL,null);
 const running=backend.apiModels?.(OLLAMA_BASE_URL,null).catch(cause=>{if(!backend.agentBotModels)throw cause;return backend.agentBotModels(ollama.id);})
  .then(models=>models.some(model=>!model.kind||model.kind==='text'),()=>false)??false;
 // A paired device can't ask which keys are saved, so there a provider counts once it lists models.
 const ready=await (backend.apiKeyStatus?.(KNOWN_APIS.map(api=>api.keyEnv)).then(keys=>rows.map((_,i)=>!!keys[i]&&keys[i]!=='missing'),
  ()=>Promise.all(rows.map(api=>backend.agentBotModels?.(api.id).then(models=>models.length>0,()=>false)??false)))??[]);
 return [...rows.filter((_,i)=>ready[i]),...await running?[ollama]:[]];
}
