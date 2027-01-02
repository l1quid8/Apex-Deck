import { useState } from "react";
import { AGENT_EFFORTS } from "./models";
import { ReasoningIcon, ReasoningIconContext } from "./ReasoningIcon";
import { REASONING_ICONS, type ReasoningIconStyle } from "./reasoningIcons";
import { ReasoningSlider } from "./ReasoningSlider";

export function ReasoningIconPicker({ value, onChange }: {
  value: ReasoningIconStyle;
  onChange: (value: ReasoningIconStyle) => void;
}) {
  // This preview has its own level and never changes an agent's settings.
  const [sample, setSample] = useState("medium");
  return <div className="reasoning-picker">
    <div className="reasoning-choices" role="group" aria-label="Reasoning icon">
      {REASONING_ICONS.map(icon => <button key={icon.id} type="button" aria-pressed={value === icon.id} onClick={() => onChange(icon.id)}>
        <ReasoningIcon style={icon.id} effort={icon.sample} />
        {icon.label}
      </button>)}
    </div>
    <ReasoningIconContext.Provider value={value}>
      <ReasoningSlider compact heading="Preview" efforts={AGENT_EFFORTS.codex} value={sample} onCommit={setSample} />
    </ReasoningIconContext.Provider>
  </div>;
}
