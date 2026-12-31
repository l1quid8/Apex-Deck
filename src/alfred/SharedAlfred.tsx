import { useEffect, useState } from "react";
import { AssistantCreationDialog } from "../AssistantCreationDialog.tsx";
import { assistantIdentityKey, type AssistantRef } from "../assistantIdentity.ts";
import type { PersonalLane } from "../personalAssistant.ts";
import type { usePersonalAssistants } from "../usePersonalAssistants.ts";
import { assistantComposerDraftFor, useAssistantComposerDraftState } from "../assistantComposerDrafts.ts";
import { alfredTextDraftFor } from "../phone/alfredTextDraft.ts";
import { PendingMessages } from "./PendingMessages.tsx";
import { sameAssistant } from "./sharedOwner.ts";
import "./sharedAlfred.css";

type Collection = ReturnType<typeof usePersonalAssistants>;

function Identity({ owner }: { owner: AssistantRef }) {
  return <details className="al-shared-id">
    <summary>Compare on another device</summary>
    <span>Machine <code>{owner.hostId}</code></span>
    <span>Assistant <code>{owner.assistantId}</code></span>
  </details>;
}

function SharedChoice({ lane, onChosen }: { lane: PersonalLane; onChosen?: (ref: AssistantRef) => void }) {
  const [error, setError] = useState("");
  const { shared, ref } = lane;
  if (!shared || !ref) return null;
  const computer = shared.computer && !shared.blockedReason;
  const queueNote = shared.enabled
    ? "This is your default here. Queued texts send when Deck is open here and the computer reconnects."
    : "Set as default on this device to queue texts offline. Open Deck here when the computer reconnects.";
  const defaultNote = shared.enabled ? "This device opens this conversation by default." : "Choose the same assistant on each device to share its chat.";
  return <div className="al-shared-choice">
    <strong>{onChosen ? lane.name : shared.enabled ? "Default conversation" : "Shared conversation"} · {lane.hostName}</strong>
    {computer && <span>Your Mac or PC can run Alfred without a VPS. Work waits while it’s asleep or off.</span>}
    {computer && shared.quitStopsWork && <span>Keep Deck open on this computer. Quitting stops Alfred.</span>}
    <span>{shared.blockedReason ?? (computer && lane.queueMessage ? queueNote : defaultNote)}</span>
    {!shared.blockedReason && !lane.queueMessage && !lane.offline && <span>Update Deck on this machine to queue messages offline.</span>}
    {!shared.blockedReason && !lane.offline && shared.replyProblem && <span>{shared.replyProblem}</span>}
    <Identity owner={ref} />
    {(shared.enabled || !shared.blockedReason) && <button type="button" disabled={lane.offline && !shared.enabled} onClick={() => {
      setError("");
      try {
        shared.set(!shared.enabled);
        if (!shared.enabled) onChosen?.(ref);
      } catch (cause) { setError(cause instanceof Error ? cause.message : "Couldn’t change the default."); }
    }}>{shared.enabled ? "Stop using as default" : "Use this Alfred on my devices"}</button>}
    {error && <span role="alert">{error}</span>}
  </div>;
}

export function SharedSetting({ lane }: { lane: PersonalLane }) {
  return lane.shared && lane.ref ? <div className="settings-row al-row stacked">
    <SharedChoice key={assistantIdentityKey(lane.ref)} lane={lane} />
  </div> : null;
}

export function PairedAlfred({ collection, routeId, onOpen, onClose }: {
  collection: Collection; routeId: string; onOpen(ref: AssistantRef): void; onClose(): void;
}) {
  const host = collection.hosts.find(h => h.routeHostId === routeId);
  const owner = host && host.state === "ready" ? host.hostId : undefined;
  const choices = owner ? collection.assistants.flatMap(row => {
    if (row.offline || row.ref.hostId !== owner || sameAssistant(row.ref, collection.shared?.ref)) return [];
    const lane = collection.lane(row.ref);
    return lane?.shared && lane.routeHostId === routeId && !lane.offline ? [lane] : [];
  }) : [];
  useEffect(() => {
    if (!choices.length && (host?.state === "ready" || host?.state === "empty" || host?.state === "unsupported")) onClose();
  }, [host?.state, choices.length, onClose]);
  if (!choices.length) return null;
  return <AssistantCreationDialog title="Choose a shared conversation" onClose={onClose}>
    <div className="al-shared-picker">
      {choices.map(lane => <SharedChoice key={lane.draftKey} lane={lane} onChosen={ref => { onClose(); onOpen(ref); }} />)}
      <button type="button" onClick={onClose}>Later</button>
    </div>
  </AssistantCreationDialog>;
}

