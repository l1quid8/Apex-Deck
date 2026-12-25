// Quiet hours, what may break through them, and the daily brief.
import { Button, Group, Note, Row, Switch } from "../kit.tsx";
import { useAlfred } from "../useAlfred.tsx";
import Quiet, { TimeBox } from "./Quiet.tsx";

/** "Los Angeles time" from "America/Los_Angeles". */
const zoneName = (zone: string) => zone.includes("/") ? `${zone.split("/").pop()!.replace(/_/g, " ")} time` : zone;

export default function Interruptions() {
  const { record, policy, modern, machineName, save } = useAlfred(), { brief, urgentThroughQuiet: urgent } = policy;
  const here = Intl.DateTimeFormat().resolvedOptions().timeZone;
  return <>
    <Group>
      <Quiet />
      {record.quietHours && <Row label="Let urgent things through" note="Approvals and work that is blocked."><Switch label="Let urgent things through" on={urgent} disabled={!modern} onChange={(urgentThroughQuiet) => save({ settings: { policy: { urgentThroughQuiet } } }, urgentThroughQuiet ? "Urgent things get through" : "Quiet hours hold everything")} /></Row>}
    </Group>
    <Group note={modern ? undefined : `Update Deck on ${machineName} to change ${record.quietHours ? "urgent things and the daily brief" : "the daily brief"}.`}>
      <Row label="Daily brief" note="What needs you, what finished and what is running."><Switch label="Daily brief" on={brief.on} disabled={!modern} onChange={(on) => save({ settings: { policy: { brief: { ...brief, on } } } }, `Daily brief is ${on ? "on" : "off"}`)} /></Row>
      {brief.on && <Row label="Time"><TimeBox label="Daily brief time" value={brief.at} disabled={!modern} onCommit={(at) => save({ settings: { policy: { brief: { ...brief, at } } } }, "Daily brief time changed")} /></Row>}
    </Group>
    {(record.quietHours || brief.on) && record.timezone !== here && <div className="al-zone">
      <Note>Times are in {zoneName(record.timezone)}.</Note>
      <Button onClick={() => save({ settings: { timezone: here, utcOffsetMinutes: -new Date().getTimezoneOffset() } }, `Times are in ${zoneName(here)}`)}>Use this device's time zone</Button>
    </div>}
    {modern && <Note>You can always say “Catch me up” in the chat.</Note>}
  </>;
}
