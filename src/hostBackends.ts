import type { Backend, HostEntry } from "./backend";
import { hostConnectionStore, type HostConnectionStore } from "./hostConnections.ts";
import { LOCAL_HOST_NAME } from "./hostFacts.ts";
import type { AgentInfo } from "./types";

export interface HostBackends {
  get(hostId?: string): Backend;
  connection(hostId?: string): HostConnectionStore;
  discover(hostId?: string): Promise<AgentInfo[]>;
  legacySession(hostId: string): Promise<unknown>;
  setHosts(hosts: HostEntry[]): void;
  dispose(hostId: string): void;
}
interface HostRuntime { backend: Backend; connection: HostConnectionStore; start(): Promise<unknown>; close(): void }
const appMethods = new Set([
  "sessionLoad", "sessionSave", "onSessionChanged", "settingsLoad", "settingsSave",
  "flagAttention", "requestCriticalAttention", "onQuitRequested", "quitHeard", "quitApp",
  "exportThread", "exportPdf", "artifactSave", "artifactOpenExternal", "onMenu", "startupFolders",
]);
const writes = new Set([
  "roomHoldPause", "roomHoldPost", "roomHoldResume", "roomHoldEdit", "roomHoldRemove",
  "refreshToolServers", "roomPost", "roomPostTo", "roomTurn", "roomDecide", "roomAnswer", "roomSetPlan", "roomSetOptions", "roomForgetAllowed", "roomAddParticipant",
  "roomUpdateParticipant", "roomRemoveParticipant", "roomClear", "roomRewind", "roomRevert", "roomPin", "roomUnpin",
  "roomFork", "roomImport", "roomCompact", "roomCurate", "roomCurateUndo", "roomDelete", "ptySpawn", "codeRunStart", "ptyWrite", "ptyResize", "saveAttachment", "copyAttachment",
  "generateImage", "importReplyImage", "libraryRemove", "libraryRename", "artifactsSave", "artifactsSaveVersioned", "answerSave",
  "monitorAssign", "monitorMessage", "monitorPause", "monitorCheckNow", "monitorResolve", "monitorSourcesUpdate",
  "botCopiesSetCheck", "worktreeAdd", "worktreeRemove", "worktreeForget", "worktreePrune",
  "providerSave", "providerRemove", "providerKeySet", "providerKeyRemove",
  "providerLoginStart", "providerLoginSubmit",
  "usagePlanReset", "autoResetsSet", "autoResetsSeen", "financeKeysSave", "financeKeysRemove", "financeLinkBegin", "financeLinkComplete", "financeLinkExchange", "financeSync", "financeItemUnlink",
]);
const rawWrites = new Set([...writes].map(key => key.replace(/[A-Z]/g, letter => "_" + letter.toLowerCase())));
rawWrites.add("deck_viewer_phone");
for (const command of ["settings_code_mode_set", "settings_reply_suggestions_set", "settings_telemetry_layer_set", "settings_agents_open_pull_requests_set", "settings_auto_compact_set", "settings_agent_copies_set", "settings_skills_set", "skill_save", "skill_delete", "skill_export", "skill_draft", "skill_test", "room_dismiss_agent_copy", "room_reply_decision_dismiss", "room_thread_git_action", "project_triage_review", "project_triage_feedback", "project_triage_dispatch_review", "project_triage_merge", "project_triage_ready", "print_grant_create", "print_grant_revoke"]) rawWrites.add(command);
for (const command of ["monitor_assign", "monitor_connect", "monitor_watch_save", "monitor_watch_stop", "monitor_message", "monitor_react", "monitor_pause", "monitor_check_now", "monitor_resolve",
  "chat_create", "sub_thread_create", "chat_update_meta", "chat_add_participant", "chat_update_participant", "chat_remove_participant",
  "chat_import", "chat_message_claim", "chat_merge_history", "chat_promote", "chat_promote_abandon",
  "personal_project_request", "personal_project_bridge",
  "personal_handoff_select", "personal_handoff_control", "personal_create", "personal_conversation_new", "personal_send", "personal_send_checked", "personal_chat_reply_checked", "personal_decide_checked", "personal_cancel_checked", "personal_transfer", "personal_ship", "personal_admin_trust_set", "personal_admin_execute", "personal_admin_undo", "personal_react", "personal_decide_always", "personal_decide", "personal_cancel", "personal_task_lifecycle", "project_task_lifecycle", "personal_todo", "personal_archive", "personal_reply_cancel", "personal_pause", "personal_schedule_cancel", "personal_watch_set", "personal_proposal_decide",
  "personal_configure", "personal_workspace_configure", "personal_project_delegate", "personal_avatar_generate", "personal_avatar_cancel", "personal_permission_set", "personal_rule_add", "personal_rule_remove", "personal_memory_add", "personal_memory_correct",
  "personal_memory_forget", "personal_notices_seen", "personal_push_register", "personal_machine_link", "personal_machine_unlink",
  "personal_machine_claim", "personal_machine_result", "personal_machine_allow", "personal_machine_copy", "personal_machine_service", "personal_execute_local",
  "project_memory_save", "project_memory_forget", "project_memory_stage", "project_memory_promote",
  "personal_browser_session", "personal_browser_take_over", "personal_browser_input",
  "browser_tab_open", "browser_tab_close", "browser_tab_control", "browser_tab_share", "browser_tab_input", "browser_tab_resize", "browser_tab_upload", "browser_tab_stop"]) rawWrites.add(command);
