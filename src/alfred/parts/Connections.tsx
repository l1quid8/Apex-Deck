// The "Connections" page: what the assistant can reach, and the other computers it may use.
import { useEffect, useRef, useState } from "react";
import { useBackLayer } from "../../backLayers.ts";
import { GitBranch, Globe, Laptop, MessageSquare } from "../../phone/icons";
import { Button, Confirm, Group, LinkRow, Row, Status } from "../kit.tsx";
import { TITLE, getSettings, go, save, short, useSettings, type Settings } from "../useAlfred.tsx";
import "./Connections.css";

const lead = (Icon: typeof Globe) => <span className="al-connections-icon" aria-hidden="true"><Icon size={18} /></span>;
const onOff = (on: boolean, yes = "Connected") => <Status state={on ? "on" : "off"}>{on ? yes : "Off"}</Status>;

export default function Connections() {
  const s = useSettings();
  const linked = (on: boolean) => on && s.localOnly ? <Status state="off">Paused</Status> : onOff(on);
  const trouble = !!s.imessage.problem || (s.imessage.keys && !s.imessage.on);
  return <>
    <Group>
      <LinkRow lead={lead(GitBranch)} label={TITLE.github} value={linked(s.github.on)} onClick={() => go("github")} />
      <LinkRow lead={lead(Globe)} label={TITLE.google} note="Gmail and Drive" value={s.google.on && !s.localOnly ? s.google.email.split("@").flatMap((part, i) => i ? [<wbr key={i} />, `@${part}`] : [part]) : linked(s.google.on)} onClick={() => go("google")} />
      <LinkRow lead={lead(MessageSquare)} label={TITLE.imessage} value={trouble ? <Status state="problem">Needs attention</Status> : linked(s.imessage.on)} onClick={() => go("imessage")} />
      <LinkRow lead={lead(Laptop)} label={TITLE.mac} value={onOff(s.mac.on, "On")} onClick={() => go("mac")} />
    </Group>
    {s.others.length > 0 && <Group title="Other computers">
      {s.others.map((computer) => <Computer key={computer.id} computer={computer} />)}
    </Group>}
  </>;
}

function Computer({ computer }: { computer: Settings["others"][number] }) {
  const s = useSettings(), [asking, setAsking] = useState(false);
  const box = useRef<HTMLDivElement>(null), was = useRef(false);
  useBackLayer(() => setAsking(false), asking);
  useEffect(() => {
    // The safe button on opening, back to Remove on closing.
    if (asking) {
      box.current?.querySelector<HTMLElement>(".al-confirm button")?.focus({ preventScroll: true });
      box.current?.querySelector(".al-confirm")?.scrollIntoView({ block: "nearest" }); // the whole question, buttons too
    }
    else if (was.current) box.current?.querySelector<HTMLElement>(".al-row button")?.focus();
    was.current = asking;
  }, [asking]);
  const remove = () => {
    const page = box.current?.closest("dialog") ?? box.current?.closest(".al-settings"); // the phone's title sits outside .al-settings
    save({ others: getSettings().others.filter((o) => o.id !== computer.id) }, `${computer.name} removed`);
    // A failed save keeps the row; otherwise it is gone, so focus moves to the page title.
    if (getSettings().others.some((o) => o.id === computer.id)) setAsking(false);
    else page?.querySelector<HTMLElement>("[data-page-title]")?.focus({ preventScroll: true });
  };
  return <div className="al-connections-computer" ref={box} onKeyDown={(e) => {
    if (asking && e.key === "Escape") { e.preventDefault(); e.stopPropagation(); setAsking(false); }
  }}>
    <Row label={computer.name} note={short(computer.folder)}>
      <Button label={`Remove ${computer.name}`} onClick={() => setAsking(true)}>Remove</Button>
    </Row>
    {asking && <div className="al-connections-ask">
      <Confirm title={`Stop using ${computer.name}?`} actions={<>
        <Button onClick={() => setAsking(false)}>Keep it</Button>
        <Button kind="danger" onClick={remove}>Remove</Button>
      </>}>{s.name} won't run anything there. Files stay where they are.</Confirm>
    </div>}
  </div>;
}
