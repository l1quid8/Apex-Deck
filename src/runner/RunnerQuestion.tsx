import type { RunnerAnswer, RunnerAsk } from './ask.ts';
import './runner.css';

/** What a run that stopped by itself is asking, with answers to tap. Typing the same words does the same. */
export function RunnerQuestion({ ask, disabled = false, onAnswer }: { ask: RunnerAsk; disabled?: boolean; onAnswer(answer: RunnerAnswer): void }) {
  return <div className="md runner-question">
    <p>{ask.said} {ask.question}</p>
    <div className="runner-question-answers" role="group" aria-label={ask.question}>
      {ask.answers.map((answer) => <button key={answer.text} type="button" className={answer.action === 'end' ? undefined : 'primary'} disabled={disabled} onClick={() => onAnswer(answer)}>{answer.text}</button>)}
    </div>
  </div>;
}