/** Reject unavailable execution; recovery reads and harmless PTY probes remain available. */
export function guardHostWrites(backend: Backend, connection: HostConnectionStore): Backend {
  // React effects depend on these methods (including attachment readers).
  // Keep wrappers stable while checking connection state at invocation time.
  const methods = new Map<string, { source: unknown; wrapped: (...args: unknown[]) => unknown }>();
  return new Proxy(backend, { get(target, key: string) {
    const value = target[key as keyof Backend];
    if (typeof value !== "function") return value;
    const cached = methods.get(key);
    if (cached?.source === value) return cached.wrapped;
    const wrapped = (...args: unknown[]) => {
      const status = connection.get().status.kind;
      const resize = key === "ptyResize" || (key === "call" && args[0] === "pty_resize");
      if ((writes.has(key) || (key === "call" && rawWrites.has(String(args[0])))) && status !== "connected" && !(resize && status === "resync"))
        return Promise.reject(new Error("Not connected to the host; nothing was queued."));
      return (value as (...values: unknown[]) => unknown).apply(target, args);
    };
    methods.set(key, { source: value, wrapped });
    return wrapped;
  } });
}
export function createHostBackends({ local, hosts, make }: { local: Backend; hosts: HostEntry[]; make(host: HostEntry, connection: ReturnType<typeof hostConnectionStore>): HostRuntime }): HostBackends {
  let known = new Map(hosts.filter(h => h.id !== "local").map(h => [h.id, h]));
  const runtimes = new Map<string, HostRuntime>(); const backends = new Map<string, Backend>();
  const idle = new Map<string, ReturnType<typeof hostConnectionStore>>();
  const localStore = local.host?.connection ?? hostConnectionStore("local", LOCAL_HOST_NAME);
  if (!local.host) (localStore as ReturnType<typeof hostConnectionStore>).setStatus({ kind: "connected", hostId: "local" });
  function runtime(hostId: string) {
    const host = known.get(hostId); if (!host) throw new Error("This host is unavailable or was removed.");
    let r = runtimes.get(hostId);
    if (!r) {
      if (!idle.has(hostId)) idle.set(hostId, hostConnectionStore(hostId, host.name));
      r = make(host, idle.get(hostId)!); runtimes.set(hostId, r);
      // Startup is independent; commands reject while offline rather than waiting in a queue.
      void r.start().catch(() => {});
    }
    return r;
  }
  async function connected(hostId: string) {
    const r = runtime(hostId);
    if (r.connection.get().status.kind === "connected") return r;
    await new Promise<void>((resolve, reject) => {
      let off = () => {};
      const unavailable = () => { off(); reject(new Error("The machine was unavailable when Deck opened.")); };
      const timer = setTimeout(unavailable, 20000);
      const check = () => {
        const status = r.connection.get().status;
        if (status.kind === "connected") { clearTimeout(timer); off(); resolve(); }
        else if (status.kind === "failed" || status.kind === "reconnecting") { clearTimeout(timer); unavailable(); }
      };
      off = r.connection.subscribe(check); check();
    });
    return r;
  }
  return {
    get(hostId = "local") {
      if (hostId === "local") return local;
      const r = runtime(hostId); let b = backends.get(hostId);
      if (!b) {
        const host = known.get(hostId)!;
        const guarded = guardHostWrites(r.backend, r.connection);
        const methods = new Map<string, { source: unknown; wrapped: (...args: unknown[]) => unknown }>();
        b = new Proxy(r.backend, {
          get(_target, key: string) {
            if (key === "host") return { id: hostId, name: (known.get(hostId) ?? host).name, connection: r.connection };
            if (key === "browser") return local.browser;
            if (key === "quitStopsWork") return false;
            const source = appMethods.has(key) ? local : guarded;
            const value = source[key as keyof Backend];
            if (typeof value !== "function") return value;
            const cached = methods.get(key);
            if (cached?.source === value) return cached.wrapped;
            const wrapped = (...args: unknown[]) => {
              if (key === "supports" && !known.has(hostId)) return false;
              if (!known.has(hostId)) return Promise.reject(new Error("This host was removed."));
              if (key === "call" && ["session_save", "settings_save"].includes(String(args[0]))) return Promise.reject(new Error(`App preferences are owned by ${LOCAL_HOST_NAME}.`));
              if (["roomPost", "roomPostTo", "roomTurn", "roomHoldPost"].includes(key)) {
                if (r.connection.get().status.kind !== "connected") return Promise.reject(new Error("Not connected to the host; nothing was queued."));
                if (!known.has(hostId)) return Promise.reject(new Error("This host was removed."));
                // Card guidance is always on: every turn carries it. Remote
                // settings stay owned by the remote machine and other clients.
                const next = [...args];
                const answersIndex = key === "roomHoldPost" ? 4 : key === "roomPost" ? 2 : 3;
                next[answersIndex] = true;
                return (value as (...args: unknown[]) => unknown).apply(source, next);
              }
              return (value as (...args: unknown[]) => unknown).apply(source, args);
            };
            methods.set(key, { source: value, wrapped });
            return wrapped;
          },
        });
        backends.set(hostId, b);
      }
      return b;
    },
    connection(hostId = "local") {
      if (hostId === "local") return localStore;
      if (!known.has(hostId)) throw new Error("There is no such host.");
      if (runtimes.has(hostId)) return runtimes.get(hostId)!.connection;
      if (!idle.has(hostId)) idle.set(hostId, hostConnectionStore(hostId, known.get(hostId)!.name));
      return idle.get(hostId)!;
    },
    async discover(hostId = "local") {
      const b = hostId === "local" ? local : runtime(hostId).backend;
      const c = (hostId === "local" ? localStore : runtimes.get(hostId)!.connection) as ReturnType<typeof hostConnectionStore>;
      c.setDiscovery?.("loading");
      try { const agents = await b.detectAgents(); c.setDiscovery?.("ready", agents); return agents; }
      catch (e) { c.setDiscovery?.("failed", []); throw e; }
    },
    async legacySession(hostId) { return (await connected(hostId)).backend.sessionLoad(); },
    setHosts(list) {
      known = new Map(list.filter(h => h.id !== "local").map(h => [h.id, h]));
      // A renamed server keeps its connection; only the name it shows changes.
      for (const [id, h] of known) {
        (runtimes.get(id)?.connection as { rename?(name: string): void } | undefined)?.rename?.(h.name);
        idle.get(id)?.rename(h.name);
      }
    },
    dispose(hostId) { known.delete(hostId); runtimes.get(hostId)?.close(); runtimes.delete(hostId); backends.delete(hostId); idle.delete(hostId); },
  };
}
