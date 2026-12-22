// The form attached to the top of the composer: a bot's question while its
// turn is paused, or the next steps it suggests after a reply. Shared by
// the desktop chat and the phone.

import { useState, type CSSProperties } from "react";
import { answerText, askPick, askSend, askStart, askType, type AskMove, type FormView } from "./questions";
import type { NextStep } from "./types";

export interface QuestionFormProps {
  view: FormView;
  nameOf: (id: string) => string;
  colorOf?: (id: string) => string;
  /** The option the arrow keys have reached. */
  highlighted: number;
  /** A question folded to one line by Esc. The bot is still waiting. */
  collapsed: boolean;
  /** A short line shown in place of the form, such as "Answered on another device". */
  notice: string | null;
  onHighlight(index: number): void;
  onExpand(): void;
  onAnswer(request: string, answers: string[][] | null): void;
  onStep(step: NextStep, by: string): void;
  onDismiss(): void;
  phone?: boolean;
}

export function QuestionForm(props: QuestionFormProps) {
  const { view } = props;
  if (props.notice) return <div className="qform qform-notice" role="status">{props.notice}</div>;
  if (view.kind === "none") return null;
  if (view.kind === "pending") return <div className="qform qform-pending" aria-live="polite">next steps…</div>;
  if (view.kind === "steps") {
    return (
      <div className={`qform qform-steps${props.phone ? " phone" : ""}`} role="group" aria-label="Suggested next steps">
        <span className="qform-label">Next</span>
        <div className="qform-chips">
          {view.offer.steps.map((step, i) => (
            <button key={i} type="button" className={i === props.highlighted ? "on" : ""} title={step.prompt}
              onMouseEnter={() => props.onHighlight(i)} onClick={() => props.onStep(step, view.offer.by)}>
              {!props.phone && <kbd>{i + 1}</kbd>}{step.label}
            </button>
          ))}
        </div>
        <button type="button" className="qform-x" aria-label="Dismiss next steps" onClick={props.onDismiss}>✕</button>
      </div>
    );
  }
  const who = props.nameOf(view.ask.id);
  if (props.collapsed) {
    return <button type="button" className="qform qform-collapsed" onClick={props.onExpand}>{who} is waiting on you</button>;
  }
  return <Asking key={view.ask.request} {...props} view={view} who={who} />;
}

function Asking(props: QuestionFormProps & { view: Extract<FormView, { kind: "question" }>; who: string }) {
  const { ask, position, of } = props.view;
  const [ask_, setAsk] = useState(() => askStart(ask.questions));
  const [other, setOther] = useState("");
  const { step, answers } = ask_;
  const q = ask.questions[step];
  if (!q) return null;
  const last = step === ask.questions.length - 1;
  const chosen = answers[step] ?? [];
  // Keep the move; a finished ask goes to the bot.
  const take = (move: AskMove) => {
    if (move.state.step !== step) setOther("");
    setAsk(move.state);
    if (move.send) props.onAnswer(ask.request, move.send);
  };
  const pick = (label: string) => take(askPick(ask_, ask.questions, label));
  const typed = () => { take(askType(ask_, ask.questions, other)); if (q.multi_select) setOther(""); };
  const next = () => {
    if (!chosen.length) return;
    const send = askSend(ask_, ask.questions);
    if (send) props.onAnswer(ask.request, send);
    else { setOther(""); setAsk({ ...ask_, step: step + 1 }); }
  };
  const multi = ask.questions.length > 1;
  // Earlier answers stay in view; the current one shows as it is picked.
  const earlier = answers.slice(0, step).filter(a => a?.length);
  return (
    <div className={`qform qform-ask${props.phone ? " phone" : ""}`} role="group" aria-label={`${props.who} asks`}>
      <div className="qform-head">
        <span className="qform-who" style={props.colorOf ? { "--agent-color": props.colorOf(ask.id) } as CSSProperties : undefined}>{props.who} asks</span>
        {q.header && <span className="qform-tag">{q.header}</span>}
        {of > 1 && <span className="qform-count">{position} of {of}</span>}
        {multi && <span className="qform-dots" role="img" aria-label={`Question ${step + 1} of ${ask.questions.length}`}>
          {ask.questions.map((_, i) => <i key={i} className={i < step ? "done" : i === step ? "now" : ""} />)}
        </span>}
        <button type="button" className="qform-skip" title="The agent hears you skipped it" onClick={() => props.onAnswer(ask.request, null)}>Skip</button>
      </div>
      <p className="qform-q">{q.question}</p>
      <ol className={`qform-options${q.multi_select ? " multi" : " single"}`}>
        {q.options.map((option, i) => {
          const { text, recommended } = splitRecommended(option.label);
          const on = chosen.includes(option.label);
          return (
            <li key={option.label}>
              <button type="button" className={`${i === props.highlighted ? "on" : ""}${on ? " picked" : ""}`}
                role={q.multi_select ? "checkbox" : "radio"} aria-checked={on}
                onMouseEnter={() => props.onHighlight(i)} onClick={() => pick(option.label)}>
                <span className="qform-mark" aria-hidden="true">{!props.phone && !q.multi_select ? i + 1 : ""}</span>
                <span className="qform-text">{text}{recommended && <span className="qform-rec">Recommended</span>}</span>
                {option.description && <span className="qform-desc">{option.description}</span>}
              </button>
            </li>
          );
        })}
        <li className={`qform-other${other.trim() ? " typing" : ""}`}>
          <input aria-label="Other answer" placeholder={q.options.length ? "Something else…" : "Your answer…"} value={other}
            onChange={(e) => setOther(e.target.value)}
            onKeyDown={(e) => { if (e.key === "Enter") { e.preventDefault(); typed(); } }} />
          {other.trim() && <button type="button" className="primary small" onClick={typed}>{q.multi_select ? "Add" : "Send"}</button>}
        </li>
      </ol>
      {(step > 0 || q.multi_select || earlier.length > 0) && (
        <div className="qform-foot">
          {step > 0 && <button type="button" className="ghost small" onClick={() => setAsk({ ...ask_, step: step - 1 })}>Back</button>}
          {(earlier.length > 0 || chosen.length > 0) && <span className="qform-so-far">So far: {answerText([...earlier, ...(chosen.length ? [chosen] : [])])}</span>}
          {q.multi_select && <button type="button" className="primary small" disabled={!chosen.length} onClick={next}>{last ? "Send" : "Next"}</button>}
        </div>
      )}
    </div>
  );
}

/** An agent marks its pick with "(Recommended)"; the form shows it as a badge. The label sent back is unchanged. */
export function splitRecommended(label: string): { text: string; recommended: boolean } {
  const match = /^(.*?)\s*\(recommended\)\s*$/i.exec(label);
  return match && match[1] ? { text: match[1], recommended: true } : { text: label, recommended: false };
}
