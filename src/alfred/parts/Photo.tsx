// The page behind the photo: a pattern, or a picture made from a few words.
import { useEffect, useReducer, useRef, useState } from "react";
import { Avatar } from "../../Avatar.tsx";
import { HexColorPicker } from "../../HexColorPicker.tsx";
import { avatarOwnerKey, createAvatarEditor, reduceAvatarEditor, type AvatarDraftOwner, type AvatarJob, type AvatarOption } from "../../assistantAvatar.ts";
import { isHardToReadOnDark } from "../../hexColor";
import { NEW_AGENT_COLORS, createAppearance } from "../../identicon.ts";
import { Button, Confirm, Field, Group, Row, Select } from "../kit.tsx";
import { useAlfred } from "../useAlfred.tsx";
import { useFace } from "./Identity.tsx";
import "./Photo.css";

const costLine = (option: AvatarOption) => option.billing === "subscription" ? "Uses your ChatGPT plan."
  : option.estimatedCostMicros === null ? "The cost is not known. You may be charged."
  : `About $${(option.estimatedCostMicros / 1e6).toFixed(3)} for each picture.`;

export default function Photo() {
  const { record, offline, save, machineName } = useAlfred();
  const { ref, look, api, image } = useFace();
  const owner: AvatarDraftOwner = { kind: "assistant", assistant: ref }, ownerKey = avatarOwnerKey(owner);
  const localOnly = !!record.privacy?.localOnly;

  const [draft, setDraft] = useState<string | null>(null);
  const pending = useRef<{ color: string; timer: ReturnType<typeof setTimeout> } | null>(null);
  /** What a lasting picture is about to be replaced by. */
  const [asking, setAsking] = useState<"same" | "new" | null>(null);
  const [state, dispatch] = useReducer(reduceAvatarEditor, undefined, () => createAvatarEditor(owner, crypto.randomUUID()));
  const [options, setOptions] = useState<AvatarOption[] | null>(null);
  const [chosen, setChosen] = useState(0);
  const [prompt, setPrompt] = useState("");
  const [preview, setPreview] = useState<{ url?: string; failed?: boolean }>({});
  const [using, setUsing] = useState(false);
  const [attempt, setAttempt] = useState(0);
  const making = useRef<string | null>(null);
  const box = useRef<HTMLDivElement>(null);
  const focus = useRef<string | null>(null);
  const shape = useRef<HTMLSpanElement>(null);
  const same = useRef<HTMLSpanElement>(null);
  const ask = useRef<HTMLDivElement>(null);
  const latest = useRef({ look, image, save, api });
  latest.current = { look, image, save, api };

  /** Saves the seed or colour. `drop` also puts the pattern back in place of a picture. */
  const saveLook = (patch: { seed?: string; color?: string }, drop: boolean, text: string) => {
    const now = latest.current;
    const next = { ...record.look, seed: now.look.seed, color: now.look.color, ...patch, ...(drop ? { kind: "pixel" as const } : {}) };
    // With nothing saved yet there is nothing to put back.
    void now.save({ settings: { look: next }, ...(drop ? { avatar: { kind: "pixel" as const } } : {}) }, text, !!record.look);
  };

  /** The colour being dragged, if it has not been saved yet. Stops its timer. */
  const take = () => {
    const now = pending.current; pending.current = null;
    if (now) clearTimeout(now.timer);
    setDraft(null);
    return now?.color;
  };
  const commit = useRef(() => {});
  commit.current = () => {
    const color = take();
    if (color && color !== latest.current.look.color) saveLook({ color }, false, "Color changed");
  };
  const pick = (color: string) => {
    take();
    setDraft(color);
    pending.current = { color, timer: setTimeout(() => commit.current(), 400) };
  };
  // Leaving the page keeps a colour that was still waiting and stops an unfinished picture.
  useEffect(() => () => {
    commit.current();
    if (making.current) void latest.current.api?.cancel(owner, making.current).catch(() => {});
  }, []);

  useEffect(() => {
    let live = true;
    setOptions(null);
    if (!api || offline) return;
    api.options(owner).then((found) => { if (live) { setOptions(found.options); setChosen(0); } }, () => { if (live) setOptions([]); });
    return () => { live = false; };
  }, [api, ownerKey, offline, localOnly]);

  const receive = (job: AvatarJob) => {
    if (job.generationId === making.current && job.state !== "pending") making.current = null;
    dispatch({ type: "result", job });
  };
  const failed = (generationId: string, editorToken: string) => (cause: unknown) => receive({ owner, generationId, editorToken, state: "error", error: String(cause).replace(/^Error: /, "") });
  useEffect(() => {
    const id = state.generationId;
    // A lost connection isn't a failed picture: wait, then ask again.
    if (!api || offline || state.status !== "pending" || !id) return;
    let live = true;
    let timer: ReturnType<typeof setTimeout>;
    const poll = () => {
      api.status(owner, id).then((job) => {
        if (!live) return;
        receive(job);
        if (job.state === "pending") timer = setTimeout(poll, 900);
      }, (cause) => { if (live) failed(id, state.editorToken)(cause); });
    };
    timer = setTimeout(poll, 900);
    return () => { live = false; clearTimeout(timer); };
  }, [api, ownerKey, offline, state.status, state.generationId, state.editorToken]);
  useEffect(() => {
    let live = true;
    let url: string | undefined;
    setPreview({});
    if (api && state.candidate && state.generationId) {
      api.asset({ owner, generationId: state.generationId, assetId: state.candidate.assetId, sha256: state.candidate.sha256 }).then((blob) => {
        if (!live) return;
        url = URL.createObjectURL(blob);
        setPreview({ url });
        focus.current = ".al-photo-use";
      }, () => { if (live) setPreview({ failed: true }); });
    }
    return () => { live = false; if (url) URL.revokeObjectURL(url); };
  }, [api, ownerKey, state.candidate?.assetId, state.generationId, attempt]);
  // A preview lost with the connection is asked for again once it is back.
  useEffect(() => { if (!offline && preview.failed) setAttempt((n) => n + 1); }, [offline]);

  // Move focus along with the step, once its button is there.
  useEffect(() => {
    const to = focus.current; if (!to) return;
    const el = to === "shape" || to === "same" ? (to === "shape" ? shape : same).current?.querySelector("button") : box.current?.querySelector<HTMLElement>(to);
    if (el) { focus.current = null; el.focus(); }
  });

  useEffect(() => { ask.current?.querySelector("button")?.focus(); }, [asking]);

  const option = options?.[chosen] ?? options?.[0];
  const busy = state.status === "pending";
  const make = () => {
    if (!api || !option || !prompt.trim() || busy || offline) return;
    const generationId = crypto.randomUUID(), editorToken = crypto.randomUUID();
    making.current = generationId;
    dispatch({ type: "generate", generationId, editorToken });
    focus.current = ".al-photo-cancel button";
    api.generate({ owner, generationId, editorToken, providerProfileId: option.providerProfileId, modelId: option.modelId, prompt }).then(receive, failed(generationId, editorToken));
  };
  const drop = () => {
    making.current = null;
    dispatch({ type: "cancel" });
    if (api && state.generationId) void api.cancel(owner, state.generationId).catch(() => {});
    focus.current = ".al-photo-make button";
  };
  const use = async () => {
    if (!state.candidate || !state.generationId) return;
    setUsing(true);
    // A refused save keeps the picture here to try again.
    const saved = await save({ avatar: { kind: "image", generationId: state.generationId, assetId: state.candidate.assetId } }, "New picture in use");
    setUsing(false);
    if (saved) { dispatch({ type: "cancel" }); focus.current = ".al-photo-make input"; }
  };
  const newPattern = () => {
    const color = take();
    saveLook({ seed: createAppearance().seed, ...(color ? { color } : {}) }, !!latest.current.image, "New pattern in use");
  };
  const confirm = () => {
    if (asking === "new") newPattern();
    else { void save({ avatar: { kind: "pixel" } }, "Using the pattern"); focus.current = "shape"; }
    setAsking(null);
  };

  const question = <div className="al-photo-ask" ref={ask}>
    <Confirm title={asking === "new" ? "Replace your picture with a new pattern?" : "Use the pattern instead?"}
      actions={<><Button kind="main" onClick={confirm}>Confirm</Button><Button onClick={() => { focus.current = asking === "new" ? "shape" : "same"; setAsking(null); }}>Cancel</Button></>}>
      Your picture can't be brought back.
    </Confirm>
  </div>;

  const note = !api ? `Update Deck on ${machineName} to make a picture.`
    : option ? costLine(option)
    : !options ? undefined
    : localOnly ? "Turn off Local only to make a picture."
    : `To make a picture, sign in to ChatGPT in Codex on ${machineName}.`;

  return <>
    <div className="al-photo-top">
      <span className="al-photo-preview" role="img" aria-label={image ? "Current picture" : "Current pattern"}>
        <Avatar seed={look.seed} color={draft ?? look.color} image={image} assistant={ref} avatarApi={api} size="lg" />
      </span>
      {image && asking !== "same" && <span ref={same}><Button onClick={() => setAsking("same")}>Use the pattern instead</Button></span>}
      {image && asking === "same" && question}
    </div>

    <Group title="Pattern">
      <Row label="Shape">
        <span ref={shape}><Button onClick={() => image ? setAsking("new") : newPattern()}>New pattern</Button></span>
      </Row>
      {image && asking === "new" && <div className="settings-row al-row stacked">{question}</div>}
      <fieldset className="settings-row al-row stacked al-photo-color" data-dim={isHardToReadOnDark(draft ?? look.color) || undefined} disabled={offline}>
        <HexColorPicker label="Color" value={draft ?? look.color} presets={NEW_AGENT_COLORS} onChange={pick} />
      </fieldset>
    </Group>

    <Group title="Picture" note={note}>
      <div className="settings-row al-row stacked" ref={box}>
        {options && options.length > 1 && <Field label="Image model">
          <Select label="Image model" value={String(chosen)} disabled={busy} onChange={(value) => setChosen(Number(value))}>
            {options.map((item, i) => <option key={`${item.providerProfileId}:${item.modelId}`} value={i}>{item.label}</option>)}
          </Select>
        </Field>}
        <div className="al-photo-make">
          <Field label="Describe a picture">
            <input type="text" value={prompt} placeholder="A friendly teal owl" maxLength={4000} disabled={offline || busy || !option}
              onChange={(e) => setPrompt(e.target.value)} onKeyDown={(e) => { if (e.key === "Enter" && !e.nativeEvent.isComposing) make(); }} />
          </Field>
        </div>
        {state.error && <span role="alert">Couldn't make the picture. {state.error}</span>}
        {busy ? <div className="al-photo-actions">
          <span role="status">Making your picture…</span>
          <span className="al-photo-cancel"><Button disabled={offline} onClick={drop}>Cancel</Button></span>
        </div> : state.candidate ? <div className="al-photo-result">
          {preview.url ? <img src={preview.url} alt="Your new picture" /> : <span role="status">{preview.failed ? "The preview didn't load." : "Loading the preview…"}</span>}
          <div className="al-photo-actions">
            <button type="button" className="al-button primary al-photo-use" disabled={offline || using || !preview.url} onClick={() => void use()}>Use this picture</button>
            <Button disabled={using} onClick={drop}>Discard</Button>
          </div>
        </div> : <div className="al-photo-actions al-photo-make">
          <Button disabled={!prompt.trim() || !option} onClick={make}>Make picture</Button>
        </div>}
      </div>
    </Group>
  </>;
}
