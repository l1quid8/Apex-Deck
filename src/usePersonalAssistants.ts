import { AlfredOutbox, DELIVERY_CAPABILITY, type DeliveryControls, type QueuedShares } from "./alfred/delivery.ts";
import { desktopActionLimits } from "./alfred/desktopActions.ts";
import { watchConversation } from "./alfred/watchConversation.ts";
import { TransferDrafts } from "./alfred/transferDraft.ts";
import { loadSharedOwner, saveSharedOwner, sameAssistant, type DeviceStorage, type SharedOwner } from "./alfred/sharedOwner.ts";
import { watchChat } from "./alfred/watchChat.ts";
import { WORKER_THREADS } from "./workerThread.ts";
import { chatWork, CHAT_WORK_CAPABILITY, isWorkStatus, workQuestion } from "./alfred/chatWork.ts";
import { checkedCancellation, checkedDecision } from "./alfred/taskControls.ts";
import { isPushAvailable, phonePlatform } from "./phone/capabilities.ts";
import { appInfoPlugin } from "./phone/appChannel.ts";
import {
  ALLOWED_PUSH_TOPICS,
  PUSH_GATEWAY_CAPABILITY,
  PUSH_GATEWAY_RETRY_MS,
  RECEIPT_REFRESH_WINDOW_SECS,
  findPushDevice,
  needsPushRegistration,
  parseHostPushInfo,
  pushGatewayPlugin,
  requestPushGatewayReceipt,
  type HostPushInfo,
  type PushReceiptGrant,
} from "./phone/pushGateway.ts";
import { readAlfredQuestion, readNotificationChoice } from "./phone/alfredQuestion.ts";
import { stageDesignContext, type CapturedDesign } from "./designContext.ts";
import { completeCommand, type BoundCommandArgs, type HostCommandArgs } from "./daemon/requests.ts";
import { useEffect, useRef, useState } from "react";
import { browserCaller } from "./browserTabs.ts";
import { subscribeToImports } from "./legacyImportRefresh.ts";
import type { Backend, HostEntry } from "./backend";
import { assistantIdentityKey, projectIdentityKey, type AssistantRef, type AssistantLook } from "./assistantIdentity.ts";
import { ASSISTANT_FOLDER, ASSISTANT_PROFILE, linkThisMacOn, requestId, runMachineBridge } from "./personalAssistant.ts";
import { machineTarget } from "./machineFolder.ts";
import type { AssistantProjectBinding } from "./assistantIdentity.ts";
import type { PersonalTask, PersonalTodo } from "./personalAssistant.ts";
import type { PersonalAssistantRecord, PersonalLane, PersonalSettings, ConnectorState, BrowserView, BrowserInput, SendblueStatus, SendblueTestReceipt } from "./personalAssistant.ts";
import { unsupported as unsupportedCommand } from "./threadMove.ts";
import { createProjectMemoryClient, PROJECT_MEMORY_CAPABILITY } from "./projectMemory.ts";
import { LOCAL_HOST_NAME } from "./hostFacts.ts";
import { readReplySteps } from "./workSteps.ts";

import type { PersonalViewContext } from "./assistantViewContext.ts";

/** A phone number as the host stores it: digits and the leading `+`. */
const digitsOnly = (value: string) => value.replace(/[^0-9+]/g, '');

type AssistantMutation =
  | "personal_archive" | "personal_cancel" | "personal_cancel_checked" | "personal_configure"
  | "personal_conversation_new" | "personal_decide" | "personal_chat_reply_checked" | "personal_decide_checked" | "personal_decide_always"
  | "personal_machine_unlink" | "personal_memory_add" | "personal_memory_correct"
  | "personal_memory_forget" | "personal_notices_seen" | "personal_pause"
  | "personal_permission_set" | "personal_react" | "personal_reply_cancel"
  | "personal_rule_add" | "personal_rule_remove" | "personal_schedule_cancel" | "personal_watch_set" | "personal_proposal_decide"
  | "personal_send" | "personal_send_checked" | "personal_task_lifecycle" | "personal_workspace_configure";

export type PersonalAssistantsOptions = {
  hosts: Pick<HostEntry, "id" | "name" | "remote" | "transport" | "ssh" | "tier" | "daemonHostId" | "hostEndpointId">[];
  hostBackend: (routeHostId: string) => Backend;
  offlineHost: (routeHostId: string) => boolean;
  open?: boolean; device?: string; bridge?: boolean;
  onOpen?: (ref: AssistantRef | null, question?: import("./phone/alfredQuestion").AlfredQuestionLink) => void;
  viewContext?: (routeHostId: string, hostId: string, owner: AssistantRef) => PersonalViewContext | undefined;
  currentThread?: (routeHostId: string, hostId: string, owner: AssistantRef) => PersonalLane["currentThread"];
  storage?: Pick<Storage, "getItem" | "setItem">;
  deviceStorage?: DeviceStorage;
  onQueuedShares?: QueuedShares;
  showChanges?: (ref: AssistantRef, grant: import("./alfred/projectLinks.ts").SharedProject, job: import("./alfred/projectLinks.ts").LinkedJob, request: string) => Promise<void>;
};
export type PersonalAssistantSummary = {
  ref: AssistantRef; name: string; hostName: string; look?: AssistantLook; shared?: boolean;
  transferLocked?: boolean;
  conversationOnly?: boolean;
  offline: boolean; revision: number; archivedAt?:number; lastSeen: number; legacy?: PersonalAssistantRecord["legacy"];
  paused: boolean; personalTasks: PersonalTask[]; taskManagerTodos?: PersonalTodo[]; schedules?: PersonalAssistantRecord["schedules"]; projects: AssistantProjectBinding[];
  /** Its service is this Mac's, so restarting that service stops its work. */
  onThisMac: boolean; events: NonNullable<PersonalAssistantRecord["events"]>;
};
type HostState = { routeHostId: string; hostId?: string; name: string; state: "ready" | "empty" | "offline" | "unsupported" | "error"; listedAfter?: number; problem?: string };
function assistantCapabilities(route: Backend) {
  return { delivery: route.supports?.(DELIVERY_CAPABILITY), chatWork: route.supports?.(CHAT_WORK_CAPABILITY) };
}
type Row = { delivery?: boolean; chatWork?: boolean; ref: AssistantRef; routeHostId: string; route: Backend; assistant: PersonalAssistantRecord; epoch: number; written: number; liveStarted?: number; lastSeen: number };
const selectionKey = "apex.personal-assistant.selection.v1";
const message = (error: unknown) => error instanceof Error ? error.message : String(error);

function transferLocked(assistant: PersonalAssistantRecord) {
  return assistant.ownerTransfer?.phase === "frozen" || assistant.ownerTransfer?.phase === "released";
}

/** Task tombstones live in a separate protected ledger. Adopt newer derived
 * lifecycle data without letting an equal-revision list replace editor settings. */
function newerAssistant(row: Row | undefined, next: PersonalAssistantRecord, started: number) {
  const liveStarted = Math.max(started, row?.liveStarted ?? row?.written ?? 0);
  if (!row) return { assistant: next, liveStarted };
  const previous = row.assistant;
  const oldLifecycle = previous.taskLifecycleSnapshotRevision ?? 0, newLifecycle = next.taskLifecycleSnapshotRevision ?? 0;
  const live = newLifecycle === oldLifecycle && started === liveStarted;
  const liveChanged = live && next.revision === previous.revision &&
    JSON.stringify(next.delegatedWork) !== JSON.stringify(previous.delegatedWork);
  if (next.revision <= previous.revision && newLifecycle <= oldLifecycle && !liveChanged) return { assistant: previous, liveStarted };
  const base = next.revision > previous.revision ? next : previous;
  const lifecycle = newLifecycle > oldLifecycle || live ? next : previous;
  const assistant = { ...base, delegatedWork: lifecycle.delegatedWork, deletedDelegatedTasks: lifecycle.deletedDelegatedTasks, purgedDelegatedTaskIds: lifecycle.purgedDelegatedTaskIds, taskLifecycleSnapshotRevision: lifecycle.taskLifecycleSnapshotRevision };
  return { assistant, liveStarted };
}

/** A single store owns all host routes. View selection is never an execution owner. */
export class PersonalAssistantsCollection {
  private options: PersonalAssistantsOptions;
  private rows = new Map<string, Row>();
  private readonly answerWatch = watchChat();
  private outbox: AlfredOutbox;
  private transferDrafts: TransferDrafts;
  private designAttachments = new WeakMap<Backend, Map<string, Promise<string>>>();
  private hosts = new Map<string, HostState>();
  private selected: AssistantRef | null = null;
  private saved: AssistantRef | null = null;
  private shared: SharedOwner | null;
  private pendingNotification: AssistantRef | null = null;
  private pendingAfter = 0;
  private listeners = new Set<() => void>();
  private polls = new Map<string, number>();
  private watching = false;
  private stopped = false;
  private observers = new Map<string, ReturnType<typeof watchConversation> & { route: Backend; name: string }>();
  private clock = 0;
  private bridges = new Set<string>();
  private pushRegistered = new Set<string>();
  private pushRegisterInFlight = new Set<string>();
  private pushHostInfoCache = new WeakMap<Backend, Map<string, Promise<HostPushInfo | null>>>();
  private pushReceiptCache = new Map<string, PushReceiptGrant>();
  private pushReceiptInFlight = new Map<string, Promise<PushReceiptGrant | null>>();
  private pushReceiptRetryAfter = new Map<string, number>();
  private lastSentPushReceipt = new Map<string, string>();
  private pushRegisteredFallback = new Map<string, string>();
  private pushTopicPromise?: Promise<string | undefined | null>;
  private token?: string;
  private zones = new Set<string>();
  localHostId?: string;

