import type { ReactNode } from 'react';
import type { CompanionMode } from '../liveCompanionState';
import { ParticleActivity } from '../ParticleActivity';
import { DEFAULT_THINKING_INDICATOR, type ThinkingIndicator } from '../thinkingMotion';
import { toolLine } from '../phoneRules';
import { ChevronDown } from './icons';

/**
 * The live-turn surface shared by phone threads and the assistant conversation.
 * Work builds up above the working line, as on desktop, so the line stays the
 * live edge at the bottom of the turn.
 */
export function PhoneWorkingTurn({ name, doing, header, open, progressId, onToggle, time, stepCount = 0, asking = false, companion = null, thinkingIndicator = DEFAULT_THINKING_INDICATOR, workingPhrases, activity, runKey, onStop, stopDisabled = false, children, footer }: {
  name: string; doing: string; header: ReactNode; open: boolean; progressId: string;
  onToggle(): void; time?: string; stepCount?: number; asking?: boolean;
  /** What the words beside the particle do. Null, as when offline, keeps the three dots. */
  companion?: CompanionMode | null;
  /** The shape and color of the particle. */
  thinkingIndicator?: ThinkingIndicator;
  workingPhrases?: readonly string[];
  activity?: string | null;
  /** One turn, so the glyph keeps its shape across re-renders. */
  runKey?: string;
  onStop?: () => void; stopDisabled?: boolean;
  /** The work so far, above the working line. */
  children?: ReactNode;
  /** What comes after this turn, below the working line. */
  footer?: ReactNode;
}) {
  return <section className={`ph-msg ph-live${open ? ' open' : ''}`} aria-busy="true">
    {header}
    {children}
    <div className={`ph-working${asking ? ' asking' : ''}`}>
      <button type="button" className="ph-working-toggle" aria-expanded={open} aria-controls={progressId}
        aria-label={`${name}: ${doing.replace(/…$/, '')}. ${open ? 'Hide' : 'Show'} progress${stepCount > 0 ? `, ${stepCount === 1 ? '1 step' : `${stepCount} steps`}` : ''}`} onClick={onToggle}>
        {companion ? (
          <ParticleActivity runKey={runKey ?? name} prefs={thinkingIndicator} mode={companion} status={doing} phrases={workingPhrases} activity={activity} />
        ) : (
          <>
            <span className="working-dots" aria-hidden="true"><i /><i /><i /></span>
            <span className="ph-grow ph-ellipsis" role="status">{doing}</span>
          </>
        )}
        {time !== undefined && <span className="ph-time">{time}</span>}
        <span className="ph-working-chevron" aria-hidden="true"><ChevronDown size={16} /></span>
      </button>
      {onStop && <button type="button" className="ph-stop" aria-label={`Stop ${name}`} disabled={stopDisabled} onClick={onStop}>Stop</button>}
    </div>
    {footer}
  </section>;
}

export const MAX_STEPS_SHOWN = 6;

/** Recent Host activity for a live turn that supplies labels. */
export function PhoneActivitySteps({ name, steps, active }: { name: string; steps: readonly string[]; active: boolean }) {
  const shown = steps.slice(-MAX_STEPS_SHOWN);
  const earlier = steps.length - shown.length;
  return <ol className="ph-steps" aria-label={`${name}'s steps so far`}>
    {earlier > 0 && <li className="ph-step done">{earlier === 1 ? '1 earlier step' : `${earlier} earlier steps`}</li>}
    {shown.map((step, index) => (
      <li key={earlier + index} className={`ph-step${active && index === shown.length - 1 ? ' now' : ' done'}`}>{toolLine(step)}</li>
    ))}
  </ol>;
}
