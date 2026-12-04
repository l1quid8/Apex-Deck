import { Plus } from './phone/icons';
import type { ReactNode } from "react";
import type { ToolServer } from "./types";
import { forwardRef, useEffect, useImperativeHandle, useRef, useState } from "react";
import { availableMenuItems, boxKeyGoesToMenu, clickCloses, menuItems, type MenuItem, type MenuPerson, type Trigger } from "./composerMenu";

export type ComposerMenuHandle = { key: (event: React.KeyboardEvent) => boolean };
export const ComposerMenu = forwardRef<ComposerMenuHandle, {
  participants: readonly MenuPerson[];
  servers: (ToolServer & {agent: string})[];
  serverStatus?: string;
  serverMeta?: string | null;
  refreshingServers?: boolean;
  onRefreshServers?: () => void;
  threadItems?: Extract<MenuItem, { kind: "thread" }>[];
  threadNotice?: ReactNode;
  /** Commands the running mods registered. */
  mods?: { mod: string; name: string; description: string }[];
  trigger: Trigger | null;
  choose: (item: MenuItem, trigger: Trigger | null) => void;
  /** The thread's Plan switch, so the menu offers Plan or Stop planning. */
  planOn?: boolean;
  /** Hide attachment choices when this destination has no verified file route. */
  talkOnly?: boolean;
  canAttach?: boolean;
  canAttachFolder?: boolean;
  canUseTools?: boolean;
  includeAll?: boolean;
  allMentionDetail?: string;
  folderUnavailableReason?: string;
  filesUnavailableReason?: string;
  /** Command key to reason when this surface cannot run it. */
  disabledCommands?: Record<string, string>;
  disabled?: boolean;
  phone?: boolean;
}>(({ participants, servers, serverStatus, serverMeta, refreshingServers = false, onRefreshServers, threadItems, threadNotice, mods = [], trigger, choose, planOn = false, talkOnly = false, canAttach = true, canAttachFolder = true, canUseTools = true, includeAll = true, allMentionDetail, folderUnavailableReason, filesUnavailableReason, disabledCommands = {}, disabled = false, phone = false }, ref) => {
  const [open, setOpen] = useState(false);
  const [dismissed, setDismissed] = useState<string | null>(null);
  const [query, setQuery] = useState("");
  const [selected, setSelected] = useState(0);
  const root = useRef<HTMLDivElement>(null);
  const search = useRef<HTMLInputElement>(null);
  const signature = trigger ? `${trigger.kind}:${trigger.start}:${trigger.end}:${trigger.query}` : null;
  const typing = !!trigger && (trigger.kind !== "thread" || !!threadItems) && signature !== dismissed && !open;
  const visible = open || typing;
  useEffect(() => { if (disabled) setOpen(false); }, [disabled]);
  const entries = availableMenuItems(!open && trigger?.kind === "thread" ? threadItems ?? [] : menuItems(open ? null : trigger, participants, servers, mods, planOn, includeAll, allMentionDetail), { talkOnly, attach: canAttach || !!filesUnavailableReason, folder: canAttachFolder || !!folderUnavailableReason, tools: canUseTools })
    .filter(item => !open || `${item.label} ${item.detail}`.toLowerCase().includes(query.toLowerCase()));
  const close = () => { setOpen(false); setDismissed(signature); };
  const pick = (item: MenuItem) => {
    if (disabled || (item.kind === 'thread' && item.disabledReason) || (item.kind === 'command' && disabledCommands[item.key])) return;
    close(); choose(item, open ? null : trigger);
  };
  useEffect(() => { setSelected(0); }, [signature, query]);
  useEffect(() => {
    if (open) search.current?.focus();
    if (!visible) return;
    const dismiss = (event: PointerEvent) => {
      if (clickCloses(open, Boolean(root.current?.contains(event.target as Node)), event.target instanceof HTMLTextAreaElement)) close();
    };
    document.addEventListener("pointerdown", dismiss);
    return () => document.removeEventListener("pointerdown", dismiss);
  }, [visible, open, signature]);
  const key = (event: React.KeyboardEvent) => {
    if (!visible || event.nativeEvent.isComposing) return false;
    if (event.key === "Escape") { event.preventDefault(); close(); return true; }
    if (event.key === "ArrowDown" || event.key === "ArrowUp") {
      event.preventDefault(); setSelected(i => entries.length ? (i + (event.key === "ArrowDown" ? 1 : -1) + entries.length) % entries.length : 0); return true;
    }
    if ((event.key === "Enter" || event.key === "Tab") && !event.shiftKey && entries.length) {
      event.preventDefault(); pick(entries[Math.min(selected, entries.length - 1)]); return true;
    }
    return false;
  };
  /** Keys from the message box. Typing there closes a menu opened with "+",
   *  and the key does what it would anyway: Enter sends. */
  const boxKey = (event: React.KeyboardEvent) => {
    if (disabled) return false;
    if (boxKeyGoesToMenu(open)) return key(event);
    if (!visible) return false;
    close();
    if (event.key === "Escape") { event.preventDefault(); return true; }
    return false;
  };
  useImperativeHandle(ref, () => ({ key: boxKey }));
  return <div className="composer-tools" ref={root}>
    <button type="button" className={`icon composer-plus${phone ? " ph-add" : ""}`} disabled={disabled} aria-label="Files, tools, commands and mentions" aria-expanded={visible} aria-haspopup={phone ? undefined : "dialog"}
      onClick={() => { if (visible) close(); else { setOpen(true); setQuery(""); setSelected(0); } }}>{phone ? <Plus size={22}/> : "+"}</button>
    {visible && <div className="composer-menu" role="dialog" aria-label="Commands and mentions" onKeyDown={key}>
      {open && <input ref={search} disabled={disabled} aria-label="Find command or participant" placeholder="Find a tool, command or @name…" value={query} onChange={e => setQuery(e.target.value)} />}
      <div role="listbox" aria-label={trigger?.kind === "thread" ? "Threads" : "Available commands and mentions"}>
        {!open && trigger?.kind === "thread" && threadNotice}
        {entries.map((item, index) => {
          const disabledReason = item.kind === 'thread' ? item.disabledReason : item.kind === 'command' ? disabledCommands[item.key]
            : item.kind === 'attach' && !canAttach ? filesUnavailableReason
              : item.kind === 'attach-folder' && !canAttachFolder ? folderUnavailableReason : undefined;
          return <button type="button" role="option" aria-selected={index === selected} aria-disabled={!!disabledReason || disabled} disabled={!!disabledReason || disabled} key={item.kind === "thread" ? item.paneId : item.kind === "server" ? `${item.agent}:${item.label}` : item.label}
          onPointerDown={e => e.preventDefault()} onPointerMove={() => setSelected(index)} onClick={() => pick(item)}>
          <span>{item.label}</span><small>{disabledReason ?? item.detail}</small>
        </button>;
        })}
        {!entries.length && <div className="muted">{trigger?.kind === "server" ? serverStatus || "No tools found." : "No matches"}</div>}
      </div>
      {trigger?.kind === "server" && (serverMeta || onRefreshServers) && <div className="composer-menu-foot">
        <span className="muted">{serverMeta ?? ""}</span>
        {onRefreshServers && <button type="button" className="composer-menu-refresh" disabled={refreshingServers} onPointerDown={e => e.preventDefault()} onClick={() => onRefreshServers()}>{refreshingServers ? "Refreshing…" : "Refresh tools"}</button>}
      </div>}
    </div>}
  </div>;
});
