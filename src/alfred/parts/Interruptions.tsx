// Quiet hours, what may break through them, the daily brief, and push notification previews.
import { Button, Group, Note, Row, Switch } from "../kit.tsx";
import { useAlfred } from "../useAlfred.tsx";
import Quiet, { TimeBox } from "./Quiet.tsx";

/** "Los Angeles time" from "America/Los_Angeles". */
const zoneName = (zone: string) => zone.includes("/") ? `${zone.split("/").pop()!.replace(/_/g, " ")} time` : zone;

export default function Interruptions() {
  const { backend, record, policy, modern, machineName, save } = useAlfred(), { brief, urgentThroughQuiet: urgent } = policy;
  const here = Intl.DateTimeFormat().resolvedOptions().timeZone;
  const privacy = record.privacy ?? { localOnly: false, allowedEndpoints: [] };
  const supportsPushPreviews = backend?.supports?.("push_gateway_v1") === true;
  const previewsOn = !privacy.localOnly && Boolean(privacy.pushPreviews);
  const savePreviews = (pushPreviews: boolean) => save(
    { settings: { privacy: { ...privacy, allowedEndpoints: privacy.allowedEndpoints ?? [], pushPreviews } } },
    pushPreviews ? "Notification previews are on" : "Notification previews are off",
  );
  return <>
    <Group>
      <Quiet />
      {record.quietHours && <Row label="Let urgent things through" note="Approvals and work that is blocked."><Switch label="Let urgent things through" on={urgent} disabled={!modern} onChange={(urgentThroughQuiet) => save({ settings: { policy: { urgentThroughQuiet } } }, urgentThroughQuiet ? "Urgent things get through" : "Quiet hours hold everything")} /></Row>}
    </Group>
    <Group note={modern ? undefined : `Update Deck on ${machineName} to change ${record.quietHours ? "urgent things and the daily brief" : "the daily brief"}.`}>
      <Row label="Daily brief" note="What needs you, what finished and what is running."><Switch label="Daily brief" on={brief.on} disabled={!modern} onChange={(on) => save({ settings: { policy: { brief: { ...brief, on } } } }, `Daily brief is ${on ? "on" : "off"}`)} /></Row>
      {brief.on && <Row label="Time"><TimeBox label="Daily brief time" value={brief.at} disabled={!modern} onCommit={(at) => save({ settings: { policy: { brief: { ...brief, at } } } }, "Daily brief time changed")} /></Row>}
    </Group>
    <Group note={!supportsPushPreviews ? `Update Deck on ${machineName} to change notification previews.` : undefined}>
      <Row
        label="Notification previews"
        note={privacy.localOnly ? "Off while Local only is on. Phone alerts stay generic." : "Include update text and quick-reply choices in phone alerts. Off sends generic alerts without message text."}
      >
        <Switch label="Notification previews" on={previewsOn} disabled={!supportsPushPreviews || privacy.localOnly} onChange={savePreviews} />
      </Row>
    </Group>
    {(record.quietHours || brief.on) && record.timezone !== here && <div className="al-zone">
      <Note>Times are in {zoneName(record.timezone)}.</Note>
      <Button onClick={() => save({ settings: { timezone: here, utcOffsetMinutes: -new Date().getTimezoneOffset() } }, `Times are in ${zoneName(here)}`)}>Use this device's time zone</Button>
    </div>}
    {modern && <Note>You can always say “Catch me up”, “Status update” or “What’s running?” in the chat.</Note>}
  </>;
}
