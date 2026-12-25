// Who the assistant is: photo, name and reply style.
import { useEffect, useLayoutEffect, useMemo, useRef, useState, type KeyboardEvent } from "react";
import { Avatar } from "../../Avatar.tsx";
import { Camera } from "../../phone/icons";
import { createAssistantAvatarApi } from "../../assistantAvatar.ts";
import { assistantAppearance } from "../../assistantIdentity.ts";
import { useAlfred } from "../useAlfred.tsx";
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

/** The saved look, and what it takes to fetch or make a picture for it. */
export function useFace() {
  const { record, lane, backend } = useAlfred();
  const ref = lane.ref ?? { hostId: record.hostId, assistantId: record.id };
  const look = assistantAppearance(ref, record.look);
  const api = useMemo(() => createAssistantAvatarApi(backend), [backend]);
  return { ref, look, api, image: look.kind === "image" ? look.image : undefined };
}

/** The same rules the service applies to a name. */
export function nameProblem(name: string) {
  if (!name) return "Your assistant needs a name";
  if ([...name].length > 64) return "Names can be up to 64 characters";
  return /\p{Cc}/u.test(name) ? "Names can't contain hidden characters" : null;
}

export default function Identity() {
  const { record, offline, save, say, go } = useAlfred();
  const { ref, look, api, image } = useFace();
  const name = useBox(record.name);

  // A refused save changes record.name back, and the box follows it.
  const saveName = () => {
    const next = name.draft.trim(), problem = nameProblem(next);
    if (next === record.name || offline) return name.setDraft(record.name);
    if (problem) { say(problem, { problem: true }); return name.setDraft(record.name); }
    name.setDraft(next);
    void save({ settings: { name: next } }, `Name is now ${next}`);
  };
  return <>
    <div className="settings-row al-row al-identity-who">
      <button type="button" className="al-photo-button al-identity-photo" aria-label="Photo: change it" onClick={() => go("photo")}>
        <Avatar seed={look.seed} color={look.color} image={image} assistant={ref} avatarApi={api} size="lg" />
        <span className="al-identity-camera" aria-hidden="true"><Camera size={11} /></span>
      </button>
      <div className="al-field al-identity-name">
        <label htmlFor="al-identity-name">Name</label>
        <textarea id="al-identity-name" ref={name.ref} rows={1} maxLength={64} value={name.draft} disabled={offline} autoComplete="off" spellCheck={false} enterKeyHint="done"
          onChange={(e) => name.setDraft(e.target.value.replace(/[\r\n]+/g, " "))} onBlur={saveName}
          onKeyDown={(e) => {
            if (e.key === "Enter" && !e.nativeEvent.isComposing) { e.preventDefault(); saveName(); }
            name.escape(e);
          }} />
      </div>
    </div>
  </>;
}
