// The one list of things the assistant always asks about, even with Full access.
import { useEffect, useRef, useState, type FormEvent } from "react";
import { Plus } from "../../phone/icons";
import { Button, Chip, Confirm, Field, Note, Row } from "../kit.tsx";
import { ASK_MENU, askLabel, useAlfred } from "../useAlfred.tsx";
import type { AlfredAsk } from "../../personalAssistant.ts";
import "./AskList.css";

const GROUPS = ["Outside Deck", "On your computers", "Inside Deck"] as const;
/** Dropping one of these with Full access is asked about first. */
const SERIOUS: AlfredAsk[] = ["send", "delete"];
const lower = (label: string) => label[0].toLowerCase() + label.slice(1);
const tidy = (words: string) => words.trim().replace(/\s+/g, " ");
const same = (a: string, b: string) => tidy(a).toLowerCase() === tidy(b).toLowerCase();

export default function AskList() {
  const { record, policy, access, name, offline, modern, machineName, save } = useAlfred();
  const [open, setOpen] = useState(false), [text, setText] = useState(""), [dupe, setDupe] = useState(false);
  const [asking, setAsking] = useState<AlfredAsk | null>(null);
  const root = useRef<HTMLDivElement>(null);
  /** Where focus goes once the list has been drawn again. */
  const next = useRef<(() => HTMLElement | null | undefined) | null>(null);
  useEffect(() => { const to = next.current; next.current = null; to?.()?.focus(); });

  const find = (css: string) => root.current?.querySelectorAll<HTMLElement>(css) ?? [];
  const locked = policy.alwaysAsk, soft = policy.preferences.map((item) => item.text);
  const left = ASK_MENU.filter((item) => !locked.includes(item.id));
  if (open && access === "read") setOpen(false); // so it does not reopen by itself later
  const show = open && access !== "read" && !offline;
  if (asking && (access !== "full" || !locked.includes(asking))) setAsking(null); // nor does an old question
  const confirming = asking && !offline ? asking : null;
  useEffect(() => { if (confirming) find(".al-confirm button")[0]?.focus(); }, [confirming]);
  const chipAt = (at: number) => () => { const chips = find(".al-chip button"); return chips[Math.min(at, chips.length - 1)] ?? find(".al-asklist-add button")[0] ?? find(".al-asklist-option, input")[0]; };

  const add = (id: AlfredAsk) => save({ settings: { policy: { alwaysAsk: [...locked, id] } } }, `${name} now asks before ${lower(askLabel(id))}`);
  const pick = (id: AlfredAsk, at: number) => {
    setDupe(false);
    next.current = () => { const rows = find(".al-asklist-option"); return rows[Math.min(at, rows.length - 1)] ?? find("input")[0]; };
    void add(id);
  };
  const drop = (id: AlfredAsk) => {
    next.current = chipAt(locked.indexOf(id));
    setAsking(null);
    void save({ settings: { policy: { alwaysAsk: locked.filter((item) => item !== id) } } }, `${name} no longer has to ask before ${lower(askLabel(id))}`);
  };
  const remove = (id: AlfredAsk) => {
    setDupe(false);
    if (access === "full" && SERIOUS.includes(id)) setAsking(id); else drop(id);
  };
  const keep = () => { const at = confirming ? locked.indexOf(confirming) : 0; next.current = chipAt(at); setAsking(null); };
  const forget = (words: string, at: number) => {
    setDupe(false);
    next.current = chipAt(locked.length + at);
    void save({ settings: { policy: { preferences: soft.filter((item) => item !== words) } } }, `Removed the preference “${words}”`);
  };
  const addOwn = (e: FormEvent) => {
    e.preventDefault();
    const words = tidy(text);
    if (!words || offline) return;
    const known = ASK_MENU.find((item) => same(item.label, words));
    if (known ? locked.includes(known.id) : soft.some((item) => same(item, words))) { setDupe(true); return; }
    setText("");
    const kept = words[0].toUpperCase() + words.slice(1);
    void (known ? add(known.id) : save({ settings: { policy: { preferences: [...soft, kept] } } }, `${name} will try to ask before “${kept}”`))
      .then((ok) => { if (!ok) setText((now) => now || words); }); // a failed save keeps the words to try again
  };
  const start = () => { next.current = () => find(".al-asklist-option, input")[0]; setOpen(true); };
  const done = () => { next.current = () => find(".al-asklist-add button")[0]; setOpen(false); setText(""); setDupe(false); };

  const note = "Even with Full access.";
  if (access === "read") return <Row stacked label="Enforced by Deck" note={note}><Note>Not needed with Read only.</Note></Row>;
  // An older service saves no list, so none is shown as if it held anything.
  if (!modern && !record.policy) return <Row stacked label="Enforced by Deck" note={note}>
    <div className="al-asklist"><Note>Update Deck on {machineName} to change this.</Note><span className="al-asklist-add"><Button disabled><Plus size={14} />Add</Button></span></div>
  </Row>;
  return <Row stacked label="Enforced by Deck" note={note}>
    <div className="al-asklist" ref={root} onKeyDown={(e) => {
      if (e.key !== "Escape" || !(confirming || show)) return;
      e.preventDefault(); e.stopPropagation();
      if (confirming) keep(); else done();
    }}>
      {!modern && <Note>Update Deck on {machineName} to change this.</Note>}
      <div className="al-asklist-chips">
        {locked.length === 0 && <Note>Nothing yet.</Note>}
        {locked.map((id) => <Chip key={id} removeLabel={`Stop asking before: ${askLabel(id)}`} onRemove={modern ? () => remove(id) : undefined}>{askLabel(id)}</Chip>)}
        {!show && <span className="al-asklist-add"><Button onClick={start} disabled={!modern}><Plus size={14} />Add</Button></span>}
      </div>
      {confirming && <Confirm danger title={`Stop asking before ${lower(askLabel(confirming))}?`} actions={<>
        <Button onClick={keep}>Keep asking</Button>
        <Button kind="danger" onClick={() => drop(confirming)}>Stop asking</Button>
      </>}>{name} has Full access, so it could do this without asking you.</Confirm>}
      {soft.length > 0 && <div className="al-asklist-soft">
        <div className="settings-label"><strong>Preferences</strong><small>{name} tries to follow these, but can miss one. They do not block anything.</small></div>
        <div className="al-asklist-chips">{soft.map((words, at) => <Chip key={words} removeLabel={`Remove preference: ${words}`} onRemove={modern ? () => forget(words, at) : undefined}>{words}</Chip>)}</div>
      </div>}
      {show && modern && <div className="al-asklist-chooser" role="group" aria-label="Add to Always ask me before">
        {GROUPS.map((group) => {
          const items = left.filter((item) => item.group === group);
          return items.length > 0 && <div key={group} role="group" aria-label={group}>
            <h4>{group}</h4>
            {items.map((item) => <button key={item.id} type="button" className="al-asklist-option" onClick={() => pick(item.id, left.indexOf(item))}><Plus size={14} /><span>{item.label}</span></button>)}
          </div>;
        })}
        <form className="al-asklist-own" onSubmit={addOwn}>
          <Field label="In your own words" note={`A preference ${name} tries to follow. It can miss one, so it is not a lock.`}><input value={text} maxLength={80} placeholder="For example: emailing clients" enterKeyHint="done" onChange={(e) => { setText(e.target.value); setDupe(false); }} /></Field>
          <Button type="submit" label="Add your own">Add</Button>
        </form>
        <div role="status">{dupe && <Note>Already on the list.</Note>}</div>
        <div className="al-asklist-done"><Button onClick={done}>Done</Button></div>
      </div>}
    </div>
  </Row>;
}
