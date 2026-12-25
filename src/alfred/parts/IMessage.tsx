// The iMessage page: text the assistant from your phone through Sendblue.
import { useEffect, useRef, useState, type FormEvent, type KeyboardEvent } from "react";
import { Button, Confirm, Field, Group, Note, Row, Segments, Status, Switch } from "../kit.tsx";
import { getSettings, go, offline, save, say, useSettings, type Settings } from "../useAlfred.tsx";
import { scenario } from "../host.ts";
import "./IMessage.css";

const tooShort = (number: string) => number.replace(/\D/g, "").length < 10;
const BAD_NUMBER = "Enter the whole number, at least 10 digits.";
const EMPTY = { key: "", secret: "", line: "", mine: "" };

export default function IMessage() {
  const s = useSettings(), im = s.imessage;
  const [draft, setDraft] = useState(EMPTY);
  const [bad, setBad] = useState({ line: false, mine: false });
  const [waiting, setWaiting] = useState<"" | "connect" | "test">("");
  const [asking, setAsking] = useState(false);
  const root = useRef<HTMLDivElement>(null), timer = useRef<ReturnType<typeof setTimeout>>(undefined);
  const focusNext = useRef("");
  useEffect(() => () => clearTimeout(timer.current), []);
  useEffect(() => {
    if (!focusNext.current) return;
    root.current?.querySelector<HTMLElement>(focusNext.current)?.focus();
    focusNext.current = "";
  });

  const set = (patch: Partial<Settings["imessage"]>, text: string) => save({ imessage: { ...getSettings().imessage, ...patch } }, text);
  const later = (kind: "connect" | "test", then: () => void) => {
    setWaiting(kind);
    timer.current = setTimeout(() => { setWaiting(""); then(); }, 1000);
  };

  const paused = s.localOnly && <Note>Texting is paused while Local only is on. Change it in <button type="button" className="al-inline-link" onClick={() => go("advanced")}>Advanced</button>.</Note>;

  if (!im.keys) {
    const filled = Object.values(draft).every((value) => value.trim());
    const connect = (event: FormEvent) => {
      event.preventDefault();
      if (!filled || waiting || offline) return;
      const wrong = { line: tooShort(draft.line), mine: tooShort(draft.mine) };
      setBad(wrong);
      if (wrong.line || wrong.mine) { root.current?.querySelector<HTMLElement>(`[name=${wrong.line ? "line" : "mine"}]`)?.focus(); return; }
      later("connect", () => {
        focusNext.current = "[role=switch]";
        set({ on: true, keys: true, line: draft.line.trim(), mine: draft.mine.trim(), problem: "" }, "iMessage is connected");
        if (getSettings().imessage.keys) setDraft(EMPTY);
        else focusNext.current = "[type=submit]";
      });
    };
    const box = (name: keyof typeof EMPTY, label: string, hidden?: boolean) => {
      const wrong = (name === "line" || name === "mine") && bad[name];
      return <Field label={label}>
        <input name={name} type={hidden ? "password" : "tel"} autoComplete={hidden ? "new-password" : "off"} value={draft[name]} disabled={offline || waiting === "connect"} aria-invalid={wrong || undefined}
          onChange={(e) => { setDraft({ ...draft, [name]: e.target.value }); if (wrong) setBad({ ...bad, [name]: false }); }} />
        {wrong && <small role="alert" className="al-imessage-error">{BAD_NUMBER}</small>}
      </Field>;
    };
    return <div className="al-imessage" ref={root}>
      <Note>Text {s.name} from the Messages app.</Note>
      {paused}
      <form className="al-imessage-form" onSubmit={connect} noValidate>
        {box("key", "Sendblue API key", true)}
        {box("secret", "Sendblue secret", true)}
        {box("line", "Sendblue number")}
        {box("mine", "Your number")}
        <Button type="submit" kind="main" disabled={!filled || !!waiting}>{waiting === "connect" ? "Connecting" : "Connect"}</Button>
      </form>
      <Note>Sendblue is a separate service with its own pricing.</Note>
    </div>;
  }

  const state = im.problem ? "problem" : im.on && !s.localOnly ? "on" : "off";
  const word = im.problem ? "Needs attention" : !im.on ? "Off" : s.localOnly ? "Paused" : "Connected";
  const close = () => { focusNext.current = ".al-imessage-disconnect button"; setAsking(false); };
  const disconnect = () => {
    clearTimeout(timer.current);
    setWaiting("");
    setAsking(false);
    setDraft(EMPTY);
    setBad({ line: false, mine: false });
    set({ on: false, keys: false, line: "", mine: "", problem: "" }, "iMessage is disconnected");
    focusNext.current = getSettings().imessage.keys ? ".al-imessage-disconnect button" : "input[name=key]";
  };
  const test = () => waiting ? undefined : later("test", () => {
    focusNext.current = ".al-imessage-test button";
    if (scenario === "error") say("Couldn't send the test text.", { problem: true });
    else say(`Test text sent to ${getSettings().imessage.mine}`);
  });
  const escape = (e: KeyboardEvent) => { if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); close(); } };

  return <div className="al-imessage" ref={root}>
    {paused}
    <Group>
      <Row label={`Text with ${s.name}`} note={<Status state={state}>{word}</Status>}>
        <Switch on={im.on} label={`Text with ${s.name}`} onChange={(on) => set({ on }, on ? "Texting is on" : "Texting is off")} />
      </Row>
      {im.problem && <Row label="Problem" note={im.problem} />}
      <Row label="Send me" stacked>
        <Segments label="Send me" value={im.notices} options={[{ id: "off", label: "Replies only" }, { id: "urgent", label: "Replies and urgent news" }]}
          onChange={(notices) => { if (notices !== im.notices) set({ notices }, notices === "urgent" ? "You get replies and urgent news" : "You get replies only"); }} />
      </Row>
    </Group>
    <Group note={`${s.name} only answers iMessages from your number.`}>
      <Row label="Sendblue number"><span className="al-value">{im.line}</span></Row>
      <Row label="Your number"><span className="al-value">{im.mine}</span></Row>
      <Row label="Test text" note="If none arrives, text the Sendblue number once first.">
        <span className="al-imessage-test"><Button onClick={test} disabled={!im.on || s.localOnly} label="Send test text">{waiting === "test" ? "Sending" : "Send"}</Button></span>
      </Row>
    </Group>
    {asking
      ? <div onKeyDown={escape}><Confirm danger title="Disconnect iMessage?" actions={<>
          <span className="al-imessage-keep"><Button onClick={close}>Keep connected</Button></span>
          <Button kind="danger" onClick={disconnect}>Disconnect</Button>
        </>}>Texts stop and your Sendblue keys are removed. Chat history stays.</Confirm></div>
      : <div className="al-imessage-disconnect"><Button kind="danger" onClick={() => { focusNext.current = ".al-imessage-keep button"; setAsking(true); }}>Disconnect</Button></div>}
  </div>;
}