type OfflineOptions = { phone?: boolean; hasSharedItems?: (key: string) => boolean };

function OfflineDraft({ collection, phone, hasSharedItems }: OfflineOptions & { collection: Collection }) {
  const owner = collection.shared!;
  const key = assistantIdentityKey(owner.ref);
  const persisted = phone ? alfredTextDraftFor(key) : undefined;
  const [text, setText] = useAssistantComposerDraftState(key, "text", persisted?.text ?? "");
  const [error, setError] = useState("");
  const fields = assistantComposerDraftFor(key)!.fields;
  const needsContext = () => hasSharedItems?.(key) || fields.get("attachedDesign") || fields.get("draftTaskContext")
    || ["attachments", "replyQuotes"].some(name => {
      const items = fields.get(name);
      return Array.isArray(items) && items.length > 0;
    });
  useEffect(() => {
    if (!persisted) return;
    window.addEventListener("pagehide", persisted.flush);
    return () => { window.removeEventListener("pagehide", persisted.flush); persisted.flush(); };
  }, [persisted]);
  if (needsContext()) return <span>Reconnect to review the items in this draft.</span>;
  const change = (value: string) => { setText(value); persisted?.change(value); setError(""); };
  const queue = () => {
    if (!collection.queueOffline || fields.get("text") !== text) {
      setError("The draft changed. Check your message and try again.");
      return;
    }
    if (needsContext()) { setError("Reconnect to review the items in this draft."); return; }
    try {
      collection.queueOffline(text);
      change("");
      persisted?.flush();
    } catch (cause) { setError(cause instanceof Error ? cause.message : "Couldn’t queue this message."); }
  };
  return <>
    <textarea className="al-shared-draft" aria-label={`Draft for ${owner.name}`} rows={3}
      placeholder="Write a message…" value={text} onChange={event => change(event.currentTarget.value)} />
    {collection.queueOffline ? <>
      <span>Text only. Open Deck when {owner.hostName} reconnects to send.</span>
      <button type="button" disabled={!text.trim()} onClick={queue}>Queue on this device</button>
    </> : <span>{phone ? "Draft only. Reconnect to send." : "Draft in this window only. Reconnect to send."}</span>}
    {error && <span role="alert">{error}</span>}
  </>;
}

export function UnavailableAlfred({ collection, onOpen, onClose, phone, hasSharedItems }: OfflineOptions & {
  collection: Collection; onOpen(ref: AssistantRef): void; onClose(): void;
}) {
  const [error, setError] = useState("");
  const owner = collection.shared;
  if (!owner) return null;
  const waiting = collection.pendingLane();
  const move = waiting?.transferReviews && sameAssistant(waiting.ref, owner.ref) ? waiting : undefined;
  const confirmed = collection.hosts.some(h => h.hostId === owner.ref.hostId && (h.state === "ready" || h.state === "empty"));
  return <div className="al-shared-unavailable">
    <strong>{owner.name} · {owner.hostName}</strong>
    <span role="status">{move?.problem ?? (confirmed ? "This machine no longer lists the selected assistant." : "Offline. Reconnect this machine to open the shared chat.")}</span>
    <Identity owner={owner.ref} />
    {!confirmed && !move && <OfflineDraft key={assistantIdentityKey(owner.ref)} collection={collection} phone={phone} hasSharedItems={hasSharedItems} />}
    {move?.transferReviews?.map(review => <PendingMessages key={assistantIdentityKey(review.owner)} delivery={review} offline />)}
    {!!collection.sharedDelivery?.pending.length && <PendingMessages delivery={collection.sharedDelivery} offline />}
    <button type="button" onClick={() => void collection.refresh()}>Check again</button>
    {collection.assistants.filter(row => !row.offline).map(row =>
      <button type="button" key={assistantIdentityKey(row.ref)} onClick={() => onOpen(row.ref)}>Open {row.name} on {row.hostName}</button>)}
    <button type="button" onClick={() => {
      try { collection.unshare(owner.ref); onClose(); }
      catch (cause) { setError(cause instanceof Error ? cause.message : "Couldn’t remove the default."); }
    }}>Stop using as default</button>
    {error && <span role="alert">{error}</span>}
  </div>;
}
