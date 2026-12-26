// When the assistant writes to you without being asked.
import { Segments } from "../kit.tsx";
import { ATTENTION, useAlfred } from "../useAlfred.tsx";
import "./Access.css";
import "./Quiet.css";

export default function Attention() {
  const { name, policy, modern, machineName, save } = useAlfred(), value = policy.attention;
  const said = { asked: "only if you ask", needed: "when needed", posted: "to keep you posted" };
  return <div className="settings-row al-row stacked al-access">
    <fieldset className="al-attention" disabled={!modern}>
      <Segments label="When it writes to you" value={value} options={ATTENTION} onChange={(attention) => attention !== value && save({ settings: { policy: { attention } } }, `${name} will write ${said[attention]}`)} />
    </fieldset>
    <p className="al-note">{!modern ? `Update Deck on ${machineName} to change this.` : value === "asked" ? "Nothing is sent to you. Things that need you wait in the chat." : value === "needed" ? "Writes when something needs your answer, is blocked, or you asked to be told." : "Also writes when work starts and finishes."}</p>
  </div>;
}
