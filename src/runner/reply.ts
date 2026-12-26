import { moreRoom, runnerAsk, spokenEvery } from './ask.ts';
import type { SaidSince } from './notes.ts';
import type { RunnerKind, RunnerSnapshot } from './types.ts';
import { runnerView, type RunnerViewModel } from './viewModel.ts';

/**
 * A chat message that is also an instruction to this thread's goal or loop: "keep going",
 * "pause", "every 30 minutes", "end the goal". `none` was understood but can't be done.
 *
 * The words always go into the thread. Nobody is asked to answer them unless `more` is set: a run
 * that keeps going reads them on its next turn, and one that stopped has nothing left to say.
 */
export type RunnerReply =
  | { action: 'resume' }
  /** `more`: the message says or asks something else too, for the agent to answer. `timed`: it names when to start again, which a pause can't do. */
  | { action: 'pause'; more?: true; timed?: true }
  | { action: 'end'; more?: true }
  | { action: 'interval'; seconds: number }
  | { action: 'none'; problem: string };

export interface RunnerReplyContext {
  /** What the run's own agents answer to, without the @. A message naming anyone else is not for the run. */
  workers?: readonly string[];
  /** What a bare "yes", "stop" or "every hour" could be about instead. Not knowing counts as a question. */
  since?: SaidSince;
  /** An agent is mid-reply. */
  busy?: boolean;
}

const MIN_INTERVAL_S = 10;
const MAX_INTERVAL_S = 86_400;

/*
 * The words, in pieces. Three rules decide what a phrase may do:
 *   - ending can't be undone, so it takes the run's own name, "end it", or an answer to its question;
 *   - any other way to say stop only pauses, which "keep going" undoes;
 *   - continuing costs money, so it takes a clear phrase, or a yes to its question.
 */
const COUNTS: Record<string, number> = { a: 1, an: 1, one: 1, two: 2, three: 3, four: 4, five: 5, six: 6, eight: 8, ten: 10, twelve: 12, fifteen: 15, twenty: 20, thirty: 30, 'forty five': 45, 'forty-five': 45, sixty: 60 };
const UNITS: Record<string, number> = { s: 1, m: 60, h: 3600, d: 86_400, w: 604_800 };
const COUNT = `\\d{1,5}|${Object.keys(COUNTS).join('|')}`;
const UNIT = 's|secs?|seconds?|m|mins?|minutes?|h|hrs?|hours?|d|days?|w|weeks?';
const A_TIME = `(?:${COUNT})[ -]?(?:${UNIT})`;
const A_MOMENT = '(?:sec|second|min|minute|moment)';
const A_BIT = `a (?:bit|while|${A_MOMENT})`;
const MORE_OF_IT = '(?:a (?:bit|little) (?:longer|more)|(?:another|one more|\\d+ more)(?: \\d+)? (?:hours?|hrs?|minutes?|mins?|days?|turns?|runs?|rounds?|tries|try|go))';
const FEW_WORDS = '[^,.!;:]{1,60}';
const HERE = ' (?:here|there|now|right (?:here|there|now|away)|immediately)';
const FOR_NOW = ` (?:(?:for )?${A_BIT}|for (?:now|today|tonight|the (?:night|day|weekend)|${A_TIME})|overnight)`;
const THE = '(?:the|this|that|your|my|our)';
const DONT = "(?:don'?t|do not)";
const TO_LOOK = '(?:let me|i (?:need|want|have) to) (?:check|look|see|think|read|test|try|review|verify|confirm|double[ -]check|take a|step (?:out|away))\\b';
const REPORT = /^(?:(?:then|also|just) )*(?:summari[sz]e|sum (?:it |this |things )?up|recap|wrap (?:it |this |things )?up|(?:give|send|write|show) me|tell me|let me know|report back)\b/;

/** One of these phrases by itself. */
const only = (...phrases: string[]) => new RegExp(`^(?:${phrases.join('|')})$`);
/** One of these phrases, by itself or joined to more words. See `read`. */
const opens = (...phrases: string[]) => new RegExp(`^(${phrases.join('|')})(?:$|([,.!;:]| (?:and|but|then|until|till|without|with|this time)) (.+)$)`);

