// The page behind the photo: a pattern, or a picture made from a few words.
import { useEffect, useRef, useState } from "react";
import { Avatar } from "../../Avatar.tsx";
import { HexColorPicker } from "../../HexColorPicker.tsx";
import { isHardToReadOnDark } from "../../hexColor";
import { NEW_AGENT_COLORS, createAppearance } from "../../identicon.ts";
import { Button, Field, Group, Row } from "../kit.tsx";
import { getSettings, offline, save, useSettings } from "../useAlfred.tsx";
import "./Photo.css";

/** A stand-in for a generated picture: a small owl, a little different each time. */
function sample(color: string, turn: number) {
  const back = ["#17313a", "#2b2140", "#33261c"][turn % 3];
  const svg = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 96 96"><rect width="96" height="96" fill="${back}"/><path d="M22 18l14 10h24l14-10v44a26 26 0 0 1-52 0z" fill="${color}"/><g fill="#fff"><circle cx="36" cy="46" r="12"/><circle cx="60" cy="46" r="12"/></g><g fill="#111"><circle cx="37" cy="47" r="5"/><circle cx="59" cy="47" r="5"/></g><path d="M42 58h12l-6 10z" fill="#f5b642"/></svg>`;
  return `data:image/svg+xml,${encodeURIComponent(svg)}`;
}

export default function Photo() {
  const s = useSettings();
  const [draft, setDraft] = useState<string | null>(null);
  const pending = useRef<{ color: string; timer: ReturnType<typeof setTimeout> } | null>(null);
  const [prompt, setPrompt] = useState("");
  const [making, setMaking] = useState(false);
  const [result, setResult] = useState<string>();
  const turn = useRef(0);
  const box = useRef<HTMLDivElement>(null);
  const focus = useRef<string | null>(null);
  const shape = useRef<HTMLSpanElement>(null);

  /** The colour being dragged, if it has not been saved yet. Stops its timer. */
  const take = () => {
    const now = pending.current; pending.current = null;
    if (now) clearTimeout(now.timer);
    setDraft(null);
    return now?.color;
  };
  const commit = () => {
    const color = take(), look = getSettings().look;
    if (color && color !== look.color) save({ look: { ...look, color } }, "Color changed");
  };
  const pick = (color: string) => {
    take();
    setDraft(color);
    pending.current = { color, timer: setTimeout(commit, 400) };
  };
  // Leaving the page keeps a colour that was still waiting.
  useEffect(() => () => commit(), []);

  useEffect(() => {
    if (!making) return;
    const timer = setTimeout(() => { setMaking(false); setResult(sample(getSettings().look.color, turn.current++)); focus.current = ".al-photo-use"; }, 1100);
    return () => clearTimeout(timer);
  }, [making]);
  // Move focus along with the step, once its button is there.
  useEffect(() => {
    const to = focus.current; if (!to) return;
    const el = to === "shape" ? shape.current?.querySelector("button") : box.current?.querySelector<HTMLElement>(to);
    if (el) { focus.current = null; el.focus(); }
  });

  const make = () => {
    if (!prompt.trim() || making || offline || s.localOnly) return;
    setResult(undefined); setMaking(true); focus.current = ".al-photo-cancel button";
  };
  const drop = () => { setMaking(false); setResult(undefined); focus.current = ".al-photo-make button"; };
  const use = () => {
    save({ look: { ...getSettings().look, image: result } }, "New picture in use");
    if (getSettings().look.image === result) drop(); // a failed save keeps the picture here to try again
  };

  return <>
    <div className="al-photo-top">
      <span className="al-photo-preview" role="img" aria-label={s.look.image ? "Current picture" : "Current pattern"}>
        {s.look.image ? <img src={s.look.image} alt="" /> : <Avatar seed={s.look.seed} color={s.look.color} size="lg" />}
      </span>
      {s.look.image && <Button onClick={() => {
        save({ look: { ...getSettings().look, image: undefined } }, "Using the pattern");
        if (!getSettings().look.image) focus.current = "shape"; // this button is about to go
      }}>Use the pattern instead</Button>}
    </div>

    <Group title="Pattern">
      <Row label="Shape">
        <span ref={shape}><Button onClick={() => {
          const color = take() ?? s.look.color;
          save({ look: { seed: createAppearance().seed, color } }, "New pattern in use");
        }}>New pattern</Button></span>
      </Row>
      <fieldset className="settings-row al-row stacked al-photo-color" data-dim={isHardToReadOnDark(draft ?? s.look.color) || undefined} disabled={offline}>
        <HexColorPicker label="Color" value={draft ?? s.look.color} presets={NEW_AGENT_COLORS} onChange={pick} />
      </fieldset>
    </Group>

    <Group title="Picture" note={s.localOnly ? "Turn off Local only to make a picture." : "Uses your ChatGPT plan."}>
      <div className="settings-row al-row stacked" ref={box}>
        <Field label="Describe a picture">
          <input type="text" value={prompt} placeholder="A friendly teal owl" maxLength={4000} disabled={offline || making || s.localOnly}
            onChange={(e) => setPrompt(e.target.value)} onKeyDown={(e) => { if (e.key === "Enter") make(); }} />
        </Field>
        {making ? <div className="al-photo-actions">
          <span role="status">Making your picture…</span>
          <span className="al-photo-cancel"><Button onClick={drop}>Cancel</Button></span>
        </div> : result ? <div className="al-photo-result">
          <img src={result} alt="Your new picture" />
          <div className="al-photo-actions">
            <button type="button" className="al-button primary al-photo-use" disabled={offline} onClick={use}>Use this picture</button>
            <Button onClick={drop}>Discard</Button>
          </div>
        </div> : <div className="al-photo-actions al-photo-make">
          <Button disabled={!prompt.trim() || s.localOnly} onClick={make}>Make picture</Button>
        </div>}
      </div>
    </Group>
  </>;
}
