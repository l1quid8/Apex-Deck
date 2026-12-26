// The most Alfred may spend in a day, and what happens with a model that doesn't say what it costs.
import { useState } from "react";
import { Group, Row, Switch } from "../kit.tsx";
import { useAlfred } from "../useAlfred.tsx";
import "./Limit.css";

/** Dollars as typed, in millionths. Null for no limit, undefined when it isn't an amount. */
export const micros = (text: string): number | null | undefined => {
  const typed = text.trim().replace(/^\$\s*/, "");
  if (!typed) return null;
  if (!/^(\d+(\.\d*)?|\.\d+)$/.test(typed)) return undefined;
  const value = Math.round(Number(typed) * 1e6);
  return Number.isSafeInteger(value) ? value : undefined;
};
/** $5, $2.50, or every digit of something finer than a cent. */
export const money = (value: number) => {
  const dollars = value / 1e6;
  return `$${value % 1e6 === 0 ? dollars : value % 1e4 === 0 ? dollars.toFixed(2) : dollars.toFixed(6).replace(/0+$/, "")}`;
};

export default function Limit() {
  const { record, name, offline, save } = useAlfred();
  const limit = record.budget?.dailyLimitMicros ?? null, unknownCostOk = record.budget?.unknownCostOk ?? false;
  const shown = limit === null ? "" : money(limit).slice(1);
  const [draft, setDraft] = useState(shown), [seen, setSeen] = useState(shown), [wrong, setWrong] = useState(false);
  if (seen !== shown) { setSeen(shown); setDraft(shown); setWrong(false); } // saved, refused, undone or changed on another device
  const commit = () => {
    const next = micros(draft);
    if (next === undefined) return setWrong(true);
    setWrong(false);
    setDraft(shown); // a save that goes through brings the new amount straight back
    if (next !== limit) void save({ settings: { budget: { ...record.budget, dailyLimitMicros: next ?? undefined, unknownCostOk } } }, next === null ? "No daily spending limit" : `Daily spending limit is ${money(next)}`);
  };
  return <Group>
    <Row label="Daily spending limit" htmlFor="al-limit" note={limit === null ? "Leave it empty for no limit." : `${name} stops when today's costs reach this. It starts again at midnight.`}>
      <span className="al-limit-box"><span aria-hidden="true">$</span><input id="al-limit" type="text" inputMode="decimal" autoComplete="off" aria-label="Daily spending limit in dollars" aria-invalid={wrong || undefined} aria-describedby={wrong ? "al-limit-wrong" : undefined} placeholder="None" value={draft} disabled={offline}
        onChange={(e) => { setDraft(e.target.value); setWrong(false); }} onBlur={commit} onKeyDown={(e) => { if (e.key === "Enter") { e.preventDefault(); commit(); } }} /></span>
      {wrong && <small id="al-limit-wrong" className="al-limit-wrong" role="alert">Enter an amount like 5 or 2.50</small>}
    </Row>
    {limit !== null && <Row label="Allow unknown costs" note={unknownCostOk ? "Models that don't report a cost keep working, and the limit can't count them." : `${name} stops if a model doesn't report what it costs.`}>
      <Switch label="Allow unknown costs" on={unknownCostOk} onChange={(on) => void save({ settings: { budget: { ...record.budget, unknownCostOk: on } } }, on ? "Unknown costs are allowed" : "Unknown costs are not allowed")} />
    </Row>}
  </Group>;
}