/** What names the run, which differs between a goal and a loop: "end the loop" is not about a goal. */
const wordsFor = (kind: RunnerKind) => {
  const its = `${THE} ${kind}`;
  const it = ` (?:it|this|that|everything|all(?: (?:of (?:it|this|that)|work|agents))?|what you(?:'re| are) doing|${THE} (?:current )?(?:${kind}|run|agent)|${kind})`;
  const awhile = `(?:${HERE}|${FOR_NOW}| (?:until|till|(?:so|while) (?:i|we)\\b)${FEW_WORDS})*`;
  return {
    named: new RegExp(`\\b${THE} ${kind === 'loop' ? '(?:loop|schedule|interval|cadence|timing)' : 'goal'}\\b`),
    end: opens(`(?:end|cancel) ${its}(?: (?:now|here))?`, `stop ${its} (?:for good|completely|permanently)`, `(?:i'm|i am|we're|we are) done with ${its}`),
    // People say "remove the loop" about code, so a loop doesn't end for that.
    drop: kind === 'goal' ? only(`(?:kill|drop|scrap|abandon|quit|delete|remove) ${its}(?: now)?`) : null,
    stop: opens(
      `(?:pause|stop|halt|hold off|abort)(?: (?:working|running|checking|looping|going))?(?: on)?(?:${it})?${awhile}`, `(?:cancel|quit|kill)${it}${awhile}`,
      `end ${THE} run`, `${DONT} (?:continue|keep going|go on)`, ...(kind === 'loop' ? [`stop (?:checking|watching|monitoring|the checks)(?: ${FEW_WORDS})?`, `cancel ${THE} schedule`, `(?:turn|switch) (?:off ${its}|(?:it|${its}) off)`, `${DONT} run(?: it)? again`] : []),
    ),
    stopHere: opens(`(?:stop|end|cancel|quit|abort|kill)(?:${it})?(?:${HERE})?`),
    carryOn: opens(
      `(?:continue|resume|un-?pause) (?:${its}|${THE} run)`, '(?:resume|un-?pause) (?:it|this|(?:the )?work|working)', `keep (?:it|this|${its}|${THE} run) (?:going|running)`,
      `(?:keep (?:going|working|trying|running|checking|watching|at it)|carry on)(?: (?:on|with) (?:it|this|that))?(?: (?:for )?${MORE_OF_IT})?(?: now)?`,
      'pick (?:it |this )?(?:back )?up(?: where you left off)?', '(?:get )?back to (?:it|work)', `${DONT} stop(?: (?:there|now|yet))?`,
      `start ${its}(?: back up)?(?: again)?`, 'start (?:it|checking|working|running)(?: back)?(?: up)? again',
    ),
  };
};
const WORDS = { goal: wordsFor('goal'), loop: wordsFor('loop') };

const END_IT = opens('end (?:it|this)(?: (?:here|now))?');
const WRAP_UP = opens('wrap (?:it |this |things |everything )?up(?: (?:here|now|for (?:now|today)))?');
/** These only mean the run while it is the one working. */
const HOLD_ON = only(
  `(?:wait|hold|hold on|hold up|hold it|hang on)(?:${HERE}|${FOR_NOW}| (?:until|till) (?:i|we)\\b${FEW_WORDS})*(?:[,.!;:]? ${TO_LOOK}.*)?`,
  `one (?:sec|moment)|(?:just|give me|gimme) (?:a|one) ${A_MOMENT}`, `(?:that's |that is )?(?:good )?enough(?:${FOR_NOW})?`, 'take a break', 'cancel', 'quit',
);
/** Both are also said to an agent that broke off mid-explanation, so they take less after them than "keep going" does. */
const CONTINUE = opens(`continue(?: (?:going|working|running|checking))?(?: (?:on|with) (?:it|this|that))?(?: (?:from )?where you left off| from (?:here|there))?(?: (?:for )?${MORE_OF_IT})?(?: now)?`);
const RESUME = opens('(?:resume|un-?pause)(?: now)?');

