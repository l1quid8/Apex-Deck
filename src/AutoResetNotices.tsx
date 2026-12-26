import { useEffect, useState } from "react";
import { seenAutoResets, setAutoResets, useAutoResets } from "./autoResets.ts";
import type { Backend } from "./backend";

export interface AutoResetHost { id: string; name: string; backend: Backend }

const plain = (error: unknown) => String(error instanceof Error ? error.message : error).replace(/^Error: /, "");

function HostNotices({ host, named, card }: { host: AutoResetHost; named: boolean; card: string }) {
  const auto = useAutoResets(host.backend);
  const [problem, setProblem] = useState("");
  // Once the switch or the notices are different, a failed press on what was there before is over.
  const shown = auto && JSON.stringify([auto.enabled, auto.notice, auto.results.map((result) => result.id)]);
  useEffect(() => setProblem(""), [shown]);
  if (!auto) return null;
  const run = (work: Promise<void>) => { setProblem(""); work.catch((error) => setProblem(plain(error))); };
  const where = named ? <small className="auto-reset-host">{host.name}</small> : null;
  return <>
    {auto.results.map((result) => (
      <div key={result.id} className={`${card} auto-reset-notice`} role="status">
        <span>{where}{result.text}</span>
        <button type="button" onClick={() => run(seenAutoResets(host.backend, false, [result.id]))}>Got it</button>
      </div>
    ))}
    {auto.notice && (
      <div className={`${card} auto-reset-notice first`} role="status">
        <span>{where}<strong>Deck now uses banked resets before they expire</strong>
          If you haven't used one with {Math.round(auto.leadSeconds / 60)} minutes left, Deck uses it for you.</span>
        <button type="button" onClick={() => run(setAutoResets(host.backend, false))}>Turn off</button>
        <button type="button" onClick={() => run(seenAutoResets(host.backend, true, []))}>Got it</button>
      </div>
    )}
    {problem && (
      <div className={`${card} auto-reset-notice`} role="alert">
        <span>{where}Couldn't save that: {problem}</span>
        <button type="button" onClick={() => setProblem("")}>Got it</button>
      </div>
    )}
  </>;
}

/** The one-time notice that Deck uses expiring resets, and what came of each, for every machine given.
 *  Each stays until answered, and answering it anywhere clears it everywhere. */
export function AutoResetNotices({ hosts, card }: { hosts: AutoResetHost[]; card: string }) {
  return <>{hosts.map((host) => <HostNotices key={host.id} host={host} named={hosts.length > 1} card={card} />)}</>;
}
