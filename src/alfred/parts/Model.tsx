// Which model the assistant uses, and how hard it thinks.
import { MODELS as HOSTED } from "../host.ts";
import { Row, Select } from "../kit.tsx";
import { go, save, useSettings, type Settings } from "../useAlfred.tsx";
import "./Model.css";

const LEVELS = ["low", "medium", "high", "max"];
const word = (level: string) => level.charAt(0).toUpperCase() + level.slice(1);
/** Every model set up in Deck, including ones that run on your own computer. */
const MODELS = { ...HOSTED, local: [{ id: "local-sample", label: "Local model", efforts: [] }] };
const SECTIONS = [["claude_code", "Claude"], ["codex", "Codex"], ["local", "On your computers"]] as const;
const ALL = SECTIONS.flatMap(([provider]) => MODELS[provider].map((m) => ({ provider, id: m.id, label: m.label, efforts: (m.efforts ?? []) as string[] })));
/** The same level if the model has it, else the closest lower one, else its lowest. */
const fit = (level: string, offered: string[]) =>
  offered.includes(level) ? level : [...offered].reverse().find((l) => LEVELS.indexOf(l) < LEVELS.indexOf(level)) ?? offered[0];

/** What the pill by the message box says. */
export const modelNow = (s: Settings) => { const m = ALL.find((x) => x.id === s.model.id) ?? ALL[0]; return { label: m.label, level: m.efforts.length ? word(fit(s.thinking, m.efforts)) : "" }; };

export default function Model() {
  const s = useSettings();
  const current = ALL.find((m) => m.id === s.model.id) ?? ALL[0];
  const pickModel = (id: string) => {
    const next = ALL.find((m) => m.id === id);
    if (!next || next.id === s.model.id) return;
    const patch: Partial<Settings> = { model: { provider: next.provider, id: next.id } };
    // A model without levels keeps the saved one for later.
    const level = next.efforts.length ? fit(s.thinking, next.efforts) : s.thinking;
    if (level !== s.thinking) patch.thinking = level;
    save(patch, `Model is now ${next.label}${level !== s.thinking ? `, thinking is ${word(level)}` : ""}`);
  };
  return <>
    <Row label="Model" note={s.localOnly && s.model.provider !== "local" ? <>Local only is on, so this model can't answer. Pick a local one or <button type="button" className="al-inline-link al-model-link" onClick={() => go("advanced")}>open Advanced</button>.</> : undefined}>
      <Select label="Model" value={current.id} onChange={pickModel}>
        {SECTIONS.map(([provider, title]) => <optgroup key={provider} label={title}>
          {MODELS[provider].map((m) => <option key={m.id} value={m.id}>{m.label}</option>)}
        </optgroup>)}
      </Select>
    </Row>
    {current.efforts.length > 0 && <Row label="Thinking" note="Higher takes longer and uses more of your plan.">
      <Select label="Thinking" value={fit(s.thinking, current.efforts)} onChange={(level) => { if (level !== s.thinking) save({ thinking: level }, `Thinking is now ${word(level)}`); }}>
        {current.efforts.map((level) => <option key={level} value={level}>{word(level)}</option>)}
      </Select>
    </Row>}
  </>;
}
