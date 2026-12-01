import { useEffect, useRef, useState } from "react";
import type { MergedHit } from "../globalSearch";
import type { PhoneHost } from "../phoneBackend";
import { CheckCircle, Command, Folder, Terminal } from "./icons";
import { PhoneThreadSearch } from "./PhoneThreadSearch";
import { readClosed } from "./phoneTerminals";
import "./phone-more.css";

export type MoreItem = "agents" | "code" | "tasks" | "library";

/** More: everything that left the bottom bar (Alfred Dot v39 board 5).
 *  Each tile opens the same screen its old tab opened. */
export function PhoneMore({ covered, taskAttention, terminalNeedsAnswer, hosts, agentCount, taskCount, voiceBusy, onOpen, onCodeHold, onOpenSearchHit }: {
  covered: boolean;
  taskAttention: boolean;
  terminalNeedsAnswer: boolean;
  hosts: PhoneHost[];
  agentCount?: number;
  taskCount: number;
  voiceBusy?: boolean;
  onOpenSearchHit: (hit: MergedHit) => void;
  onOpen: (item: MoreItem) => void;
  /** Holding Code opens the terminal switcher, as holding the old Code tab did. */
  onCodeHold: () => void;
}) {
  const holdTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const held = useRef(false);
  const clearHold = () => { if (holdTimer.current) clearTimeout(holdTimer.current); holdTimer.current = null; };
  const connectedKey = JSON.stringify(hosts.flatMap(host => {
    const identity = host.connection.get().status;
    return identity.kind === "connected" ? [[host.machine.id, identity.hostId]] : [];
  }));
  const [terminalList, setTerminalList] = useState<{ owners: string; count: number } | null>(null);
  useEffect(() => {
    let active = true;
    const online = hosts.filter(host => host.connection.get().status.kind === "connected");
    if (online.length) {
      void Promise.all(online.map(async host => {
        const hidden = readClosed(host.machine.id);
        const terminals = await host.backend.ptyList();
        return terminals.filter(item => item.state === "running" && !hidden.has(item.id)).length;
      })).then(counts => {
        if (active) setTerminalList({ owners: connectedKey, count: counts.reduce((a, b) => a + b, 0) });
      }).catch(() => { if (active) setTerminalList(null); });
    }
    return () => { active = false; };
  }, [hosts, connectedKey]);
  const count = terminalList?.owners === connectedKey ? terminalList.count : undefined;
  const codeDetail = terminalNeedsAnswer ? "A terminal needs you" : count === undefined ? "Tap to open · hold to switch"
    : `${count} open ${count === 1 ? "terminal" : "terminals"}`;
  const tiles = [
    { item: "agents", title: "Agents", detail: agentCount === undefined ? "Agents and assistants" : `${agentCount} ${agentCount === 1 ? "agent" : "agents"}`, Icon: Command, tone: "mint", attention: false },
    { item: "code", title: "Code", detail: codeDetail, Icon: Terminal, tone: "cyan", attention: terminalNeedsAnswer },
    { item: "tasks", title: "Tasks", detail: taskCount ? `${taskCount} ${taskCount === 1 ? "needs" : "need"} you` : "Nothing needs you", Icon: CheckCircle, tone: "amber", attention: taskAttention },
    { item: "library", title: "Library", detail: "Files and images", Icon: Folder, tone: "plain", attention: false },
  ] as const;
  return (
    <main className="ph-content ph-more" inert={covered}>
      <PhoneThreadSearch hosts={hosts} onOpen={onOpenSearchHit} covered={covered} voiceBusy={voiceBusy}>
        <div className="ph-more-grid">
          {tiles.map(({ item, title, detail, Icon, tone, attention }) => (
            <button key={item} type="button" className={`ph-more-tile ph-more-${tone}`}
              aria-label={item === "code" ? `Code. ${detail}. Hold to switch terminals.` : `${title}. ${detail}`}
              onPointerDown={item === "code" ? () => { held.current = false; clearHold(); holdTimer.current = setTimeout(() => { held.current = true; onCodeHold(); }, 500); } : undefined}
              onPointerUp={item === "code" ? clearHold : undefined}
              onPointerLeave={item === "code" ? clearHold : undefined}
              onClick={() => { if (item === "code" && held.current) { held.current = false; return; } onOpen(item); }}>
              <span className="ph-more-words"><strong>{title}</strong><small className={attention ? "ph-more-needs" : undefined}>{detail}</small></span>
              <Icon size={26} />
              {attention && <i className="ph-tabs-amber-dot ph-more-dot" aria-hidden="true" />}
            </button>
          ))}
        </div>
      </PhoneThreadSearch>
    </main>
  );
}
