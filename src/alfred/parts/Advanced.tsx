// The few things most people never touch: the daily spending limit, Local only, allowed model addresses, removing the assistant.
import { useEffect, useRef, useState, type KeyboardEvent } from "react";
import { useAlfred } from "../useAlfred.tsx";
import { Plus } from "../../phone/icons";
import { Button, Chip, Confirm, Group, Row, Switch } from "../kit.tsx";
import type { ParticipantConfig } from "../../types.ts";
import Limit from "./Limit.tsx";
import "./Advanced.css";

/** The name the service compares with the allowed list: no scheme, path or port. Empty when it isn't an address. */
export const addressHost = (text: string) => {
  const host = text.trim().replace(/^[a-z][a-z0-9+.-]*:\/\//i, "").split(/[/?#]/)[0].replace(/:\d+$/, "").toLowerCase();
  return /^(\[[0-9a-f:.]+\]|[a-z0-9_.-]+)$/.test(host) ? host : "";
};
const AGENT_HOSTS: Record<string, string> = { claude_code: "api.anthropic.com", codex: "api.openai.com", gemini: "generativelanguage.googleapis.com", grok: "api.x.ai", muse: "api.meta.ai" };
/** Why the service would refuse to call this model, mirroring its own check. */
export const blocked = (profile: ParticipantConfig | null, privacy: { localOnly: boolean; allowedEndpoints: string[] }): "local" | "list" | null => {
  if (!profile) return null;
  const backend = profile.backend as { kind: string; tool?: string; base_url?: string; program?: string };
  const host = backend.kind === "agent" ? AGENT_HOSTS[backend.tool ?? ""] ?? "" : backend.kind === "open_ai_compatible" ? addressHost(backend.base_url ?? "") : backend.kind === "cli" ? `cli:${backend.program}` : "scripted";
  const local = host === "scripted" || host === "localhost" || host === "[::1]" || /^(127|10|192\.168|172\.(1[6-9]|2\d|3[01]))(\.\d+)+$/.test(host);
  if (privacy.localOnly && !local) return "local";
  return privacy.allowedEndpoints.length && !privacy.allowedEndpoints.some((a) => a.trim().toLowerCase() === host) ? "list" : null;
};

const escape = (close: () => void) => (e: KeyboardEvent) => {
  if (e.key !== "Escape") return;
  e.preventDefault(); e.stopPropagation(); // closes this, not the whole screen
  close();
};

export default function Advanced() {
  const { lane, record, name, machineName, offline, phone, openScheduled, save, run, onRemoved } = useAlfred();
  const privacy = record.privacy ?? { localOnly: false, allowedEndpoints: [] }, addressList = privacy.allowedEndpoints ?? [];
  const unfinished = (record.schedules ?? []).filter((x) => x.status !== "cancelled").length;
  const [adding, setAdding] = useState(false), [draft, setDraft] = useState(""), [wrong, setWrong] = useState(false);
  const [removing, setRemoving] = useState(false), [busy, setBusy] = useState(false);
  const local = useRef<HTMLDivElement>(null), addresses = useRef<HTMLDivElement>(null), remove = useRef<HTMLDivElement>(null);
  const open = useRef(false), next = useRef<number | "add" | null>(null);

  // Put focus somewhere sensible after the thing that had it goes away.
  useEffect(() => {
    const to = next.current; if (to === null) return; next.current = null;
    const box = addresses.current;
    const target = !box ? local.current?.querySelector<HTMLElement>("input")
      : (to === "add" ? null : box.querySelectorAll<HTMLElement>(".al-chip button")[Math.min(to, addressList.length - 1)]) ?? box.querySelector<HTMLElement>(".al-advanced-add button");
    target?.focus();
  });
  useEffect(() => { if (removing) remove.current?.querySelector<HTMLElement>(".al-confirm button")?.focus(); }, [removing]);

  const savePrivacy = (change: Partial<typeof privacy>, text: string) => void save({ settings: { privacy: { ...privacy, allowedEndpoints: addressList, ...change } } }, text);
  const setLocal = (on: boolean) => savePrivacy({ localOnly: on }, on ? "Local only is on. Web tools and connections pause." : "Local only is off");

  const close = (refocus: boolean) => { open.current = false; setAdding(false); setDraft(""); setWrong(false); if (refocus) next.current = "add"; };
  const add = (refocus: boolean) => {
    if (!open.current) return; // already closed: ignore the blur that follows
    if (!draft.trim()) return close(refocus);
    const address = addressHost(draft);
    if (!address) return setWrong(true);
    close(refocus);
    if (!addressList.includes(address)) savePrivacy({ allowedEndpoints: [...addressList, address] }, "Address added");
  };
  const drop = (address: string, i: number) => {
    next.current = i;
    const rest = addressList.filter((a) => a !== address);
    savePrivacy({ allowedEndpoints: rest }, rest.length ? "Address removed" : "Address removed. Models at any address are allowed.");
  };

  const shut = () => { setRemoving(false); remove.current?.querySelector<HTMLElement>(".al-link")?.focus(); };
  const archive = async () => {
    const call = lane.archiveAssistant; if (!call || busy) return;
    setBusy(true);
    const done = await run(() => call(record.revision), `${name} was removed`);
    setBusy(false);
    if (done) onRemoved?.();
  };
  const schedules = unfinished === 1 ? "the remaining schedule" : "the remaining schedules";
  const beforeRemoval = (phone ? openScheduled : lane.cancelSchedule)
    ? `Before removing ${name}, cancel ${schedules} in Settings under ${phone ? "Scheduled" : "Watches and schedules"}.`
    : `${lane.actionLimits?.schedule ?? "This connection can’t cancel schedules."} Before removing ${name}, cancel ${schedules} from a device with full access to ${machineName}.`;
  const why = blocked(record.profile, { localOnly: privacy.localOnly, allowedEndpoints: addressList });

  return <>
    <Limit />
    <Group note={why && <span role="status">{name} can't reply now. {why === "local" ? "Its model is not on your own computers. Change the model or turn off Local only." : "Its model's address is not on the allowed list."}</span>}>
      <div ref={local}>
        <Row label="Local only" note="Only models on your own computers. Web tools and connections pause.">
          <Switch label="Local only" on={privacy.localOnly} onChange={setLocal} />
        </Row>
      </div>
      {addressList.length > 0 && <div ref={addresses} className="al-advanced-addresses">
        <Row label="Allowed model addresses" note={`${name}'s model has to be at one of these.`} stacked>
          <div className="al-advanced-list">
            {addressList.map((address, i) => <Chip key={address} removeLabel={`Remove ${address}`} onRemove={() => drop(address, i)}>{address}</Chip>)}
            {!adding && <span className="al-advanced-add"><Button label="Add address" onClick={() => { open.current = true; setAdding(true); }}><Plus size={14} />Add</Button></span>}
          </div>
          {adding && <div className="al-advanced-new">
            <input type="text" inputMode="url" autoFocus autoCapitalize="none" autoCorrect="off" spellCheck={false} aria-label="New address" aria-invalid={wrong || undefined} aria-describedby={wrong ? "al-advanced-wrong" : undefined} placeholder="models.example.com" value={draft} disabled={offline}
              onChange={(e) => { setDraft(e.target.value); setWrong(false); }} onBlur={() => add(false)}
              onKeyDown={(e) => { if (e.key === "Enter") { e.preventDefault(); add(true); } else escape(() => close(true))(e); }} />
            {wrong && <small id="al-advanced-wrong" role="alert">Enter an address like models.example.com</small>}
          </div>}
        </Row>
      </div>}
    </Group>
    <div ref={remove} className="al-advanced-remove" onKeyDown={removing ? escape(shut) : undefined}>
      <Group note={!lane.archiveAssistant ? `Update Deck on ${machineName} to remove ${name}.` : removing && unfinished > 0 ? <span role="alert">{beforeRemoval}</span> : undefined}>
        <button type="button" className="settings-row al-row al-link" data-danger aria-expanded={removing} disabled={offline || busy || !lane.archiveAssistant} onClick={() => setRemoving(!removing)}>
          <span className="settings-label"><strong>Remove {name}</strong></span>
        </button>
        {removing && !unfinished && <Confirm danger title={`Remove ${name}?`} actions={<>
          <Button onClick={shut}>Keep {name}</Button>
          <Button kind="danger" disabled={busy} onClick={() => { shut(); void archive(); }}>Remove</Button>
        </>}>It stops working and leaves your sidebar. Chats and history are kept, and you can bring it back later.</Confirm>}
      </Group>
    </div>
  </>;
}
