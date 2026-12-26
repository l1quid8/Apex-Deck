// Projects that allow less than the access level: set before one level covered every project, or in an older app.
import { useState } from "react";
import type { PersonalAssistantRecord } from "../../personalAssistant.ts";
import { Button, Confirm, Group, Row } from "../kit.tsx";
import { ACCESS, short, useAlfred } from "../useAlfred.tsx";

/** Below Full access every project asks first, so only one that is off stands out. */
export const limited = (record: Pick<PersonalAssistantRecord, "projects">, access: string) =>
  (record.projects ?? []).filter((item) => item.tools === "off" || (access === "full" && item.tools === "ask"));

export default function Limits() {
  const { record, access, name, lane, save } = useAlfred();
  const [asking, setAsking] = useState<string | null>(null);
  const rows = limited(record, access);
  if (!rows.length || access === "read") return null;
  const level = access === "full" ? ACCESS.full : ACCESS.ask;
  const lift = (cwd: string) => {
    setAsking(null);
    void save({ projects: record.projects!.map((item) => item.project.cwd === cwd ? { ...item, tools: "full" as const } : item) }, `${level} now covers ${short(cwd)}`, false);
  };
  return <Group title="Projects with their own limit" note={`A command can reach outside its folder, so while one of these is ${rows.some((item) => item.tools === "off") ? "off, " + name + " can't run commands on that computer" : "set to ask first, " + name + " asks before every command there"}.`}>
    {rows.map(({ project: { cwd }, tools }) => <div key={cwd}>
      <Row label={short(cwd)} note={tools === "off" ? "Off" : "Asks first"}>
        {lane.configureWorkspace && <Button label={`Use ${level} in ${short(cwd)}`} onClick={() => setAsking(asking === cwd ? null : cwd)}>Use {level}</Button>}
      </Row>
      {asking === cwd && <Confirm title={`Use ${level} in this project?`} actions={<>
        <Button onClick={() => setAsking(null)}>Keep the limit</Button>
        <Button kind="main" onClick={() => lift(cwd)}>Use {level}</Button>
      </>}>{name} then works there as it does in your other projects.</Confirm>}
    </div>)}
  </Group>;
}