  constructor(options: PersonalAssistantsOptions) {
    this.options = options;
    this.shared = loadSharedOwner(options.deviceStorage);
    this.outbox = new AlfredOutbox(options.deviceStorage, (ids, status) => this.options.onQueuedShares?.(ids, status));
    this.transferDrafts = new TransferDrafts(options.device === "phone", options.deviceStorage);
    this.selected = this.shared?.ref ?? null;
    try {
      const value = this.storage()?.getItem(selectionKey);
      if (value) { const ref = JSON.parse(value); assistantIdentityKey(ref); this.saved = ref; }
    } catch { /* Storage can be disabled. */ }
  }
  update(options: PersonalAssistantsOptions) { this.options = options; }
  private storage() { return this.options.storage ?? (typeof sessionStorage === "undefined" ? undefined : sessionStorage); }
  subscribe = (listener: () => void) => { this.listeners.add(listener); return () => { this.listeners.delete(listener); }; };
  private published = "";
  private emit(poll = false) {
    // Keep freshness timestamps for offline displays, but don't wake the entire
    // desktop for a heartbeat. newerAssistant gates content on these revisions.
    const key = JSON.stringify([
      this.selected, this.shared, this.pendingNotification, this.localHostId, this.outbox.revision,
      [...this.hosts.values()].map(h => [h.routeHostId, h.hostId, h.name, h.state, h.problem]),
      [...this.rows.values()].map(row => [row.epoch, row.delivery, row.assistant.revision,
        row.assistant.taskLifecycleSnapshotRevision, row.assistant.delegatedWork, this.offline(row)]),
    ]);
    if (poll && key === this.published) return;
    this.published = key;
    for (const listener of this.listeners) listener();
  }
  private clearShared() {
    try { saveSharedOwner(null, this.options.deviceStorage); } catch {}
    this.shared = null;
  }
  private sharedOwner(row: Row): SharedOwner {
    const event = row.assistant.counters?.event;
    return {
      ref: { ...row.ref }, routeId: row.routeHostId, name: row.assistant.name,
      ownerAttempt: row.assistant.ownerTransfer?.attempt,
      hostName: this.hosts.get(row.routeHostId)?.name ?? row.routeHostId,
      ...(row.delivery && !this.sendProblem(row) && event != null && Number.isSafeInteger(event) && event >= 0
        ? { queueAfterEvent: event } : {}),
    };
  }
  private transferPeer(row: Row): Row | undefined {
    const link = row.assistant.ownerTransfer;
    if (!link?.attempt || this.offline(row)) return;
    const phase = { frozen: "active", released: "restored", active: "frozen", restored: "released" }[link.phase];
    const peer = this.rows.get(assistantIdentityKey(link.peer));
    const reverse = peer?.assistant.ownerTransfer;
    if (peer && !this.offline(peer) && row.ref.hostId !== peer.ref.hostId && phase && reverse?.phase === phase
        && reverse.attempt === link.attempt && assistantIdentityKey(reverse.peer) === assistantIdentityKey(row.ref)
        && (row.assistant.archivedAt == null) !== (peer.assistant.archivedAt == null)) return peer;
  }
  private choose() {
    if (this.shared) {
      const pinned = this.rows.get(assistantIdentityKey(this.shared.ref));
      if (pinned?.assistant.archivedAt != null && pinned.assistant.ownerTransfer) {
        const destination = this.transferPeer(pinned);
        const previous = this.shared;
        const next = destination ? this.sharedOwner(destination) : { ...previous, queueAfterEvent: undefined };
        if (destination && sameAssistant(this.selected, previous.ref)) {
          this.selected = destination.ref;
          this.persist(destination.ref);
        }
        this.shared = next;
        try {
          if (sameAssistant(loadSharedOwner(this.options.deviceStorage)?.ref, previous.ref)) saveSharedOwner(next, this.options.deviceStorage);
        } catch {}
      } else if (pinned?.assistant.archivedAt != null) this.clearShared();
      else if (pinned && !this.offline(pinned)) {
        const next = this.sharedOwner(pinned);
        if (this.shared.routeId !== next.routeId || this.shared.name !== next.name || this.shared.hostName !== next.hostName
          || this.shared.queueAfterEvent !== next.queueAfterEvent || this.shared.ownerAttempt !== next.ownerAttempt) {
          this.shared = next;
          try {
            if (sameAssistant(loadSharedOwner(this.options.deviceStorage)?.ref, next.ref)) saveSharedOwner(next, this.options.deviceStorage);
          } catch {}
        }
      }
    }
    if (this.pendingNotification) {
      const pending = this.rows.get(assistantIdentityKey(this.pendingNotification));
      if (pending?.assistant.archivedAt!=null) { this.pendingNotification=null; }
      else if (pending) { this.selected = { ...pending.ref }; this.persist(this.selected); this.pendingNotification = null; }
      else {
        const hosts = this.options.hosts.map(host => this.hosts.get(host.id));
        const authoritative = (host: HostState | undefined) => !!host && (host.listedAfter ?? -1) >= this.pendingAfter && (host.state === "ready" || host.state === "empty");
        if (hosts.some(host => authoritative(host) && host?.hostId === this.pendingNotification?.hostId)
          || (hosts.length > 0 && hosts.every(authoritative))) this.pendingNotification = null;
      }
    }
    if (this.selected && this.rows.get(assistantIdentityKey(this.selected))?.assistant.archivedAt==null && this.rows.has(assistantIdentityKey(this.selected))) return;
    if (this.shared) {
      const pinned = this.rows.get(assistantIdentityKey(this.shared.ref));
      this.selected = pinned?.assistant.archivedAt != null ? null : this.shared.ref;
      return;
    }
    const desired = this.saved && this.rows.get(assistantIdentityKey(this.saved));
    if (desired?.assistant.archivedAt != null && transferLocked(desired.assistant)) {
      this.selected = this.transferPeer(desired)?.ref ?? null;
      if (this.selected) this.persist(this.selected);
      return;
    }
    this.selected = (desired?.assistant.archivedAt==null?desired?.ref:undefined) ?? [...this.rows.values()].find(row=>row.assistant.archivedAt==null)?.ref ?? null;
    if (this.selected) this.persist(this.selected);
  }
  private persist(ref: AssistantRef) { this.saved = { ...ref }; try { this.storage()?.setItem(selectionKey, JSON.stringify(ref)); } catch { /* Optional session persistence. */ } }
  hasQueuedShare = (id: string) => this.outbox.hasQueuedShare(id);
  forgetRoute = (routeId: string, knownOwners: readonly string[] = []) => {
    this.stopRoute(routeId);
    const cleared = this.outbox.forget(routeId, knownOwners, this.options.hosts.map(h => h.id));
    const removedHosts = new Set(knownOwners);
    if (this.shared) {
      const other = [...this.hosts.values()].some(h => h.routeHostId !== routeId && h.hostId === this.shared?.ref.hostId
        && this.options.hosts.some(candidate => candidate.id === h.routeHostId));
      if (!other && (this.shared.routeId === routeId || knownOwners.includes(this.shared.ref.hostId))) this.clearShared();
    }
    if (this.pendingNotification && knownOwners.includes(this.pendingNotification.hostId)) this.pendingNotification = null;
    this.hosts.delete(routeId);
    for (const [key, row] of this.rows) {
      if (row.routeHostId === routeId || (knownOwners.includes(row.ref.hostId) && !this.options.hosts.some(h => h.id === row.routeHostId))) {
        removedHosts.add(row.ref.hostId);
        this.rows.delete(key);
      }
    }
    const draftsCleared = this.transferDrafts.forget(removedHosts);
    this.choose();
    this.emit();
    return cleared && draftsCleared;
  };
  unshare = (ref: AssistantRef) => {
    if (!sameAssistant(ref, this.shared?.ref)) throw new Error("The default assistant has changed. Reopen its settings.");
    saveSharedOwner(null, this.options.deviceStorage);
    this.shared = null;
    this.choose();
    this.emit();
  };
  select = (ref: AssistantRef) => {
    const row = this.rows.get(assistantIdentityKey(ref));
    if (sameAssistant(ref, this.shared?.ref) && (!row || (row.assistant.archivedAt != null && row.assistant.ownerTransfer))) {
      this.selected = row ? null : { ...ref };
      this.pendingNotification = null;
      this.emit();
      return;
    }
    if (row && transferLocked(row.assistant)) throw new Error("This is a read-only transfer copy.");
    if (!row || row.assistant.archivedAt!=null) throw new Error("That assistant is removed. Restore it from Archived assistants first.");
    this.pendingNotification = null; this.selected = { ...row.ref }; this.persist(this.selected); this.emit();
  };
  private offline(row: Row) {
    try {
      return !this.options.hosts.some(h => h.id === row.routeHostId) || this.options.offlineHost(row.routeHostId)
        || this.options.hostBackend(row.routeHostId) !== row.route || this.owner(row.route) !== row.ref.hostId
        || this.hosts.get(row.routeHostId)?.state === "offline" || this.hosts.get(row.routeHostId)?.state === "error" || this.hosts.get(row.routeHostId)?.state === "unsupported";
    } catch { return true; }
  }
  private summary(row:Row):PersonalAssistantSummary { return {ref:{...row.ref},name:row.assistant.name,legacy:row.assistant.legacy,look:row.assistant.look,revision:row.assistant.revision,archivedAt:row.assistant.archivedAt,transferLocked:transferLocked(row.assistant),conversationOnly:!!row.chatWork && !!row.assistant.counters,hostName:this.hosts.get(row.routeHostId)?.name??row.routeHostId,offline:this.offline(row),paused:!!row.assistant.paused,personalTasks:row.assistant.tasks,taskManagerTodos:row.assistant.taskManagerTodos,schedules:row.assistant.schedules,projects:row.assistant.projects??[],onThisMac:this.options.hosts.some(h=>h.id===row.routeHostId&&!h.remote),events:row.assistant.events??[],lastSeen:row.lastSeen}; }
  private offlineTarget(owner: SharedOwner) {
    const { ref, routeId } = owner;
    if (this.stopped || !sameAssistant(this.selected, ref) || !sameAssistant(this.shared?.ref, ref)
      || this.shared?.routeId !== routeId || this.rows.has(assistantIdentityKey(ref))
      || this.hosts.get(routeId)?.state !== "offline" || this.accessProblem(this.options.hosts.find(h => h.id === routeId))) return false;
    try { return this.options.offlineHost(routeId); }
    catch { return false; }
  }
  private queueOffline(owner: SharedOwner, text: string) {
    const saved = loadSharedOwner(this.options.deviceStorage);
    if (!saved || !sameAssistant(saved.ref, owner.ref) || saved.routeId !== owner.routeId
      || saved.ownerAttempt !== owner.ownerAttempt || saved.queueAfterEvent === undefined || !this.offlineTarget(owner))
      throw new Error("This conversation changed. Reopen it before queuing a message.");
    if (!text.trim()) throw new Error("Enter a message first.");
    this.outbox.add(saved.routeId, {
      expectedHostId: saved.ref.hostId, assistantId: saved.ref.assistantId, afterEvent: saved.queueAfterEvent,
      requestId: requestId(this.options.device ?? "mac"), text,
    }, undefined, saved.ownerAttempt);
    this.emit();
  }
  snapshot = () => {
    const assistants = [...this.rows.values()].filter(row => row.assistant.archivedAt == null).map(row => this.summary(row));
    const shared = this.shared && { ...this.shared, ref: { ...this.shared.ref } };
    const roster = assistants.map(row => ({ ...row, shared: sameAssistant(shared?.ref, row.ref) }));
    if (shared && !roster.some(row => row.shared)) {
      roster.unshift({ ref: shared.ref, name: shared.name, hostName: shared.hostName, shared: true,
        offline: true, revision: 0, lastSeen: 0, paused: false, onThisMac: false,
        personalTasks: [], projects: [], events: [] });
    }
    const unavailableQueues = this.options.device !== "phone" ? [] : this.outbox.pendingOwners(new Set(this.options.hosts.map(host => host.id)))
      .filter(({ref}) => !this.rows.has(assistantIdentityKey(ref)) && !sameAssistant(ref, shared?.ref))
      .map(({ref, requests}) => ({
        ref, count: requests.size,
        review: () => {
          const delivery = this.deliveryControls(ref);
          return { ...delivery, pending: delivery.pending.filter(row => requests.has(row.id)) };
        },
      }));
    return {
      assistants, shared, roster, unavailableQueues, sharedDelivery: shared ? this.deliveryControls(shared.ref) : undefined,
      queueOffline: shared?.queueAfterEvent !== undefined && this.offlineTarget(shared)
        ? (text: string) => this.queueOffline(shared, text) : undefined,
      archivedAssistants: [...this.rows.values()].filter(row => row.assistant.archivedAt != null).map(row => this.summary(row)),
      selected: this.selected ? { ...this.selected } : null,
      hosts: [...this.hosts.values()],
      localHostId: this.localHostId,
    };
  };
  /** Only authenticated welcome identity can bind a transport alias such as `local`. */
  private owner(route: Backend): string {
    const status = route.host?.connection.get().status;
    if (status?.kind !== "connected" || !status.hostId || status.hostId === "local") throw new Error("The machine's connected identity is unavailable. Reconnect to verify its owner.");
    return status.hostId;
  }
  private validate(assistant: PersonalAssistantRecord, hostId: string) {
    if (!assistant || assistant.hostId !== hostId || !assistant.id || !Number.isFinite(assistant.revision)) throw new Error("The assistant record does not match the authenticated machine owner identity.");
    assistantIdentityKey({ hostId, assistantId: assistant.id });
    if (assistant.ownerTransfer) {
      assistantIdentityKey(assistant.ownerTransfer.peer);
      if (typeof assistant.ownerTransfer.attempt !== "string" || !assistant.ownerTransfer.attempt || assistant.ownerTransfer.peer.hostId === hostId) throw new Error("Invalid transfer identity.");
    }
  }
  private invalidate(routeId: string) {
    this.polls.set(routeId, (this.polls.get(routeId) ?? 0) + 1);
  }
  private stopRoute(routeId: string) {
    this.invalidate(routeId);
    this.observers.get(routeId)?.stop();
    this.observers.delete(routeId);
  }
  syncRoutes = () => {
    if (!this.watching) return;
    const current = new Set(this.options.hosts.map(h => h.id));
    for (const id of this.observers.keys()) if (!current.has(id)) this.stopRoute(id);
    for (const { id, name } of this.options.hosts) {
      const old = this.observers.get(id);
      let route: Backend;
      try { route = this.options.hostBackend(id); }
      catch { if (old) this.stopRoute(id); continue; }
      if (old?.route === route && old.name === name) continue;
      if (old) this.stopRoute(id);
      const observer = watchConversation(route, {
        visible: () => this.options.device !== "phone" || typeof document === "undefined" || !document.hidden,
        seen: change => {
          const status = route.host?.connection.get().status;
          if (status?.kind !== "connected" || !change?.assistantId || !Number.isSafeInteger(change.revision)) return false;
          try {
            const row = this.rows.get(assistantIdentityKey({ hostId: status.hostId, assistantId: change.assistantId }));
            return row?.route === route && !this.offline(row) && row.assistant.revision >= change.revision;
          } catch { return false; }
        },
        disconnected: () => {
          this.invalidate(id);
          this.hosts.set(id, { routeHostId: id, name, state: "offline" });
          this.emit(true);
        },
        read: async () => {
          await this.refreshHosts(id);
          if (this.observers.get(id)?.route === route) void this.syncTimezones();
        },
      });
      this.observers.set(id, { ...observer, route, name });
    }
  };
  watch = () => {
    this.stopped = false;
    this.watching = true;
    this.syncRoutes();
    const wake = () => {
      if (typeof document !== "undefined" && document.hidden) return;
      const existing = [...this.observers.values()];
      this.syncRoutes();
      for (const observer of existing) observer.refresh();
    };
    const imports = subscribeToImports(wake);
    const doc = typeof document === "undefined" ? undefined : document;
    const win = typeof window === "undefined" ? undefined : window;
    doc?.addEventListener("visibilitychange", wake);
    const syncOutbox = (event: StorageEvent) => {
      try { if (this.outbox.sync(event.key)) this.emit(); }
      catch { return; }
    };
    win?.addEventListener("storage", syncOutbox);
    win?.addEventListener("pageshow", wake);
    return () => {
      this.stopped = true;
      this.watching = false;
      imports();
      doc?.removeEventListener("visibilitychange", wake);
      win?.removeEventListener("storage", syncOutbox);
      win?.removeEventListener("pageshow", wake);
      for (const id of this.observers.keys()) this.stopRoute(id);
    };
  };
  refresh = () => this.refreshHosts();
  private refreshHosts = async (only?: string) => {
    const options = this.options;
    await Promise.all(options.hosts.filter(h => only === undefined || h.id === only).map(async host => {
      const ticket = (this.polls.get(host.id) ?? 0) + 1; this.polls.set(host.id, ticket);
      const started = ++this.clock;
      let route: Backend | undefined;
      const current = () => {
        try { return this.polls.get(host.id) === ticket && this.options.hosts.some(h => h.id === host.id) && (!route || this.options.hostBackend(host.id) === route); }
        catch { return false; }
      };
      try {
        if (options.offlineHost(host.id)) { this.hosts.set(host.id, { routeHostId: host.id, name: host.name, state: "offline" }); return; }
        route = options.hostBackend(host.id);
        const connection = route.host?.connection.get().status;
        const ownerAtStart = connection?.kind === "connected" ? connection.hostId : undefined;
        // Calling personal_list may establish the initial connection; read welcome afterward.
        const list = await route.call<PersonalAssistantRecord[]>("personal_list", {});
        if (!current()) return;
        const hostId = this.owner(route);
        if (ownerAtStart && ownerAtStart !== hostId) return;
        if (!Array.isArray(list)) throw new Error("The machine returned an invalid assistant list.");
        list.forEach(assistant => this.validate(assistant, hostId));
        const keys = new Set(list.map(assistant => assistantIdentityKey({ hostId, assistantId: assistant.id })));
        for (const [key, row] of this.rows) if (row.routeHostId === host.id && !keys.has(key) && row.written <= started) this.rows.delete(key);
        for (const assistant of list) {
          const ref = { hostId, assistantId: assistant.id }, key = assistantIdentityKey(ref), old = this.rows.get(key);
          if (old && old.routeHostId !== host.id && !this.offline(old)) continue;
          const prior = old?.assistant.ownerTransfer, move = assistant.ownerTransfer;
          const changedMove = prior?.attempt !== move?.attempt || prior?.phase !== move?.phase
            || (prior && move && !sameAssistant(prior.peer, move.peer));
          const rebound = old && (old.route !== route || old.routeHostId !== host.id || changedMove);
          const { assistant: merged, liveStarted } = newerAssistant(old, assistant, started);
          const latest = changedMove && old?.assistant.revision === assistant.revision ? { ...merged, ownerTransfer: move } : merged;
          this.rows.set(key, { ref, routeHostId: host.id, route, ...assistantCapabilities(route), assistant: latest, liveStarted, epoch: !rebound && old ? old.epoch : ++this.clock, written: old?.written ?? 0, lastSeen: Date.now() });
        }
        this.hosts.set(host.id, { routeHostId: host.id, hostId, name: host.name, state: list.length ? "ready" : "empty", listedAfter: started });
        if (!host.remote) this.localHostId = hostId;
        for (const key of keys) {
          const row = this.rows.get(key);
          if (!row || row.route !== route || row.routeHostId !== host.id) continue;
          const peer = this.transferPeer(row);
          if (peer) this.transferDrafts.verify(row.assistant.archivedAt != null ? peer.assistant : row.assistant);
          this.outbox.reconcile(row.assistant, host.name, peer?.ref);
          if (peer?.assistant.archivedAt != null) this.outbox.reconcile(peer.assistant, this.hosts.get(peer.routeHostId)?.name, row.ref);
          this.deliver(row.ref);
        }
        this.transferDrafts.observe(hostId, list);
      } catch (error) {
        if (!current()) return;
        const unsupported = /unknown variant|personal_list.*not supported/i.test(message(error));
        this.hosts.set(host.id, { routeHostId: host.id, name: host.name, state: unsupported ? "unsupported" : "error", problem: unsupported ? "Update this machine's service to use personal assistants." : message(error) });
      }
    }));
    this.choose(); this.emit(true);
    if (this.token) await this.registerPushToken(this.token);
  };
  private deliveryControls(ref: AssistantRef): DeliveryControls {
    const change = (id: string, action: "discard" | "retry") => {
      this.outbox.change(ref, id, action);
      this.emit();
      const row = this.rows.get(assistantIdentityKey(ref));
      if (row && !this.offline(row)) void this.refreshHosts(row.routeHostId);
    };
    return {
      pending: this.outbox.list(ref),
      retry: id => change(id, "retry"),
      discard: id => change(id, "discard"),
    };
  }
  private accessProblem(host: PersonalAssistantsOptions["hosts"][number] | undefined) {
    if (!host) return "This machine is no longer available.";
    if (host.tier === "read_only") return "This paired device has read-only access. Sending requires chat access.";
    if (host.remote && host.transport !== "paired" && host.ssh)
      return "Pair this machine to send Alfred messages. An SSH connection only supports reading this chat.";
  }
  private sendProblem(row: Row) {
    const host = this.options.hosts.find(entry => entry.id === row.routeHostId);
    const access = this.accessProblem(host);
    if (access) return access;
    if (host?.remote && host.transport === "paired" && this.options.device !== "phone" &&
        (!row.delivery || !row.assistant.counters || (!this.offline(row) && !row.route.supports?.(DELIVERY_CAPABILITY))))
      return "Update Deck on the paired machine to send Alfred messages from this computer.";
  }
  private deliver(ref: AssistantRef) {
    void this.outbox.deliver(ref, () => {
      const bound = this.captured(ref);
      if (this.stopped || !bound || this.offline(bound.row)) return;
      if (this.accessProblem(this.options.hosts.find(host => host.id === bound.row.routeHostId))) return;
      return {
        afterEvent: bound.row.assistant.counters?.event,
        ownerAttempt: bound.row.assistant.ownerTransfer?.attempt,
        hostName: this.hosts.get(bound.row.routeHostId)?.name,
        supported: bound.route.supports?.(DELIVERY_CAPABILITY) === true,
        submit: ({assistantId: _, ...args}) => bound.afterResult("personal_send_checked", args),
      };
    }, () => this.emit());
  }
  private followReply(row: Row, eventId: string, requestId: string) {
    const { routeHostId, route, epoch } = row;
    const observer = this.observers.get(routeHostId);
    if (observer?.route !== route) return;
    const key = assistantIdentityKey(row.ref);
    observer.followReply(() => {
      const current = this.rows.get(key);
      if (!this.options.open || current?.epoch !== epoch || current.assistant.archivedAt != null || this.offline(current)) return false;
      const event = current.assistant.events?.find(e => e.id === eventId && e.requestId === requestId);
      return event?.source?.kind === "human" && (event.state === "received" || event.state === "processing");
    });
  }
  private acceptMutation(key: string, current: Row, result: PersonalAssistantRecord, started: number) {
    const ownerTransfer = current.assistant.ownerTransfer;
    const next = ownerTransfer && !result.ownerTransfer ? { ...result, ownerTransfer } : result;
    const update = newerAssistant(current, next, started);
    const written = update.assistant === current.assistant ? current.written : ++this.clock;
    this.rows.set(key, { ...current, ...update, written });
    return update.assistant;
  }
  private captured(ref: AssistantRef, allowArchived=false) {
    const key = assistantIdentityKey(ref), row = this.rows.get(key);
    if (!row || (!allowArchived && row.assistant.archivedAt!=null)) return null;
    const route = row.route, epoch = row.epoch;
    const need = () => {
      const current = this.rows.get(key);
      if (!current || current.epoch !== epoch || (!allowArchived && current.assistant.archivedAt!=null)) throw new Error("That assistant was removed or is no longer available.");
      if (this.offline(current)) throw new Error("This assistant's machine is offline.");
      if (this.options.hostBackend(row.routeHostId) !== route || this.owner(route) !== row.ref.hostId) throw new Error("This assistant's machine identity changed. Refresh before trying again.");
      return row.ref.assistantId;
    };
    const afterResult = async (...request: BoundCommandArgs<AssistantMutation, "assistantId">) => {
      const assistantId = need();
      const started = ++this.clock;
      const result = await route.call<{ assistant: PersonalAssistantRecord; eventId?: string }>(...completeCommand<AssistantMutation, "assistantId">(request, { assistantId }));
      this.validate(result?.assistant, row.ref.hostId);
      if (result.assistant.id !== assistantId) throw new Error("The host returned a different assistant owner.");
      const current = this.rows.get(key);
      if (current?.epoch === epoch) {
        const assistant = this.acceptMutation(key, current, result.assistant, started);
        if (assistant !== current.assistant) {
          this.outbox.reconcile(assistant, this.hosts.get(current.routeHostId)?.name);
          this.choose();
          this.emit();
        }
        if (result.eventId && (request[0] === "personal_send" || request[0] === "personal_send_checked")) {
          this.followReply(current, result.eventId, request[1].requestId);
        }
      }
      return result;
    };
    const after = async (...request: BoundCommandArgs<AssistantMutation, "assistantId">) => { await afterResult(...request); };
    return { key, row, route, need, after, afterResult, epoch };
  }
  private actionLimits(row: Row) {
    return desktopActionLimits(row.routeHostId, this.options.bridge === true && this.options.device !== "phone");
  }
  lane = (ref: AssistantRef): PersonalLane | null => {
    const bound = this.captured(ref); if (!bound) return null;
    const { key, row, route, need, after, afterResult, epoch } = bound;
    const savedHost = this.options.hosts.find(entry => entry.id === row.routeHostId);
    const actionLimits = this.actionLimits(row);
    const settingsReadOnly = actionLimits?.settings;
    const canControlTasks = () => {
      const host = this.options.hosts.find(entry => entry.id === row.routeHostId);
      return !!host && (!host.remote || (host.transport === "paired" && host.tier === "full"
        && (this.options.device === "phone" || host.daemonHostId === row.ref.hostId)));
    };
    const canSupplyCopy = !!savedHost?.remote && route.supports?.("alfred_machine_v2") === true && canControlTasks();
    const machineFolder = this.options.bridge
      ? machineTarget(savedHost, this.localHostId, row.assistant, route.supports?.("alfred_machine_v2") === true)
      : undefined;
    const projectAccess = savedHost?.remote && route.supports?.("alfred_remote_projects_v1") === true
      && (this.options.device === "phone" || (savedHost.transport === "paired" && savedHost.tier === "full" && savedHost.daemonHostId === row.ref.hostId));
    const request = () => requestId(this.options.device ?? "mac");
    const sendProblem = this.sendProblem(row);
    const call = <T,>(...request: HostCommandArgs): Promise<T> => { need(); return route.call<T>(...request); };
    const attachment = async (work: () => Promise<string>) => { need(); const result = await work(); if (this.rows.get(key)?.epoch !== epoch) throw new Error("The attachment's assistant was removed while saving."); return result; };
    const checkedTasks = route.supports?.("alfred_task_controls_v1") === true;
    const taskControls = checkedTasks && canControlTasks();
    const actOnTask = async (send: () => Promise<void>) => {
      try {
        need();
        if (!taskControls || !canControlTasks() || route.supports?.("alfred_task_controls_v1") !== true) throw new Error("Reconnect and review the current task.");
        await send();
      } catch (error) {
        void this.refresh();
        throw error;
      }
    };
    const decide = (decisionId: string, paramsHash: string, approve: boolean) => checkedTasks
      ? actOnTask(() => after("personal_decide_checked", { requestId: request(), ...checkedDecision(row.assistant, decisionId, paramsHash, approve) }))
      : after("personal_decide", { requestId: request(), decisionId, paramsHash, approve });
    const expectedMemoryRevision = row.assistant.revision;
    const memoryRevision = () => route.supports?.(PROJECT_MEMORY_CAPABILITY) === true ? { expectedRevision: expectedMemoryRevision } : {};
    const projectMemory = route.supports?.(PROJECT_MEMORY_CAPABILITY) !== true ? undefined : createProjectMemoryClient({
      assistant: { ...row.ref }, route, writeProblem: actionLimits?.memory, assertAvailable: () => { need(); },
      assertBinding: project => {
        const identity = projectIdentityKey(project);
        if (!this.rows.get(key)?.assistant.projects?.some(binding => projectIdentityKey(binding.project) === identity)) throw new Error("This project is no longer assigned to this assistant. Refresh its projects before reading memory.");
      },
    });
    const sendContext = async (captured?: CapturedDesign) => {
      if (captured && captured.host !== row.ref.hostId) throw new Error("This design belongs to another machine.");
      if (captured && route.supports?.("design_context_v1") !== true) throw new Error("Update the assistant host to send the open design.");
      if (route.supports?.("assistant_live_context_v1") !== true) return {};
      const value = this.options.viewContext?.(row.routeHostId, row.ref.hostId, row.ref);
      const view = value?.hostId === row.ref.hostId ? {
        hostId: value.hostId, focusedThreadId: value.focusedThreadId,
        openThreadIds: value.openThreadIds.slice(0, 64),
        ...(value.followedThreadIds ? {followedThreadIds: value.followedThreadIds.slice(0, 64)} : {}),
      } : undefined;
      if (!captured) return view ? { viewContext: view } : {};
      // A repeated send reuses the exact file already pinned for this owner.
      const saved = this.designAttachments.get(route) ?? new Map<string, Promise<string>>();
      this.designAttachments.set(route, saved);
      const design = await stageDesignContext(captured, (name, bytes) => {
        const id = JSON.stringify([key, name]);
        const existing = saved.get(id);
        if (existing) return existing;
        const put = attachment(() => route.saveAttachment(need(), name, bytes)).catch(error => {
          saved.delete(id);
          throw error;
        });
        if (saved.size >= 256) saved.delete(saved.keys().next().value!);
        saved.set(id, put);
        return put;
      });
      return { viewContext: { ...view, hostId: row.ref.hostId, design: { ...design, explicitlyAttached: true } } };
    };
    const paired = savedHost?.remote === true && savedHost.transport === "paired";
    const checked = paired && row.delivery && !!row.assistant.counters;
    const legacyPhone = paired && this.options.device === "phone" && !row.delivery && !route.supports?.("alfred_reply_stop_v1");
    const replyProblem = () => {
      const host = this.options.hosts.find(entry => entry.id === row.routeHostId);
      if (!host || this.accessProblem(host) || (host.transport === "paired") !== paired ||
          (host.remote && this.options.bridge && !paired) ||
          (paired && (host.tier !== "full" || (this.options.device !== "phone" && host.daemonHostId !== row.ref.hostId))))
        return "Calls and stopping replies require a full connection to the original machine.";
      if (legacyPhone && (route.supports?.(DELIVERY_CAPABILITY) || route.supports?.("alfred_reply_stop_v1")))
        return "Refresh this conversation before starting another call.";
      if (!route.supports?.("assistant_voice_v1") || (paired && !legacyPhone && (!checked || !route.supports(DELIVERY_CAPABILITY) || !route.supports("alfred_reply_stop_v1"))))
        return "Update Deck on the paired machine to make calls and stop replies.";
    };
    const unavailable = replyProblem();
    const sendNow = async (requestId: string, text: string, context: Awaited<ReturnType<typeof sendContext>> = {}) => {
      need();
      const current = this.rows.get(key)!;
      const problem = this.sendProblem(current);
      if (problem) throw new Error(problem);
      if (!checked) return afterResult("personal_send", { requestId, text, ...context });
      if (!current.assistant.counters || !route.supports?.(DELIVERY_CAPABILITY))
        throw new Error("Reconnect to the original machine before sending.");
      return afterResult("personal_send_checked", { expectedHostId:row.ref.hostId, afterEvent:current.assistant.counters.event, requestId, text, ...context });
    };
    const requestProject: NonNullable<PersonalLane["requestProject"]> = async (grantId, request) => {
      const assistantId = need();
      const receipt = await call<{ kind: string }>("personal_project_request", { assistantId, expectedHostId: row.ref.hostId, grantId, request });
      if (receipt?.kind !== "accepted") throw new Error("Check the status on the original computer before trying again.");
      need(); await this.refresh();
    };
    const supportsChatWork = () => route.supports?.(CHAT_WORK_CAPABILITY) === true && canControlTasks();
    const supportsWorkActions = () => canControlTasks() && route.supports?.(WORKER_THREADS) === true
      && route.supports?.("assistant_conversation_handoff_v1") === true && route.supports?.("assistant_task_lifecycle_v1") === true;
    const manageChatWork: NonNullable<PersonalLane["manageChatWork"]> = async (action, work) => {
      const assistantId = need();
      const current = this.rows.get(key)!;
      const assistant = current.assistant;
      const matches = assistant.delegatedWork?.filter(link => link.taskId === work.taskId);
      const live = matches?.length === 1 ? matches[0] : undefined;
      if (!live || !supportsWorkActions() || this.stopped || transferLocked(assistant) || current.route !== route ||
          assistant.revision !== row.assistant.revision || live.sourceEventId !== work.sourceEventId ||
          live.revision !== work.revision || live.executionThreadId !== work.executionThreadId ||
          live.deleted !== work.deleted || !Number.isSafeInteger(live.revision) || live.revision < 0 ||
          !(action === "stop" ? live.canStop && !live.deleted :
            action === "delete" ? live.canRemove && !live.deleted : action === "restore" && live.deleted)) {
        throw new Error("Refresh this conversation and check the latest work before trying again.");
      }
      const expected = { expectedHostId: row.ref.hostId, expectedRevision: assistant.revision };
      if (action === "stop") {
        const result = await call<import('./personalAssistant').HandoffControlReceipt>("personal_handoff_control", {
          ...expected, assistantId, requestId: request(), taskId: live.taskId, expectedTaskRevision: live.revision, action,
        });
        need();
        await this.refresh();
        if (result?.taskId !== live.taskId || !["stopping", "stopped", "already_settled"].includes(result.outcome))
          throw new Error("I couldn’t confirm the stop. Check the original conversation.");
      } else {
        const result = await afterResult("personal_task_lifecycle", {
          ...expected, action, task: { source: "delegated", taskId: live.taskId, revision: live.revision },
        });
        const receipt = result.assistant.delegatedWork?.filter(link => link.taskId === live.taskId);
        if (receipt?.length !== 1 || receipt[0].sourceEventId !== live.sourceEventId ||
            receipt[0].revision <= live.revision || receipt[0].deleted !== (action === "delete"))
          throw new Error("I couldn’t confirm that change. Refresh this conversation to check.");
      }
    };
    const canAnswerWork = supportsChatWork() && !!row.assistant.counters;
    const answerInChat = async (text: string, requestId: string) => {
      let restoreWatch: (() => void) | undefined;
      const work = this.answerWatch(row.assistant, text, restore => { restoreWatch = restore; }) ?? chatWork(row.assistant, text);
      if (!work) return false;
      if (work.kind === "reply" && work.target.kind === "review" && isWorkStatus(text) &&
          (!canAnswerWork || this.offline(row))) return false;
      if (work.kind === "clarify") throw new Error(work.text);
      const counters = row.assistant.counters;
      try {
        need();
        const current = this.rows.get(key)!;
        const problem = this.sendProblem(current);
        if (problem) throw new Error(problem);
        if (!counters || !canAnswerWork || !supportsChatWork() || this.stopped || current.route !== route) {
          throw new Error("Reconnect to an updated machine with full access before answering Alfred.");
        }
        if (this.outbox.list(row.ref).length) throw new Error("Wait for your earlier messages to arrive before answering.");
        if (current.assistant.counters?.event !== counters.event || current.assistant.counters.message !== counters.message)
          throw new Error("The conversation changed. Check Alfred’s latest message before answering.");
        const reply = { text: text.trim(), requestId, expectedAfterEvent: counters.event, expectedAfterMessage: counters.message };
        if (work.kind === "watch") {
          await sendNow("watch-decision:" + work.messageId, work.text);
        } else if (work.kind === "reviewProject" || work.kind === "showChanges") {
          const book = current.assistant.remoteProjects;
          const {grant, job} = work;
          if (!projectAccess || !route.supports?.("alfred_remote_projects_v1")
              || !book?.grants.some(g => g.id === grant.id && g.computerId === grant.computerId && g.project === grant.project)
              || !book.jobs.some(j => j.grantId === grant.id && j.id === job.id && j.revision === job.revision && j.pending === job.pending))
            throw new Error("The project changed. Check the latest message and ask again.");
          if (work.kind === "showChanges") {
            if (!this.options.showChanges) throw new Error("Open the project on its computer to see the changes, or ask from a paired phone.");
            await this.options.showChanges(row.ref, grant, job, text);
          } else {
            const desktop = this.options.device !== "phone" && this.options.bridge && typeof window !== "undefined" && window.apexDeck?.projects;
            if (!desktop) throw new Error("Ask on the " + grant.computer + " that owns " + grant.project + " to review this.");
            await desktop.review({assistantId:row.ref.assistantId, ownerId:row.ref.hostId, routeId:row.routeHostId}, grant.id,
              {jobId: job.id, revision: job.revision, pending: job.pending});
            await this.refresh();
          }
        } else if (work.kind === "project") {
          if (!projectAccess || !route.supports?.("alfred_remote_projects_v1"))
            throw new Error("Reconnect to the computer that owns this project before answering.");
          await requestProject(work.grantId, {kind: "chat", ...reply, action: work.action});
        } else {
          await after("personal_chat_reply_checked", { ...reply, expectedHostId: row.ref.hostId, target: work.target });
        }
        return true;
      } catch (error) {
        restoreWatch?.();
        void this.refresh();
        throw error;
      }
    };
    const view = this.options.viewContext?.(row.routeHostId,row.ref.hostId,row.ref);
    const currentThread = this.options.currentThread?.(row.routeHostId,row.ref.hostId,row.ref);
    const permittedThread = view?.hostId === row.ref.hostId && view.focusedThreadId === currentThread?.id && row.assistant.projects?.some(binding =>
      binding.tools !== "off" && binding.project.hostId === currentThread?.project?.hostId && binding.project.cwd === currentThread.project.cwd);
    return {
      ref: { ...row.ref }, routeHostId: row.routeHostId, draftKey: key, attachmentKey: key,
      previousDraftKey: this.transferPeer(row) ? assistantIdentityKey(row.assistant.ownerTransfer!.peer) : undefined,
      previousDraft: row.assistant.ownerTransfer && !this.offline(row) ? this.transferDrafts.review(row.assistant) : undefined,
      transferReviews: this.outbox.transferReviews(row.assistant, () => this.emit()),
      currentThread: permittedThread && currentThread ? {...currentThread,project:currentThread.project && {...currentThread.project}} : undefined,
      shared: route.supports?.("alfred_home_v1") ? {
        enabled: sameAssistant(row.ref, this.shared?.ref),
        computer: savedHost?.remote === false ||
          (this.options.device === "phone" && savedHost?.transport === "paired" && savedHost.id === "local"),
        quitStopsWork: this.options.device !== "phone" && savedHost?.remote === false && route.quitStopsWork === true,
        blockedReason: sendProblem,
        replyProblem: paired ? unavailable : undefined,
        set: enabled => {
          if (!enabled) return this.unshare(row.ref);
          need();
          if (!route.supports?.("alfred_home_v1")) throw new Error("Update Deck on this machine first.");
          const current = this.rows.get(key)!;
          const problem = this.sendProblem(current);
          if (problem) throw new Error(problem);
          const shared = this.sharedOwner(current);
          saveSharedOwner(shared, this.options.deviceStorage);
          this.shared = shared;
          this.select(current.ref);
        },
      } : undefined,
      name: row.assistant.name, assistant: row.assistant, hostName: this.hosts.get(row.routeHostId)?.name ?? row.routeHostId, offline: this.offline(row), problem: this.hosts.get(row.routeHostId)?.problem,
      designRoute: route.supports?.("design_context_v1") && route.supports?.("assistant_live_context_v1") ? row.routeHostId : undefined,
      delivery: this.deliveryControls(row.ref),
      queueMessage: sendProblem || !row.delivery || !row.assistant.counters ? undefined : async (text, design, batchIds, requestId = request()) => {
        if (!design && !batchIds?.length && await answerInChat(text, requestId)) return;
        const afterEvent = row.assistant.counters!.event;
        const context = await sendContext(design);
        const current = this.rows.get(key);
        if (this.stopped) throw new Error("Reopen this conversation before sending.");
        if (current?.epoch !== epoch || current.assistant.archivedAt != null || current.route !== route
          || !current.delivery || this.sendProblem(current)
          || this.options.hostBackend(row.routeHostId) !== route) {
          throw new Error("This assistant changed. Reopen the original conversation before sending.");
        }
        const status = route.host?.connection.get().status;
        if (status?.kind === "connected" && status.hostId !== row.ref.hostId) throw new Error("Reconnect to the original machine before sending.");
        const added = this.outbox.add(row.routeHostId, { expectedHostId: row.ref.hostId, assistantId: row.ref.assistantId,
          afterEvent, requestId, text, ...context }, batchIds, current.assistant.ownerTransfer?.attempt);
        this.emit();
        if (added) this.deliver(row.ref);
      },
      send: async (text, design, requestId = request()) => {
        const problem = this.sendProblem(this.rows.get(key) ?? row);
        if (problem) throw new Error(problem);
        if (!design && await answerInChat(text, requestId)) return;
        await sendNow(requestId, text, await sendContext(design));
      },
      requestProject: projectAccess ? requestProject : undefined,
      canAnswerWork,
      workQuestion: canAnswerWork ? workQuestion(row.assistant) : undefined,
      readSteps: async eventId => {
        const reply = await call("personal_steps", { assistantId: need(), eventId });
        need();
        return readReplySteps(reply);
      },
      answerResponsibility: async (messageId, text) => { await sendNow('watch-decision:' + messageId, text); },
      handoffSelect: route.supports?.("assistant_conversation_handoff_v1") !== true ? undefined : async (draft, selection) => {
        const result = await call<import('./personalAssistant').HandoffSelectReceipt>("personal_handoff_select", {assistantId: need(), requestId: request(), draftId: draft.id, expectedDraftRevision: draft.revision, slot: draft.missing, selection});
        need(); await this.refresh(); return result;
      },
      handoffOptions: route.supports?.("assistant_conversation_handoff_v1") !== true ? undefined : draftId => call("personal_handoff_options", {assistantId: need(), draftId}),
      handoffQuestion: route.supports?.("assistant_conversation_handoff_v1") !== true ? undefined : taskId => call("personal_handoff_question", {assistantId: need(), taskId}),
      manageChatWork: !this.offline(row) && !transferLocked(row.assistant) && supportsWorkActions() ? manageChatWork : undefined,
      handoffControl: route.supports?.("assistant_conversation_handoff_v1") !== true ? undefined : async input => {
        const result = await call<import('./personalAssistant').HandoffControlReceipt>("personal_handoff_control", {assistantId: need(), requestId: request(), ...input});
        if (result.taskId !== input.taskId) throw new Error("The host returned a control for a different task.");
        need(); await this.refresh(); return result;
      },
      undoAdmin: row.assistant.adminTrust === undefined ? undefined : receiptId => call("personal_admin_undo", {assistantId: need(), receiptId}),
      setAdminTrust: row.assistant.adminTrust === undefined ? undefined : trust => call<PersonalAssistantRecord>("personal_admin_trust_set", {assistantId: need(), trust}),
      shipOffers: route.supports?.("assistant_ship_v1") !== true ? undefined : () => call("personal_ship_offers", {assistantId: need()}),
      ship: route.supports?.("assistant_ship_v1") !== true ? undefined : (pr, head, repo) => call("personal_ship", {assistantId: need(), pr, head, repo}),
      cancelShip: route.supports?.("assistant_ship_v1") !== true ? undefined : (room, expected) => call("room_thread_git_action", {id: room, action: {kind: "cancel_merge", expected}}),
      voiceEpoch: epoch,
      sendRequest: unavailable ? undefined : async (text, requestId) => {
        const context = await sendContext();
        const problem = replyProblem();
        if (problem) throw new Error(problem);
        const result = await sendNow(requestId, text, context);
        if (!result.eventId || (checked && !result.assistant.events?.some(e => e.id === result.eventId && e.requestId === requestId && e.source?.kind === "human")))
          throw new Error("The host did not return the reply identity.");
        return {eventId: result.eventId};
      },
      cancelReply: unavailable ? undefined : async (eventId, original) => {
        need();
        const problem = replyProblem();
        if (problem) throw new Error(problem);
        if (!checked) return after("personal_reply_cancel", {requestId:request(), eventId});
        const event = this.rows.get(key)?.assistant.events?.find(e => e.id === eventId && e.source?.kind === "human");
        const expectedRequestId = original ?? row.assistant.events?.find(e => e.id === eventId)?.requestId ?? event?.requestId;
        if (!expectedRequestId || event?.requestId !== expectedRequestId) throw new Error("Refresh the original message before stopping this reply.");
        await after("personal_reply_cancel", {requestId:request(), eventId, expectedHostId:row.ref.hostId, expectedRequestId});
      },
      taskLifecycle: route.supports?.("assistant_task_lifecycle_v1") !== true ? undefined : (action, task, expectedDeleted) => after("personal_task_lifecycle", {expectedRevision: row.assistant.revision, action, task: task ? {source: task.source, taskId: task.taskId, ...(task.revision == null ? {} : {revision: task.revision})} : undefined, expectedDeleted}),
      archiveAssistant: route.supports?.("assistant_archive_v1")!==true?undefined:async expectedRevision=>{
        if(!Number.isSafeInteger(expectedRevision)||expectedRevision<0)throw new Error("Archive requires the saved assistant revision.");
        const result=await afterResult("personal_archive",{expectedRevision,archived:true});
        if(result.assistant.archivedAt==null||!Number.isSafeInteger(result.assistant.archivedAt)||result.assistant.revision<=expectedRevision)throw new Error("The host did not confirm saved assistant removal. Refresh before trying again.");
      },
      react: async (messageId, emoji, enabled) => {
        try { await after("personal_react", { messageId, emoji, enabled }); }
        catch (error) { if (unsupportedCommand(error, "personal_react")) throw new Error("This host does not support saved assistant reactions. Update its service to use reactions here."); throw error; }
      },
      saveAttachment: (name, bytes) => attachment(() => route.saveAttachment(need(), name, bytes)),
      pickFolder: async () => { need(); const path = await route.pickFolder(); if (!path) return null; return attachment(() => route.copyAttachment(need(), path)); },
      approvalOptions: route.supports?.("assistant_approval_grants_v1") !== true ? undefined : async (decisionId,paramsHash) => {
        const result=await call<import("./personalAssistant.ts").PersonalApprovalOptions>("personal_approval_options",{assistantId:need(),decisionId,paramsHash});need();
        if(result.decisionId!==decisionId||result.paramsHash!==paramsHash)throw new Error("The host returned a different approval.");return result;
      },
      decideAlways: route.supports?.("assistant_approval_grants_v1") !== true ? undefined : (options,scope) => after("personal_decide_always",{requestId:request(),decisionId:options.decisionId,paramsHash:options.paramsHash,expectedRevision:options.permissionRevision,capability:options.capability,scope}),
      taskControls, decide,
      cancel: taskId => checkedTasks
        ? actOnTask(() => after("personal_cancel_checked", { requestId: request(), ...checkedCancellation(row.assistant, taskId) }))
        : after("personal_cancel", { requestId: request(), taskId }),
      pause: paused => after("personal_pause", { requestId: request(), paused }),
      newConversation: () => after("personal_conversation_new", {}),
      settingsReadOnly, actionLimits,
      configure: settingsReadOnly ? undefined : settings => { this.legacySettings(settings); return after("personal_configure", { settings }); },
      configureWorkspace: settingsReadOnly || route.supports?.("assistant_workspace_v4") !== true ? undefined : configuration => {
        if (route.supports?.("assistant_workspace_v4") !== true) throw new Error("This machine no longer supports workspace settings. Reconnect and refresh.");
        if (!Number.isSafeInteger(configuration.expectedRevision) || configuration.expectedRevision < 0) throw new Error("Workspace settings require the editor's saved revision.");
        return afterResult("personal_workspace_configure", { ...configuration }).then(result=>result.assistant);
      },
      setPermission: route.supports?.("assistant_permissions_v1") === true ? (capability, scope, mode, delegate) => after("personal_permission_set", { expectedRevision: row.assistant.permissions?.revision ?? 0, capability, scope, mode, delegate }) : undefined,
      addRule: (text, cls, mode) => after("personal_rule_add", { text, class: cls, mode }),
      removeRule: ruleId => after("personal_rule_remove", { ruleId }),
      remember: actionLimits?.memory ? undefined : text => after("personal_memory_add", { text, ...memoryRevision() }),
      correctFact: actionLimits?.memory ? undefined : (factId, text) => after("personal_memory_correct", { factId, text, ...memoryRevision() }),
      forgetFact: actionLimits?.memory ? undefined : factId => after("personal_memory_forget", { factId, ...memoryRevision() }),
      projectMemory, projectMemoryProblem: projectMemory ? undefined : "Update this machine's service to inspect and edit shared project memory.",
      workerHealth: route.supports?.("alfred_worker_health_v1") !== true ? undefined : async () => {
        const health = await route.call<import("./generated/protocol").PersonalWorkerHealth>("personal_worker_health", { assistantId: need() });
        need();
        return health;
      },
      home: route.supports?.("alfred_home_v1") !== true ? undefined : () => call<import("./personalAssistant").AlfredHome>("personal_home", {assistantId: need()}),
      setWatch: actionLimits?.watches || route.supports?.("alfred_home_v1") !== true ? undefined : (watchId, on) => after("personal_watch_set", { requestId: request(), watchId, on }),
      decideProposal: actionLimits?.proposal || route.supports?.("alfred_home_v1") !== true ? undefined : (messageId, accept) => after("personal_proposal_decide", { messageId, accept }),
      answerNeed: route.supports?.("alfred_home_v1") !== true ? undefined : async (item, answer) => {
        if (item.from === "alfred") {
          if (!("approve" in answer)) throw new Error("This one only takes yes or no.");
          return decide(item.decisionId, item.paramsHash, answer.approve);
        }
        if (item.from === "waiting") throw new Error("Open the thread to answer this one.");
        const thread = item.threadId, ask = item.need;
        if (!thread) throw new Error("Open the thread to answer this one.");
        if (ask.kind === "approval") {
          if (!("approve" in answer)) throw new Error("Open the thread to answer this one.");
          need(); await route.roomDecide(thread, ask.request, answer.approve);
          return;
        }
        // No to a question is the thread's own Skip.
        if ("approve" in answer && answer.approve) throw new Error("Open the thread to answer this one.");
        const questions = (ask.payload as { questions?: unknown[] } | null)?.questions;
        if ("text" in answer && questions?.length !== 1) throw new Error("Open the thread to answer this one.");
        need(); await route.roomAnswer(thread, ask.request, "text" in answer ? [[answer.text]] : null);
      },
      cancelSchedule: actionLimits?.schedule ? undefined : scheduleId => after("personal_schedule_cancel", { requestId: request(), scheduleId }),
      seeNotices: () => after("personal_notices_seen", { upTo: Date.now() }),
      localHostId: this.localHostId,
      machineFolder,
      copyMachineFile: !canSupplyCopy ? undefined : async (taskId, expectedRevision, text) => {
        const assistantId = need();
        const current = this.rows.get(key)?.assistant;
        const task = current?.tasks.find(t => t.id === taskId);
        if (!canControlTasks() || route.supports?.("alfred_machine_v2") !== true || current?.revision !== expectedRevision || current.privacy.localOnly ||
          !task || task.status !== "waiting" || task.wait?.kind !== "machine" || task.decision?.status !== "approved" ||
          !task.operation || !["machine.read", "machine.search"].includes(task.operation.tool) || task.wait.hostId !== task.operation.host) {
          throw new Error("This request changed. Check my latest message before sharing a copy.");
        }
        const ack = await call<{kind: string}>("personal_machine_copy", {
          expectedHostId: row.ref.hostId, assistantId, taskId, expectedRevision, machineId: task.wait.hostId, paramsHash: task.decision.paramsHash, text,
        });
        if (ack?.kind !== "accepted") throw new Error("I couldn’t confirm that I received the copy. Check my latest message before trying again.");
        await this.refresh();
      },
      linkThisMac: machineFolder || actionLimits?.machine ? undefined : async folder => {
        need(); const mac = this.options.hosts.find(h => !h.remote); if (!mac || this.options.offlineHost(mac.id)) throw new Error(`${LOCAL_HOST_NAME}'s Deck isn't running.`);
        const local = this.options.hostBackend(mac.id), localId = this.owner(local);
        const assertOwner = () => {
          need();
          if (this.options.hostBackend(mac.id) !== local || this.owner(local) !== localId || this.options.offlineHost(mac.id)) throw new Error(`${LOCAL_HOST_NAME}'s identity changed while linking.`);
        };
        const started = ++this.clock;
        const linked = await linkThisMacOn({ local, vps: route, assistantId: need(), assistantHostId: row.ref.hostId, folder, assertOwner });
        this.localHostId = linked.hostId;
        this.validate(linked.assistant, row.ref.hostId);
        if (linked.assistant.id !== row.ref.assistantId) throw new Error("The machine link returned a different assistant.");
        const current = this.rows.get(key);
        if (current?.epoch === epoch) this.acceptMutation(key, current, linked.assistant, started);
        this.emit();
      },
      unlinkMachine: actionLimits?.machine ? undefined : hostId => after("personal_machine_unlink", { hostId }),
      connectors: () => call<ConnectorState[]>("personal_connectors"),
      sendblue: () => call<SendblueStatus>("personal_sendblue_status", { assistantId: need() }),
      configureSendblue: async input => {
        const status = await call<SendblueStatus>("personal_sendblue_configure", { assistantId: need(), ...input });
        need();
        // The host stores the number in E.164 form, so `+1 (555) 123-4567` comes
        // back as `+15551234567`. Compare the digits, not the typed text.
        if (digitsOnly(status.sendblueNumber) !== digitsOnly(input.sendblueNumber)) throw new Error("The host saved a different Sendblue number. Refresh before trying again.");
        return status;
      },
      testSendblueText: () => call<SendblueTestReceipt>("personal_sendblue_test", { assistantId: need() }),
      disconnectSendblue: () => call<SendblueStatus>("personal_sendblue_disconnect", { assistantId: need() }),
      saveKey: async (name, value) => { await call("api_key_save", { name, key: value }); },
      removeKey: async name => { await call("api_key_remove", { name }); },
      browserView: () => browserCaller(row.routeHostId, call)<BrowserView>("personal_browser_view"),
      browserTakeOver: on => browserCaller(row.routeHostId, call)<BrowserView>("personal_browser_take_over", { on }),
      browserInput: (input: BrowserInput) => browserCaller(row.routeHostId, call)<BrowserView>("personal_browser_input", { input: input.kind === "scroll" ? { kind: "scroll", delta_y: input.deltaY } : input }),
      browserCall: call,
    };
  };
  /** Legacy configure denies unknown fields. V4 runtime/projects require negotiated support and its separate API. */
  private legacySettings(settings: Partial<PersonalSettings>) {
    const fields = new Set(["name", "style", "look", "timezone", "quietHours", "modes", "budget", "privacy", "contextBudgetChars", "utcOffsetMinutes"]);
    if (Object.keys(settings).some(key => !fields.has(key))) throw new Error("Update this host and use supported workspace configuration to change runtime or projects.");
    if (settings.look && Object.keys(settings.look).some(key => key !== "color" && key !== "shape")) throw new Error("This host's legacy settings cannot save extended assistant appearance. Workspace configuration support is required.");
  }
  private creationRoute(routeHostId: string, expectedHostId?: string) {
    const saved = this.options.hosts.find(entry => entry.id === routeHostId);
    if (!saved || this.options.offlineHost(routeHostId)) throw new Error("This machine is offline.");
    const route = this.options.hostBackend(routeHostId), hostId = this.owner(route);
    if (expectedHostId != null && hostId !== expectedHostId) throw new Error("The machine identity changed. Reopen setup on the intended machine.");
    if (route.supports?.('assistant_workspace_v4') !== true) throw new Error("Update this machine’s service to create workspace assistants.");
    const pairedDesktop = saved.remote && this.options.device !== "phone";
    if (pairedDesktop) {
      if (saved.transport !== "paired" || saved.tier !== "full" || !saved.hostEndpointId?.trim() || saved.daemonHostId !== hostId)
        throw new Error("Pair this computer with full access to the intended machine.");
      if (route.supports?.("alfred_paired_setup_v1") !== true)
        throw new Error("Update Deck on the paired machine to create an assistant there.");
    }
    return { route, hostId, pairedDesktop };
  }
  creationProblem = (routeHostId: string, expectedHostId: string): string | undefined => {
    try { this.creationRoute(routeHostId, expectedHostId); }
    catch (error) { return error instanceof Error ? error.message : "Reconnect the intended machine."; }
  };
  create = async (routeHostId: string, input: import('./AssistantWorkspace').AssistantCreation, expectedHostId?: string): Promise<AssistantRef> => {
    const { route, hostId, pairedDesktop } = this.creationRoute(routeHostId, expectedHostId);
    const assistant = await route.call<PersonalAssistantRecord>('personal_create', {
      ...input, look: { ...input.look }, ...(pairedDesktop ? { expectedHostId: hostId } : {}),
    });
    if (this.options.hostBackend(routeHostId) !== route || this.owner(route) !== hostId) throw new Error("The machine identity changed during creation. Refresh this machine before continuing.");
    this.validate(assistant, hostId);
    const ref = {hostId, assistantId:assistant.id}, key = assistantIdentityKey(ref);
    this.rows.set(key, {ref,routeHostId,route,assistant,...assistantCapabilities(route),epoch:++this.clock,written:this.clock,lastSeen:Date.now()});
    this.select(ref); return ref;
  };
  emptyLane = (): PersonalLane | null => {
    const host = [...this.hosts.values()].find(h => h.state === "empty") ?? [...this.hosts.values()][0];
    if (!host) return null;
    const unavailable = async (): Promise<never> => { throw new Error(host.problem ?? "Set up an assistant first."); };
    return { name: "Assistant", hostName: host.name, assistant: null, offline: host.state === "offline", problem: host.problem,
      send: unavailable, react: unavailable, saveAttachment: unavailable, pickFolder: unavailable, decide: unavailable, cancel: unavailable,
      setUp: host.state !== "empty" || (this.options.device !== "phone" && host.routeHostId !== "local") ? undefined : async () => {
        if (this.options.offlineHost(host.routeHostId)) throw new Error("This machine is offline.");
        const route = this.options.hostBackend(host.routeHostId), hostId = this.owner(route);
        const assistant = await route.call<PersonalAssistantRecord>("personal_create", { name: "Assistant", folder: ASSISTANT_FOLDER, profile: ASSISTANT_PROFILE });
        this.validate(assistant, hostId);
        const ref = { hostId, assistantId: assistant.id }, key = assistantIdentityKey(ref);
        this.rows.set(key, { ref, routeHostId: host.routeHostId, route, assistant, ...assistantCapabilities(route), epoch: ++this.clock, written: this.clock, lastSeen: Date.now() });
        this.select(ref);
      } };
  };
  restoreAssistant = async (ref:AssistantRef,expectedRevision:number):Promise<void> => {
    const bound=this.captured(ref,true);
    if(!bound || bound.row.assistant.archivedAt==null)throw new Error("This assistant is not archived. Refresh the assistant list.");
    if (transferLocked(bound.row.assistant)) throw new Error("This is a read-only transfer copy.");
    if(bound.route.supports?.("assistant_archive_v1")!==true)throw new Error("Update this machine’s service to restore assistants.");
    if(!Number.isSafeInteger(expectedRevision)||expectedRevision<0)throw new Error("Restore requires the saved assistant revision.");
    const result=await bound.afterResult("personal_archive",{expectedRevision,archived:false});
    if(result.assistant.archivedAt!=null||result.assistant.revision<=expectedRevision)throw new Error("The host did not confirm restoration. Refresh and try again.");
  };
  bridge = async () => {
    const local = this.options.hosts.find(h => !h.remote);
    if (!local || this.options.offlineHost(local.id)) return;
    const localRoute = this.options.hostBackend(local.id);
    let localId: string;
    try { localId = this.owner(localRoute); this.localHostId = localId; } catch { return; }
    await Promise.all([...this.rows.values()].map(async row => {
      const key = assistantIdentityKey(row.ref);
      if (this.actionLimits(row)?.machine || row.assistant.archivedAt!=null || this.bridges.has(key) || this.offline(row) || !row.assistant.machines?.some(m => m.hostId === localId && !m.service)) return;
      const bound = this.captured(row.ref); if (!bound) return;
      this.bridges.add(key);
      try {
        const assertOwner = () => {
          bound.need();
          if (this.options.hostBackend(local.id) !== localRoute || this.owner(localRoute) !== localId || this.options.offlineHost(local.id)) throw new Error(`${LOCAL_HOST_NAME}'s identity changed during a command.`);
        };
        await runMachineBridge({ local: localRoute, vps: bound.route, assistantId: row.ref.assistantId, assistantHostId: row.ref.hostId, localHostId: localId, assertOwner });
      }
      catch (error) { console.warn(`Machine bridge: ${message(error)}`); }
      finally { this.bridges.delete(key); }
    }));
  };
  private pushTopic(): Promise<string | undefined | null> {
    if (this.pushTopicPromise) return this.pushTopicPromise;
    const plugin = appInfoPlugin();
    if (!plugin?.getInfo) return Promise.resolve(undefined);
    this.pushTopicPromise = plugin.getInfo().then(
      info => {
        const candidate = typeof info?.pushTopic === "string" ? info.pushTopic : typeof info?.bundleId === "string" ? info.bundleId : undefined;
        return candidate === undefined || ALLOWED_PUSH_TOPICS.has(candidate) ? candidate : null;
      },
      () => { this.pushTopicPromise = undefined; return undefined; },
    );
    return this.pushTopicPromise;
  }
  private hostPushInfo(route: Backend, hostId: string, forceRefresh = false): Promise<HostPushInfo | null> {
    let byHost = this.pushHostInfoCache.get(route);
    if (!byHost) {
      byHost = new Map();
      this.pushHostInfoCache.set(route, byHost);
    }
    if (forceRefresh) {
      byHost.delete(hostId);
    } else {
      const existing = byHost.get(hostId);
      if (existing) return existing;
    }
    const pending = route
      .call("personal_push_info", {})
      .then((raw) => {
        const parsed = parseHostPushInfo(raw);
        if (!parsed && byHost?.get(hostId) === pending) byHost.delete(hostId);
        return parsed;
      })
      .catch(() => {
        if (byHost?.get(hostId) === pending) byHost.delete(hostId);
        return null;
      });
    byHost.set(hostId, pending);
    return pending;
  }
  private gatewayReceipt(info: HostPushInfo, token: string, topic: string, forceRefresh: boolean): Promise<PushReceiptGrant | null> {
    const cacheKey = JSON.stringify([info.hostKey, token.trim().toLowerCase(), topic, info.gatewayUrl]);
    const nowMs = Date.now();
    const nowSecs = Math.floor(nowMs / 1000);
    if (forceRefresh) {
      this.pushReceiptCache.delete(cacheKey);
    } else {
      const cached = this.pushReceiptCache.get(cacheKey);
      if (cached && cached.expiresAt > nowSecs + RECEIPT_REFRESH_WINDOW_SECS) {
        return Promise.resolve(cached);
      }
    }
    const existing = this.pushReceiptInFlight.get(cacheKey);
    if (existing) return existing;
    const retryAfter = this.pushReceiptRetryAfter.get(cacheKey) ?? 0;
    if (nowMs < retryAfter) return Promise.resolve(null);
    const pending = requestPushGatewayReceipt({
      hostKey: info.hostKey,
      deviceToken: token,
      topic,
      gatewayUrl: info.gatewayUrl,
      nativePlugin: pushGatewayPlugin(),
    })
      .then((grant) => {
        this.pushReceiptCache.set(cacheKey, grant);
        this.pushReceiptRetryAfter.delete(cacheKey);
        return grant;
      })
      .catch(() => {
        this.pushReceiptRetryAfter.set(cacheKey, Date.now() + PUSH_GATEWAY_RETRY_MS);
        return null;
      })
      .finally(() => {
        if (this.pushReceiptInFlight.get(cacheKey) === pending) {
          this.pushReceiptInFlight.delete(cacheKey);
        }
      });
    this.pushReceiptInFlight.set(cacheKey, pending);
    return pending;
  }
  registerPushToken = async (token: string) => {
    if (phonePlatform() === "android") return;
    this.token = token;
    const topic = await this.pushTopic();
    if (topic === null) return;
    await Promise.all([...this.rows.values()].map(async row => {
      if (row.assistant.archivedAt != null || this.offline(row)) return;
      const assistantKey = assistantIdentityKey(row.ref);
      const supportsGateway = row.route.supports?.(PUSH_GATEWAY_CAPABILITY) === true;

      if (!supportsGateway) {
        const key = JSON.stringify([assistantKey, token, topic ?? ""]);
        if (this.pushRegistered.has(key)) return;
        const bound = this.captured(row.ref); if (!bound) return;
        this.pushRegistered.add(key);
        try {
          await bound.route.call("personal_push_register", topic ? { assistantId: bound.need(), token, topic } : { assistantId: bound.need(), token });
        }
        catch { this.pushRegistered.delete(key); }
        return;
      }

      if (this.pushRegisterInFlight.has(assistantKey)) return;
      const bound = this.captured(row.ref); if (!bound) return;
      this.pushRegisterInFlight.add(assistantKey);
      try {
        bound.need();
        let info = await this.hostPushInfo(bound.route, row.ref.hostId);
        if (!info) return;
        const nowSecs = Math.floor(Date.now() / 1000);
        let gatewayMode = Boolean(!info.localApns && topic && ALLOWED_PUSH_TOPICS.has(topic));
        const hasServerDevices = Array.isArray(row.assistant.pushDevices);
        if (hasServerDevices && !needsPushRegistration(row.assistant.pushDevices, token, topic, gatewayMode, nowSecs)) {
          return;
        }
        const tokenLower = token.trim().toLowerCase();
        const fallbackKey = JSON.stringify([tokenLower, topic ?? "", gatewayMode ? "gw" : "local"]);
        if (!hasServerDevices && this.pushRegisteredFallback.get(assistantKey) === fallbackKey) {
          return;
        }

        let receipt: PushReceiptGrant | null = null;
        if (gatewayMode && topic) {
          const existingDevice = findPushDevice(row.assistant.pushDevices, token);
          const cacheKey = JSON.stringify([info.hostKey, tokenLower, topic, info.gatewayUrl]);
          const cached = this.pushReceiptCache.get(cacheKey);
          const receiptKey = JSON.stringify([assistantKey, info.hostKey, tokenLower, topic]);
          // If the host cleared a previously sent receipt (e.g. after 403), force a fresh one
          // and refresh hostPushInfo in case <data>/push-host-key was rotated while connected.
          const forceRefresh = Boolean(
            existingDevice &&
            existingDevice.receiptExpiresAt == null &&
            cached &&
            this.lastSentPushReceipt.get(receiptKey) === cached.receipt,
          );
          if (forceRefresh) {
            const refreshed = await this.hostPushInfo(bound.route, row.ref.hostId, true);
            if (!refreshed) return;
            info = refreshed;
            gatewayMode = Boolean(!info.localApns && topic && ALLOWED_PUSH_TOPICS.has(topic));
          }
          if (gatewayMode) {
            receipt = await this.gatewayReceipt(info, token, topic, forceRefresh);
            if (!receipt && existingDevice && (!topic || existingDevice.topic === topic)) {
              // Token/topic already saved on host; wait for backoff to retry fetching a receipt.
              return;
            }
          } else if (hasServerDevices && !needsPushRegistration(row.assistant.pushDevices, token, topic, false, nowSecs)) {
            return;
          }
        }

        const payload: { assistantId: string; token: string; topic?: string; receipt?: string } = {
          assistantId: bound.need(),
          token,
          ...(topic ? { topic } : {}),
          ...(receipt ? { receipt: receipt.receipt } : {}),
        };
        const started = ++this.clock;
        const result = await bound.route.call<{ assistant?: PersonalAssistantRecord }>("personal_push_register", payload);
        if (receipt && info && topic) {
          const receiptKey = JSON.stringify([assistantKey, info.hostKey, tokenLower, topic]);
          this.lastSentPushReceipt.set(receiptKey, receipt.receipt);
        }
        if (result?.assistant && result.assistant.id === row.ref.assistantId && result.assistant.hostId === row.ref.hostId) {
          const current = this.rows.get(assistantKey);
          if (current && current.route === bound.route && current.epoch === row.epoch) {
            this.validate(result.assistant, row.ref.hostId);
            this.acceptMutation(assistantKey, current, result.assistant, started);
          }
        } else if (!hasServerDevices && (!gatewayMode || receipt)) {
          this.pushRegisteredFallback.set(assistantKey, fallbackKey);
        }
      } catch {
        // Best-effort; retried on the next refresh or push registration event.
      } finally {
        this.pushRegisterInFlight.delete(assistantKey);
      }
    }));
  };
  openNotification = (data: unknown): AssistantRef | null => {
    const info = (data as { notification?: { data?: { hostId?: string; assistantId?: string; question?: unknown; choiceLabels?: unknown } } })?.notification?.data;
    let ref: AssistantRef | null = null;
    let question: import("./phone/alfredQuestion").AlfredQuestionLink | undefined;
    if (typeof info?.hostId === "string" && typeof info.assistantId === "string") {
      try {
        const candidate = { hostId: info.hostId, assistantId: info.assistantId };
        const row = this.rows.get(assistantIdentityKey(candidate));
        if (row?.assistant.archivedAt!=null) { this.pendingNotification=null; }
        else if (row) { ref = { ...row.ref }; this.select(ref); }
        else { this.pendingNotification = candidate; this.pendingAfter = ++this.clock; this.emit(); }
        for (const observer of this.observers.values()) {
          const status = observer.route.host?.connection.get().status;
          if (status?.kind === "connected" && status.hostId === candidate.hostId) observer.refresh();
        }
        const target = readAlfredQuestion(info.question);
        if (target && row?.assistant.archivedAt == null) {
          const choice = readNotificationChoice((data as { actionId?: unknown }).actionId, info.choiceLabels);
          question = { ...target, assistant: candidate, ...(choice && { choice }) };
        }
      } catch { /* Malformed notifications open the current safe view. */ }
    }
    // Legacy notifications have no host owner; opening the current safe view never guesses by id.
    this.options.onOpen?.(ref, question); return ref;
  };
  /** A notification for an unseen identity never presents another assistant as its writable destination. */
  pendingLane = (): PersonalLane | null => {
    const previous = this.shared?.ref ?? this.saved;
    const saved = !this.selected && previous ? this.rows.get(assistantIdentityKey(previous)) : undefined;
    const moving = saved?.assistant.archivedAt != null && transferLocked(saved.assistant);
    const ref = this.pendingNotification ?? (moving ? saved?.ref : null);
    if (!ref) return null;
    const problem = this.pendingNotification ? "Waiting for the assistant from this notification. Its machine has not confirmed this identity yet."
      : this.options.device === "phone" ? "This copy is read-only. Pair this phone with the new machine, then reconnect both machines to verify the move."
      : "This copy of Alfred is read-only. Reconnect both machines to verify the move.";
    const unavailable = async (): Promise<never> => { throw new Error(problem); };
    return { ref: { ...ref }, draftKey: assistantIdentityKey(ref), attachmentKey: assistantIdentityKey(ref), name: "Assistant", hostName: [...this.hosts.values()].find(host => host.hostId === ref.hostId)?.name ?? ref.hostId,
      transferReviews: moving && !this.pendingNotification ? this.outbox.transferReviews(saved.assistant, () => this.emit()) : undefined,
      assistant: null, offline: true, problem, send: unavailable, react: unavailable, saveAttachment: unavailable, pickFolder: unavailable, decide: unavailable, cancel: unavailable };
  };
  syncTimezones = async () => {
    const timezone = Intl.DateTimeFormat().resolvedOptions().timeZone, utcOffsetMinutes = -new Date().getTimezoneOffset();
    if (timezone === "UTC") return;
    await Promise.all([...this.rows.values()].map(async row => {
      const key = assistantIdentityKey(row.ref);
      if (row.assistant.archivedAt!=null || this.zones.has(key) || this.offline(row) || (row.assistant.utcOffsetMinutes === utcOffsetMinutes && row.assistant.timezone !== "UTC")) return;
      this.zones.add(key);
      try { await this.lane(row.ref)?.configure?.({ timezone, utcOffsetMinutes }); } catch { /* Best effort, as before. */ }
    }));
  };
}

