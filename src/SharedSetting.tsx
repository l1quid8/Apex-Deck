import { useEffect, useRef, useState, useSyncExternalStore } from "react";
import { MAX_COPIES_PER_AGENT, type CopyPolicy } from "./copyNames";
import type { SharedChange, SharedKey, SharedSettings, SharedTag, SharedValues, SharedView } from "./sharedSettings.ts";
import { SHARED } from "./sharedSettings.ts";
import { SettingsSwitch } from "./SettingsSwitch";
import "./shared-setting.css";

export const SHARED_LABEL: Record<SharedKey, string> = {
  suggestions: "Suggested next steps",
  emoji: "Emoji",
  compact: "Compact long chats",
  codeMode: "Apex Code Mode",
  copies: "Copies of one agent",
  pullRequests: "Open pull requests with Full access",
  skills: "Load skills on their own",
};

/** One setting for every machine, with a tag for each one that isn't the same. */
export function SharedSetting({ shared, setting, id, className = "settings-row" }: { shared: SharedSettings; setting: SharedKey; id?: string; className?: string }) {
  useSyncExternalStore(shared.subscribe, shared.snapshot, shared.snapshot);
  const view = shared.view(setting) as SharedView<SharedKey>;
  const [open, setOpen] = useState("");
  const label = SHARED_LABEL[setting];
  const tagsRef = useRef<HTMLDivElement>(null);
  const rowRef = useRef<HTMLDivElement>(null);
  // Opening and closing a tag swaps its buttons, so the focus goes along.
  const tagOf = (id: string) => [...(tagsRef.current?.children ?? [])].find((item) => (item as HTMLElement).dataset.machine === id) as HTMLElement | undefined;
  useEffect(() => { if (open) tagOf(open)?.querySelector("button")?.focus(); }, [open]);
  const gone = open !== "" && !view.tags.some((tag) => tag.id === open);
  useEffect(() => { if (gone) setOpen(""); }, [gone]);
  const close = async (id: string, work?: Promise<void>) => {
    setOpen("");
    await work;
    await new Promise((resolve) => setTimeout(resolve));
    const at = document.activeElement;
    if (at && at !== document.body && !tagsRef.current?.contains(at)) return;
    const tag = tagOf(id);
    (tag?.matches(":not(:disabled)") ? tag : rowRef.current?.querySelector<HTMLElement>(".shared-control :is(button, select, input):not(:disabled)"))?.focus();
  };
  const why = view.tags.find((tag) => tag.id === open && tag.kind === "failed");
  return <div ref={rowRef} className={`${className} shared-setting`} id={id} tabIndex={id ? -1 : undefined}>
    <div className="settings-label ph-grow"><strong>{label}</strong></div>
    <Control setting={setting} view={view} onSave={(value) => void shared.save(setting, value as never)} />
    {view.tags.length > 0 && <div className="shared-tags" ref={tagsRef}>
      {view.tags.map((tag) => open === tag.id && tag.kind !== "waiting"
        ? <span key={tag.id} className="shared-tag open" data-machine={tag.id} role="group" aria-label={`${label} on ${tag.name}`} onKeyDown={(event) => { if (event.key === "Escape") { event.stopPropagation(); void close(tag.id); } }}>
          {!(tag.kind === "differs" && tag.away) && <button type="button" onClick={() => { void close(tag.id, shared.match(setting, tag.id)); }}>{tag.kind === "failed" ? `Try ${tag.name} again` : `Match ${tag.name}`}</button>}
          <button type="button" onClick={() => { shared.keep(setting, tag.id); void close(tag.id); }}>Keep it different</button>
        </span>
        : <button type="button" key={tag.id} data-machine={tag.id} aria-expanded={tag.kind === "waiting" ? undefined : false} className={`shared-tag ${tag.kind}`} disabled={tag.kind === "waiting"} title={tag.kind === "failed" ? tag.why : undefined} onClick={() => setOpen(tag.id)}>{tagWords(tag)}</button>)}
      {why?.kind === "failed" && <span className="shared-why" role="status">{why.why}</span>}
    </div>}
  </div>;
}

export function tagWords(tag: SharedTag): string {
  switch (tag.kind) {
    case "differs": return `${tag.words} on ${tag.name}${tag.away ? ", away" : ""}`;
    case "waiting": return `${tag.name} when it's back`;
    default: return tag.phoneOnly ? `Change ${tag.name} from your phone` : `${tag.name} didn't save`;
  }
}

function Control({ setting, view, onSave }: { setting: SharedKey; view: SharedView<SharedKey>; onSave: (change: SharedChange<SharedKey>) => void }) {
  const { value, busy } = view;
  const label = SHARED_LABEL[setting];
  const off = busy || value === null;
  if (setting === "suggestions") return <span className="shared-control">
    {value !== null && value !== "off" && <span className="usage-credit-chip">Usage credits</span>}
    <select aria-label={label} disabled={off} value={(value as string | null) ?? ""} onChange={(event) => onSave(event.target.value as SharedValues["suggestions"])}>
      {value === null && <option value="" />}
      {(["off", "decision_card", "next_steps"] as const).map((mode) => <option key={mode} value={mode}>{SHARED.suggestions.words(mode)}</option>)}
    </select>
  </span>;
  if (setting === "emoji") return <span className="shared-control">
    <span className="segmented" role="radiogroup" aria-label={label} aria-busy={busy}>
      {(["off", "minimal", "full"] as const).map((mode) => <button key={mode} type="button" role="radio" aria-checked={value === mode} className={value === mode ? "seg on" : "seg"} disabled={off} onClick={() => { if (value !== mode) onSave(mode); }}>{SHARED.emoji.words(mode)}</button>)}
    </span>
  </span>;
  if (setting === "copies") {
    const policy = value as CopyPolicy | null;
    const still = off || !policy?.enabled;
    const step = (by: number) => policy && onSave({ maxPerAgent: policy.maxPerAgent + by });
    return <span className="shared-control">
      <span className="stepper" role="group" aria-label="Copies per agent">
        <button type="button" aria-label="Fewer copies per agent" disabled={still || policy!.maxPerAgent <= 1} onClick={() => step(-1)}>−</button>
        <output aria-live="polite">{policy?.maxPerAgent ?? "–"}</output>
        <button type="button" aria-label="More copies per agent" disabled={still || policy!.maxPerAgent >= MAX_COPIES_PER_AGENT} onClick={() => step(1)}>+</button>
      </span>
      <SettingsSwitch label={label} on={policy?.enabled ?? false} busy={busy} disabled={off} onChange={(enabled) => onSave({ enabled })} />
    </span>;
  }
  return <span className="shared-control"><SettingsSwitch label={label} on={value === true} busy={busy} disabled={off} onChange={onSave} /></span>;
}