/** Answers to the run's own question, and to nothing else. */
const YES = only('y|yes|yea|yeah|ya|yep|yup|sure(?: thing)?|k|ok|okay|alright|all right|fine|go|go ahead|go on|go for it|do it|please do|proceed|absolutely|definitely|of course|why not|sounds good', '(?:try|ask)(?: (?:it|that|me))? again', 'retry(?: (?:it|that))?', 'give it another (?:go|shot|try)', MORE_OF_IT);
const YES_AND = opens('yes|yea|yeah|yep|yup');
const OK_AND = opens('ok|okay|sure|fine|alright|all right|go ahead|sounds good');
const NO = only("n|no|nope|nah|no thanks|no thank you|(?:that's |that is )?(?:good )?enough|that'll do|(?:i'm|i am|we're|we are) (?:done|good)(?: here)?|leave it(?: (?:there|here))?|call it(?: (?:a day|quits|here|done))?", "no[,.]? (?:that's|that is) (?:fine|good|ok|okay|it|all)");
const NO_AND = opens('no|nope|nah');
/** "Another $5": only the button that names the amount can give it. */
const MORE_ROOM = /^(?:(?:continue|keep going|go on|add|give (?:it|you)|take|spend|use)(?: with| for)? )?(?:(?:another|an extra|up to) )?\$?\d[\d.,]*(?: more)?(?: (?:dollars?|bucks|calls|model calls))?(?: more)?$/;

