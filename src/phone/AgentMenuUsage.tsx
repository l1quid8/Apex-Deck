import { useEffect, useState, type ReactNode } from "react";
import { percent } from "../battery.ts";
import { clockCountdown, exactDeadline } from "../resetCredits.ts";
import type { MeterRow } from "../phoneRules.ts";
import { compactAgentMeters } from "./agentMenu.ts";

function resetTime(deadline: number, now: Date): string {
  const at = new Date(deadline * 1000);
  const time = at.toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });
  return at.toDateString() === now.toDateString() ? time : `${at.toLocaleDateString([], { month: "short", day: "numeric" })}, ${time}`;
}

/** Render only the usage windows actually supplied by this account. The reset
 * summary is a sibling grid cell, not a second card; its expanded details span
 * both columns. Every countdown uses actual deadlines rather than invented data. */
export function AgentMenuUsage({ name, meters, shared, tokens, resets }: {
  name: string; meters: MeterRow[]; shared: string; tokens: string; resets: ReactNode;
}) {
  const [now, setNow] = useState(() => Date.now() / 1000);
  useEffect(() => {
    const tick = setInterval(() => setNow(Date.now() / 1000), 1000);
    return () => clearInterval(tick);
  }, []);
  const live = compactAgentMeters(meters, now);
  return <section className="ph-agent-usage" role="group" aria-label={`What ${name} has left`}>
    <div className="ph-agent-meters">
      {live.map(row => <div key={row.key} className={`ph-agent-meter${row.low ? " low" : ""}`}>
        <div className="ph-agent-meter-line">
          <span>{row.compactLabel ?? row.label} <b>{row.value}</b></span>
          {row.resetsAt != null
            ? <time title={exactDeadline(row.resetsAt)} dateTime={new Date(row.resetsAt * 1000).toISOString()}>{resetTime(row.resetsAt, new Date(now * 1000))} · {clockCountdown(row.resetsAt, now)}</time>
            : row.detail && row.detail !== row.value && <small>{row.detail}</small>}
        </div>
        {row.left != null && <span className="ph-meter-track" aria-hidden="true"><i style={{ width: `${percent(row.left)}%` }} /></span>}
      </div>)}
      {shared && <p className="ph-agent-usage-note">{shared}</p>}
      {tokens && <p className="ph-agent-usage-note">{tokens}</p>}
    </div>
    {resets}
  </section>;
}
