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
    return <button type="button" className="qform qform-collapsed" onClick={props.onExpand}>{who} is waiting for you</button>;
  }
  return <Asking key={view.ask.request} {...props} view={view} who={who} />;
}

function Asking(props: QuestionFormProps & { view: Extract<FormView, { kind: "question" }>; who: string }) {
  const { ask, position, of } = props.view;
  const [ask_, setAsk] = useState(() => askStart(ask.questions));
  const { step, answers } = ask_;
  const q = ask.questions[step];
  if (!q) return null;
  const last = step === ask.questions.length - 1;
  const chosen = answers[step] ?? [];
  // Keep the move; a finished ask goes to the bot.
  const take = (move: AskMove) => {
    setAsk(move.state);
    if (move.send) props.onAnswer(ask.request, move.send);
  };
  const pick = (label: string) => take(askPick(ask_, ask.questions, label));
  const typed = (text: string) => take(askType(ask_, ask.questions, text));
  const next = () => {
    if (!chosen.length) return;
    const send = askSend(ask_, ask.questions);
    if (send) props.onAnswer(ask.request, send);
    else setAsk({ ...ask_, step: step + 1 });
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
      <QuestionAnswers key={step} question={q.question} options={q.options} multi={q.multi_select} chosen={chosen} numbered={!props.phone && !multi}
        highlighted={props.highlighted} onHighlight={props.onHighlight} onPick={pick} onType={typed} />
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

/** The answers under a question: round marks for one answer, boxes for several, and a
 *  row to type your own. The blocking form and a reply's question both use it. */
export function QuestionAnswers({ question, options, multi = false, chosen = [], numbered = false, highlighted = -1, disabled = false, onHighlight, onPick, onType }: {
  question: string; options: { label: string; description?: string | null }[]; multi?: boolean; chosen?: string[];
  /** Show the number key that picks each row. */
  numbered?: boolean; highlighted?: number; disabled?: boolean;
  onHighlight?(index: number): void; onPick(label: string): void; onType(text: string): void;
}) {
  const [other, setOther] = useState("");
  const typed = () => {
    if (disabled || !other.trim()) return;
    onType(other);
    if (multi) setOther("");
  };
  return (
    <ol className={`qform-options${multi ? " multi" : " single"}`} role={multi ? "group" : "radiogroup"} aria-label={question}>
      {options.map((option, i) => {
        const { text, recommended } = splitRecommended(option.label);
        const on = chosen.includes(option.label);
        return (
          <li key={option.label} role="none">
            <button type="button" className={`qform-option${i === highlighted ? " on" : ""}${on ? " picked" : ""}`} disabled={disabled}
              role={multi ? "checkbox" : "radio"} aria-checked={on}
              onMouseEnter={() => onHighlight?.(i)} onClick={() => onPick(option.label)}>
              <span className="qform-mark" aria-hidden="true">{numbered && !multi ? i + 1 : ""}</span>
              <span className="qform-text">{text}{recommended && <span className="qform-rec">Recommended</span>}</span>
              {option.description && <span className="qform-desc">{option.description}</span>}
            </button>
          </li>
        );
      })}
      <li role="none" className={`qform-other${other.trim() ? " typing" : ""}`}>
        <input aria-label="Other answer" placeholder={options.length ? "Something else…" : "Your answer…"} value={other} disabled={disabled}
          onChange={(e) => setOther(e.target.value)}
          onKeyDown={(e) => { if (e.key === "Enter" && !e.nativeEvent.isComposing) { e.preventDefault(); typed(); } }} />
        {other.trim() && <button type="button" className="primary small" disabled={disabled} onClick={typed}>{multi ? "Add" : "Send"}</button>}
      </li>
    </ol>
  );
}

/** An agent marks its pick with "(Recommended)"; the form shows it as a badge. The label sent back is unchanged. */
export function splitRecommended(label: string): { text: string; recommended: boolean } {
  const match = /^(.*?)\s*\(recommended\)\s*$/i.exec(label);
  return match && match[1] ? { text: match[1], recommended: true } : { text: label, recommended: false };
}
