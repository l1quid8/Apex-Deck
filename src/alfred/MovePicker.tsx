import { useEffect, useRef, useState } from "react";
import type { AssistantRef } from "../assistantIdentity";
import type { HostEntry } from "../backend";
import type { AlfredTransferLocations as Locations, AlfredTransferRoute as Route } from "../generated/protocol";
import { destinationProblem, moveLocations, type Connections } from "./transfer";

type Props = Connections & {
  expected?: AssistantRef;
  select(route: Route): void;
  manage(): void;
};

const explain = (error: unknown) => error instanceof Error ? error.message : "Reconnect your computers and try again.";

export function MovePicker(props: Props) {
  const live = useRef(props);
  live.current = props;
  const [source, setSource] = useState<Locations>();
  const [selected, setSelected] = useState<HostEntry>();
  const [target, setTarget] = useState<Locations>();
  const [profile, setProfile] = useState("");
  const [problem, setProblem] = useState("");
  const [retry, setRetry] = useState(0);
  useEffect(() => {
    let active = true;
    const {expected} = live.current;
    void moveLocations(() => live.current).then(local => {
      if (!active) return;
      const pending = expected && local.pending.find(({route, targetId}) =>
        (expected.hostId === route.sourceHostId && expected.assistantId === route.sourceAssistantId)
        || (expected.hostId === route.destinationHostId && expected.assistantId === targetId));
      if (pending) live.current.select(pending.route);
      else setSource(local);
    }).catch(error => { if (active) setProblem(explain(error)); });
    return () => { active = false; };
  }, [retry]);

  useEffect(() => {
    if (!selected) return;
    let active = true;
    void moveLocations(() => live.current, selected).then(other => {
      if (!active) return;
      setTarget(other);
      setProfile(other.providers[0]?.id || "");
    }).catch(error => { if (active) setProblem(explain(error)); });
    return () => { active = false; };
  }, [selected]);

  const peers = props.hosts.filter(host => host.remote);
  const { expected } = props;
  const current = selected && peers.find(host => host.id === selected.id && host.hostEndpointId === selected.hostEndpointId
    && host.daemonHostId === selected.daemonHostId);
  const ready = current && !destinationProblem(props, current) && target?.hostId === current.daemonHostId;
  const reset = () => {
    setSelected(undefined); setTarget(undefined); setSource(undefined); setProfile(""); setProblem(""); setRetry(retry + 1);
  };
  return <section className="assistant-transfer">
    {!source && !problem && <p role="status">Checking this computer…</p>}
    {source && (!expected ? <>
      <h3>Resume a move</h3>
      {!source.pending.length && <p>No moves in progress. Open an agent’s settings and choose Agent location to start a move.</p>}
      {source.pending.map(({route, name, targetId}) => <button type="button" key={targetId} onClick={() => props.select(route)}>
        {name} · {peers.find(h => h.hostEndpointId === route.destinationEndpointId)?.name || "Reconnect the destination"}
      </button>)}
    </> : expected.hostId !== source.hostId ? <>
      <p>This agent belongs to another computer. Open its settings on the original computer to start or resume a move.</p>
    </> : <>
      <p>Currently on <strong>This computer</strong>. Your agent can work while this computer is awake. A VPS is optional.</p>
      {!peers.length && <p>Pair another Mac, PC or VPS with full access to move your agent there.</p>}
      {!!peers.length && <fieldset>
        <legend>Move to</legend>
        {peers.map(host => {
          const why = destinationProblem(props, host);
          return <label key={host.id} className="agent-location-option">
            <input type="radio" name="destination" disabled={!!why} checked={current?.id === host.id} onChange={() => {
              setTarget(undefined); setProfile(""); setProblem(""); setSelected(host);
            }} />
            <span>{host.name}<small>{why || "Paired · Full access"}</small></span>
          </label>;
        })}
      </fieldset>}
      {selected && !target && !problem && <p role="status">Checking providers on {selected.name}…</p>}
      {selected && !current && <p role="alert">The connection changed. Check your machines again.</p>}
      {target && current && (target.providers.length ? <label className="agent-move-provider">Provider on {current.name}
        <select value={profile} onChange={e => setProfile(e.target.value)}>
          {target.providers.map(item => <option key={item.id} value={item.id}>{item.name}</option>)}
        </select>
      </label> : <p role="status">Set up a text provider on {current.name}, then check again. Your agent stays here.</p>)}
      <div>
        <button type="button" onClick={props.manage}>Manage machines</button>
        {!!peers.length && <button type="button" className="agent-move-primary" disabled={!ready || !profile}
          onClick={() => {
            if (ready && target?.clientEndpointId && target.providers.some(item => item.id === profile)) props.select({
              sourceHostId: source.hostId, sourceEndpointId: source.endpointId, sourceAssistantId: expected.assistantId,
              destinationHostId: target.hostId, destinationEndpointId: target.endpointId,
              clientEndpointId: target.clientEndpointId, profileAssistantId: profile,
            });
          }}>Review move</button>}
      </div>
    </>)}
    {problem && <p role="alert">{problem}</p>}
    {(problem || source) && <button type="button" className="agent-move-check" onClick={reset}>Check again</button>}
  </section>;
}
