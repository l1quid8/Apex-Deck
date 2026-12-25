// Quiet hours, what may break through them, and the daily brief.
import { Group, Note, Row, Switch } from "../kit.tsx";
import { offline, save, useSettings } from "../useAlfred.tsx";
import Quiet from "./Quiet.tsx";

export default function Interruptions() {
  const s = useSettings();
  return <>
    <Group>
      <Quiet />
      {s.quiet.on && <Row label="Let urgent things through" note="Approvals and work that is blocked."><Switch label="Let urgent things through" on={s.urgent} onChange={(urgent) => save({ urgent }, urgent ? "Urgent things get through" : "Quiet hours hold everything")} /></Row>}
    </Group>
    <Group>
      <Row label="Daily brief" note="What needs you, what finished and what is running."><Switch label="Daily brief" on={s.brief.on} onChange={(on) => save({ brief: { ...s.brief, on } }, `Daily brief is ${on ? "on" : "off"}`)} /></Row>
      {s.brief.on && <Row label="Time"><input type="time" aria-label="Daily brief time" value={s.brief.at} disabled={offline} onChange={(e) => e.target.value && save({ brief: { ...s.brief, at: e.target.value } }, "Daily brief time changed")} /></Row>}
    </Group>
    <Note>You can always say “Catch me up” in the chat.</Note>
  </>;
}
