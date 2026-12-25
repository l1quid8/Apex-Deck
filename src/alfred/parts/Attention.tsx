// When the assistant writes to you without being asked.
import { ATTENTION } from "../home/home.ts";
import { Segments } from "../kit.tsx";
import "./Access.css";
import { save, useSettings } from "../useAlfred.tsx";

export default function Attention() {
  const s = useSettings();
  return <div className="settings-row al-row stacked al-access">
    <Segments label="When it writes to you" value={s.attention} options={ATTENTION} onChange={(attention) => attention !== s.attention && save({ attention }, "Interruptions changed")} />
    <p className="al-note">{s.attention === "asked" ? "Nothing is sent to you. Things that need you wait in the chat." : s.attention === "needed" ? "Writes when something needs your answer, is blocked, or you asked to be told." : "Also writes when work starts and finishes."}</p>
  </div>;
}
