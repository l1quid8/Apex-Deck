import { Plus } from './phone/icons';
import type { ReactNode } from "react";
import type { ToolServer } from "./types";
import { forwardRef, useEffect, useImperativeHandle, useLayoutEffect, useRef, useState } from "react";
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
  const menu = useRef<HTMLDivElement>(null);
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
    if (open && !phone) search.current?.focus();
    if (!visible) return;
    const dismiss = (event: PointerEvent) => {
      if (clickCloses(open, Boolean(root.current?.contains(event.target as Node)), event.target instanceof HTMLTextAreaElement)) close();
    };
    document.addEventListener("pointerdown", dismiss);
    return () => document.removeEventListener("pointerdown", dismiss);
  }, [visible, open, phone, signature]);
  useLayoutEffect(() => {
    const el = menu.current;
    if (!phone || !visible || !el) return;
    const gap = 8;
    const margin = 8;
    const surface = el.closest<HTMLElement>(".apex-agent-all") ?? el.closest<HTMLElement>(".phone-frame");
    const anchor = el.offsetParent instanceof HTMLElement ? el.offsetParent : null;
    const headerSelectors = [".alfred-dot-header", ".alfred-dot-call-banner-slot", ".apex-agent-head"];
    const fit = () => {
      const currentAnchor = el.offsetParent instanceof HTMLElement ? el.offsetParent : anchor;
      if (!currentAnchor) return;
      const anchorRect = currentAnchor.getBoundingClientRect();
      if (anchorRect.height <= 0) return;
      const surfaceRect = surface?.getBoundingClientRect();
      if (surfaceRect && surfaceRect.height <= 0) return;
      const surfaceTop = surfaceRect ? Math.max(0, surfaceRect.top) : 0;
      const surfaceBottom = surfaceRect ? Math.min(window.innerHeight, surfaceRect.bottom) : window.innerHeight;
      let obstacleBottom = surfaceTop;
      let safeTop = margin;
      if (surface) {
        for (const selector of headerSelectors) {
          const node = surface.querySelector<HTMLElement>(selector);
          if (!node) continue;
          const rect = node.getBoundingClientRect();
          if (rect.height <= 0) continue;
          if (rect.bottom > obstacleBottom) obstacleBottom = rect.bottom;
          if (selector !== ".alfred-dot-call-banner-slot") {
            const padTop = Number.parseFloat(getComputedStyle(node).paddingTop);
            if (Number.isFinite(padTop) && padTop > safeTop) safeTop = padTop;
          }
        }
      }
      const topBound = surfaceTop + safeTop;
      const bottomBound = Math.max(topBound, surfaceBottom - margin);
      const belowHeader = Math.floor(anchorRect.top - gap - obstacleBottom - margin);
      const aboveComposer = Math.floor(anchorRect.top - gap - topBound);
      const menuStyle = getComputedStyle(el);
      const chrome =
        (Number.parseFloat(menuStyle.paddingTop) || 0) +
        (Number.parseFloat(menuStyle.paddingBottom) || 0) +
        (Number.parseFloat(menuStyle.borderTopWidth) || 0) +
        (Number.parseFloat(menuStyle.borderBottomWidth) || 0);
      const searchHeight = search.current
        ? search.current.getBoundingClientRect().height + (Number.parseFloat(getComputedStyle(search.current).marginBottom) || 0)
        : 0;
      const foot = el.querySelector<HTMLElement>(".composer-menu-foot");
      const footHeight = foot
        ? foot.getBoundingClientRect().height + (Number.parseFloat(getComputedStyle(foot).marginTop) || 0)
        : 0;
      const rowHeight = el.querySelector<HTMLElement>('[role="option"], [role="listbox"] > .muted')?.getBoundingClientRect().height || 36;
      const minUsable = Math.ceil(chrome + searchHeight + footHeight + rowHeight);
      const minBelowHeader = Math.max(open ? 120 : 88, minUsable);
      if (belowHeader >= minBelowHeader) {
        el.style.bottom = "";
        el.style.maxHeight = `${Math.min(360, belowHeader)}px`;
        return;
      }
      if (aboveComposer >= minUsable) {
        el.style.bottom = "";
        el.style.maxHeight = `${Math.min(360, aboveComposer)}px`;
        return;
      }
      // When a multiline draft + keyboard leaves too little room above the composer,
      // anchor inside the visible surface (first above the "+" button, then to the surface bottom).
      const borderBottom = Number.parseFloat(getComputedStyle(currentAnchor).borderBottomWidth) || 0;
      const anchorPaddingBottom = anchorRect.bottom - borderBottom;
      const plusRect = root.current?.getBoundingClientRect();
      const plusBottom = plusRect && plusRect.height > 0 ? Math.min(plusRect.top - gap, bottomBound) : topBound;
      const abovePlus = Math.floor(plusBottom - topBound);
      const surfaceAvailable = Math.floor(bottomBound - topBound);
      const menuBottom = abovePlus >= minUsable || abovePlus >= surfaceAvailable ? plusBottom : bottomBound;
      const available = Math.max(0, Math.min(360, Math.floor(menuBottom - topBound)));
      el.style.bottom = `${Math.round(anchorPaddingBottom - menuBottom)}px`;
      el.style.maxHeight = `${available}px`;
    };
    fit();
    const ro = typeof ResizeObserver !== "undefined" ? new ResizeObserver(fit) : null;
    if (ro) {
      if (surface) ro.observe(surface);
      if (anchor) ro.observe(anchor);
      if (root.current) ro.observe(root.current);
      if (surface) {
        for (const selector of headerSelectors) {
          const node = surface.querySelector<HTMLElement>(selector);
          if (node) ro.observe(node);
        }
      }
    }
    window.addEventListener("resize", fit);
    window.visualViewport?.addEventListener("resize", fit);
    window.visualViewport?.addEventListener("scroll", fit);
    return () => {
      ro?.disconnect();
      window.removeEventListener("resize", fit);
      window.visualViewport?.removeEventListener("resize", fit);
      window.visualViewport?.removeEventListener("scroll", fit);
      el.style.maxHeight = "";
      el.style.bottom = "";
    };
  }, [phone, visible, open, trigger?.kind === "server" && Boolean(serverMeta || onRefreshServers), entries.length > 0]);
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
      onClick={(event) => {
        if (visible) close();
        else {
          if (phone && document.activeElement instanceof HTMLElement && document.activeElement !== event.currentTarget) document.activeElement.blur();
          setOpen(true); setQuery(""); setSelected(0);
        }
      }}>{phone ? <Plus size={22}/> : "+"}</button>
    {visible && <div ref={menu} className="composer-menu" role="dialog" aria-label="Commands and mentions" onKeyDown={key}>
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
