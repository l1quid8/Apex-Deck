import { useEffect, useRef } from 'react';
import { PersonalPanels } from '../PersonalPanels';
import type { PersonalLane } from '../personalAssistant';
import './alfred-memory.css';

export function AlfredMemory({ lane, onClose }: { lane: PersonalLane; onClose: () => void }) {
  const dialog = useRef<HTMLDialogElement>(null);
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
