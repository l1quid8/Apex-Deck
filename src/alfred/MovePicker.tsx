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
const here: HostEntry = {id: "local", name: "This computer", remote: false};

export function MovePicker(props: Props) {
  const live = useRef(props);
  live.current = props;
  const [recovery, setRecovery] = useState<NonNullable<Locations["recovery"]>[number]>();
  const [source, setSource] = useState<Locations>();
  const [local, setLocal] = useState<Locations>();
  const [pending, setPending] = useState<Locations["pending"]>();
  const [incomplete, setIncomplete] = useState(false);
  const [selected, setSelected] = useState<HostEntry>();
  const [target, setTarget] = useState<Locations>();
  const [profile, setProfile] = useState("");
  const [problem, setProblem] = useState("");
  const [retry, setRetry] = useState(0);
  useEffect(() => {
    let active = true;
    const current = () => live.current;
    const {expected} = current();
    async function load() {
      const desktop = await moveLocations(current);
      if (!active) return;
      setLocal(desktop);
      const peers = current().hosts.filter(h => h.remote && h.transport === "paired" && h.tier === "full");
      if (!expected) {
        const checked = await Promise.allSettled(peers.map(host => moveLocations(current, host)));
        if (!active) return;
        setIncomplete(checked.some(result => result.status === "rejected"));
        const moves = desktop.pending.concat(checked.flatMap(result => result.status === "fulfilled" ? result.value.pending : []));
        // A previous host stays frozen when the current owner moves onward.
        // Show the newest outgoing step for that agent, never an old return.
        setPending(moves.filter(move => !moves.some(next => next.route.sourceHostId === move.route.destinationHostId
          && next.route.sourceEndpointId === move.route.destinationEndpointId && next.route.sourceAssistantId === move.targetId)));
        return;
      }
      let owner = desktop;
      if (expected.hostId !== desktop.hostId) {
        const host = peers.find(h => h.daemonHostId === expected.hostId);
        const prior = desktop.pending.find(p => p.route.destinationHostId === expected.hostId && p.targetId === expected.assistantId);
        if (prior && (!host || destinationProblem(current(), host))) return current().select(prior.route);
        if (!host) throw new Error("Reconnect the agent’s current machine with full access.");
        owner = await moveLocations(current, host);
      }
      if (!active) return;
      const outgoing = owner.pending.find(p => p.route.sourceAssistantId === expected.assistantId);
      if (outgoing) return current().select(outgoing.route);
      if (owner !== desktop && !owner.movable?.includes(expected.assistantId)) {
        const grant = owner.recovery?.find(item => item.assistantId === expected.assistantId
          && item.hostId === owner.hostId && item.endpointId === owner.endpointId
          && item.clientEndpointId === owner.clientEndpointId);
        if (grant) return setRecovery(grant);
        throw new Error("Use the desktop that created or moved this agent, or open Deck on its current machine.");
      }
      setSource(owner);
    }
    void load().catch(error => { if (active) setProblem(explain(error)); });
    return () => { active = false; };
  }, [retry]);

  const {expected} = props;
  const remoteSource = source?.clientEndpointId != null;
  const sourceEntry = remoteSource ? props.hosts.find(h => h.remote && h.daemonHostId === source?.hostId
    && h.hostEndpointId === source.endpointId) : here;
  const peers = [here, ...props.hosts.filter(host => host.remote)].filter(host => host.id !== sourceEntry?.id);
  const arrival = source?.arrivals?.find(move => move.targetId === expected?.assistantId)?.route;
  const previous = (host: HostEntry) => arrival && arrival.sourceHostId === (host.remote ? host.daemonHostId : local?.hostId)
    && arrival.sourceEndpointId === (host.remote ? host.hostEndpointId : local?.endpointId) ? arrival : undefined;
  const current = selected && peers.find(host => host.id === selected.id && host.hostEndpointId === selected.hostEndpointId
    && host.daemonHostId === selected.daemonHostId);
  const returning = current && previous(current);
  useEffect(() => {
    if (!selected || returning) return;
    let active = true;
    void moveLocations(() => live.current, selected.remote ? selected : undefined).then(other => {
      if (!active) return;
      if (source?.clientEndpointId && other.clientEndpointId && source.clientEndpointId !== other.clientEndpointId)
        throw new Error("These machines are paired to different desktops. Check your connections.");
      setTarget(other);
      setProfile(other.providers[0]?.id || "");
    }).catch(error => { if (active) setProblem(explain(error)); });
    return () => { active = false; };
  }, [selected, returning, source]);

  const available = (host: HostEntry) => !host.remote || !destinationProblem(props, host);
  const ready = sourceEntry && available(sourceEntry) && current && available(current)
    && (returning || (target?.hostId === (current.remote ? current.daemonHostId : local?.hostId)
        && target?.providers.some(item => item.id === profile)));
  const reset = () => {
    setRecovery(undefined); setSelected(undefined); setTarget(undefined); setSource(undefined); setLocal(undefined);
    setPending(undefined); setIncomplete(false); setProfile(""); setProblem(""); setRetry(retry + 1);
  };
  const name = (id: string, endpoint: string) => local?.hostId === id && local.endpointId === endpoint
    ? here.name : props.hosts.find(h => h.hostEndpointId === endpoint && h.daemonHostId === id)?.name || "Disconnected machine";
  return <section className="assistant-transfer">
    {!source && !pending && !problem && !recovery && <p role="status">Checking agent locations…</p>}
    {recovery && <>
      <h3>Authorize this desktop</h3>
      <p>{name(recovery.hostId, recovery.endpointId)} has no desktop recorded for this agent. Its administrator can authorize this computer to move the agent.</p>
      <details className="agent-move-summary">
        <summary>VPS administrator instructions</summary>
        <p>Verify the agent and both public device IDs independently. Save the details below as a root-owned file at <code>/etc/apex-deck/agent-owner.json</code> and restart the Deck daemon. Only root may edit the file and its parent folders.</p>
        <pre>{JSON.stringify(recovery, null, 2)}</pre>
        <p>Choose Check again, then remove the file after authorization. This grants ongoing access to move this agent while paired.</p>
      </details>
    </>}
    {pending && <>
      <h3>Resume a move</h3>
      {!pending.length && <p>No moves found on connected machines. Open an agent’s settings and choose Agent location to start a move.</p>}
      {incomplete && <p>Reconnect offline machines to check for other moves.</p>}
      {pending.map(({route, name: agent, targetId}) => <button type="button" key={targetId} onClick={() => props.select(route)}>
        {agent} · {name(route.sourceHostId, route.sourceEndpointId)} → {name(route.destinationHostId, route.destinationEndpointId)}
      </button>)}
    </>}
    {source && expected && <>
      <p>Currently on <strong>{sourceEntry?.name || "Disconnected machine"}</strong>. {!remoteSource && "Your agent can work while this computer is awake. A VPS is optional."}</p>
      {!peers.length && <p>Pair another Mac, PC or VPS with full access to move your agent there.</p>}
      {!!peers.length && <fieldset>
        <legend>Move to</legend>
        {peers.map(host => {
          const why = host.remote ? destinationProblem(props, host) : undefined;
          return <label key={host.id} className="agent-location-option">
            <input type="radio" name="destination" disabled={!!why} checked={current?.id === host.id} onChange={() => {
              setTarget(undefined); setProfile(""); setProblem(""); setSelected(host);
            }} />
            <span>{host.name}<small>{why || (previous(host) ? "Return to previous location" : host.remote ? "Paired · Full access" : "Local")}</small></span>
          </label>;
        })}
      </fieldset>}
      {selected && !target && !problem && !returning && <p role="status">Checking providers on {selected.name}…</p>}
      {(!sourceEntry || (selected && !current)) && <p role="alert">The connection changed. Check your machines again.</p>}
      {target && current && (target.providers.length ? <label className="agent-move-provider">Provider on {current.name}
        <select value={profile} onChange={e => setProfile(e.target.value)}>
          {target.providers.map(item => <option key={item.id} value={item.id}>{item.name}</option>)}
        </select>
      </label> : <p role="status">Set up a text provider on {current.name}, then check again. Your agent stays on {sourceEntry?.name}.</p>)}
      {!!peers.length && <button type="button" className="agent-move-primary" disabled={!ready}
        onClick={() => {
          if (!ready) return;
          if (returning) return props.select(returning);
          const clientEndpointId = source.clientEndpointId ?? target?.clientEndpointId;
          if (target && clientEndpointId) props.select({
            sourceHostId: source.hostId, sourceEndpointId: source.endpointId, sourceAssistantId: expected.assistantId,
            destinationHostId: target.hostId, destinationEndpointId: target.endpointId, clientEndpointId, profileAssistantId: profile,
            ...(remoteSource ? {controller: target.clientEndpointId ? "paired" : "destination"} : {}),
          });
        }}>{returning ? "Review return" : "Review move"}</button>}
    </>}
    {problem && <p role="alert">{problem}</p>}
    <div>
      <button type="button" onClick={props.manage}>Manage machines</button>
      {(problem || source || pending || recovery) && <button type="button" className="agent-move-check" onClick={reset}>Check again</button>}
    </div>
  </section>;
}
