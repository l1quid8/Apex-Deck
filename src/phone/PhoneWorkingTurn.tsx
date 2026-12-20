import type { ReactNode } from 'react';
import { LiveActivityCompanion, type CompanionMode } from '../LiveActivityCompanion';
import { ParticleActivity } from '../ParticleActivity';
import type { ThinkingIndicator } from '../thinkingMotion';
import { toolLine } from '../phoneRules';
import { ChevronDown } from './icons';

/** The live-turn surface shared by phone threads and the assistant conversation. */
export function PhoneWorkingTurn({ name, doing, header, open, progressId, onToggle, time, stepCount = 0, asking = false, companion = null, thinkingIndicator = null, workingPhrases, activity, runKey, onStop, stopDisabled = false, children }: {
  name: string; doing: string; header: ReactNode; open: boolean; progressId: string;
  onToggle(): void; time?: string; stepCount?: number; asking?: boolean;
  companion?: CompanionMode | null;
  /** The shape and color of the busy glyph, in place of the three dots. */
  thinkingIndicator?: ThinkingIndicator | null;
  workingPhrases?: readonly string[];
  activity?: string | null;
  /** One turn, so the glyph keeps its shape across re-renders. */
  runKey?: string;
  onStop?: () => void; stopDisabled?: boolean; children?: ReactNode;
}) {
  return <section className={`ph-msg ph-live${open ? ' open' : ''}`} aria-busy="true">
    {header}
    <div className={`ph-working${asking ? ' asking' : ''}`}>
      <button type="button" className="ph-working-toggle" aria-expanded={open} aria-controls={progressId}
        aria-label={`${name}: ${doing.replace(/…$/, '')}. ${open ? 'Hide' : 'Show'} progress${stepCount > 0 ? `, ${stepCount === 1 ? '1 step' : `${stepCount} steps`}` : ''}`} onClick={onToggle}>
        {companion === 'full' && thinkingIndicator && !asking ? (
          <ParticleActivity runKey={runKey ?? name} prefs={thinkingIndicator} status={doing} phrases={workingPhrases} activity={activity} />
        ) : companion ? (
          <LiveActivityCompanion mode={companion} status={doing} showStatus />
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
    {children}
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
