import { useEffect, useMemo, useState } from 'react';
import { detectRunnerProposal, proposalObjective } from './proposal.ts';
import type { RunnerKind } from './types.ts';

const TEN_MINUTES = 600;

/** A goal or loop that Start would begin, from the mode you picked or from what you typed. */
export interface RunnerOffer { kind: RunnerKind; objective: string; interval: number }

/**
 * A message that reads like a goal or loop is offered as one, on the desktop and the phone alike.
 * Only Start starts it; Send still just sends. Turning it down holds until the box is empty again.
 */
export function useRunnerOffer(room: string | null, text: string, offerable: boolean) {
  /** The schedule picked on an offered loop. */
  const [picked, setPicked] = useState<number | null>(null);
  const [off, setOff] = useState(false);
  const empty = !text.trim();
  useEffect(() => { setPicked(null); setOff(false); }, [room, empty]);
  const proposal = useMemo(() => offerable && !off ? detectRunnerProposal(text) : null, [offerable, off, text]);
  const objective = proposal ? proposalObjective(text, proposal) : '';
  const offer: RunnerOffer | null = proposal && objective ? { kind: proposal.kind, objective, interval: picked ?? proposal.intervalSeconds ?? TEN_MINUTES } : null;
  return { offer, reschedule: setPicked, turnDown: () => setOff(true) };
}
