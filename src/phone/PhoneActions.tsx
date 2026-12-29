import { useEffect, useRef, useState } from "react";
import { Capacitor, registerPlugin, type PluginListenerHandle } from "@capacitor/core";
import type { PersonalMessage } from "../personalAssistant";
import {
  actionMessage, currentTitleDraft, localMinute, planFor, resultOf, titleChoices,
  type ActionKind, type ActionResult, type PhoneLaunch, type PhonePlan, type TitleDraft,
} from "./phonePlan.ts";
import "./phone-actions.css";

const native = registerPlugin<{
  capabilities(): Promise<{ alarm: boolean }>;
  review(plan: PhonePlan): Promise<unknown>;
  addListener(name: "shortcut", listener: () => void): Promise<PluginListenerHandle>;
  takeShortcut(): Promise<{route?: string} | undefined>;
}>("PhoneActions");

export function hasPhoneActions() {
  return Capacitor.getPlatform() === "ios" && Capacitor.isPluginAvailable("PhoneActions");
}

export function observeShortcuts(onOpen: (route: PhoneLaunch) => void) {
  if (!hasPhoneActions()) return;
  let live = true;
  const take = () => {
    if (!live || document.hidden) return;
    void native.takeShortcut().then(result => {
      if (live && (result?.route === "actions" || result?.route === "alfred")) onOpen(result.route);
    }).catch(() => {});
  };
  const handle = native.addListener("shortcut", take).catch(() => undefined);
  document.addEventListener("visibilitychange", take);
  void handle.then(take);
  return () => {
    live = false;
    document.removeEventListener("visibilitychange", take);
    void handle.then(listener => listener?.remove()).catch(() => {});
  };
}

const labels: Record<ActionKind, string> = { calendar: "Calendar", reminder: "Reminder", alarm: "Alarm" };

export function PhoneActions({ owner, messages, close }: { owner: string; messages: readonly PersonalMessage[]; close(): void }) {
  const choices = titleChoices(messages);
  const [kind, setKind] = useState<ActionKind>("calendar");
  const [draft, setDraft] = useState<TitleDraft>({ owner, text: "" });
  const current = currentTitleDraft(draft, owner, messages);
  if (current !== draft) setDraft(current);
  const title = current.text;
  const [minute, setMinute] = useState(() => localMinute(new Date(Date.now() + 3600000)));
  const [alarm, setAlarm] = useState(false);
  const [outcome, setOutcome] = useState<ActionResult>();
  const [busy, setBusy] = useState(false);
  const inFlight = useRef(false);
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    void native.capabilities().then(value => setAlarm(value.alarm === true)).catch(() => {});
    const refresh = () => setNow(Date.now());
    document.addEventListener("visibilitychange", refresh);
    const timer = setInterval(refresh, 30000);
    return () => { clearInterval(timer); document.removeEventListener("visibilitychange", refresh); };
  }, []);
  const done = outcome === "saved" || outcome === "unknown";
  const preview = planFor(kind, title, minute, now);
  const display = typeof preview === "string" ? null : new Intl.DateTimeFormat(undefined, {
    weekday: "short", month: "short", day: "numeric", year: "numeric", hour: "numeric", minute: "2-digit", timeZoneName: "shortOffset",
  }).format(preview.timestamp);
  const submit = async () => {
    if (inFlight.current || done || typeof preview === "string") return;
    const checked = planFor(kind, title, minute, Date.now());
    if (typeof checked === "string" || checked.timestamp !== preview.timestamp || checked.utcOffsetMinutes !== preview.utcOffsetMinutes) {
      setNow(Date.now());
      setOutcome("invalid");
      return;
    }
    if (document.hidden) { setOutcome("waiting"); return; }
    inFlight.current = true;
    setBusy(true);
    setOutcome(undefined);
    try { setOutcome(resultOf(await native.review(checked))); }
    catch { setOutcome("unknown"); }
    finally { inFlight.current = false; setBusy(false); }
  };
  return <section className="ph-local-plan">
    <fieldset disabled={busy || done} onChange={() => setOutcome(undefined)}>
      <div role="group" aria-label="Action">
        {(["calendar", "reminder", "alarm"] as const).map(value =>
          <button type="button" key={value} aria-pressed={kind === value} disabled={value === "alarm" && !alarm}
            onClick={() => { setKind(value); setOutcome(undefined); }}>{labels[value]}</button>)}
      </div>
      {!alarm && <small>Alarms require iOS 26 or later.</small>}
      {!!choices.length && <label>Use a chat message
        <select value="" onChange={event => {
          const item = choices.find(choice => choice.id === event.currentTarget.value);
          if (item) setDraft({ owner, messageId: item.id, text: item.title });
        }}>
          <option value="">Choose a recent message…</option>
          {choices.map(item => <option key={item.id} value={item.id}>{item.title}</option>)}
        </select>
      </label>}
      <label>Title<input value={title} maxLength={120} onChange={event => {
        const text = event.currentTarget.value;
        setDraft(text ? { ...current, text } : { owner, text });
      }} placeholder="What’s happening?"/></label>
      <label>Local date and time<input type="datetime-local" value={minute} onChange={event => setMinute(event.currentTarget.value)}/></label>
    </fieldset>
    {display && <strong>{display}{kind === "calendar" ? " · 30 minutes" : ""}</strong>}
    {!outcome && title && typeof preview === "string" && <p role="alert">{preview}</p>}
    {!done && <p>{kind === "alarm" ? "You’ll review a one-time alarm on this iPhone." :
      "Review the destination before saving. Your calendar or reminders account may sync with other devices."}</p>}
    {outcome && <p role="status">{actionMessage(outcome, kind)}</p>}
    {done ? <button type="button" className="primary" onClick={close}>Done</button> :
      <button type="button" className="primary" disabled={busy || typeof preview === "string"} onClick={() => void submit()}>
        {busy ? "Waiting for iPhone…" : outcome === "waiting" ? "Resume review" : "Review on iPhone"}
      </button>}
  </section>;
}
