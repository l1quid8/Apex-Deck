// Every exception to the one Access setting, on one page.
import { Group, Note } from "../kit.tsx";
import { useAlfred } from "../useAlfred.tsx";
import Allowed from "./Allowed.tsx";
import AskList from "./AskList.tsx";

export default function Exceptions() {
  const { access, name, modern } = useAlfred();
  return <>
    <Group title="Always ask me before"><AskList /></Group>
    {access === "ask" && <section className="al-group" aria-label="Never ask me about"><h3 className="al-group-title">Never ask me about</h3><Allowed /></section>}
    {access === "ask" && modern && <Note>If something is on both, the Always ask list wins and {name} asks.</Note>}
  </>;
}
