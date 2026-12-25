// How the assistant talks, in your own words.
import { useAlfred } from "../useAlfred.tsx";
import { useBox } from "./Identity.tsx";

export default function Personality() {
  const { record, offline, save } = useAlfred(), style = useBox(record.style);
  const saveStyle = () => {
    // Just passing through must not rewrite words saved elsewhere with spaces around them.
    if (style.draft === record.style) return;
    const next = style.draft.trim();
    if (next !== record.style) void save({ settings: { style: next } }, next ? "Personality saved" : "Personality cleared");
    // A refused save puts the old words back through the box itself.
    style.setDraft(offline ? record.style : next);
  };

  return <div className="settings-row al-row stacked">
    <textarea aria-label="Personality" className="al-identity-style" ref={style.ref} rows={2} maxLength={2000} value={style.draft} disabled={offline} enterKeyHint="done"
      placeholder="How should it talk to you? For example: Short answers. No jargon."
      onChange={(e) => style.setDraft(e.target.value)} onBlur={saveStyle}
      onKeyDown={(e) => {
        if (e.key === "Enter" && !e.shiftKey && !e.nativeEvent.isComposing) { e.preventDefault(); saveStyle(); }
        style.escape(e);
      }} />
  </div>;
}
