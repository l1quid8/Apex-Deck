// The one list of things the assistant always asks about, even with Full access.
import { useEffect, useRef, useState, type FormEvent } from "react";
import { Plus } from "../../phone/icons";
import { Button, Chip, Field, Note, Row } from "../kit.tsx";
import { ASK_MENU, getSettings, offline, save, useSettings, type AskItem } from "../useAlfred.tsx";
import "./AskList.css";

const GROUPS = ["Outside Deck", "On your computers", "Inside Deck"] as const;
const lower = (label: string, own?: boolean) => own ? `“${label}”` : label[0].toLowerCase() + label.slice(1);
const tidy = (words: string) => words.trim().replace(/\s+/g, " ");
const same = (a: string, b: string) => tidy(a).toLowerCase() === tidy(b).toLowerCase();

export default function AskList() {
  const s = useSettings();
  const [open, setOpen] = useState(false), [text, setText] = useState(""), [dupe, setDupe] = useState(false);
  const root = useRef<HTMLDivElement>(null);
  /** Where focus goes once the list has been drawn again. */
  const next = useRef<(() => HTMLElement | null | undefined) | null>(null);
  useEffect(() => { const to = next.current; next.current = null; to?.()?.focus(); });

  const find = (css: string) => root.current?.querySelectorAll<HTMLElement>(css) ?? [];
  const left = ASK_MENU.filter((item) => !s.askBefore.some((a) => a.id === item.id || same(a.label, item.label)));
  if (open && s.access === "read") setOpen(false); // so it does not reopen by itself later
  const show = open && s.access !== "read" && !offline;

  const add = ({ id, label, own }: AskItem) => save({ askBefore: [...getSettings().askBefore, own ? { id, label, own } : { id, label }] }, `Now asks before ${lower(label, own)}`);
  /** A failed save draws nothing new, so it must not leave a focus move waiting. */
  const saved = () => getSettings().askBefore !== s.askBefore;
  const pick = (item: AskItem, at: number) => {
    setDupe(false);
    add(item);
    if (saved()) next.current = () => { const rows = find(".al-asklist-option"); return rows[Math.min(at, rows.length - 1)] ?? find("input")[0]; };
  };
  const remove = (item: AskItem, at: number) => {
    setDupe(false);
    save({ askBefore: s.askBefore.filter((a) => a.id !== item.id) }, `No longer asks before ${lower(item.label, item.own)}`);
    if (saved()) next.current = () => { const chips = find(".al-chip button"); return chips[Math.min(at, chips.length - 1)] ?? find(".al-asklist-add button")[0] ?? find(".al-asklist-option, input")[0]; };
  };
  const addOwn = (e: FormEvent) => {
    e.preventDefault();
    const words = tidy(text);
    if (!words) return;
    if (s.askBefore.some((a) => same(a.label, words))) { setDupe(true); return; }
    const known = ASK_MENU.find((item) => same(item.label, words));
    add(known ?? { id: "own-" + Date.now(), label: words[0].toUpperCase() + words.slice(1), own: true });
    if (saved()) setText(""); // a failed save keeps the words to try again
  };
  const start = () => { next.current = () => find(".al-asklist-option, input")[0]; setOpen(true); };
  const done = () => { next.current = () => find(".al-asklist-add button")[0]; setOpen(false); setText(""); setDupe(false); };

  const locked = s.askBefore.filter((a) => !a.own), soft = s.askBefore.filter((a) => a.own);
  const chip = (item: AskItem) => <Chip key={item.id} removeLabel={`Stop asking before: ${item.label}`} onRemove={() => remove(item, s.askBefore.indexOf(item))}>{item.label}</Chip>;
  return <Row stacked label="Enforced by Deck" note="Even with Full access.">
    {s.access === "read" ? <Note>Not needed with Read only.</Note> :
      <div className="al-asklist" ref={root} onKeyDown={(e) => { if (e.key === "Escape" && show) { e.preventDefault(); e.stopPropagation(); done(); } }}>
        <div className="al-asklist-chips">
          {locked.length === 0 && <Note>Nothing yet.</Note>}
          {locked.map(chip)}
          {!show && <span className="al-asklist-add"><Button onClick={start}><Plus size={14} />Add</Button></span>}
        </div>
        {soft.length > 0 && <div className="al-asklist-soft"><div className="settings-label"><strong>Preferences</strong><small>{s.name} tries to follow these, but can miss one.</small></div><div className="al-asklist-chips">{soft.map(chip)}</div></div>}
        {show && <div className="al-asklist-chooser" role="group" aria-label="Add to Always ask me before">
          {GROUPS.map((group) => {
            const items = left.filter((item) => item.group === group);
            return items.length > 0 && <div key={group} role="group" aria-label={group}>
              <h4>{group}</h4>
              {items.map((item) => <button key={item.id} type="button" className="al-asklist-option" onClick={() => pick(item, left.indexOf(item))}><Plus size={14} /><span>{item.label}</span></button>)}
            </div>;
          })}
          <form className="al-asklist-own" onSubmit={addOwn}>
            <Field label="In your own words" note="Saved as a preference unless it matches one above."><input value={text} maxLength={80} placeholder="For example: emailing clients" enterKeyHint="done" onChange={(e) => { setText(e.target.value); setDupe(false); }} /></Field>
            <Button type="submit" label="Add your own">Add</Button>
          </form>
          <div role="status">{dupe && <Note>Already on the list.</Note>}</div>
          <div className="al-asklist-done"><Button onClick={done}>Done</Button></div>
        </div>}
      </div>}
  </Row>;
}
