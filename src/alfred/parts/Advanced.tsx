// The few things most people never touch: Local only, extra model addresses, removing the assistant.
import { useEffect, useRef, useState, useSyncExternalStore, type KeyboardEvent } from "react";
import { getSettings, offline, say, save, useSettings } from "../useAlfred.tsx";
import { onRecord, record } from "../host.ts";
import { Plus } from "../../phone/icons";
import { Button, Chip, Confirm, Group, Row, Switch } from "../kit.tsx";
import "./Advanced.css";

const escape = (close: () => void) => (e: KeyboardEvent) => {
  if (e.key !== "Escape") return;
  e.preventDefault(); e.stopPropagation(); // closes this, not the whole screen
  close();
};

export default function Advanced() {
  const s = useSettings();
  const unfinished = useSyncExternalStore(onRecord, () => ((record.schedules ?? []) as { status: string }[]).filter((x) => x.status !== "cancelled").length);
  const [adding, setAdding] = useState(false), [draft, setDraft] = useState(""), [wrong, setWrong] = useState(false);
  const [removing, setRemoving] = useState(false);
  const local = useRef<HTMLDivElement>(null), addresses = useRef<HTMLDivElement>(null), remove = useRef<HTMLDivElement>(null);
  const open = useRef(false), next = useRef<number | "add" | null>(null);

  // Put focus somewhere sensible after the thing that had it goes away.
  useEffect(() => {
    const to = next.current; if (to === null) return; next.current = null;
    const box = addresses.current;
    const target = !box ? local.current?.querySelector<HTMLElement>("input")
      : (to === "add" ? null : box.querySelectorAll<HTMLElement>(".al-chip button")[Math.min(to, s.endpoints.length - 1)]) ?? box.querySelector<HTMLElement>(".al-advanced-add button");
    target?.focus();
  });
  useEffect(() => { if (removing) remove.current?.querySelector<HTMLElement>(".al-confirm button")?.focus(); }, [removing]);

  const setLocal = (on: boolean) => {
    const paused = [s.imessage.on && "iMessage", s.github.on && "GitHub", s.google.on && "Google"].filter(Boolean) as string[];
    const list = paused.length > 1 ? `${paused.slice(0, -1).join(", ")} and ${paused.at(-1)}` : paused[0];
    save({ localOnly: on }, !on ? "Local only is off" : list ? `Local only is on. ${list} ${paused.length > 1 ? "pause" : "pauses"} too.` : "Local only is on");
  };

  const close = (refocus: boolean) => { open.current = false; setAdding(false); setDraft(""); setWrong(false); if (refocus) next.current = "add"; };
  const add = (refocus: boolean) => {
    if (!open.current) return; // already closed: ignore the blur that follows
    const address = draft.trim();
    if (!address) return close(refocus);
    if (!/^https?:\/\/[^\s/?#]+\S*$/i.test(address)) return setWrong(true);
    close(refocus);
    if (!getSettings().endpoints.includes(address)) save({ endpoints: [...getSettings().endpoints, address] }, "Address added");
  };

  const shut = () => { setRemoving(false); remove.current?.querySelector<HTMLElement>(".al-link")?.focus(); };
  const tasks = unfinished === 1 ? "1 scheduled task. Cancel it" : `${unfinished} scheduled tasks. Cancel them`;

  return <>
    <Group>
      <div ref={local}>
        <Row label="Local only" note="Only models on your own computers. Web tools and connections pause.">
          <Switch label="Local only" on={s.localOnly} onChange={setLocal} />
        </Row>
      </div>
      {s.endpoints.length > 0 && <div ref={addresses} className="al-advanced-addresses">
        <Row label="Allowed model addresses" stacked>
          <div className="al-advanced-list">
            {s.endpoints.map((address, i) => <Chip key={address} removeLabel={`Remove ${address}`} onRemove={() => { next.current = i; save({ endpoints: s.endpoints.filter((a) => a !== address) }, "Address removed"); }}>{address}</Chip>)}
            {!adding && <span className="al-advanced-add"><Button label="Add address" onClick={() => { open.current = true; setAdding(true); }}><Plus size={14} />Add</Button></span>}
          </div>
          {adding && <div className="al-advanced-new">
            <input type="url" inputMode="url" autoFocus autoCapitalize="none" autoCorrect="off" spellCheck={false} aria-label="New address" aria-invalid={wrong || undefined} aria-describedby={wrong ? "al-advanced-wrong" : undefined} placeholder="https://" value={draft} disabled={offline}
              onChange={(e) => { setDraft(e.target.value); setWrong(false); }} onBlur={() => add(false)}
              onKeyDown={(e) => { if (e.key === "Enter") { e.preventDefault(); add(true); } else escape(() => close(true))(e); }} />
            {wrong && <small id="al-advanced-wrong" role="alert">Enter a full address that starts with https:// or http://</small>}
          </div>}
        </Row>
      </div>}
    </Group>
    <div ref={remove} className="al-advanced-remove" onKeyDown={removing ? escape(shut) : undefined}>
      <Group note={removing && unfinished > 0 ? <span role="alert">{s.name} still has {tasks} under Scheduled, in {s.name}'s menu, before you remove it.</span> : undefined}>
        <button type="button" className="settings-row al-row al-link" data-danger aria-expanded={removing} disabled={offline} onClick={() => setRemoving(!removing)}>
          <span className="settings-label"><strong>Remove {s.name}</strong></span>
        </button>
        {removing && !unfinished && <Confirm danger title={`Remove ${s.name}?`} actions={<>
          <Button onClick={shut}>Keep {s.name}</Button>
          <Button kind="danger" onClick={() => { shut(); say(`In the real app ${s.name} would be removed now`); }}>Remove</Button>
        </>}>It stops working and leaves your sidebar. Chats and history are kept, and you can bring it back later.</Confirm>}
      </Group>
    </div>
  </>;
}
