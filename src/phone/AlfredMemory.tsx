import { useEffect, useRef } from 'react';
import { useBackLayer } from '../backLayers.ts';
import { PersonalPanels, PHONE_SECTION_TITLE, type PanelName } from '../PersonalPanels';
import type { PersonalLane } from '../personalAssistant';
import './alfred-memory.css';

export function AlfredMemory({ lane, onClose }: { lane: PersonalLane; onClose: () => void }) {
  const dialog = useRef<HTMLDialogElement>(null);
  useBackLayer(onClose);
  useEffect(() => {
    const element = dialog.current;
    element?.showModal();
    return () => element?.close();
  }, []);

  return <dialog ref={dialog} className="alfred-memory" aria-label={`${lane.name}’s memory`}
    onCancel={event => { event.preventDefault(); onClose(); }}
    onKeyDown={event => { if (event.key === 'Escape') event.stopPropagation(); }}>
    <PersonalPanels lane={lane} initial="memory" phoneMemory onClose={onClose} />
  </dialog>;
}

/** Any other assistant section as a phone screen. The phone never shows the desktop panel's tab strip or its Close button. */
export function AlfredPanelScreen({ lane, section, onClose, onOpenBrowser }: { lane: PersonalLane; section: Exclude<PanelName, 'memory'>; onClose: () => void; onOpenBrowser?: () => void }) {
  const dialog = useRef<HTMLDialogElement>(null);
  useBackLayer(onClose);
  useEffect(() => {
    const element = dialog.current;
    element?.showModal();
    return () => element?.close();
  }, []);

  return <dialog ref={dialog} className="alfred-memory alfred-panel-screen" data-section={section} aria-label={PHONE_SECTION_TITLE[section]}
    onCancel={event => { event.preventDefault(); onClose(); }}
    onKeyDown={event => { if (event.key === 'Escape') event.stopPropagation(); }}>
    <PersonalPanels key={section} lane={lane} phoneSection={section} onClose={onClose} onOpenBrowser={onOpenBrowser} />
  </dialog>;
}
