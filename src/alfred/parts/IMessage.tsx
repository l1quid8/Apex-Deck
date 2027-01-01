// The iMessage page: text the assistant from your phone through Sendblue.
import { useEffect, useRef, useState, type FormEvent, type KeyboardEvent, type ReactNode } from "react";
import { sendblueLineNote, type SendblueInput, type SendblueStatus } from "../../personalAssistant.ts";
import { Button, Confirm, Field, Group, Note, Row, Segments, Status, Switch } from "../kit.tsx";
import { useAlfred } from "../useAlfred.tsx";
import "./IMessage.css";

const KEY_ID = "SENDBLUE_API_KEY_ID", KEY_SECRET = "SENDBLUE_API_SECRET_KEY";
/** The same rule the computer applies, so a refusal never has to come back to the screen. */
export const phoneNumber = (value: string) => { const digits = value.trim().replace(/[ \-().]/g, ""); return /^\+[1-9]\d{7,14}$/.test(digits) ? digits : null; };
export const BAD_NUMBER = "Use the full number with country code, like +15551234567.";
const SAME_NUMBER = "Your number and the Sendblue number have to be different.";
const delivery = (status: string) => ({ DELIVERED: "delivered", READ: "read", ERROR: "failed", DECLINED: "failed", FAILED: "failed", SENT: "sent" } as Record<string, string>)[status.toUpperCase()] ?? status.toLowerCase();
const plain = (cause: unknown) => (cause instanceof Error ? cause.message : String(cause)).replace(/^Error: /, "");
type Which = "line" | "mine";
const field = { line: "sendblueNumber", mine: "ownerNumber" } as const;