const FILLER = '(?:(?:and|but|though|although|then|so|or|only|just|maybe|also|first|please|ok|no|still|for now|right now) )*';
const RUN_OBJ = `(?:it|this|that|${THE} (?:goal|loop|run|schedule|interval|cadence|timing)|things)`;
const APPROVAL = `(?:(?:my|our|your|the|user|human|explicit|final|written) )?(?:approv(?:al|e|ed)?|confirm(?:ation|ed)?|permiss?ion|sign[- ]?off|go[- ]?ahead|green ?light|ok|okay|yes|say[- ]?so|consent|review|feedback|input|word|instructions?|signal|check[- ]?in)`;
/** "Let's not do that yet". What follows "let's not touch the header" or "let's not start a new branch" is work for the run, so the run's own verbs must end there or say when. */
const LETS_NOT = `(?:let'?s not|let us not|we (?:shouldn'?t|should not|won'?t))(?: (?:actually|really))?(?: (?:do (?:it|that|this)|act|proceed|(?:resume|un-?pause|continue|start)(?: ${RUN_OBJ})?|keep (?:it |this )?going|carry on|go on|(?:run|end|cancel|change|switch|update|set|move|adjust) ${RUN_OBJ})(?=$|[,.!;:]| (?:just |quite )?(?:yet|now|right now|today|tonight|for now|until|till|before|without|unless|after all|anymore)\\b)|(?: (?:just )?(?:yet|now))?(?=$|[,.!;:]))`;
const CANCEL_ACTION = `${DONT}(?: (?:actually|really))?(?: (?:do (?:it|that|this)|act|proceed|execute|resume|un-?pause|continue|keep (?:going|working|running|checking|watching|at it)|carry on|go on|start|run|end|cancel|kill|drop|scrap|abandon|delete|remove|change|switch|update|set|move|adjust|apply|make (?:that|this|the) change|let ${RUN_OBJ} (?:run|go|continue|resume))\\b|(?: (?:yet|now))?(?=$|[,.!;:]))`;
const HOLD_BACK = `(?:(?:keep|leave|hold) ${RUN_OBJ} (?:paused|stopped|halted|off|as is|as-is|where it is|on hold|alone|be|for now|unchanged|idle|waiting|still|put)\\b|(?:keep|stay|remain) (?:paused|stopped|halted|off|as is|as-is|on hold|unchanged|idle|waiting|put)\\b|(?:put|place) ${RUN_OBJ} on hold\\b|(?:pause|halt|stop)(?: (?:${RUN_OBJ}|for now|now|here|first|right now))?(?=$|[,.!;:]| (?:for|until|till|before|first|while)\\b)|hold off(?=$|[,.!;:]| (?:for|until|till|before|first|now|here)\\b| on (?:${RUN_OBJ}|doing|resuming|continuing|ending|canceling|cancelling|changing|updating|setting|starting|running|applying)\\b)|hold ${RUN_OBJ}(?=$|[,.!;:]| (?:there|here|for|until|till|before|first|now)\\b))`;
const WAIT_GATE = `(?:wait(?:ing)?|hold on|hold up|hang on)(?=$|[,.!;:]| (?:${A_BIT}|first\\b|until\\b|till\\b|before\\b|after\\b|on (?:${RUN_OBJ}|doing|ending|resuming|changing|updating|running|starting|${APPROVAL})\\b|to (?:do|end|cancel|resume|continue|change|update|set|run|start|proceed|act)\\b|for (?:me|my|us|our|${APPROVAL})\\b))`;
const APPROVAL_GATE = `(?:(?:ask|check|confirm)(?: (?:me|us)| with (?:me|us)| in)? (?:first|before)\\b|(?:need|needs|require|requires|get|getting|await|awaiting|pending|without) ${APPROVAL}\\b|(?:after|once|until|till|when|if|unless) (?:(?:i|we) (?:approve|confirm|check|review|look|verify|say|decide|agree|ok|okay|tell you)\\b|${APPROVAL}\\b)|before (?:you )?(?:do (?:it|that|this)|act|proceed|resume|un-?pause|continue|end|cancel|change|switch|update|set|apply|start|run)\\b)`;
/** Takes it back: "end the goal. Actually, wait", "yes, but keep it paused", "end the goal, but wait for approval". */
const TAKEN_BACK = new RegExp(`^${FILLER}(?:actually\\b|never ?mind\\b|nvm\\b|on second thoughts?\\b|forget (?:it|that|this)\\b|scratch that\\b|disregard(?: that)?\\b|cancel that\\b|(?:i'?m|i am|we'?re|we are) not sure\\b|not sure (?:yet|if|whether)\\b|maybe not\\b|probably not\\b|(?:i|we) (?:haven'?t|have not) (?:decided|approved|agreed|confirmed)\\b|not (?:(?:just |quite )?yet|now|right now|today|tonight|until|till|before|without|unless|if|actually|so fast|automatically|immediately|right away)\\b|only (?:if|when|after|once|with|pending|upon)\\b|unless\\b|provided(?: that)?\\b|assuming\\b|(?:as|so) long as\\b|pending\\b|given ${APPROVAL}\\b|subject to\\b|depending on\\b|${CANCEL_ACTION}|${LETS_NOT}|${HOLD_BACK}|${WAIT_GATE}|${APPROVAL_GATE}|i (?:don'?t|do not) want (?:you )?to (?:do (?:it|that|this)|resume|continue|keep going|end|cancel|change|update|start|run)\\b|(?:i'?ll|i will) (?:do|handle|resume|end|change) (?:it|that|this) myself\\b|(?:i'?d |we'?d )?rather not\\b|better not\\b|no (?:changes?|action)(?: yet| now)?(?=$|[,.!;:])|(?:shouldn'?t|should not|mustn'?t|must not|cannot|can'?t) (?:do (?:it|that|this)|resume|continue|end|cancel|change|update|start|run)\\b|let me (?!know\\b)|give me ${A_BIT}|${TO_LOOK})`);
/** Takes a pause back: "stop, actually keep going", "pause, but not yet", "pause, but wait for approval". */
const PAUSE_TAKEN_BACK = new RegExp(`^${FILLER}(?:actually\\b|never ?mind\\b|nvm\\b|on second thoughts?\\b|forget (?:it|that|this)\\b|scratch that\\b|not (?:yet|now|right now|today|tonight|until|till|before|without|unless|if|actually)\\b|only (?:if|when|after|once)\\b|unless\\b|provided(?: that)?\\b|${DONT}(?: (?:actually|really))? (?:pause|stop|halt|do (?:it|that|this)|cancel|quit|kill)\\b|(?:keep ${RUN_OBJ}? (?:going|running|working)|keep going|carry on|continue|resume|un-?pause)\\b|wait(?:ing)? (?:for ${APPROVAL}|until (?:i|we) (?:approve|confirm|say))\\b|${APPROVAL_GATE})`);
/** Puts it off, in the same breath: "keep going, once CI is green". */
const PUT_OFF = new RegExp(`^${FILLER}(?:tomorrow|later|tonight|after|once|when|if|unless|until|till|as soon as|before|at \\d|in (?:${A_BIT}|a few|${A_TIME}))\\b`);
/** A pause that names its end, unlike "for a minute", which only means "for now". */
const TIMED = new RegExp(`\\b(?:until|till) |\\bfor (?!${A_BIT}$)${A_TIME}$`);

