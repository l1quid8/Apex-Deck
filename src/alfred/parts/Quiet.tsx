// Quiet hours: a switch, and when it is on, the two times it runs between.
import { useState } from "react";
import { Row, Switch } from "../kit.tsx";
import { clock, getSettings, offline, save, say, useSettings } from "../useAlfred.tsx";
import "./Quiet.css";

/** One end of the quiet hours. It saves when you leave the box or press Enter, never halfway through typing. */
function Time({ end, label }: { end: "from" | "to"; label: string }) {
  const value = useSettings().quiet[end];
  const [draft, setDraft] = useState(value), [seen, setSeen] = useState(value);
  if (seen !== value) { setSeen(value); setDraft(value); } // Undo changed it
  const commit = () => {
    const { quiet } = getSettings();
    if (draft && draft !== quiet[end]) {
      if (draft === quiet[end === "from" ? "to" : "from"]) say("Pick two different times", { problem: true });
      else save({ quiet: { ...quiet, [end]: draft } }, `Quiet hours ${end === "from" ? "start" : "end"} at ${clock(draft)}`);
    }
    setDraft(getSettings().quiet[end]);
  };
  return <input type="time" aria-label={label} value={draft} disabled={offline} onChange={(e) => setDraft(e.target.value)} onBlur={commit} onKeyDown={(e) => { if (e.key === "Enter") commit(); }} />;
}

export default function Quiet() {
  const s = useSettings(), { quiet } = s;
  return <Row label="Quiet hours">
    <Switch label="Quiet hours" on={quiet.on} onChange={(on) => save({ quiet: { ...quiet, on } }, `Quiet hours are ${on ? "on" : "off"}`)} />
    {quiet.on && <div className="al-quiet-more">
      <div className="al-quiet-times">
        <span>From <Time end="from" label="Quiet hours start" /></span>
        <span>to <Time end="to" label="Quiet hours end" /></span>
      </div>
      <small>{s.name} won't notify you until {clock(quiet.to)}{s.urgent ? ", unless it is urgent" : ""}.</small>
    </div>}
  </Row>;
}