export default function IMessage() {
  const { lane, name, record, machineName, offline, run, say, go } = useAlfred();
  const laneNow = useRef(lane); laneNow.current = lane;
  const [status, setStatus] = useState<SendblueStatus | null>(null);
  const [failed, setFailed] = useState(false);
  const [keys, setKeys] = useState({ id: "", secret: "" });
  const [numbers, setNumbers] = useState<Partial<Record<Which, string>>>({});
  const [bad, setBad] = useState<Partial<Record<Which | "keys", string>>>({});
  const [busy, setBusy] = useState<"" | "connect" | "test" | "keys">("");
  const [asking, setAsking] = useState<"" | "disconnect" | "remove">("");
  const [replacing, setReplacing] = useState(false);
  const root = useRef<HTMLDivElement>(null), focusNext = useRef(""), latest = useRef(status), writes = useRef(0);
  const adopt = (next: SendblueStatus) => { writes.current++; latest.current = next; setStatus(next); setFailed(false); };
  /** A check that started before a change never overwrites what the change returned. */
  const check = async () => {
    const read = laneNow.current.sendblue, at = writes.current;
    if (!read || laneNow.current.offline) return;
    try { const next = await read(); if (writes.current === at) { latest.current = next; setStatus(next); setFailed(false); } }
    catch { if (writes.current === at) setFailed(true); }
  };
  useEffect(() => {
    void check();
    const timer = setInterval(() => void check(), 5000);
    return () => clearInterval(timer);
  }, [offline]);
  useEffect(() => {
    if (!focusNext.current) return;
    const target = root.current?.querySelector<HTMLElement>(focusNext.current);
    if (target) { target.focus(); focusNext.current = ""; }
  });

  const wrap = (children: ReactNode) => <div className="al-imessage" ref={root}>{children}</div>;
  if (!lane.sendblue || !lane.configureSendblue || !lane.saveKey) return wrap(<Note>Update Deck on {machineName} to use iMessage.</Note>);
  if (!status) return wrap(offline ? <Note>{machineName} is offline, so iMessage can't be checked.</Note>
    : failed ? <><p className="al-note" role="alert">Couldn't check iMessage.</p><div className="al-imessage-disconnect"><Button onClick={() => void check()}>Try again</Button></div></>
    : <Note>Checking iMessage…</Note>);

  const why = record.privacy?.localOnly ? "Local only is on" : record.paused ? `${name} is paused` : "";
  const paused = why && <Note>Texting is paused while {why}.{record.privacy?.localOnly && <> Change it in <button type="button" className="al-inline-link" onClick={() => go("advanced")}>Advanced</button>.</>}</Note>;
  const input = (from: SendblueStatus): SendblueInput => ({ sendblueNumber: from.sendblueNumber, ownerNumber: from.ownerNumber, enabled: from.enabled, notices: from.notices });
  /** Change only these fields of the saved setup, and offer to put them back. */
  const configure = (patch: Partial<SendblueInput>, text: string, undoable = true): Promise<boolean> => {
    const before = latest.current!;
    const back = Object.fromEntries(Object.keys(patch).map(key => [key, before[key as keyof SendblueInput]])) as Partial<SendblueInput>;
    return run(async () => adopt(await laneNow.current.configureSendblue!({ ...input(latest.current!), ...patch })), text,
      undoable ? () => { void configure(back, "Put back", false); } : undefined);
  };
  const saveKeys = async () => {
    await laneNow.current.saveKey!(KEY_ID, keys.id.trim());
    await laneNow.current.saveKey!(KEY_SECRET, keys.secret.trim());
    setKeys({ id: "", secret: "" });
  };
  const keyBox = (which: "id" | "secret", label: string) => <Field label={label}>
    <input name={which} type="password" autoComplete="new-password" value={keys[which]} disabled={offline || !!busy} onChange={(e) => { setKeys({ ...keys, [which]: e.target.value }); setBad({ ...bad, keys: undefined }); }} />
  </Field>;
  const numberBox = (which: Which, label: string, value: string, extra?: { onBlur(): void; onKeyDown(e: KeyboardEvent): void }) => <Field label={label}>
    <input name={which} type="tel" autoComplete="off" value={value} disabled={offline || busy === "connect"} aria-invalid={!!bad[which] || undefined} {...extra}
      onChange={(e) => { setNumbers({ ...numbers, [which]: e.target.value }); setBad({ ...bad, [which]: undefined }); }} />
    {bad[which] && <small role="alert" className="al-imessage-error">{bad[which]}</small>}
  </Field>;
  const removeKeys = () => {
    setAsking("");
    focusNext.current = "input";
    void run(async () => {
      await laneNow.current.removeKey!(KEY_ID);
      await laneNow.current.removeKey!(KEY_SECRET);
      writes.current++;
      await check();
    }, "Sendblue keys removed");
  };
  const closeAsk = () => { focusNext.current = asking === "remove" ? ".al-imessage-remove button" : ".al-imessage-disconnect button"; setAsking(""); };
  const escape = (e: KeyboardEvent) => { if (e.key === "Escape") { e.preventDefault(); e.stopPropagation(); closeAsk(); } };
  const removeAsk = <div onKeyDown={escape}><Confirm danger title="Remove Sendblue keys?" actions={<>
    <span className="al-imessage-keep"><Button onClick={closeAsk}>Keep keys</Button></span>
    <Button kind="danger" onClick={removeKeys}>Remove keys</Button>
  </>}>Texting through Sendblue on {machineName} stops until you add them again.</Confirm></div>;
  const askRemove = <span className="al-imessage-remove"><Button kind="quiet" label="Remove Sendblue keys" onClick={() => { focusNext.current = ".al-imessage-keep button"; setAsking("remove"); }}>Remove</Button></span>;

  if (!status.configured) {
    const line = numbers.line ?? status.sendblueNumber, mine = numbers.mine ?? status.ownerNumber;
    const anyKey = !!(keys.id.trim() || keys.secret.trim()), bothKeys = !!(keys.id.trim() && keys.secret.trim());
    const filled = !!line.trim() && !!mine.trim() && (status.connected ? !anyKey || bothKeys : bothKeys);
    const connect = (event: FormEvent) => {
      event.preventDefault();
      if (!filled || busy || offline) return;
      const a = phoneNumber(line), b = phoneNumber(mine);
      const wrong: Partial<Record<Which, string>> = { line: a ? undefined : BAD_NUMBER, mine: !b ? BAD_NUMBER : a === b ? SAME_NUMBER : undefined };
      setBad(wrong);
      if (wrong.line || wrong.mine) { root.current?.querySelector<HTMLElement>(`[name=${wrong.line ? "line" : "mine"}]`)?.focus(); return; }
      setBusy("connect");
      focusNext.current = "[role=switch]";
      void run(async () => {
        if (bothKeys) await saveKeys();
        adopt(await laneNow.current.configureSendblue!({ sendblueNumber: a!, ownerNumber: b!, enabled: true, notices: status.notices }));
        setNumbers({});
      }, "iMessage is connected").then((ok) => { setBusy(""); if (!ok) focusNext.current = ""; });
    };
    return wrap(<>
      <Note>Text {name} from the Messages app.</Note>
      {paused}
      {status.connected && <Note>Sendblue keys are saved. Fill in the key boxes only to replace them.</Note>}
      <form className="al-imessage-form" onSubmit={connect} noValidate>
        {keyBox("id", "Sendblue API key ID")}
        {keyBox("secret", "Sendblue API secret key")}
        {numberBox("line", "Sendblue number", line)}
        {numberBox("mine", "Your number", mine)}
        <Button type="submit" kind="main" disabled={offline || !filled || !!busy}>{busy === "connect" ? "Connecting" : "Connect"}</Button>
      </form>
      {status.connected && lane.removeKey && (asking === "remove" ? removeAsk : <div className="al-imessage-disconnect">{askRemove}</div>)}
      <Note>Sendblue is a separate service with its own pricing. On its free plan the number is shared, so text it once from your phone first.</Note>
    </>);
  }

  // What's on screen is the last answer; say so when it can't be refreshed.
  const problems = [
    failed && !offline && "Couldn't check iMessage. This may be out of date.",
    !status.connected && "No Sendblue keys are saved.",
    status.lineWarning, status.lineHealthNote, status.lastError, status.deliveryFailure,
    status.undelivered === 1 ? "A reply may not have arrived. Sendblue didn't confirm it, so it isn't sent again." : status.undelivered > 1 && `${status.undelivered} replies may not have arrived. Sendblue didn't confirm them, so they aren't sent again.`,
  ].filter((text): text is string => !!text);
  const state = offline ? "off" : problems.length ? "problem" : status.enabled && !why ? "on" : "off";
  const word = offline ? "Offline" : problems.length ? "Needs attention" : !status.enabled ? "Off" : why ? "Paused" : "Connected";
  const live = status.enabled && !why && !offline && !failed;
  const lineNote = live && sendblueLineNote(status);
  const ago = status.lastPollAt ? Math.max(0, Math.round((Date.now() - status.lastPollAt) / 1000)) : null;
  const detail = [
    offline && `${machineName} can't be checked right now.`,
    live && `${machineName} answers your texts.`,
    live && (status.streamConnected ? "They arrive in about a second." : "It checks for new ones every few seconds."),
    ago != null && `Last checked ${ago < 120 ? `${ago} seconds` : `${Math.round(ago / 60)} minutes`} ago.`,
    status.lastDeliveryStatus && `Last reply ${delivery(status.lastDeliveryStatus)}.`,
  ].filter(Boolean).join(" ");

  const commit = (which: Which) => {
    const typed = numbers[which];
    if (typed === undefined) return;
    const clear = () => setNumbers((all) => all[which] === typed ? { ...all, [which]: undefined } : all);
    const value = phoneNumber(typed), other = status[field[which === "line" ? "mine" : "line"]];
    if (typed.trim() === status[field[which]] || value === status[field[which]]) return clear();
    if (!value || value === other) { setBad({ ...bad, [which]: value ? SAME_NUMBER : BAD_NUMBER }); return; }
    void configure({ [field[which]]: value }, which === "line" ? "Sendblue number changed" : "Your number changed").then((ok) => { if (ok) clear(); }); // A refused number stays typed.
  };
  const savedBox = (which: Which, label: string) => <div className="al-imessage-number">{numberBox(which, label, numbers[which] ?? status[field[which]], {
    onBlur: () => commit(which),
    onKeyDown: (e) => {
      if (e.key === "Enter") { e.preventDefault(); commit(which); }
      else if (e.key === "Escape" && numbers[which] !== undefined) { e.preventDefault(); e.stopPropagation(); setNumbers({ ...numbers, [which]: undefined }); setBad({ ...bad, [which]: undefined }); }
    },
  })}</div>;
  const test = () => {
    setBusy("test");
    void run(async () => {
      try {
        const receipt = await laneNow.current.testSendblueText!();
        say(`Test text sent to ${receipt.number}. If it doesn't arrive, text your Sendblue number once first.`);
      } catch (cause) { say(`Couldn't send the test text. ${plain(cause)}`, { problem: true }); }
    }, "").then(() => { setBusy(""); void check(); });
  };
  const replaceKeys = (event: FormEvent) => {
    event.preventDefault();
    if (busy || offline) return;
    if (!keys.id.trim() || !keys.secret.trim()) { setBad({ ...bad, keys: "Enter both the key ID and the secret key." }); return; }
    setBusy("keys");
    void run(async () => { await saveKeys(); writes.current++; await check(); }, "Sendblue keys saved").then((ok) => { setBusy(""); if (ok) { setReplacing(false); focusNext.current = ".al-imessage-replace button"; } });
  };
  const disconnect = () => {
    setAsking("");
    setNumbers({});
    setBad({});
    focusNext.current = "input";
    void run(async () => adopt(await laneNow.current.disconnectSendblue!()), "iMessage is disconnected");
  };

  return wrap(<>
    {paused}
    <Group note={lineNote ? `${lineNote} Keep texting on in only one copy.` : undefined}>
      <Row label={`Text with ${name}`} note={<><Status state={state}>{word}</Status>{detail && <span className="al-imessage-detail">{detail}</span>}</>}>
        <Switch on={status.enabled} label={`Text with ${name}`} onChange={(enabled) => void configure({ enabled }, enabled ? "Texting is on" : "Texting is off")} />
      </Row>
      {problems.map((text) => <div key={text} role="alert"><Row label="Problem" note={text} /></div>)}
      {status.lastIgnored && <Row label="Ignored text" note={status.lastIgnored} />}
      <Row label="Send me" stacked>
        <Segments label="Send me" value={status.notices} options={[{ id: "off", label: "Replies only" }, { id: "urgent", label: "Replies and urgent news" }]}
          onChange={(notices) => { if (notices !== status.notices) void configure({ notices }, notices === "urgent" ? "You get replies and urgent news" : "You get replies only"); }} />
      </Row>
    </Group>
    <Group note={`${name} only answers iMessages from your number. Text messages and group chats are ignored. Nothing you type in Deck is texted.`}>
      {savedBox("line", "Sendblue number")}
      {savedBox("mine", "Your number")}
      <Row label="Sendblue keys" note={status.connected ? "Saved" : "Not saved"}>
        <span className="al-imessage-keys">
          <span className="al-imessage-replace"><Button label={status.connected ? "Replace Sendblue keys" : "Add Sendblue keys"} onClick={() => { focusNext.current = "[name=id]"; setReplacing(!replacing); setKeys({ id: "", secret: "" }); setBad({ ...bad, keys: undefined }); }}>{replacing ? "Cancel" : status.connected ? "Replace" : "Add"}</Button></span>
          {status.connected && lane.removeKey && askRemove}
        </span>
      </Row>
      {asking === "remove" && <div className="al-imessage-inset">{removeAsk}</div>}
      {replacing && <form className="al-imessage-form al-imessage-inset" onSubmit={replaceKeys} noValidate>
        {keyBox("id", "Sendblue API key ID")}
        {keyBox("secret", "Sendblue API secret key")}
        {bad.keys && <small role="alert" className="al-imessage-error">{bad.keys}</small>}
        <Button type="submit" kind="main" disabled={offline || !!busy}>Save keys</Button>
      </form>}
      {lane.testSendblueText && <Row label="Test text" note="If none arrives, text the Sendblue number once first.">
        <Button onClick={test} disabled={offline || !!busy || !status.connected || !!why} label="Send test text">{busy === "test" ? "Sending" : "Send"}</Button>
      </Row>}
    </Group>
    {lane.disconnectSendblue && (asking === "disconnect"
      ? <div onKeyDown={escape}><Confirm danger title="Disconnect iMessage?" actions={<>
          <span className="al-imessage-keep"><Button onClick={closeAsk}>Keep connected</Button></span>
          <Button kind="danger" onClick={disconnect}>Disconnect</Button>
        </>}>Texting stops and both numbers are forgotten. Your Sendblue keys stay saved. Chat history stays.</Confirm></div>
      : <div className="al-imessage-disconnect"><Button kind="danger" onClick={() => { focusNext.current = ".al-imessage-keep button"; setAsking("disconnect"); }}>Disconnect</Button></div>)}
  </>);
}
