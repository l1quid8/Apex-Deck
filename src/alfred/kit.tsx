// The building blocks every part of the new settings page is made from.
// They reuse the classes of the app's own Settings page (settings-card, settings-row, settings-label, segmented, settings-confirm).
import { useId, type ReactNode } from "react";
import { ChevronRight, X } from "../phone/icons";
import { useAlfred } from "./useAlfred.tsx";
import "./kit.css";

/** A group of rows. On the phone it has no box: just rows and hairlines. `title` only when the rows don't explain themselves. */
export const Group = ({ title, note, children, id }: { title?: string; note?: ReactNode; children: ReactNode; id?: string }) =>
  <section className="al-group" aria-label={title} id={id}>
    {title && <h3 className="al-group-title">{title}</h3>}
    <div className="settings-card al-card">{children}</div>
    {note && <p className="al-group-note">{note}</p>}
  </section>;
/** One setting: words on the left, its control on the right. Keep `note` to one short sentence, or leave it out. */
export const Row = ({ label, note, children, stacked, htmlFor, lead }: { label: ReactNode; note?: ReactNode; children?: ReactNode; stacked?: boolean; htmlFor?: string; lead?: ReactNode }) =>
  <div className={`settings-row al-row${stacked ? " stacked" : ""}`}>
    {lead}
    <div className="settings-label">{htmlFor ? <label htmlFor={htmlFor}><strong>{label}</strong></label> : <strong>{label}</strong>}{note && <small>{note}</small>}</div>
    {children}
  </div>;
/** A row that opens another page. `value` is the short summary shown before the arrow. */
export const LinkRow = ({ label, note, value, onClick, lead, danger }: { label: ReactNode; note?: ReactNode; value?: ReactNode; onClick: () => void; lead?: ReactNode; danger?: boolean }) =>
  <button type="button" className="settings-row al-row al-link" data-danger={danger || undefined} onClick={onClick}>
    {lead}
    <span className="settings-label"><strong>{label}</strong>{note && <small>{note}</small>}</span>
    {value != null && <span className="al-value">{value}</span>}
    <ChevronRight size={16} />
  </button>;
/** An on/off switch. Pass `label` for screen readers: the row's own words. */
export const Switch = ({ on, onChange, label, disabled }: { on: boolean; onChange: (on: boolean) => void; label: string; disabled?: boolean }) => {
  const { offline } = useAlfred();
  return <span className="al-switch-hit"><input type="checkbox" role="switch" className="assistant-switch al-switch" aria-label={label} checked={on} disabled={disabled || offline} onChange={(e) => onChange(e.target.checked)} /></span>;
};
/** Pick one of a few. The app's own segmented control, equal widths on the phone. */
export const Segments = <T extends string>({ value, options, onChange, label, disabled }: { disabled?: boolean; value: T; options: { id: T; label: string }[]; onChange: (id: T) => void; label: string }) => {
  const { offline } = useAlfred();
  return <div className="segmented al-segments" role="radiogroup" aria-label={label} onKeyDown={(e) => {
    const step = ({ ArrowRight: 1, ArrowDown: 1, ArrowLeft: -1, ArrowUp: -1 } as Record<string, number>)[e.key]; if (!step) return;
    e.preventDefault(); // arrows move, Space or Enter picks
    const all = [...e.currentTarget.querySelectorAll<HTMLButtonElement>("button")], at = all.indexOf(document.activeElement as HTMLButtonElement);
    all[(at + step + all.length) % all.length]?.focus();
  }}>
    {options.map((o) => <button key={o.id} type="button" role="radio" aria-checked={o.id === value} tabIndex={o.id === value ? 0 : -1} className={`seg${o.id === value ? " on" : ""}`} disabled={offline || disabled} onClick={() => onChange(o.id)}>{o.label}</button>)}
  </div>;
};
/** A drop-down. Children are <option>/<optgroup>. */
export const Select = ({ value, onChange, label, children, id, disabled }: { value: string; onChange: (value: string) => void; label: string; children: ReactNode; id?: string; disabled?: boolean }) => {
  const { offline } = useAlfred();
  return <select id={id} className="al-select" aria-label={label} value={value} disabled={disabled || offline} onChange={(e) => onChange(e.target.value)}>{children}</select>;
};
/** kind: "main" for the one thing to do next, "danger" to remove or delete, "quiet" for text-only, plain otherwise. */
export const Button = ({ children, onClick, kind, disabled, type = "button", label }: { children: ReactNode; onClick?: () => void; kind?: "main" | "danger" | "quiet"; disabled?: boolean; type?: "button" | "submit"; label?: string }) => {
  const { offline } = useAlfred();
  return <button type={type} className={`al-button${kind === "main" ? " primary" : ""}`} data-kind={kind} aria-label={label} disabled={disabled || offline} onClick={onClick}>{children}</button>;
};
/** Ask before something that matters, inside the page, right under what was tapped. `danger` tints it red. */
export const Confirm = ({ title, children, actions, danger }: { title: string; children?: ReactNode; actions: ReactNode; danger?: boolean }) => {
  const id = useId();
  return <div className="settings-confirm al-confirm" data-danger={danger || undefined} role="group" aria-labelledby={id}><strong id={id}>{title}</strong>{children && <p>{children}</p>}<div className="settings-confirm-actions">{actions}</div></div>;
};
/** A removable word or phrase. */
export const Chip = ({ children, onRemove, removeLabel }: { children: ReactNode; onRemove?: () => void; removeLabel?: string }) => {
  const { offline } = useAlfred();
  return <span className="al-chip"><span>{children}</span>{onRemove && <button type="button" aria-label={removeLabel} disabled={offline} onClick={onRemove}><X size={13} /></button>}</span>;
};
/** Label above a text box. */
export const Field = ({ label, note, children }: { label: string; note?: ReactNode; children: ReactNode }) =>
  <label className="al-field"><span>{label}</span>{children}{note && <small>{note}</small>}</label>;
/** A quiet line of help. One sentence. */
export const Note = ({ children }: { children: ReactNode }) => <p className="al-note">{children}</p>;
/** Connected / Off / Needs attention: a dot plus the word, never colour alone. */
export const Status = ({ state, children }: { state: "on" | "off" | "problem"; children: ReactNode }) => <span className="al-status" data-state={state}><i aria-hidden="true" />{children}</span>;
