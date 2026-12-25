// Quiet hours: a switch, and when it is on, the two times it runs between.
import { useState } from "react";
import { Row, Switch } from "../kit.tsx";
import { clock, useAlfred } from "../useAlfred.tsx";
import "./Quiet.css";

/** A time box that saves when you leave it or press Enter, never halfway through typing. */
export function TimeBox({ value, label, disabled, onCommit }: { value: string; label: string; disabled?: boolean; onCommit: (time: string) => void }) {
  const { offline } = useAlfred();
  const [draft, setDraft] = useState(value), [seen, setSeen] = useState(value);
  if (seen !== value) { setSeen(value); setDraft(value); } // saved, refused or undone
  const commit = () => {
    setDraft(value); // a save that goes through brings the new value straight back
    if (draft && draft !== value) onCommit(draft);
  };
  return <input type="time" aria-label={label} value={draft} disabled={disabled || offline} onChange={(e) => setDraft(e.target.value)} onBlur={commit} onKeyDown={(e) => { if (e.key === "Enter") commit(); }} />;
}

/** The host forgets the times when quiet hours go off, so they are kept here to bring back. */
const kept = new Map<string, { start: string; end: string }>();

export default function Quiet() {
  const { record, name, policy, save, say } = useAlfred(), quiet = record.quietHours;
  if (quiet) kept.set(record.id, { start: quiet.start, end: quiet.end });
  const set = (end: "start" | "end", time: string) => {
    if (!quiet) return;
    if (time === quiet[end === "start" ? "end" : "start"]) say("Pick two different times", { problem: true });
    else save({ settings: { quietHours: { ...quiet, [end]: time } } }, `Quiet hours ${end} at ${clock(time)}`);
  };
  return <Row label="Quiet hours">
    <Switch label="Quiet hours" on={!!quiet} onChange={(on) => save({ settings: { quietHours: on ? kept.get(record.id) ?? { start: "22:00", end: "07:00" } : null } }, `Quiet hours are ${on ? "on" : "off"}`)} />
    {quiet && <div className="al-quiet-more">
      <div className="al-quiet-times">
        <span>From <TimeBox label="Quiet hours start" value={quiet.start} onCommit={(time) => set("start", time)} /></span>
        <span>to <TimeBox label="Quiet hours end" value={quiet.end} onCommit={(time) => set("end", time)} /></span>
      </div>
      <small>{name} won't notify you until {clock(quiet.end)}{policy.urgentThroughQuiet ? ", unless it is urgent" : ""}.</small>
    </div>}
  </Row>;
}
