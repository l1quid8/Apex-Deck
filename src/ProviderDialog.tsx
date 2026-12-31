import { useEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";
import type { Backend, ProviderConnection } from "./backend";
import { KNOWN_PROVIDERS, agentsLine, knownAt, lacksKey, namedElsewhere, providerHost } from "./providerList.ts";
import { ProviderLogo } from "./providerLogos";
import "./provider-dialog.css";

const words = (error: unknown) => (error instanceof Error ? error.message : String(error));
/** Scheme, host and port: a key saved for one stays with it. */
const originOf = (address: string) => { try { return new URL(address.trim()).origin; } catch { return address.trim(); } };

/** Add an API provider to this machine, or change one: its name, address and key. */
export function ProviderDialog({ backend, provider, onClose, onSaved }: {
  backend: Backend;
  /** The one to change. None adds a provider. */
  provider?: ProviderConnection;
  onClose: () => void;
  onSaved?: (saved: ProviderConnection) => void;
}) {
  const [saved, setSaved] = useState(provider);
  const [name, setName] = useState(provider?.name ?? "");
  const [address, setAddress] = useState(provider?.baseUrl ?? "");
  const [asksKey, setAsksKey] = useState(provider ? provider.keyName !== null : true);
  // Deck already knows whether a well-known provider needs a key.
  const known = knownAt(address);
  const needsKey = known?.needsKey ?? asksKey;
  const [key, setKey] = useState("");
  const [picked, setPicked] = useState(provider ? "" : null as string | null);
  const [busy, setBusy] = useState("");
  const [problem, setProblem] = useState("");
  const [removing, setRemoving] = useState<"" | "ask" | "threads">("");
  const form = useRef<HTMLFormElement>(null);
  const open = useRef(true);
  const close = useRef(onClose);
  close.current = onClose;
  useEffect(() => {
    open.current = true;
    const opener = document.activeElement;
    const onKey = (event: KeyboardEvent) => { if (event.key === "Escape") { event.preventDefault(); event.stopPropagation(); close.current(); } };
    window.addEventListener("keydown", onKey, true);
    return () => { open.current = false; window.removeEventListener("keydown", onKey, true); if (opener instanceof HTMLElement && opener.isConnected) opener.focus(); };
  }, []);
  useEffect(() => { form.current?.querySelector<HTMLElement>(picked === null ? ".provider-pick" : key || !needsKey ? "input" : "input[type=password], input")?.focus(); }, [picked]); // eslint-disable-line react-hooks/exhaustive-deps

  const moved = !!saved && originOf(saved.baseUrl) !== originOf(address);
  const hasKey = !!saved && !moved && (saved.key === "saved" || saved.key === "environment");
  const pick = (choice: string) => {
    const known = KNOWN_PROVIDERS.find((item) => item.name === choice);
    setName(known?.name ?? ""); setAddress(known?.baseUrl ?? ""); setAsksKey(known?.needsKey ?? true); setPicked(choice); setProblem("");
  };
  const save = async () => {
    if (busy) return;
    setBusy("Saving…"); setProblem("");
    const typed = key.trim();
    setKey("");
    try {
      let next = await backend.providerSave!({ ...(saved ? { id: saved.id } : {}), name, baseUrl: address, needsKey });
      setSaved(next); setAddress(next.baseUrl); setName(next.name);
      if (typed && next.keyName) {
        // A key named before providers existed can also be on agents in threads, so it is replaced in place.
        if (namedElsewhere(next)) { await backend.apiKeySave(next.keyName, typed); next = { ...next, key: "saved" }; }
        else next = await backend.providerKeySet!(next.id, next.baseUrl, typed);
        setSaved(next);
      }
      // Closed while saving: it is saved, and whatever opened this has moved on.
      if (!open.current) return;
      onSaved?.(next);
      if (lacksKey(next) && !(provider && !moved)) { setBusy(""); setProblem(`Paste the API key for ${next.name}.`); return; }
      if (typed || !needsKey) {
        setBusy("Checking…");
        try { await backend.providerModels!(next.id); }
        catch (error) { setBusy(""); setProblem(`Saved, but ${providerHost(next.baseUrl) || "the provider"} didn't answer as expected. ${words(error)}`); return; }
      }
      onClose();
    } catch (error) { setProblem(words(error)); setBusy(""); }
  };
  const removeKey = async () => {
    if (!saved || busy) return;
    setBusy("Removing…"); setProblem("");
    try { let next = saved;
      if (saved.keyName && namedElsewhere(saved)) { await backend.apiKeyRemove(saved.keyName); next = { ...saved, key: "missing" }; } else next = await backend.providerKeyRemove!(saved.id);
      setSaved(next); onSaved?.(next); } catch (error) { setProblem(words(error)); }
    finally { setBusy(""); }
  };
  const remove = async (anyway: boolean) => {
    if (!saved || busy) return;
    setBusy("Removing…"); setProblem("");
    try { await backend.providerRemove!(saved.id, anyway); onClose(); }
    catch (error) { const why = words(error); setProblem(why); setRemoving(!anyway && /\bthreads?\b|legacy room/.test(why) ? "threads" : ""); setBusy(""); }
  };

  const title = provider ? provider.name : "Add provider";
  return createPortal(
    <div className="confirm-backdrop" onMouseDown={(event) => { if (event.target === event.currentTarget) onClose(); }}>
      <form ref={form} className="confirm connection-dialog provider-dialog" role="dialog" aria-modal="true" aria-labelledby="provider-dialog-title" onSubmit={(event) => { event.preventDefault(); void save(); }}>
        <strong id="provider-dialog-title">{title}</strong>
        {picked === null ? <>
          <div className="provider-picks" role="group" aria-label="Provider">
            {[...KNOWN_PROVIDERS.map((item) => ({ name: item.name, logo: item.logo ?? "api" })), { name: "Other", logo: "api" }].map((item) =>
              <button type="button" className="provider-pick" key={item.name} onClick={() => pick(item.name)}><ProviderLogo preset={item.logo} label={`${item.name} logo`} /><span>{item.name}</span></button>)}
          </div>
          <div className="confirm-actions"><button type="button" onClick={onClose}>Cancel</button></div>
        </> : <>
          <label>Name<input name="provider-name" value={name} maxLength={60} autoComplete="off" readOnly={!!busy} onChange={(event) => setName(event.target.value)} /></label>
          <label>Address<input name="provider-address" className="mono" value={address} placeholder="https://api.example.com/v1" autoComplete="off" spellCheck={false} readOnly={!!busy} onChange={(event) => setAddress(event.target.value)} /></label>
          {needsKey && <label>API key
            <span className="provider-key">
              <input name="provider-key" type="password" autoComplete="off" spellCheck={false} value={key} readOnly={!!busy} placeholder={hasKey ? (saved?.key === "environment" ? "From environment" : "Saved") : ""} onChange={(event) => setKey(event.target.value)} />
              {hasKey && saved?.key === "saved" && <button type="button" className="ghost" disabled={!!busy} onClick={() => void removeKey()}>Remove key</button>}
            </span>
          </label>}
          {!known && <label className="provider-check"><input type="checkbox" checked={needsKey} disabled={!!busy} onChange={(event) => setAsksKey(event.target.checked)} />Needs an API key</label>}
          {problem && <div className="conn-test bad" role="alert">{problem}</div>}
          <div className="confirm-actions">
            {saved && provider && (saved.agents.length > 0
              ? <span className="conn-left muted">{agentsLine(saved.agents.length)}</span>
              : removing
                ? <button type="button" className="conn-left danger" disabled={!!busy} onClick={() => void remove(removing === "threads")}>{removing === "threads" ? "Remove anyway" : "Remove it?"}</button>
                : <button type="button" className="conn-left ghost" disabled={!!busy} onClick={() => setRemoving("ask")}>Remove provider</button>)}
            <button type="button" onClick={onClose}>{saved && !provider ? "Done" : "Cancel"}</button>
            <button type="submit" className="primary" disabled={!!busy || !name.trim() || !address.trim() || (needsKey && !known && !key.trim() && (!saved || moved))}>{busy || (provider || saved ? "Save" : "Add")}</button>
          </div>
        </>}
      </form>
    </div>,
    document.body,
  );
}
