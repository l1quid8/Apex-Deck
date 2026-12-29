// Model, thinking and access in one place by the message box. The same settings as the Settings page.
import { useEffect, useRef, useState } from "react";
import { useBackLayer } from "../../backLayers.ts";
import { ChevronDown } from "../../phone/icons";
import { Group, LinkRow } from "../kit.tsx";
import Access, { levelOf } from "../parts/Access.tsx";
import Model, { useModelNow } from "../parts/Model.tsx";
import Toast from "../parts/Toast.tsx";
import { ACCESS, useAlfred } from "../useAlfred.tsx";
import "./home.css";

function Body({ close, phone }: { close: () => void; phone?: boolean }) {
  const { open } = useAlfred();
  return <div className="al-settings al-quick">
    <Group><Model quick /></Group><Group title="Access"><Access /></Group><Group><LinkRow label="All settings" onClick={() => { close(); open("settings"); }} /></Group>
    {/* The sheet covers the page's own message, so it shows its own, with Undo. */}
    {phone && <Toast />}</div>;
}
export function Pill({ phone }: { phone?: boolean }) {
  const level = ACCESS[levelOf(useAlfred().access)], now = useModelNow(), [open, setOpen] = useState(false);
  const root = useRef<HTMLDivElement>(null), trigger = useRef<HTMLButtonElement>(null), sheet = useRef<HTMLDialogElement>(null);
  // The sheet closes first: while it is modal the pill can't take focus.
  const close = () => { sheet.current?.close(); setOpen(false); trigger.current?.focus({ preventScroll: true }); };
  useBackLayer(close, open);
  useEffect(() => {
    if (!open) return;
    if (phone) { sheet.current?.showModal(); return; }
    const pop = root.current?.querySelector<HTMLElement>(".al-pop");
    (pop?.querySelector<HTMLElement>("select:not(:disabled)") ?? pop)?.focus();
    const away = (e: PointerEvent) => { if (!root.current?.contains(e.target as Node)) setOpen(false); };
    document.addEventListener("pointerdown", away, true);
    return () => document.removeEventListener("pointerdown", away, true);
  }, [open, phone]);
  // Tabbing out of the popover closes it and leaves focus where it went.
  return <div className="al-pill-line" ref={root} onBlur={(e) => { if (open && !phone && e.relatedTarget && !e.currentTarget.contains(e.relatedTarget)) setOpen(false); }} onKeyDown={(e) => { if (open && e.key === "Escape") { e.preventDefault(); e.stopPropagation(); close(); } if (e.key === "Enter" && (e.target as HTMLElement).tagName !== "BUTTON") e.preventDefault(); }}>
    <button type="button" ref={trigger} className="al-pill" aria-expanded={open} aria-haspopup="dialog" aria-label={`Model and access: ${now.label}${now.level ? `, ${now.level} thinking` : ""}, ${level}`} onClick={() => open ? close() : setOpen(true)}>
      <span>{now.label}{now.level && <em>{now.level}</em>}</span><i aria-hidden="true" /><span>{level}</span><ChevronDown size={14} />
    </button>
    {open && (phone
      ? <dialog ref={sheet} className="al-sheet" aria-label="Model and access" onCancel={(e) => { e.preventDefault(); close(); }} onClick={(e) => { if (e.target === e.currentTarget) close(); }}><div className="al-sheet-in"><header><h2>Model and access</h2><button type="button" onClick={close}>Done</button></header><Body phone close={close} /></div></dialog>
      : <div className="al-pop" role="dialog" aria-label="Model and access" tabIndex={-1}><Body close={close} /></div>)}
  </div>;
}
