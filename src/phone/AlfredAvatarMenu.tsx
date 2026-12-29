import { useEffect, useId, useRef, useState, type ReactNode } from 'react';
import { useBackLayer } from '../backLayers.ts';
import { PersonalBrowser } from '../PersonalBrowser';
import type { PersonalLane } from '../personalAssistant';
import type { AlfredComputerStatus, AlfredMenuComputer } from './alfredComputers.ts';
import { Check, ChevronRight, Files, Laptop, Settings } from './icons';
import './alfred-avatar-menu.css';

export type { AlfredComputerStatus, AlfredMenuComputer };

export type AlfredAvatarActions = {
  computers: AlfredMenuComputer[];
  homeRouteId?: string;
  showHostName?: boolean;
  modern?: boolean;
  startsOnAlfred: boolean;
  onToggleStartScreen: () => void;
  onEdit?: () => void;
  onPhoneActions?: () => void;
};

type Props = AlfredAvatarActions & {
  name: string;
  avatar: ReactNode;
  paused: boolean;
  onTogglePause?: () => void;
  onOpenBrowser: () => void;
  onOpenMemory: () => void;
};

const reachability: Record<AlfredComputerStatus, string> = {
  online: 'Online',
  connecting: 'Connecting',
  offline: 'Offline',
  linked: 'Linked',
};

export function AlfredAvatarMenu({ name, avatar, computers, homeRouteId, showHostName, modern, startsOnAlfred, paused,
  onToggleStartScreen, onEdit, onPhoneActions, onTogglePause, onOpenBrowser, onOpenMemory }: Props) {
  const [open, setOpen] = useState(false);
  const [computersOpen, setComputersOpen] = useState(false);
  const identity = useRef<HTMLDivElement>(null);
  const trigger = useRef<HTMLButtonElement>(null);
  const menuId = useId();
  const computersId = useId();
  const home = computers.find(computer => computer.isHost) ?? (homeRouteId ? computers.find(computer => computer.id === homeRouteId) : undefined);
  const homeLabel = (showHostName ?? computers.length > 1) ? home?.name : undefined;
  const homeLabelId = useId();
  const orderedComputers = home ? [home, ...computers.filter(computer => computer !== home)] : computers;

  const close = () => {
    setOpen(false);
    setComputersOpen(false);
  };
  useBackLayer(close, open);
  const choose = (action: () => void) => {
    close();
    trigger.current?.focus({ preventScroll: true });
    action();
  };

  useEffect(() => {
    if (!open) return;
    const dismissOutside = (event: PointerEvent) => {
      if (!identity.current?.contains(event.target as Node)) close();
    };
    document.addEventListener('pointerdown', dismissOutside, true);
    return () => document.removeEventListener('pointerdown', dismissOutside, true);
  }, [open]);

  return <div ref={identity} className="alfred-dot-identity alfred-avatar-identity"
    onBlur={event => { if (event.relatedTarget && !event.currentTarget.contains(event.relatedTarget)) close(); }}
    onKeyDown={event => {
      if (open && event.key === 'Escape') {
        event.preventDefault();
        event.stopPropagation();
        close();
        trigger.current?.focus({ preventScroll: true });
      }
    }}>
    <button ref={trigger} type="button" className="alfred-avatar-trigger" aria-label={`${name} options`}
      aria-describedby={homeLabel ? homeLabelId : undefined}
      aria-expanded={open} aria-controls={menuId} onClick={() => {
        if (open) close();
        else setOpen(true);
      }}>
      {avatar && <span className="alfred-dot-avatar">{avatar}</span>}
      <span className="alfred-dot-name">
        <span className="alfred-dot-assistant">{name}</span>
        {homeLabel && <span id={homeLabelId} className="alfred-dot-host" dir="rtl"><bdi>{homeLabel}</bdi></span>}
      </span>
    </button>
    <div className="alfred-avatar-menu" id={menuId} hidden={!open} role="group" aria-label={`${name} actions`}>
      <button type="button" onClick={() => choose(onOpenBrowser)}>
        <MenuIcon><rect x="3" y="4" width="18" height="12" rx="2.5"/><path d="M9 20h6m-3-4v4"/></MenuIcon>
        <span>{name}'s browser</span>
      </button>
      <hr/>
      <button type="button" aria-expanded={computersOpen} aria-controls={computersId} onClick={() => setComputersOpen(current => !current)}>
        <Laptop size={22}/><span>Computers</span><ChevronRight size={16}/>
      </button>
      <div id={computersId} className="alfred-avatar-computers" hidden={!computersOpen}>
        {orderedComputers.length ? <ul>{orderedComputers.map(computer => <li key={computer.id} className="alfred-avatar-computer">
          <div className="alfred-avatar-computer-head">
            <span className="alfred-avatar-computer-name">{computer.name}</span>
            {computer === home && <span className="alfred-avatar-computer-host">Host</span>}
          </div>
          <small className="alfred-avatar-computer-status" data-reachability={computer.status}>{reachability[computer.status]}</small>
        </li>)}</ul> : <small className="alfred-avatar-computers-empty">No computers</small>}
      </div>
      <button type="button" disabled={!onEdit} onClick={() => onEdit && choose(onEdit)}>
        {modern ? <><Settings size={22}/><span>Settings</span></> : <><MenuIcon><path d="m4 20 4-1L19 8l-3-3L5 16z"/></MenuIcon><span>Edit {name}</span></>}
      </button>
      {onPhoneActions && <button type="button" onClick={() => choose(onPhoneActions)}>
        <MenuIcon><rect x="3" y="5" width="18" height="16" rx="3"/><path d="M7 3v4m10-4v4M3 10h18m-9 3v5m-2.5-2.5h5"/></MenuIcon>
        <span>iPhone actions</span>
      </button>}
      <button type="button" onClick={() => choose(onOpenMemory)}>
        <Files size={22}/><span>{name}'s memory</span>
      </button>
      <button type="button" onClick={() => choose(onToggleStartScreen)}>
        <MenuIcon><path d="m4 11 8-7 8 7v9h-5v-6H9v6H4z"/></MenuIcon>
        <span>{startsOnAlfred ? 'Remove as start screen' : 'Set as start screen'}</span>
        {startsOnAlfred && <Check size={16}/>}
      </button>
      <hr/>
      <button type="button" disabled={!onTogglePause} onClick={() => onTogglePause && choose(onTogglePause)}>
        <MenuIcon>{paused ? <path d="m8 5 12 7-12 7z" fill="currentColor"/> : <><rect x="6" y="5" width="4" height="14" rx="1" fill="currentColor"/><rect x="14" y="5" width="4" height="14" rx="1" fill="currentColor"/></>}</MenuIcon>
        <span>{paused ? 'Resume' : 'Pause'}</span>
      </button>
    </div>
  </div>;
}

function MenuIcon({ children }: { children: ReactNode }) {
  return <svg width="22" height="22" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">{children}</svg>;
}

export function AlfredBrowserDialog({ lane, onClose }: { lane: PersonalLane; onClose: () => void }) {
  const dialog = useRef<HTMLDialogElement>(null);
  useBackLayer(onClose);
  useEffect(() => {
    const element = dialog.current;
    element?.showModal();
    return () => { element?.close(); };
  }, []);
  return <dialog ref={dialog} className="alfred-browser-dialog" aria-label={`${lane.name}'s browser`}
    onKeyDown={event => { if (event.key === 'Escape') event.stopPropagation(); }}
    onCancel={event => { event.preventDefault(); onClose(); }}>
    <PersonalBrowser lane={lane} onClose={onClose} />
  </dialog>;
}
