// How the assistant talks, in your own words.
import { getSettings, offline, save, useSettings } from "../useAlfred.tsx";
import { useBox } from "./Identity.tsx";

export default function Personality() {
  const s = useSettings(), style = useBox(s.style);
  const saveStyle = () => {
    const next = style.draft.trim();
    if (next !== getSettings().style) save({ style: next }, next ? "Personality saved" : "Personality cleared");
    style.setDraft(getSettings().style);
  };

  return <>
    <div className="settings-row al-row stacked">
            <textarea aria-label="Personality" className="al-identity-style" ref={style.ref} rows={2} value={style.draft} disabled={offline} placeholder="How should it talk to you? For example: Short answers. No jargon."
        onChange={(e) => style.setDraft(e.target.value)} onBlur={saveStyle}
        onKeyDown={(e) => {
          if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) { e.preventDefault(); saveStyle(); }
          style.escape(e);
        }} />
    </div>
  </>;
}
