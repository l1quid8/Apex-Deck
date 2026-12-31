import { useId, useRef, useState } from "react";
import { PairingArt, type PairingArtMachine } from "../PairingArt";
import "./device-match.css";

type Decision =
  | { step: "choose"; choice: string }
  | { step: "waiting"; choice: "cancel" }
  | { step: "show-number"; choice: "later" }
  | { step: "confirm"; choice: "no" | "yes" };

export type DeviceMatchIntent = Decision & { attemptId: string };

export type DeviceMatchProps = {
  machine: PairingArtMachine;
  deviceName: string;
  phoneName: string;
  attemptId: string;
  pending: boolean;
  onIntent(intent: DeviceMatchIntent): void;
} & (
  | { audience: "phone"; step: "choose"; challenges: readonly [string, string, string] }
  | { audience: "phone"; step: "waiting" }
  | { audience: "desktop"; step: "show-number" | "confirm"; code: string }
);

function validCode(code: string) {
  return typeof code === "string" && /^\d{6}$/.test(code);
}

function number(code: string) {
  return <span className="device-match-digits" dir="ltr">{code.slice(0, 3)} {code.slice(3)}</span>;
}

// This is a view of a native challenge. It never receives the correct answer
// on the choosing phone, generates numbers or treats a click as authority.
export function DeviceMatch(props: DeviceMatchProps) {
  return <MatchStep key={props.attemptId + ":" + props.step} {...props} />;
}

function MatchStep(props: DeviceMatchProps) {
  const title = useId();
  const sent = useRef(false);
  const [submitted, setSubmitted] = useState(false);
  const locked = props.pending || submitted;
  function submit(decision: Decision) {
    if (props.pending || sent.current || decision.step !== props.step) return;
    sent.current = true;
    setSubmitted(true);
    props.onIntent({ attemptId: props.attemptId, ...decision });
  }
  const confirmedNumber = props.step === "waiting" || props.step === "confirm";
  const device = <strong><bdi>{props.deviceName}</bdi></strong>;
  const phone = <strong><bdi>{props.phoneName}</bdi></strong>;
  const kind = props.machine === "mac" ? "Mac" : "PC";
  const valid = props.step === "choose"
    ? props.challenges.length === 3 && new Set(props.challenges).size === 3 && props.challenges.every(validCode)
    : props.step === "waiting" || validCode(props.code);

  return <section className="device-match" aria-labelledby={title} aria-busy={locked}>
    <PairingArt machine={props.machine} phase={!valid ? "unavailable" : confirmedNumber ? "confirm" : "number"} caption="Device check" />
    {props.step === "choose" && <>
      <h2 id={title}>Match your {kind}</h2>
      {valid ? <p>Tap the number you see on {device}.</p>
        : <p role="alert">The numbers are unavailable. Choose None of these to stop the match.</p>}
      <div className="device-match-choices" role="group" aria-label="Numbers on the computer">
        {props.challenges.map((code, index) =>
          <button key={index} type="button" disabled={locked || !valid} className="device-match-number"
            aria-label={valid ? `Number ${index + 1}: ${code.split("").join(" ")}` : `Unavailable number ${index + 1}`}
            onClick={() => valid && submit({ step: "choose", choice: code })}>
            {valid ? number(code) : "Unavailable"}<span aria-hidden="true">›</span>
          </button>)}
      </div>
      <div className="device-match-actions">
        <button type="button" className="ghost" disabled={locked} onClick={() => submit({ step: "choose", choice: "none" })}>None of these</button>
        <button type="button" className="ghost" disabled={locked} onClick={() => submit({ step: "choose", choice: "later" })}>Later</button>
      </div>
    </>}
    {props.step === "waiting" && <>
      <h2 id={title}>Confirm on your {kind}</h2>
      <p>Press “Yes, that was me” on {device} to finish. Nothing is shared until you do.</p>
      <p role="status">Waiting for {device}</p>
      <div className="device-match-actions">
        <button type="button" className="ghost" disabled={locked} onClick={() => submit({ step: "waiting", choice: "cancel" })}>Cancel</button>
      </div>
    </>}
    {props.step === "show-number" && <>
      <h2 id={title}>Match this {kind}</h2>
      {valid ? <>
        <p>Tap this number in Deck on your {phone}.</p>
        <div className="device-match-code" aria-label={`Code ${props.code.split("").join(" ")}`}>{number(props.code)}</div>
        <p role="status">Waiting for your {phone}</p>
      </> : <p role="alert">This number is unavailable. Try matching again later.</p>}
      <div className="device-match-actions">
        <button type="button" disabled={locked} onClick={() => submit({ step: "show-number", choice: "later" })}>Later</button>
      </div>
    </>}
    {props.step === "confirm" && <>
      <h2 id={title}>Was that you?</h2>
      {valid ? <>
        <p>You’re connecting {device} to Alfred.<br />Your {phone} selected {number(props.code)}.</p>
        <p>Confirm to share your chat and let Alfred work on this {kind}.</p>
      </> : <p role="alert">The number is unavailable. Choose No to stop the match.</p>}
      <div className="device-match-actions">
        <button type="button" disabled={locked} onClick={() => submit({ step: "confirm", choice: "no" })}>No</button>
        <button type="button" className="primary" disabled={locked || !valid} onClick={() => valid && submit({ step: "confirm", choice: "yes" })}>Yes, that was me</button>
      </div>
    </>}
  </section>;
}
