import { useEffect, useRef, useState, type CSSProperties, type ReactNode } from 'react';
import { ReasoningIcon } from './ReasoningIcon';
import { effortLabel } from './models';

const label = (value: string, defaultLabel?: string) => value === 'xhigh' ? 'xHigh' : value ? effortLabel(value) : defaultLabel ? `Default (${effortLabel(defaultLabel)})` : 'Default';

export function ReasoningSlider({ efforts, value, onCommit, defaultLabel, compact = false, accessory, heading = "Reasoning", onPreview }: {
  efforts: string[];
  value: string;
  onCommit: (value: string) => void;
  /** The level the server uses when none is picked; shown on the Default step. */
  defaultLabel?: string;
  heading?: string;
  /** Compact menu: no overlapping tick captions; an optional control beside the value. */
  compact?: boolean;
  accessory?: ReactNode;
  /** Mirror a drag in a companion control without saving intermediate values. */
  onPreview?: (value: string | null) => void;
}) {
  const steps = ['', ...efforts];
  const selected = Math.max(0, steps.indexOf(value));
  const [position, setPosition] = useState(selected);
  // WebKit can report :focus-visible even for the focus we take on touch.
  const [pointerFocus, setPointerFocus] = useState(false);
  const raw = useRef(selected);
  const input = useRef<HTMLInputElement>(null);
  const rail = useRef<HTMLDivElement>(null);
  const gesture = useRef<{ pointer: number; start: number } | null>(null);
  const update = (next: number) => { raw.current = next; setPosition(next); };
  useEffect(() => { if (!gesture.current) update(selected); }, [selected]);
  const stop = Math.max(0, Math.min(steps.length - 1, Math.round(position)));
  const pointerPosition = (clientX: number) => {
    const rect = rail.current?.getBoundingClientRect();
    if (!rect?.width) return raw.current;
    return Math.max(0, Math.min(efforts.length, (clientX - rect.left) / rect.width * efforts.length));
  };
  const preview = (next: number) => {
    update(next);
    onPreview?.(steps[Math.round(next)]);
  };
  const commit = (next: number) => {
    if (input.current?.matches(':disabled')) return;
    update(next);
    onCommit(steps[next] ?? '');
  };
  const cancel = () => {
    if (!gesture.current) return;
    update(gesture.current.start);
    gesture.current = null;
    onPreview?.(null);
  };
  useEffect(() => {
    if (gesture.current && input.current?.matches(':disabled')) cancel();
    const move = (event: PointerEvent) => {
      if (gesture.current?.pointer === event.pointerId) preview(pointerPosition(event.clientX));
    };
    const release = (event: PointerEvent) => {
      if (gesture.current?.pointer !== event.pointerId || !input.current) return;
      if (input.current.matches(':disabled')) { cancel(); return; }
      gesture.current = null;
      onPreview?.(null);
      commit(Math.round(pointerPosition(event.clientX)));
      if (input.current.hasPointerCapture(event.pointerId)) input.current.releasePointerCapture(event.pointerId);
    };
    const abort = (event: PointerEvent) => { if (gesture.current?.pointer === event.pointerId) cancel(); };
    document.addEventListener('pointermove', move);
    document.addEventListener('pointerup', release);
    document.addEventListener('pointercancel', abort);
    return () => {
      document.removeEventListener('pointermove', move);
      document.removeEventListener('pointerup', release);
      document.removeEventListener('pointercancel', abort);
    };
  });
  return <div className={`effort-slider${compact ? " effort-slider-compact" : ""}`}>
    <div className="effort-heading"><span>{heading}</span><span className="effort-value">{efforts.length ? label(steps[stop], defaultLabel) : 'Not supported'}{accessory}</span></div>
    <div className={`effort-control${gesture.current ? ' dragging' : ''}`} style={{ '--effort-position': `${efforts.length ? position / efforts.length * 100 : 0}%` } as CSSProperties}>
      <div ref={rail} className="effort-rail" aria-hidden="true">
        <div className="effort-fill" />
        <div className="effort-thumb"><ReasoningIcon effort={steps[stop]} /></div>
      </div>
      <input ref={input} type="range" aria-label={heading} data-pointer-focus={pointerFocus || undefined} aria-valuetext={label(steps[stop], defaultLabel)} min={0} max={efforts.length} step={1} value={stop} disabled={!efforts.length}
        onChange={event => { if (gesture.current) preview(Number(event.currentTarget.value)); else commit(Math.round(Number(event.currentTarget.value))); }}
        onPointerDown={event => {
          if (gesture.current || event.button !== 0 || event.currentTarget.matches(':disabled')) return;
          event.preventDefault();
          setPointerFocus(true);
          event.currentTarget.focus({ preventScroll: true });
          gesture.current = { pointer: event.pointerId, start: selected };
          event.currentTarget.setPointerCapture(event.pointerId);
          preview(pointerPosition(event.clientX));
        }}
        onPointerCancel={cancel} onLostPointerCapture={cancel} onBlur={() => { setPointerFocus(false); cancel(); }}
        onKeyDown={event => {
          setPointerFocus(false);
          if (event.key === 'Escape' && gesture.current) { event.preventDefault(); event.stopPropagation(); cancel(); return; }
          if (gesture.current) { if (event.key !== 'Tab') event.preventDefault(); return; }
          const current = Math.round(raw.current);
          const next = event.key === 'Home' ? 0 : event.key === 'End' ? efforts.length
            : ['ArrowRight', 'ArrowUp'].includes(event.key) ? Math.min(efforts.length, current + 1)
            : ['ArrowLeft', 'ArrowDown'].includes(event.key) ? Math.max(0, current - 1) : null;
          if (next !== null) { event.preventDefault(); commit(next); }
        }} />
    </div>
    {!!efforts.length && !compact && <div className={`effort-ticks${steps.length > 5 ? ' compact' : ''}`}>
      {steps.map((s, i) => <button type="button" key={s || 'default'} className={i === stop ? 'on' : ''}
        style={{ left: `${i / efforts.length * 100}%` }} aria-label={`Reasoning: ${label(s, defaultLabel)}`} aria-pressed={i === stop}
        onClick={() => commit(i)}><span>{label(s)}</span></button>)}
    </div>}
  </div>;
}
