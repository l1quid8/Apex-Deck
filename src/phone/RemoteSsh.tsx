import { useEffect, useRef, useState } from "react";

import { Capacitor } from "@capacitor/core";
import { Check, Lock, X } from "./icons";
import { useBackLayer } from "../backLayers";
import { goodPort, handOff, MAX_KEY_BYTES, readKey, sshFormError, sshTarget, type ServerKey, type SetupEvent, type SshForm, type SshKey } from "./sshSetup";
import type { SetupRuns } from "./sshNative";

const words = (error: unknown) => String(error).replace(/^Error: /, "");

interface Line { id: string; text: string; failed?: boolean }

/**
 * Remote SSH on Add a machine: the form, then a list that runs by itself.
 * The form's secrets live in this component's state until Connect moves them to
 * the run, which wipes them, so a failed try asks for them again. Leaving only detaches: the run keeps going above
 * this screen, and coming back shows it again. `setup` is null where the app
 * can't sign in over SSH (a browser); Connect then says so.
 */
export function RemoteSsh({ setup, onCancel, onDone, onPairByQr }: { setup: SetupRuns | null; onCancel?: () => void; onDone(): void; onPairByQr(): void }) {
  const [form, setForm] = useState<SshForm>({ label: "", host: "", user: "", port: "22", password: "", key: null, passphrase: "", keep: false });
  const [error, setError] = useState("");
  const [lines, setLines] = useState<Line[] | null>(null);
  const [finishing, setFinishing] = useState(false);
  const [paired, setPaired] = useState(false);
  const [trustAsk, setTrustAsk] = useState<{ message: string } | null>(null);
  const [end, setEnd] = useState<{ failed: boolean; message: string; trust?: ServerKey; qr?: boolean } | null>(null);
  const picker = useRef<HTMLInputElement>(null);
  const heardRef = useRef<(event: SetupEvent) => void>(() => {});
  // Back answers "Not now", never "Trust".
  useBackLayer(() => { setTrustAsk(null); setup?.decideTrust(false); }, lines !== null && trustAsk !== null);

  const target = sshTarget(form);
  const change = (next: Partial<SshForm>) => { setError(""); setForm({ ...form, ...next }); };
  const typed = form.host.trim();
  const cleaned = target.host !== "" && target.host !== typed;

  const importKey = async (file: File | undefined) => {
    if (!file) return;
    setError("");
    try {
      if (file.size > MAX_KEY_BYTES) throw new Error("That file is too big to be a private key.");
      const key: SshKey = readKey(file.name, await file.text());
      setForm((current) => ({ ...current, key, passphrase: "" }));
    } catch (failure) { setError(words(failure)); }
  };

  const heard = (event: SetupEvent) => {
    if (event.kind === "step") setLines((list) => [...(list ?? []).filter((line) => line.id !== event.id), { id: event.id, text: event.text }]);
    else if (event.kind === "finishing") setFinishing(true);
    else if (event.kind === "paired") setPaired(true);
    else if (event.kind === "trust") setTrustAsk({ message: event.message });
    else if (event.kind === "qr" || event.kind === "done") setEnd({ failed: false, message: event.message, qr: event.kind === "qr" });
    else {
      setLines((list) => [...(list ?? []).filter((line) => line.id !== event.id), { id: event.id, text: event.label, failed: true }]);
      setEnd({ failed: true, message: event.message, trust: event.trust });
    }
  };

  heardRef.current = heard;
  useEffect(() => {
    if (!setup?.current()) return undefined;
    setLines([]);
    return setup.watch((event) => heardRef.current(event));
  }, [setup]);

  const isAndroid = Capacitor.getPlatform() === "android";
  const connect = () => {
    const wrong = sshFormError(form);
    if (wrong) { setError(wrong); return; }
    if (!setup) { setError(isAndroid ? "Remote SSH needs the Apex Deck mobile app. Use a QR code here." : "Remote SSH needs the iPhone app. Use a QR code here."); return; }
    setError("");
    setLines([]);
    setFinishing(false);
    setPaired(false);
    setEnd(null);
    const { request, form: emptied } = handOff(form);
    setForm(emptied);
    setup.start(request);
    setup.watch((event) => heardRef.current(event));
  };

  const back = () => {
    setup?.clear();
    setLines(null);
    setError("The sign-in was wiped. Type the password or import the key again.");
  };

  if (lines) {
    const failed = end?.failed === true;
    const name = form.label.trim() || target.host || "the server";
    const status = end?.message ?? (paired ? "Paired and saved. Safe to close now." : `Setting up ${name}… If this stops before pairing, nothing is added to this phone. Connect again and it picks up where it left off, never adding a second copy.`);
    return <>
      <div className="ph-list">
        {lines.map((line) => <div key={line.id} className="ph-srow"><span className="ph-srow-icon">{line.failed ? <span className="ph-red"><X size={16} /></span> : <Check size={16} />}</span><span className={`ph-grow${line.failed ? " ph-red" : ""}`}>{line.text}</span></div>)}
      </div>
      {trustAsk && (
        <div className="ph-card ph-trust-card" role="dialog" aria-label="Trust this machine">
          <h3>Trust this machine?</h3>
          <p className="ph-sheet-text">{trustAsk.message}</p>
          <p className="ph-muted">Deck can&apos;t check this machine for you. Only continue if you trust what has run on this account. Your tap carries the decision over your SSH session.</p>
          <div className="ph-row2">
            <button type="button" className="primary" onClick={() => { setTrustAsk(null); setup?.decideTrust(true); }}>Trust this machine</button>
            <button type="button" className="ph-plain" onClick={() => { setTrustAsk(null); setup?.decideTrust(false); }}>Not now</button>
          </div>
        </div>
      )}
      <p className={`ph-sheet-text${failed ? " ph-red" : " ph-quiet"}`} role={failed ? "alert" : "status"}>{status}</p>
      {end?.trust && <button type="button" className="ph-plain ph-wide" onClick={() => { setup?.trust(end.trust!); back(); }}>I rebuilt this server. Trust {end.trust.fingerprint}</button>}
      {end?.qr ? <button type="button" className="primary ph-wide" onClick={() => { setup?.clear(); onPairByQr(); }}>Continue to QR pairing</button> : failed
        ? <button type="button" className="primary ph-wide" onClick={back}>Back</button>
        : <button type="button" className="primary ph-wide" disabled={!paired} onClick={() => { if (end) setup?.clear(); onDone(); }}>Done</button>}
      {!paired && !end && !trustAsk && <button type="button" className="ph-plain ph-wide" disabled={finishing} onClick={() => setup?.cancel()}>{finishing ? "Finishing pairing" : "Stop setup"}</button>}
    </>;
  }

  return <form onSubmit={(event) => { event.preventDefault(); connect(); }}>
    <p className="ph-sheet-text">Connect over SSH to set up the Deck daemon. On Linux, setup also pairs this phone. On a Mac or Windows PC, finish by approving the phone in Deck.</p>
    <label className="ph-label">Label (optional)<input value={form.label} onChange={(event) => change({ label: event.target.value })} placeholder="My Remote VPS" autoCapitalize="words" /><small>Shown in Chats. Blank uses the machine's own name.</small></label>
    <label className="ph-label">IP or host<input value={form.host} onChange={(event) => change({ host: event.target.value })} placeholder="203.0.113.10 or server.example.com" inputMode="url" autoCapitalize="off" autoCorrect="off" spellCheck={false} />{cleaned && <small>SSH uses the bare host, so this connects to <b>{target.host}</b>{target.fromHost && goodPort(target.port) ? <> on port <b>{target.port}</b></> : null}.</small>}</label>
    <div className="ph-row2">
      <label className="ph-label">User<input value={form.user} onChange={(event) => change({ user: event.target.value })} placeholder="demo" autoCapitalize="off" autoCorrect="off" spellCheck={false} /></label>
      <label className="ph-label ph-port">Port<input value={target.port} disabled={target.fromHost} onChange={(event) => change({ port: event.target.value.replace(/\D/g, "") })} inputMode="numeric" />{target.fromHost && <small>From the address</small>}</label>
    </div>
    <label className="ph-label">Password (optional)<input type="password" value={form.password} onChange={(event) => change({ password: event.target.value })} autoComplete="off" autoCapitalize="off" autoCorrect="off" spellCheck={false} /><small>For SSH sign-in and Linux admin setup. On Linux, installing bubblewrap for Codex requires admin rights.</small></label>
    <span className="ph-label">Private key</span>
    {form.key
      ? <div className="ph-group ph-srow"><span className="ph-srow-icon">{form.key.locked ? <Lock size={16} /> : <Check size={16} />}</span><span className="ph-grow"><strong>{form.key.name}</strong><small>OpenSSH · {form.key.type} · {form.key.locked ? "locked with a passphrase" : "no passphrase"}</small></span><button type="button" className="ph-plain" onClick={() => change({ key: null, passphrase: "" })}>Remove</button></div>
      : <>
        <input ref={picker} className="ph-hidden-file" type="file" tabIndex={-1} aria-hidden="true" onChange={(event) => { void importKey(event.target.files?.[0]); event.target.value = ""; }} />
        <button type="button" className="ph-wide" onClick={() => picker.current?.click()}>{isAndroid ? "Import private key from device" : "Import private key from Files"}</button>
        <small className="ph-muted">{isAndroid ? "The app can't see your computer's ~/.ssh. Copy the key (id_ed25519) to this phone first." : "The phone can't see your computer's ~/.ssh. AirDrop or save the key (id_ed25519) into Files first."}</small>
      </>}
    {form.key?.locked && <label className="ph-label ph-after-key">Private key passphrase<input type="password" value={form.passphrase} onChange={(event) => change({ passphrase: event.target.value })} autoComplete="off" autoCapitalize="off" autoCorrect="off" spellCheck={false} /><small>This key is locked, so the passphrase is needed. Keys without one skip this box. Unlocks the key on this phone only; never sent to the server.</small></label>}
    {(form.key || form.password) && <>
      <span className="ph-label ph-after-key">After setup</span>
      <div className="ph-segment" role="radiogroup" aria-label="After setup">
        <button type="button" role="radio" aria-checked={!form.keep} onClick={() => change({ keep: false })}>Forget sign-in</button>
        <button type="button" role="radio" aria-checked={form.keep} onClick={() => change({ keep: true })}>{isAndroid ? "Keep with device lock" : "Keep with Face ID"}</button>
      </div>
      <p className="ph-muted">{form.keep
        ? (isAndroid ? "Key, passphrase and password stay encrypted on this phone and open only with your biometrics or screen lock. Use them to repair the pairing later." : "Key, passphrase and password stay in this phone's Keychain and open only with Face ID. Use them to repair the pairing later.")
        : (isAndroid ? "Deck's imported copy of the key, the passphrase and the password are wiped from this phone once setup ends. Nothing is saved. Your original key file is not touched." : "Deck's imported copy of the key, the passphrase and the password are wiped from this phone once setup ends. Nothing is saved. Your original key file in Files is not touched.")}</p>
    </>}
    {error && <p className="ph-sheet-text ph-red" role="alert">{error}</p>}
    <button type="submit" className="primary ph-wide">Connect</button>
    {onCancel && <button type="button" className="ph-plain ph-wide" onClick={onCancel}>Cancel</button>}
  </form>;
}
