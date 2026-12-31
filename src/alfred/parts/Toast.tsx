// The small message after a change, with Undo.
import { useEffect, useLayoutEffect, useRef } from "react";
import { X } from "../../phone/icons";
import { useAlfred } from "../useAlfred.tsx";
import "./Toast.css";

export default function Toast() {
  const { toast, hold, release, dismiss, phone } = useAlfred();
  const root = useRef<HTMLDivElement>(null), box = useRef<HTMLDivElement>(null), tapped = useRef<HTMLElement | null>(null), trail = useRef<HTMLElement[]>([]);
  // If it sits on the question or row just used, scroll that up above it (the page keeps room for this).
  const keepClear = () => {
    if (phone) return; // Inline on phones, so the message never covers a row.
    const el = tapped.current, ask = document.activeElement?.closest<HTMLElement>(".al-confirm");
    const row = el?.isConnected ? el.closest<HTMLElement>(".al-row") : null;
    const near = ask ?? (row && row.offsetHeight < 200 ? row : el);
    const scroller = near?.closest(".al-scroll,.assistant-workspace-subview");
    if (!box.current || !near?.isConnected || !scroller) return;
    const a = near.getBoundingClientRect(), b = box.current.getBoundingClientRect();
    if (a.bottom > b.top - 8 && a.top < b.bottom) scroller.scrollBy({ top: Math.min(a.bottom - b.top + 8, Math.max(0, a.top - scroller.getBoundingClientRect().top)) });
  };
  // Remember what was last used on the page. A tap can also open a question under an earlier message.
  useEffect(() => {
    let frame = 0;
    const note = (e: Event) => {
      const el = e.target as HTMLElement, page = root.current?.closest(".al-settings, .al-screen, .al-sheet");
      if (!page?.contains(el) || root.current!.contains(el)) return;
      if ((e as KeyboardEvent).key === "Tab") return; // tabbing over to the message is not using a control
      tapped.current = el;
      trail.current = [];
      for (let up = el.parentElement; up && up !== page; up = up.parentElement) trail.current.push(up);
      if (e.type === "click") { cancelAnimationFrame(frame); frame = requestAnimationFrame(keepClear); }
    };
    const events = ["pointerdown", "keydown", "click"];
    events.forEach((name) => document.addEventListener(name, note, true));
    return () => { cancelAnimationFrame(frame); events.forEach((name) => document.removeEventListener(name, note, true)); };
  }, []);
  useLayoutEffect(keepClear, [toast?.id]);
  /** Don't drop keyboard focus when the message's own button goes away. */
  const then = (act: () => void) => () => {
    const had = box.current?.contains(document.activeElement);
    act();
    // Next frame, so the page has redrawn. What was used may be gone or remade (a removed row, then Undo).
    if (had) requestAnimationFrame(() => {
      const el = tapped.current, label = el?.getAttribute("aria-label");
      const same = el?.isConnected ? el : label ? root.current?.closest(".al-settings, .al-screen, .al-sheet")?.querySelector<HTMLElement>(`[aria-label="${CSS.escape(label)}"]`) : null;
      const near = () => trail.current.find((up) => up.isConnected)?.querySelector<HTMLElement>("button:enabled,input:enabled,select:enabled,textarea:enabled");
      (same ?? near())?.focus({ preventScroll: true });
    });
  };
  const message = toast && <div className="al-toast-box" key={toast.id} ref={box} onFocus={hold} onBlur={release} data-problem={toast.problem || undefined}>
    {toast.problem && <svg width="16" height="16" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true"><path d="M12 3 2 20h20L12 3Z" /><path d="M12 10v4M12 17h.01" /></svg>}
    <span className="al-toast-text">{toast.text}</span>
    {toast.undo && <button type="button" className="al-toast-undo" onClick={then(toast.undo)}>Undo</button>}
    <button type="button" className="al-toast-close" aria-label="Dismiss" onClick={then(dismiss)}><X size={16} /></button>
  </div>;
  // Both live regions stay on the page so a new message is read out once.
  return <div className="al-toast" ref={root}>
    <div role="status">{!toast?.problem && message}</div>
    <div role="alert">{toast?.problem && message}</div>
  </div>;
}
