// Every exception to the one Access setting, on one page.
import { Group, Note } from "../kit.tsx";
import { useSettings } from "../useAlfred.tsx";
import Allowed from "./Allowed.tsx";
import AskList from "./AskList.tsx";

export default function Exceptions() {
  const s = useSettings();
  return <>
    <Group title="Always ask me before"><AskList /></Group>
    {s.access === "ask" && <section className="al-group" aria-label="Never ask about"><h3 className="al-group-title">Never ask about</h3><Allowed /></section>}
    <Note>If something is on both lists, {s.name} asks. Both lists count in every thread and project.</Note>
  </>;
}