/** Words around an instruction that don't change it: "ok, can you keep going please". */
const LEAD = /^(?:(?:ok(?:ay)?|yes|yeah|yep|yup|sure|great|good|nice|perfect|cool|thanks|thank you|alright|all right|actually|hey|hi|oh|whoa|please|pls|just|now|so|and|then|let's|lets|go ahead and|i said|(?:i think )?(?:you|we) (?:can|should|may)|feel free to|i(?: want|'d like| need) you to|(?:can|could|would|will) you)\b[,.!:;]*|(?:no|nope|nah)(?:[,.!:;]+|(?= (?:keep|carry|continue|stop|wait|pause|don'?t)\b))|that's (?:good|great|fine|perfect|enough)[,.!:;]+|(?:wait|hold on)[,.!:;]*(?= (?:no[,.!]? )?(?:stop|pause|halt|keep|don'?t)\b))\s*/;
const TAIL = /[\s,]+(?:please|pls|plz|thanks|thank you|thx|for me|then|ok(?:ay)?)$/;
/** "Stop stop stop" is one stop. */
const REPEATED = /^(\p{L}+)(?:[ ,.!]+(?:please |pls )?\1\b)+/u;

const LOOSE = '(?: (?:instead|from now on|from here on|going forward|now|at most))*';
const THE_LOOP = '(?:it|this|(?:the|this|your) (?:loop|schedule|interval|timing))';
const CADENCE = `(?:every (?:(${COUNT})[ -]?(${UNIT})|(second|minute|hour|day|week)|(half (?:an )?hour))|(hourly|daily|weekly)|once (?:an|a|every) (hour|day|week))`;
const EVERY_ALONE = new RegExp(`^(?:only |just )?${CADENCE}${LOOSE}$`);
/** "Change it to every hour", but not "update it every hour", which is something for the agent to build. */
const RUN_EVERY = new RegExp(`^(?:(?:make|run|check|do|have)(?: (?:${THE_LOOP}|again|back|in|run|check))*|(?:change|set|switch|move|update|adjust|slow|speed|bump|drop|go)(?: (?:${THE_LOOP}|back|down|up|over))* to)(?: only| just)? ${CADENCE}${LOOSE}(?:([,.!;:]) (.+))?$`);
const SET_SCHEDULE = new RegExp(`^(?:change|set|switch|move|make|update|adjust) (?:the|this|your) (?:loop|schedule|interval|cadence|timing)(?: to)? (?:every )?(${COUNT})[ -]?(${UNIT})${LOOSE}(?:([,.!;:]) (.+))?$`);
const NAMED_CADENCE: Record<string, number> = { second: 1, minute: 60, hour: 3600, day: 86_400, week: 604_800, hourly: 3600, daily: 86_400, weekly: 604_800 };

const amount = (count: string, unit: string) => (COUNTS[count] ?? Number(count)) * UNITS[unit[0]];

/** The cadence a message asks for, in seconds and never clamped: a request out of range is told so. */
function cadenceOf(said: string): number | null {
  const set = SET_SCHEDULE.exec(said);
  if (set) {
    const tail = opening('', set[3], set[4]);
    return joinedBy(tail, '.', ',', 'and', 'then') && stands(tail) ? amount(set[1], set[2]) : null;
  }
  const every = EVERY_ALONE.exec(said) ?? RUN_EVERY.exec(said);
  if (!every) return null;
  const [, count, unit, word, half, adverb, once, by, rest] = every;
  const tail = opening('', by, rest);
  if (!joinedBy(tail, '.', ',', 'and', 'then') || !stands(tail)) return null;
  if (count && unit) return amount(count, unit);
  return half ? 1800 : NAMED_CADENCE[word ?? adverb ?? once] ?? null;
}

const THUMBS_UP = /^(?:[👍👌✅]\p{Emoji_Modifier}?\s*)+$/u;
const HANDLE = /@([\p{L}\p{N}_.-]*[\p{L}\p{N}_-])[,:]?/gu;
const firstSentence = (said: string) => /^(?:[^.!;]|[.!;](?=\S))*/.exec(said)![0];
/** A question asks. Only "can you …?" and "stop, what are you doing?" also tell. */
const TELLS = /^(?:(?:ok(?:ay)?|hey|please)[, ]+)?(?:can|could|would|will) you\b|^(?:(?:no|wait|oh|hey)[,.! ]+)*(?:stop|pause|halt)(?: it| that)?[,.!]/;

/** "Stop you're deleting it" and "yes skip the footer", typed in too much of a hurry for a comma. */
const UNPUNCTUATED = /^(?:(?:stop|pause|halt)(?= (?:you'?re|you are|that'?s|that is|this is|it'?s|don'?t|do not|i'?m|i|we|no|wait|why|not|wrong)\b)|(?:yes|yea|yeah|yep|yup)(?= \p{L}))/u;

/** The message without its politeness, emoji and the run's own names, or null when it can't be an instruction. */
function plain(text: string, workers: readonly string[] = []): string | null {
  if (THUMBS_UP.test(text.trim())) return 'yes';
  let said = text.trim().toLowerCase().replace(/[‘’]/g, "'").replace(/[\p{Extended_Pictographic}\p{Emoji_Modifier}\u{fe0f}“”"]/gu, ' ')
    // A new line or a dash is a pause for breath, like the punctuation it stands in for.
    .replace(/\s*\n\s*/g, '. ').replace(/ +[-–] +| *— */g, ', ').replace(/…/g, '.').replace(/([,.!;:])[,.!;:]+/g, '$1').replace(/\s+/g, ' ').trim();
  const names = workers.map((name) => name.toLowerCase()).filter(Boolean);
  const ours = (name: string) => name === 'all' || name === 'everyone' || names.includes(name);
  const sentence = firstSentence(said);
  if ([...sentence.matchAll(HANDLE)].some(([, name]) => !ours(name))) return null;
  if (sentence.includes('?') && !TELLS.test(said)) return null;
  said = said.replace(HANDLE, (handle, name) => (ours(name) ? ' ' : handle)).replace(/\?/g, '.').replace(/ (?:please|pls|plz)(?=[,.!;:])/g, '').replace(/\s+/g, ' ');
  const trim = () => { said = said.replace(/^[\s,.!:;]+|[\s,.!;:]+$/g, ''); };
  trim();
  said = said.replace(UNPUNCTUATED, '$&,');
  for (const name of names) {
    if (said.startsWith(`${name} `) || said.startsWith(`${name},`)) said = said.slice(name.length);
    else if (said.endsWith(` ${name}`)) said = said.slice(0, -name.length);
    trim();
  }
  while (TAIL.test(said)) { said = said.replace(TAIL, ''); trim(); }
  return said || null;
}

/** A message that opens with an instruction. `join` is "" when that is all it says; otherwise ".", "," or the word that leads to the `rest`. */
interface Opening { phrase: string; join: string; rest: string }

function opening(phrase: string, by = '', rest = ''): Opening {
  const join = by.trim().replace('!', '.').replace(/[;:]/, ',');
  const word = join === ',' ? /^(and|but|then|until|till|without|with|this time) (.+)$/.exec(rest) : null;
  return word ? { phrase, join: word[1], rest: word[2] } : { phrase, join, rest };
}

function read(said: string, pattern: RegExp | null): Opening | null {
  const [, phrase, by = '', rest = ''] = pattern?.exec(said) ?? [];
  return phrase === undefined ? null : opening(phrase, by, rest);
}

/** Sub-clauses inside `rest`, split on punctuation or coordinating conjunctions, preserving whether `but` opened the clause. */
function clausesOf(rest: string): Array<{ but: boolean; text: string }> {
  const parts = rest.split(/([,.!;:]+|\s+(?:but|and|then))\s+/);
  const out: Array<{ but: boolean; text: string }> = [];
  for (let i = 2; i < parts.length; i += 2) {
    const sep = parts[i - 1].trim();
    const text = parts[i].trim();
    if (text) out.push({ but: sep === 'but' || /^but\b/.test(text), text });
  }
  return out;
}

/** Whether what follows leaves the instruction standing: not "…, but keep it paused", "…, but wait for approval", or "… once CI is green". */
function stands({ join, rest }: Opening): boolean {
  if (!rest) return true;
  if (['.', ',', 'and', 'but', 'then'].includes(join)) {
    if (TAKEN_BACK.test(rest) || (join !== '.' && PUT_OFF.test(rest))) return false;
  }
  for (const clause of clausesOf(rest)) {
    if (TAKEN_BACK.test(clause.text) || (clause.but && PUT_OFF.test(clause.text))) return false;
  }
  return true;
}

function pauseStands(rest: string): boolean {
  if (!rest) return true;
  if (PAUSE_TAKEN_BACK.test(rest)) return false;
  return !clausesOf(rest).some((clause) => PAUSE_TAKEN_BACK.test(clause.text));
}
const joinedBy = (opening: Opening, ...joins: string[]) => !opening.join || joins.includes(opening.join);
/** "Stop here and summarize": the rest only asks for a last word. */
const asksForReport = ({ join, rest }: Opening) => (join === 'and' || join === 'then') && REPORT.test(rest);

/** A message on its way to being understood. */
interface Heard {
  /** The words as their politeness comes off: "yes, please do", "please do", "do". */
  stages: string[];
  /** The last of those, which is the instruction if there is one. */
  said: string;
  /** It calls the run by its name, so it can't be about anything else. */
  named: boolean;
  since: SaidSince;
  busy: boolean;
}

const pause = (extra: { more?: boolean; timed?: boolean } = {}): RunnerReply => ({ action: 'pause', ...(extra.more && { more: true }), ...(extra.timed && { timed: true }) });
const end = (more: unknown): RunnerReply => ({ action: 'end', ...(more ? { more: true } : {}) });

/**
 * Read a chat message as an instruction to the run in this thread, or null for ordinary chat.
 *
 * It has to open with words that can't mean much else, so "keep going, but skip the footer" counts
 * and "how do we keep going from here?" doesn't. Nothing here approves or answers a pending request: a run waiting on one only ends, by name.
 */
export function detectRunnerReply(text: string, snapshot: RunnerSnapshot | null, { workers, since = 'a question', busy = false }: RunnerReplyContext = {}): RunnerReply | null {
  const view = runnerView(snapshot, Date.now());
  if (!snapshot || !view || view.isTerminal) return null;
  const full = plain(text, workers);
  if (!full) return null;
  const stages = [full.replace(REPEATED, '$1')];
  for (let next = ''; ;) {
    next = stages.at(-1)!.replace(LEAD, '').replace(REPEATED, '$1');
    if (!next || next === stages.at(-1)) break;
    stages.push(next);
  }
  const said = stages.at(-1)!, words = WORDS[snapshot.kind];
  const heard: Heard = { stages, said, named: words.named.test(firstSentence(said)), since, busy };

  // Typing the words on a button presses it, except on the one that spends.
  if (runnerAsk(snapshot)?.answers.some((answer) => answer.action === 'end' && plain(answer.text) === said)) return end(true);
  // "You should end the goal" is an opinion.
  const ending = /\bshould\b/.test(full.slice(0, full.length - said.length)) ? null : words.drop?.test(said) ? { phrase: said, join: '', rest: '' } : read(said, words.end);
  // "End the loop and return the total" is about code.
  const aboutCode = snapshot.kind === 'loop' && !!ending && ['and', 'then'].includes(ending.join) && !asksForReport(ending) && !ending.rest.startsWith('start ');
  if (ending && !aboutCode && joinedBy(ending, '.', ',', 'and', 'then') && stands(ending)) return end(ending.rest);
  if (view.waiting) return null;

  if (snapshot.kind === 'loop' && (heard.named || (since !== 'a question' && (snapshot.phase === 'running' || !busy)))) {
    const seconds = cadenceOf(said);
    if (seconds !== null) {
      if (seconds >= MIN_INTERVAL_S && seconds <= MAX_INTERVAL_S) return { action: 'interval', seconds };
      const now = snapshot.intervalSeconds ? ` This one still runs ${spokenEvery(snapshot.intervalSeconds)}.` : '';
      return { action: 'none', problem: `A loop can run from every 10 seconds to every 24 hours.${now}` };
    }
  }
  return view.paused ? toPaused(snapshot, view, heard) : toWorking(snapshot, heard);
}

/** Said to a run that is on: working, or a loop between its runs, when "stop" to a busy agent or after its question is about that instead. */
function toWorking(run: RunnerSnapshot, { stages, said, named, since, busy }: Heard): RunnerReply | null {
  const running = run.phase === 'running';
  const endIt = read(said, END_IT);
  if (endIt && (running || (!busy && since === 'nothing')) && joinedBy(endIt, '.', ',', 'and', 'then') && stands(endIt)) return end(endIt.rest);
  const stop = read(said, WORDS[run.kind].stop);
  if (stop && (named || running || (!busy && since !== 'a question')) && pauseStands(stop.rest)) {
    const waits = /^(?:wait|hold on|let me)\b/.test(stop.rest) || (joinedBy(stop, 'and', 'then') && /\b(?:tomorrow|later|tonight)$/.test(stop.rest));
    if (waits || joinedBy(stop, '.', ',', 'but') || asksForReport(stop)) return pause({ more: !!stop.rest && !waits, timed: TIMED.test(stop.phrase) });
  }
  if (!running) return null;
  const wrap = read(said, WRAP_UP);
  if (wrap && joinedBy(wrap, '.', ',', 'and', 'then') && stands(wrap)) return pause({ more: true });
  return stages.some((stage) => HOLD_ON.test(stage)) ? pause() : null;
}

/** Said to a paused run, which may have a question of its own on screen. */
function toPaused(run: RunnerSnapshot, view: RunnerViewModel, { stages, said, since, busy }: Heard): RunnerReply | null {
  const asking = !!runnerAsk(run);
  // A blocked run asks something of its agent's, so there bare words are for the agent.
  const about: SaidSince = asking && !busy && !(run.reason === 'blocked' && run.checkpoint?.blocker) ? since : 'a question';
  const endIt = read(said, END_IT), stop = read(said, WORDS[run.kind].stopHere);
  if (endIt && joinedBy(endIt, '.', ',', 'and', 'then') && stands(endIt) && !busy && (about !== 'a question' || (!asking && since === 'nothing'))) return end(endIt.rest);
  if (about !== 'a question') {
    if (stop && (!stop.join || asksForReport(stop)) && stands(stop)) return end(stop.rest);
    const wrap = read(said, WRAP_UP);
    if (wrap && joinedBy(wrap, '.', ',', 'and', 'then') && stands(wrap)) return end(true);
  }
  // Once something else has been said, a "no" may be about that.
  if (about === 'nothing') {
    if (stages.some((stage) => NO.test(stage))) return end(false);
    if (REPORT.test(read(stages[0], NO_AND)?.rest ?? '')) return end(true);
  }
  // "Yes, but hold on" and "stop for now" leave it as it is.
  if (read(said, WORDS[run.kind].stop) || stages.some((stage) => HOLD_ON.test(stage))) return null;
  const goes = (about !== 'a question' && saysYes(stages)) || carriesOn(run.kind, said, since);
  if (view.canResume) return goes ? { action: 'resume' } : null;
  if (!goes && !MORE_ROOM.test(said)) return null;
  const more = moreRoom(run);
  return { action: 'none', problem: more ? `This ${run.kind} used up its limit. Press “Keep going with another ${more.amount}” to give it more.`
    : `This ${run.kind} used up its limit and can't be given more. End it and start again.` };
}

/** "Yes", or a yes with more words for the run's next turn: "yes, but skip the footer". */
function saysYes(stages: string[]): boolean {
  if (stages.some((stage) => YES.test(stage))) return true;
  const yes = read(stages[0], YES_AND), ok = read(stages[0], OK_AND);
  return !!(yes && stands(yes)) || !!(ok && joinedBy(ok, 'and', 'but', 'then') && stands(ok));
}

function carriesOn(kind: RunnerKind, said: string, since: SaidSince): boolean {
  const clear = read(said, WORDS[kind].carryOn), goesOn = read(said, CONTINUE), resumes = read(said, RESUME);
  if (clear) return stands(clear);
  if (goesOn) return since !== 'a question' && joinedBy(goesOn, 'and', 'but', 'then', 'until', 'till', 'without', 'this time', ...(since === 'nothing' ? ['.', ','] : [])) && stands(goesOn);
  return !!resumes && joinedBy(resumes, 'but', 'until', 'till', 'without', 'this time') && stands(resumes);
}

/** Whether the run can still take this instruction, asked again when it moved on in the meantime. */
export function replyStillFits(reply: RunnerReply, snapshot: RunnerSnapshot): boolean {
  const view = runnerView(snapshot, Date.now());
  if (!view || view.isTerminal) return false;
  switch (reply.action) {
    case 'resume': return view.canResume;
    case 'pause': return snapshot.phase === 'running' || snapshot.phase === 'scheduled';
    case 'interval': return snapshot.kind === 'loop';
    case 'end': return true;
    case 'none': return false;
  }
}
