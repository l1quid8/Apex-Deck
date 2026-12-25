import { useEffect, useId, useRef, useState, type PointerEvent as ReactPointerEvent } from 'react';
import { useBackLayer } from '../backLayers.ts';
import type { RunnerActionTag, RunnerSnapshot } from '../runner/types.ts';
import { runnerStatus, type RunnerAnswer } from '../runner/ask.ts';
import { RunnerControlsView } from '../runner/RunnerControlsView.tsx';
import './runner-sheet.css';

const DISMISS_SWIPE_PX = 64;

export function sheetDragOffset(startY: number, currentY: number): number {
  return Math.max(0, currentY - startY);
}

export function sheetDragDismissed(startY: number, endY: number): boolean {
  return endY - startY >= DISMISS_SWIPE_PX;
}

export interface RunnerSheetProps {
  snapshot: RunnerSnapshot;
  hostNowOffsetMs: number;
  disabled?: boolean;
  onAction(action: RunnerActionTag): void;
  /** An answer to its question. The sheet steps aside, so you see it land in the thread. */
  onAnswer(answer: RunnerAnswer): void;
  onReviewChanges(): void;
  onClose(): void;
  onUpdateInterval?(seconds: number): void;
  nameOf?(id: string): string;
}

/**
 * The phone bottom-sheet frame around the shared RunnerControlsView, which says where the run is.
 * The pill composer below it never changes shape.
 */
export function RunnerSheet({ snapshot, hostNowOffsetMs, disabled, onAction, onAnswer, onReviewChanges, onClose, onUpdateInterval, nameOf = (id) => id }: RunnerSheetProps) {
  const dragStart = useRef<number | null>(null);
  const [dragOffset, setDragOffset] = useState<number | null>(null);
  const sheetRef = useRef<HTMLDivElement>(null);
  const closeRef = useRef<HTMLButtonElement>(null);
  const returnFocus = useRef<HTMLElement | null>(null);
  const titleId = useId();
  useBackLayer(onClose);

  const label = snapshot.kind === 'goal' ? 'Goal' : 'Loop';
  const needsYou = runnerStatus(snapshot)?.tone === 'needs';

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

  const startDrag = (event: ReactPointerEvent<HTMLElement>) => {
    event.currentTarget.setPointerCapture?.(event.pointerId);
    dragStart.current = event.clientY;
    setDragOffset(0);
  };
  const moveDrag = (event: ReactPointerEvent<HTMLElement>) => {
    if (dragStart.current === null) return;
    setDragOffset(sheetDragOffset(dragStart.current, event.clientY));
  };
  const cancelDrag = () => {
    dragStart.current = null;
    setDragOffset(null);
  };
  const endDrag = (event: ReactPointerEvent<HTMLElement>) => {
    if (dragStart.current === null) return;
    const startY = dragStart.current;
    dragStart.current = null;
    setDragOffset(null);
    if (sheetDragDismissed(startY, event.clientY)) onClose();
  };

  return <div className="rs-backdrop" onClick={onClose}>
    <div ref={sheetRef} className={`rs-sheet${needsYou ? ' needs-you' : ''}`} role="dialog" aria-modal="true" aria-labelledby={titleId}
      style={dragOffset !== null ? { transform: `translateY(${dragOffset}px)` } : undefined} onClick={(event) => event.stopPropagation()}>
      <div className="rs-grip" aria-hidden="true" onPointerDown={startDrag} onPointerMove={moveDrag} onPointerUp={endDrag} onPointerCancel={cancelDrag}><span /></div>
      <header className="rs-head">
        <p className="rs-kind" id={titleId}>{label}</p>
        <button ref={closeRef} type="button" className="rs-close" aria-label={`Close ${label.toLowerCase()} details`} onClick={onClose}>×</button>
      </header>
      <div className="rs-body">
        <RunnerControlsView
          snapshot={snapshot}
          hostNowOffsetMs={hostNowOffsetMs}
          disabled={disabled}
          onAction={onAction}
          onAnswer={(answer) => { onClose(); onAnswer(answer); }}
          onReviewChanges={onReviewChanges}
          onUpdateInterval={onUpdateInterval}
          nameOf={nameOf}
        />
      </div>
    </div>
  </div>;
}
