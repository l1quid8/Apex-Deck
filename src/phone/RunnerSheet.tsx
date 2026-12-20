import { useEffect, useId, useRef, useState, type PointerEvent as ReactPointerEvent } from 'react';
import { formatInterval, type RunnerActionTag, type RunnerSnapshot } from '../runner/types.ts';
import { runnerView } from '../runner/viewModel.ts';
import { RunnerControlsView } from '../runner/RunnerControlsView.tsx';
import './runner-sheet.css';

/** A goal or loop that is over says nothing in the header. */
const TERMINAL: string[] = ['completed', 'ended'];

export function runnerIsTerminal(snapshot: RunnerSnapshot | null): boolean {
  return !!snapshot && TERMINAL.includes(snapshot.phase);
}

/** The short word or count on the header pill. Null hides the pill entirely. */
export function runnerStatusPill(snapshot: RunnerSnapshot | null): string | null {
  if (!snapshot || snapshot.dismissed || TERMINAL.includes(snapshot.phase)) return null;
  const view = runnerView(snapshot, Date.now());
  if (snapshot.phase === 'waiting' || view?.isCheckIn || view?.needsYou) return 'Needs you';
  const criteria = snapshot.checkpoint?.criteria ?? [];
  if (criteria.length) return `${criteria.filter((item) => item.status === 'done').length}/${criteria.length}`;
  if (snapshot.kind === 'loop' && snapshot.intervalSeconds) return formatInterval(snapshot.intervalSeconds);
  return snapshot.phase === 'paused' ? 'Paused' : 'Working';
}

export interface RunnerSheetProps {
  snapshot: RunnerSnapshot;
  hostNowOffsetMs: number;
  onAction(action: RunnerActionTag): void;
  onReviewChanges(): void;
  onClose(): void;
  onUpdateInterval?(seconds: number): void;
  nameOf?(id: string): string;
}

/**
 * The phone bottom-sheet frame around the shared RunnerControlsView.
 * The transcript keeps one quiet RunnerProgressLine; everything you can do to a run
 * happens here, and the pill composer below it never changes shape.
 */
export function RunnerSheet({ snapshot, hostNowOffsetMs, onAction, onReviewChanges, onClose, onUpdateInterval, nameOf = (id) => id }: RunnerSheetProps) {
  const [drag, setDrag] = useState<number | null>(null);
  const sheetRef = useRef<HTMLDivElement>(null);
  const closeRef = useRef<HTMLButtonElement>(null);
  const returnFocus = useRef<HTMLElement | null>(null);
  const titleId = useId();

  const terminal = runnerIsTerminal(snapshot);
  const label = snapshot.kind === 'goal' ? 'Goal' : 'Loop';
  const view = runnerView(snapshot, Date.now() + hostNowOffsetMs);
  const needsYou = !!view?.needsYou || !!view?.isCheckIn || snapshot.phase === 'waiting';

  useEffect(() => {
    returnFocus.current = document.activeElement instanceof HTMLElement ? document.activeElement : null;
    closeRef.current?.focus({ preventScroll: true });
    return () => returnFocus.current?.focus({ preventScroll: true });
  }, []);

  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape') { event.preventDefault(); event.stopPropagation(); onClose(); return; }
      if (event.key !== 'Tab' || !sheetRef.current) return;
      const focusable = [...sheetRef.current.querySelectorAll<HTMLElement>('button:not(:disabled), input:not(:disabled), [tabindex="0"]')].filter((item) => item.offsetParent !== null);
      if (!focusable.length) return;
      const first = focusable[0];
      const last = focusable[focusable.length - 1];
      if (event.shiftKey && document.activeElement === first) { event.preventDefault(); last.focus(); }
      else if (!event.shiftKey && document.activeElement === last) { event.preventDefault(); first.focus(); }
    };
    window.addEventListener('keydown', onKey, true);
    return () => window.removeEventListener('keydown', onKey, true);
  }, [onClose]);

  const endDrag = (event: ReactPointerEvent<HTMLElement>) => {
    if (drag === null) return;
    const moved = event.clientY - drag;
    setDrag(null);
    if (moved >= 64) onClose();
  };
  const startDrag = (event: ReactPointerEvent<HTMLElement>) => {
    event.currentTarget.setPointerCapture(event.pointerId);
    setDrag(event.clientY);
  };

  return <div className="rs-backdrop" onClick={onClose}>
    <div ref={sheetRef} className={`rs-sheet${needsYou ? ' needs-you' : ''}`} role="dialog" aria-modal="true" aria-labelledby={titleId}
      style={drag !== null ? { transform: `translateY(${Math.max(0, drag - 40)}px)` } : undefined} onClick={(event) => event.stopPropagation()}>
      <div className="rs-grip" aria-hidden="true" onPointerDown={startDrag} onPointerMove={(event) => { if (drag !== null) setDrag(event.clientY); }} onPointerUp={endDrag} onPointerCancel={() => setDrag(null)}><span /></div>
      <header className="rs-head">
        <p className="rs-kind" id={titleId}>
          <span className={`rs-dot ${needsYou ? 'needs' : terminal ? 'done' : snapshot.phase === 'paused' ? 'paused' : 'running'}`} aria-hidden="true">●</span>
          {label}<span className="rs-state">· {view?.stateLabel ?? snapshot.phase}</span>
        </p>
        <button ref={closeRef} type="button" className="rs-close" aria-label={`Close ${label.toLowerCase()} details`} onClick={onClose}>×</button>
      </header>
      <div className="rs-body">
        <RunnerControlsView
          snapshot={snapshot}
          hostNowOffsetMs={hostNowOffsetMs}
          onAction={onAction}
          onReviewChanges={onReviewChanges}
          onUpdateInterval={onUpdateInterval}
          nameOf={nameOf}
        />
      </div>
    </div>
  </div>;
}
