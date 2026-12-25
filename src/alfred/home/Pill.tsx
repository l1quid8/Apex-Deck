// Model, thinking and access in one place by the message box. The same settings as the Settings page.
import { useEffect, useRef, useState } from "react";
import { useBackLayer } from "../../backLayers.ts";
import { ChevronDown } from "../../phone/icons";
import { Group, LinkRow } from "../kit.tsx";
import { modelNow } from "../parts/Model.tsx";
import Model from "../parts/Model.tsx";
import Access from "../parts/Access.tsx";
import { useSettings } from "../useAlfred.tsx";
import { nav } from "./home.ts";

export const ACCESS = { read: "Read only", ask: "Ask first", full: "Full access" };
function Body({ close }: { close: () => void }) {
  return <div className="al-settings al-quick"><Group><Model /></Group><Group title="Access"><Access /></Group><Group><LinkRow label="All settings" onClick={() => { close(); nav.open("settings"); }} /></Group></div>;
}
export function Pill({ phone }: { phone?: boolean }) {
  const s = useSettings(), now = modelNow(s), [open, setOpen] = useState(false);
  const root = useRef<HTMLDivElement>(null), trigger = useRef<HTMLButtonElement>(null), sheet = useRef<HTMLDialogElement>(null);
  const close = () => { setOpen(false); trigger.current?.focus({ preventScroll: true }); };
  useBackLayer(close, open);
  useEffect(() => {
    if (!open) return;
    if (phone) { sheet.current?.showModal(); return; }
    root.current?.querySelector<HTMLElement>(".al-pop select")?.focus();
    const away = (e: PointerEvent) => { if (!root.current?.contains(e.target as Node)) setOpen(false); };
    document.addEventListener("pointerdown", away, true);
    return () => document.removeEventListener("pointerdown", away, true);
  }, [open, phone]);
  return <div className="al-pill-line" ref={root} onKeyDown={(e) => { if (open && e.key === "Escape") { e.preventDefault(); e.stopPropagation(); close(); } if (e.key === "Enter" && (e.target as HTMLElement).tagName !== "BUTTON") e.preventDefault(); }}>
    <button type="button" ref={trigger} className="al-pill" aria-expanded={open} aria-haspopup="dialog" aria-label={`Model and access: ${now.label}${now.level ? `, ${now.level} thinking` : ""}, ${ACCESS[s.access]}`} onClick={() => open ? close() : setOpen(true)}>
      <span>{now.label}{now.level && <em>{now.level}</em>}</span><i aria-hidden="true" /><span>{ACCESS[s.access]}</span><ChevronDown size={14} />
    </button>
    {open && (phone
      ? <dialog ref={sheet} className="al-sheet" aria-label="Model and access" onCancel={(e) => { e.preventDefault(); close(); }} onClick={(e) => { if (e.target === e.currentTarget) close(); }}><div className="al-sheet-in"><header><h2>Model and access</h2><button type="button" onClick={close}>Done</button></header><Body close={close} /></div></dialog>
      : <div className="al-pop" role="dialog" aria-label="Model and access"><Body close={close} /></div>)}
  </div>;
}
