// Who the assistant is: photo, name and reply style.
import { useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent } from "react";
import { Avatar } from "../../Avatar.tsx";
import { Camera } from "../../phone/icons";
import { getSettings, go, offline, save, say, useSettings } from "../useAlfred.tsx";
import "./Identity.css";

/** A text box that is as tall as its words and follows the saved value while you're not in it. */
export function useBox(saved: string) {
  const ref = useRef<HTMLTextAreaElement>(null);
  const [draft, setDraft] = useState(saved);
  // Undo hands focus back to the box, so an untouched box follows too.
  const last = useRef(saved);
  useEffect(() => {
    const before = last.current; last.current = saved;
    setDraft((now) => document.activeElement !== ref.current || now === before ? saved : now);
  }, [saved]);
  const fit = () => {
    const box = ref.current; if (!box) return;
    box.style.height = "auto";
    box.style.height = `${box.scrollHeight + box.offsetHeight - box.clientHeight}px`;
  };
  useLayoutEffect(fit, [draft]);
  useEffect(() => {
    const box = ref.current; if (!box) return;
    let width = 0;
    const watch = new ResizeObserver(() => { if (box.offsetWidth !== width) { width = box.offsetWidth; fit(); } });
    watch.observe(box);
    return () => watch.disconnect();
  }, []);
  /** Escape puts the saved text back. */
  const escape = (e: KeyboardEvent) => {
    if (e.key !== "Escape" || draft === saved) return;
    e.preventDefault(); e.stopPropagation(); setDraft(saved);
  };
  return { ref, draft, setDraft, escape };
}

export default function Identity() {
  const s = useSettings();
  const name = useBox(s.name);

  // Afterwards the box shows what was really saved, so a failed save puts the old text back.
  const saveName = () => {
    const next = name.draft.trim();
    if (!next) say("Your assistant needs a name", { problem: true });
    else if (next !== getSettings().name) save({ name: next }, `Name is now ${next}`);
    name.setDraft(getSettings().name);
  };
  return <>
    <div className="settings-row al-row al-identity-who">
      <button type="button" className="al-photo-button al-identity-photo" aria-label="Photo: change it" onClick={() => go("photo")}>
        {s.look.image ? <img className="identicon identicon-lg" src={s.look.image} alt="" /> : <Avatar seed={s.look.seed} color={s.look.color} size="lg" />}
        <span className="al-identity-camera" aria-hidden="true"><Camera size={11} /></span>
      </button>
      <div className="al-field al-identity-name">
        <label htmlFor="al-identity-name">Name</label>
        <textarea id="al-identity-name" ref={name.ref} rows={1} maxLength={40} value={name.draft} disabled={offline} autoComplete="off" spellCheck={false} enterKeyHint="done"
          onChange={(e) => name.setDraft(e.target.value.replace(/[\r\n]+/g, " "))} onBlur={saveName}
          onKeyDown={(e) => {
            if (e.key === "Enter" && !e.nativeEvent.isComposing) { e.preventDefault(); saveName(); }
            name.escape(e);
          }} />
      </div>
    </div>
  </>;
}
