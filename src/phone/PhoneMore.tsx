import { useRef } from "react";
import { CheckCircle, Command, Folder, Terminal } from "./icons";
import "./phone-more.css";

export type MoreItem = "agents" | "code" | "tasks" | "library";

/** More: everything that left the bottom bar (Alfred Dot v39 board 5).
 *  Each tile opens the same screen its old tab opened. */
export function PhoneMore({ covered, taskAttention, terminalNeedsAnswer, onOpen, onCodeHold }: {
  covered: boolean;
  taskAttention: boolean;
  terminalNeedsAnswer: boolean;
  onOpen: (item: MoreItem) => void;
  /** Holding Code opens the terminal switcher, as holding the old Code tab did. */
  onCodeHold: () => void;
}) {
  const holdTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const held = useRef(false);
  const clearHold = () => { if (holdTimer.current) clearTimeout(holdTimer.current); holdTimer.current = null; };
  const tiles = [
    { item: "agents", title: "Agents", detail: "Your agents and assistants", Icon: Command, tone: "mint", attention: false },
    { item: "code", title: "Code", detail: terminalNeedsAnswer ? "A terminal needs you" : "Terminals · hold to switch", Icon: Terminal, tone: "cyan", attention: terminalNeedsAnswer },
    { item: "tasks", title: "Tasks", detail: taskAttention ? "Needs you" : "To-dos and handoffs", Icon: CheckCircle, tone: "amber", attention: taskAttention },
    { item: "library", title: "Library", detail: "Files and images", Icon: Folder, tone: "plain", attention: false },
  ] as const;
  return (
    <main className="ph-content ph-more" inert={covered}>
      <p className="ph-more-intro">Everything that left the tab bar</p>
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
    </main>
  );
}
