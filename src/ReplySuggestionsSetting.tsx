import { useState } from "react";
import type { Backend } from "./backend";
import type { SuggestionsMode } from "./replyDecision";
import { useSuggestionsMode } from "./useSuggestionsMode";

import "./reply-suggestions-setting.css";

const descriptions: Record<SuggestionsMode, string> = {
  off: "Hide suggested replies.",
  decision_card: "Offer one suggested reply to edit before sending.",
  next_steps: "Show up to three choices beneath the latest agent reply.",
};

export function ReplySuggestionsSetting({ backend, hostName }: { backend: Backend; hostName?: string }) {
  const { mode, loadError, refresh, confirmMode } = useSuggestionsMode(backend);
  const [saving, setSaving] = useState(false);
  const [saveError, setSaveError] = useState("");
  const error = saveError || loadError;
  async function save(next: SuggestionsMode) {
    setSaving(true); setSaveError("");
    try {
      const result = await backend.call<{ mode: SuggestionsMode }>("settings_reply_suggestions_set", { mode: next });
      if (result.mode !== next) throw new Error("The Host did not confirm this change.");
      confirmMode(result.mode);
    } catch (e) { setSaveError(String(e)); }
    finally { setSaving(false); }
  }
  return <>
    <div className="settings-label ph-grow"><strong>Suggestions after a reply</strong>
      <small>{hostName && `${hostName} · `}{mode && descriptions[mode]}</small>
    </div>
    <div className="suggestion-controls">
      {mode && <span className="usage-credit-chip">{mode === "off" ? "No usage credits" : "Usage credits"}</span>}
      <select aria-label="Suggestions after a reply" disabled={saving || mode === null} value={mode ?? ""} onChange={e => void save(e.target.value as SuggestionsMode)}>
        {mode === null && <option value="">Loading…</option>}
        <option value="off">Off</option>
        <option value="decision_card">One suggestion</option>
        <option value="next_steps">Up to three next steps</option>
      </select>
    </div>
    {error && <span role="alert">{error} <button onClick={() => { setSaveError(""); refresh(); }}>Refresh</button></span>}
  </>;
}
