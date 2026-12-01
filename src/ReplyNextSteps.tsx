import { Fragment, useEffect, useId, useLayoutEffect, useRef, useState } from 'react';
import { createPortal } from 'react-dom';
import type { Offer } from './questions';
import type { NextStep } from './types';
import './reply-next-steps.css';

/** How long the pointer rests on a suggestion before its prompt shows. */
const PREVIEW_MS = 320;
/** How long a finger holds a suggestion before its prompt shows instead of filling the draft. */
const HOLD_MS = 450;

interface Preview { text: string; left: number; top: number; bottom: number }

/** Follow-ups belong to the offering agent's latest finished response. */
export function ReplyNextSteps({ offer, onStep, limit = 3, disabled }: { offer: Offer; limit?: 1 | 3; disabled?: boolean; onStep(step: NextStep, by: string): void }) {
  const [preview, setPreview] = useState<Preview | null>(null);
  const timer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  // A touch screen has no hover: a hold shows the prompt, and the tap that
  // ends a hold must not fill the draft.
  const held = useRef(false);
  const id = useId();
  useEffect(() => () => clearTimeout(timer.current), []);
  // The preview is anchored where the suggestion was when it opened, so a
  // scroll or a layout change would leave it pointing at nothing. Hide it.
  useEffect(() => {
    if (!preview) return;
    const hide = () => setPreview(null);
    const key = (event: KeyboardEvent) => { if (event.key === 'Escape') hide(); };
    window.addEventListener('scroll', hide, true);
    window.addEventListener('resize', hide);
    window.addEventListener('blur', hide);
    window.addEventListener('keydown', key, true);
    return () => {
      window.removeEventListener('scroll', hide, true);
      window.removeEventListener('resize', hide);
      window.removeEventListener('blur', hide);
      window.removeEventListener('keydown', key, true);
    };
  }, [preview]);
  if (offer.pending || !offer.steps.length) return null;

  const hide = () => { clearTimeout(timer.current); setPreview(null); };
  const show = (step: NextStep, el: HTMLElement, delay: number) => {
    hide();
    // A suggestion whose label already is its prompt needs no preview.
    if (!step.prompt.trim() || step.prompt.trim() === step.label.trim()) return;
    const box = el.getBoundingClientRect();
    const open = () => setPreview({ text: step.prompt, left: box.left, top: box.top, bottom: box.bottom });
    if (delay) timer.current = setTimeout(open, delay); else open();
  };

  return <div className="reply-next-steps" onPointerLeave={hide}>
    <hr aria-hidden="true" />
    <div className="reply-next-steps-links" role="group" aria-label="Suggested reply">
      {/* A span, not a button: Chromium lays an inline button out as one
          atomic box, so its label could never continue across a line. */}
      {offer.steps.slice(0, limit).map((step, index) => <Fragment key={index}>
        {index > 0 && <span className="reply-next-separator" aria-hidden="true"> · </span>}
        <span className="reply-next-step" role="button" tabIndex={0} aria-disabled={disabled || undefined} aria-describedby={`${id}-${index}`}
          onPointerEnter={event => { if (event.pointerType === 'mouse') show(step, event.currentTarget, PREVIEW_MS); }}
          onPointerDown={event => {
            held.current = false;
            if (event.pointerType === 'mouse') return;
            const el = event.currentTarget;
            hide();
            timer.current = setTimeout(() => { held.current = true; show(step, el, 0); }, HOLD_MS);
          }}
          onPointerUp={event => { if (event.pointerType !== 'mouse') hide(); }}
          onPointerCancel={() => { held.current = false; hide(); }}
          onContextMenu={event => { if (held.current) event.preventDefault(); }}
          onClick={() => {
            if (held.current) { held.current = false; return; }
            if (!disabled) onStep(step, offer.by);
          }}
          onKeyDown={event => {
            if (event.key !== 'Enter' && event.key !== ' ') return;
            event.preventDefault();
            if (!disabled) onStep(step, offer.by);
          }}
          onFocus={event => show(step, event.currentTarget, 0)}
          onBlur={hide}>{step.label}</span>
        <span id={`${id}-${index}`} className="reply-next-steps-sr">{step.prompt}</span>
      </Fragment>)}
    </div>
    {preview && <SuggestionPreview {...preview} />}
  </div>;
}

/** The suggestion’s prompt: the rail's hover-card look, above the
 *  suggestion and kept inside the window. */
function SuggestionPreview({ text, left, top, bottom }: Preview) {
  const ref = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    const el = ref.current;
    if (!el) return;
    const box = el.getBoundingClientRect();
    el.style.left = `${Math.round(Math.min(Math.max(8, left), Math.max(8, window.innerWidth - 8 - box.width)))}px`;
    const above = top - 8 - box.height;
    el.style.top = `${Math.round(above >= 8 ? above : Math.min(bottom + 8, window.innerHeight - 8 - box.height))}px`;
  });
  return createPortal(<div ref={ref} className="hover-card reply-next-steps-tip" role="tooltip" style={{ left, top: top - 8 }}>{text}</div>, document.body);
}