type PushPlugin = {
  requestPermissions(): Promise<{ receive: string }>; register(): Promise<void>;
  addListener(event: string, callback: (data: unknown) => void): Promise<{ remove(): Promise<void> | void }>;
};
export function usePersonalAssistants(options: PersonalAssistantsOptions) {
  const store = useRef<PersonalAssistantsCollection | null>(null);
  if (!store.current) store.current = new PersonalAssistantsCollection(options);
  const collection = store.current; collection.update(options);
  const [, render] = useState(0);
  useEffect(() => collection.subscribe(() => render(value => value + 1)), [collection]);
  useEffect(collection.watch, [collection]);
  useEffect(collection.syncRoutes);
  useEffect(() => {
    if (!options.bridge) return;
    const timer = setInterval(() => void collection.bridge(), 5000); return () => clearInterval(timer);
  }, [collection, options.bridge]);
  const snapshot = collection.snapshot();
  const pushStarted = useRef(false);
  useEffect(() => {
    if (options.device !== "phone" || !isPushAvailable()) return;
    const plugin = (globalThis as unknown as { Capacitor?: { Plugins?: { PushNotifications?: PushPlugin } } }).Capacitor?.Plugins?.PushNotifications;
    if (!plugin) return;
    const handles = [plugin.addListener("registration", data => {
      const token = (data as { value?: string }).value; if (token) void collection.registerPushToken(token);
    }), plugin.addListener("pushNotificationActionPerformed", collection.openNotification)];
    return () => { for (const handle of handles) void handle.then(h => h.remove()).catch(() => undefined); };
  }, [collection, options.device]);
  useEffect(() => {
    if (options.device !== "phone" || !snapshot.assistants.length || pushStarted.current || !isPushAvailable()) return;
    const plugin = (globalThis as unknown as { Capacitor?: { Plugins?: { PushNotifications?: PushPlugin } } }).Capacitor?.Plugins?.PushNotifications;
    if (!plugin) return;
    pushStarted.current = true;
    void plugin.requestPermissions().then(permission => permission.receive === "granted" ? plugin.register() : undefined).catch(error => console.warn(`Notifications: ${message(error)}`));
  }, [options.device, snapshot.assistants.length]);
  return { ...snapshot, hasQueuedShare: collection.hasQueuedShare, forgetRoute: collection.forgetRoute, unshare: collection.unshare, select: collection.select, lane: collection.lane, refresh: collection.refresh, create: collection.create, creationProblem: collection.creationProblem, restoreAssistant: collection.restoreAssistant, emptyLane: collection.emptyLane, pendingLane: collection.pendingLane };
}
