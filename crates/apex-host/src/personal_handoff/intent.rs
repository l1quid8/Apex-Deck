//! What a handoff needs, read only from the human's own words.
//!
//! Pure and host-side. Nothing here reads model output or outside text: the
//! caller passes the verified human message and the saved names to match.

/// A saved agent: its id and the name the human knows it by now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Named {
    pub id: String,
    pub name: String,
}

/// Where the human asked the work to go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ThreadPick {
    Existing(String),
    New { title: Option<String> },
}

/// Result of resolving a thread mention in verified human text.
/// Preserves the difference between no destination mentioned (`Absent`) and an
/// explicit destination that could not be resolved (`Unresolved`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ThreadTarget {
    Absent,
    Unresolved,
    Picked(ThreadPick),
}

/// Complete thread routing analysis from verified human text, preserving
/// explicit exclusions separately from positive selections.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThreadIntent {
    pub target: ThreadTarget,
    pub excluded_threads: Vec<String>,
    pub excluded_new_thread: bool,
}

pub(in crate::personal_handoff) const RENAME_CUES: &[&str] = &[
    "rename it to ",
    "rename the thread to ",
    "rename the chat to ",
    "rename the conversation to ",
    "rename the room to ",
    "rename the title to ",
    "rename the name to ",
    "rename to ",
    "retitle it to ",
    "retitle the thread to ",
    "retitle the chat to ",
    "retitle the conversation to ",
    "retitle the room to ",
    "retitle the title to ",
    "retitle to ",
    "change the title to ",
    "change the name to ",
    "new title ",
    "title it ",
];

const TITLE_CUES: &[&str] = &[
    "call it ",
    "name it ",
    "title it ",
    "new title ",
    "called ",
    "named ",
    "titled ",
    "title:",
    "title ",
];

/// Lowercase with curly quotes and dashes folded, so matching is plain.
fn fold(text: &str) -> String {
    text.to_lowercase().replace(['’', '‘'], "'").replace(['‐', '‑', '–', '—'], "-")
}

/// Natural openers that turn the rest of the sentence into a request:
/// "lets create…", "i think we need a…", "can we get…".
const FRAMES: &[&str] = &[
    "i think we need to ", "i think we need ", "i think we should ", "we need to ", "we need ", "we should ",
    "let's ", "lets ", "let us ", "i want you to ", "i want ", "i'd like you to ", "i'd like ",
    "i would like you to ", "i would like ", "go ahead and ", "can we ", "could we ", "can you ", "could you ",
    "please ", "ok ", "okay ", "so ", "and ", "now ", "then ",
];

/// Frames that say the human wants something. Only these let a bare noun
/// phrase ("we need a new dev reload") count as work; a discourse lead-in
/// like "so a quick note…" or "ok a couple thoughts" does not.
const DESIRE: &[&str] = &[
    "i think we need to ", "i think we need ", "i think we should ", "we need to ", "we need ", "we should ",
    "i want ", "i'd like ", "i would like ",
];

const QUESTION: &[&str] = &[
    "tell me ", "explain ", "summarize ", "describe ", "what ", "what's ", "why ", "how ", "when ", "where ",
    "who ", "which ", "is ", "are ", "was ", "were ", "did ", "does ", "do you ", "have you ", "has ",
    "get me ", "give me ", "show me ", "remind me ",
];
const EXCLUDED: &[&str] = &[
    "if ", "suppose ", "imagine ", "don't ", "do not ", "never ", "wait", "stop", "cancel", "update me ",
    "thanks", "thank you", "no ", "not ", "looks ",
];

/// The request verbs and "get/put X on" frames that mean "start this".
const WORK: &[&str] = &[
    "clean up ", "check ", "do ", "handle ", "take ", "work ", "fix ", "review ", "build ", "implement ", "run ",
    "investigate ", "make ", "ask ", "assign ", "send ", "inspect ", "research ", "perform ", "create ", "finish ",
    "repair ", "edit ", "change ", "update ", "add ", "remove ", "delete ", "write ", "design ", "test ",
    "delegate ", "start ", "open ", "launch ", "spin up ", "have ", "tell ", "get ", "put ", "hand ", "give ",
    "kick off ", "set up ", "redo ", "rerun ", "a new ", "an new ", "a ", "an ", "new thread", "another ",
];

/// Personal-assistant work intent over the verified human text. Wider than
/// `human_requests_work` (which per-project ApexAgent shares), never narrower.
pub fn requests_work(text: &str) -> bool {
    if crate::assistant_delegation::human_requests_work(text) {
        return true;
    }
    let scoped = fold(crate::assistant_conversation::strip_leading_scope(text).trim());
    if scoped.is_empty() || scoped.starts_with(['"', '\'', '`', '“', '>']) || (scoped.trim_end().ends_with('?') && !asks_for_action(&scoped)) {
        return false;
    }
    if framed_work(&scoped) {
        return true;
    }
    // "In tiles/features we need…": a short scope with no comma. Try after
    // one, two or three scope words.
    if !["in ", "for ", "on "].iter().any(|p| scoped.starts_with(p)) {
        return false;
    }
    let words = scoped.split(' ').collect::<Vec<_>>();
    (2..=4.min(words.len().saturating_sub(1))).any(|skip| framed_work(&words[skip..].join(" ")))
}

fn framed_work(text: &str) -> bool {
    let mut rest = text.trim_start().to_owned();
    if EXCLUDED.iter().chain(QUESTION).any(|p| rest.starts_with(p)) {
        return false;
    }
    let mut framed = false;
    while let Some((frame, next)) = FRAMES.iter().find_map(|p| rest.strip_prefix(p).map(|n| (*p, n))) {
        framed |= DESIRE.contains(&frame);
        rest = next.trim_start().to_owned();
        if EXCLUDED.iter().chain(QUESTION).any(|p| rest.starts_with(p)) {
            return false;
        }
    }
    // "a new dev reload" or "a thread for…" only counts after a frame like
    // "we need"; on its own a bare noun phrase is just talk.
    WORK.iter().any(|p| rest.starts_with(p) && (framed || !matches!(*p, "a " | "an " | "a new " | "an new " | "another ")))
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum RequestKind {
    Excluded,
    Question,
    Possible,
}

pub(super) fn request_kind(text: &str) -> RequestKind {
    let scoped = fold(crate::assistant_conversation::strip_leading_scope(text).trim());
    let mut rest = scoped.as_str();
    while let Some(next) = FRAMES.iter().find_map(|p| rest.strip_prefix(p)) {
        rest = next.trim_start();
    }
    if scoped.is_empty() || scoped.starts_with(['"', '\'', '`', '“', '>'])
        || rest.starts_with(['"', '\'', '`', '“', '>'])
        || EXCLUDED.iter().any(|p| scoped.starts_with(p) || rest.starts_with(p))
        || matches!(scoped.trim_end_matches(['.', '!']), "ok" | "okay" | "cool" | "nice" | "great" | "got it" | "lol" | "hmm")
    {
        RequestKind::Excluded
    } else if (scoped.trim_end().ends_with('?') && !asks_for_action(&scoped))
        || QUESTION.iter().any(|p| scoped.starts_with(p) || rest.starts_with(p))
    {
        RequestKind::Question
    } else {
        RequestKind::Possible
    }
}

pub fn clearly_not_work(text: &str) -> bool {
    request_kind(text) != RequestKind::Possible
}

pub(super) fn mentions_worker(text: &str, agents: &[Named]) -> bool {
    let text = fold(text);
    agents.iter().any(|a| phrase_occurs(&text, &fold(&a.name)) || phrase_occurs(&text, &fold(&a.id)))
}

/// The object of the handoff is an earlier topic, not a thread or a worker.
/// This only requests a read-only interpretation. It never authorizes work.
pub(super) fn refers_to_task(text: &str) -> bool {
    let text = fold(text);
    ["assign", "delegate", "hand", "pass", "send"].iter().any(|verb| {
        text.match_indices(verb).any(|(at, matched)| {
            if text[..at].ends_with(char::is_alphanumeric) {
                return false;
            }
            let Some(rest) = text[at + matched.len()..].strip_prefix(char::is_whitespace) else {
                return false;
            };
            let mut words = rest.split_whitespace().map(|w| w.trim_end_matches(['.', '!', '?', ',']));
            matches!((*verb, words.next(), words.next()),
                ("assign" | "delegate", Some("it" | "this" | "that"), None | Some("to"))
                | (_, Some("it" | "this" | "that"), Some("off" | "over" | "on" | "along" | "to"))
                | (_, Some("off" | "over"), Some("it" | "this" | "that")))
                && !is_negated_before(&text, at)
        })
    })
}

/// True when verified human text contains a non-negated anaphoric back-reference
/// to a recent thread or worker ("have him ... in that thread", "put her on it
/// in there") so the initial-handoff interpreter can resolve it against catalog.
pub(super) fn references_prior_context(text: &str) -> bool {
    const PHRASES: &[&str] = &[
        "that thread",
        "this thread",
        "same thread",
        "the thread",
        "that conversation",
        "this conversation",
        "same conversation",
        "the conversation",
        "that chat",
        "this chat",
        "same chat",
        "in there",
        "over there",
        "back there",
        "there too",
        "there as well",
        "there again",
        "have him",
        "have her",
        "have them",
        "ask him",
        "ask her",
        "ask them",
        "get him",
        "get her",
        "get them",
        "tell him",
        "tell her",
        "tell them",
        "let him",
        "let her",
        "let them",
        "put him",
        "put her",
        "put them",
        "send him",
        "send her",
        "send them",
        "use him",
        "use her",
        "use them",
        "assign him",
        "assign her",
        "assign them",
    ];
    let folded = fold(text);
    PHRASES.iter().any(|phrase| {
        folded.match_indices(phrase).any(|(at, found)| {
            let end = at + found.len();
            let before = folded[..at].chars().next_back();
            let after = folded[end..].chars().next();
            before.is_none_or(|c| !c.is_alphanumeric())
                && after.is_none_or(|c| !c.is_alphanumeric())
                && !is_negated_before(&folded, at)
        })
    })
}

/// "Can you…/could we…?" asks for action even with a question mark.
fn asks_for_action(text: &str) -> bool {
    ["can you ", "could you ", "can we ", "could we ", "will you ", "would you "].iter().any(|p| text.starts_with(p))
}

/// Words that put the agents after them on the job.
const ASSIGN: &[&str] = &["with", "use", "using", "have", "ask", "get", "put", "assign", "to", "let", "add", "include", "tell"];
/// Words before "by" that introduce a task assignee ("review by Methos",
/// "handled by Opussy") rather than a source attribution ("written by Methos",
/// "feedback by Methos").
const BY_ASSIGN_PRECEDERS: &[&str] = &[
    "done", "handled", "reviewed", "review", "checked", "check", "inspected", "inspection",
    "fixed", "fix", "built", "run", "executed", "performed", "taken", "audited", "audit",
    "investigated", "tested", "implemented", "pass", "work", "worked",
];
/// Words before "to" that introduce a source or comparison rather than assignment
/// ("according to Methos", "compared to Opussy").
const NON_ASSIGN_TO_PRECEDERS: &[&str] = &[
    "according", "compared", "similar", "thanks", "due", "prior", "referring", "reference",
    "replying", "responding", "related", "relative", "back", "up", "next", "close",
];
/// Words that keep a list of agents going.
const JOIN: &[&str] = &["and", "&", "+", "plus", "also"];
/// Words that take the next agent off the job.
const NEGATE: &[&str] = &["not", "never", "without", "except", "dont", "don't", "no", "skip", "skipping", "avoid", "avoiding"];

/// Agents the human put on the job, in the order they named them.
///
/// A name counts only with assignment framing ("with Opussy", "get Opussy and
/// Methos on…", "@opussy"), so "fix the null check" does not name Null and
/// "have Opussy fix what Negron broke" names only Opussy. A negated name
/// ("not Negron", "don't use Negron") is skipped. When `bare` is true the
/// message is an answer to "who should work on it?", so plain names count.
pub fn named_workers(text: &str, agents: &[Named], bare: bool) -> Vec<String> {
    let folded = fold(text);
    let tokens = tokenize(&folded);
    let mut out = Vec::<String>::new();
    let mut listing = bare;
    let mut negated = false;
    let mut index = 0;
    while index < tokens.len() {
        let (word, at_sign) = &tokens[index];
        if let Some((id, used)) = agent_at(&tokens, index, agents) {
            let for_agent_to = !listing
                && !negated
                && index > 0
                && tokens[index - 1].0 == "for"
                && tokens
                    .get(index + used)
                    .is_some_and(|(w, _)| w == "to");
            if (listing || *at_sign || for_agent_to) && !negated && !out.contains(&id) {
                out.push(id);
            }
            negated = false;
            index += used;
            continue;
        }
        if NEGATE.contains(&word.as_str()) {
            negated = true;
            listing = false;
        } else if word == "by" {
            let prev = index.checked_sub(1).map(|i| tokens[i].0.as_str());
            if prev.is_some_and(|w| BY_ASSIGN_PRECEDERS.contains(&w)) {
                listing = !negated;
            } else {
                listing = false;
                negated = false;
            }
        } else if word == "to"
            && index
                .checked_sub(1)
                .is_some_and(|i| NON_ASSIGN_TO_PRECEDERS.contains(&tokens[i].0.as_str()))
        {
            listing = false;
            negated = false;
        } else if ASSIGN.contains(&word.as_str()) {
            listing = !negated;
            // "don't use Negron": the negation carries through the verb.
        } else if word == "," {
            // A comma keeps comma-separated lists going ("with Opussy, Methos,
            // and Negron" or "not Opussy, Methos, or Negron"), but resets
            // negation after a standalone "no," or before a new positive clause
            // ("no, use Negron", "not Methos, use Opussy").
            let after_no = index > 0
                && matches!(tokens[index - 1].0.as_str(), "no" | "nope" | "nah");
            let before_positive_clause = tokens.get(index + 1).is_some_and(|(w, _)| {
                ASSIGN.contains(&w.as_str())
                    || matches!(
                        w.as_str(),
                        "keep"
                            | "stick"
                            | "stay"
                            | "make"
                            | "switch"
                            | "change"
                            | "swap"
                            | "go"
                            | "try"
                            | "pick"
                            | "choose"
                            | "give"
                            | "hand"
                            | "i"
                            | "let's"
                            | "lets"
                            | "we"
                            | "just"
                    )
            });
            if negated && (after_no || before_positive_clause) {
                negated = false;
                listing = false;
            }
        } else if JOIN.contains(&word.as_str()) {
            // Keeps the current list (or negation) going.
        } else {
            listing = false;
            negated = false;
        }
        index += 1;
    }
    if out.is_empty() && bare {
        if let Some(ids) = bare_assignment_workers(text, agents) {
            return ids;
        }
    }
    out
}

/// Extract explicit worker IDs from a short bare or casual-correction reply
/// ("Methos", "use Methos", "actually, make that Methos", "wait, switch to Opussy and Methos").
/// Every remaining name segment must match a saved agent via `bare_choice`.
pub(in crate::personal_handoff) fn bare_assignment_workers(
    text: &str,
    agents: &[Named],
) -> Option<Vec<String>> {
    let mut part = text.trim().trim_end_matches(['.', '!']).trim();
    if part.is_empty() || part.contains('?') {
        return None;
    }
    let lower = part.to_ascii_lowercase();
    let mut requires_explicit_cue = false;
    let mut matched_lead = false;
    for lead in [
        "on second thought,",
        "on second thought ",
        "no wait,",
        "no wait ",
        "actually,",
        "actually ",
        "instead,",
        "instead ",
        "wait,",
        "wait ",
        "hmm,",
        "hmm ",
        "okay,",
        "okay ",
        "ok,",
        "ok ",
        "oh,",
        "oh ",
    ] {
        if lower.starts_with(lead) {
            part = part[lead.len()..].trim();
            matched_lead = true;
            break;
        }
    }
    if !matched_lead {
        for lead in ["no,", "nah,", "nope,"] {
            if lower.starts_with(lead) {
                part = part[lead.len()..].trim();
                requires_explicit_cue = true;
                break;
            }
        }
    }
    let lower = part.to_ascii_lowercase().replace('’', "'");
    let mut matched_cue = false;
    for cue in [
        "let's switch back to ",
        "lets switch back to ",
        "let's go back to ",
        "lets go back to ",
        "let's go with ",
        "lets go with ",
        "let's stick with ",
        "lets stick with ",
        "let's stay with ",
        "lets stay with ",
        "let's use ",
        "lets use ",
        "let's try ",
        "lets try ",
        "switch back to ",
        "change back to ",
        "go back to ",
        "back to ",
        "switch it to ",
        "switch that to ",
        "change it to ",
        "change that to ",
        "give it to ",
        "hand it to ",
        "stick with ",
        "stay with ",
        "just use ",
        "make that ",
        "make it ",
        "switch to ",
        "change to ",
        "go with ",
        "swap to ",
        "swap in ",
        "i meant ",
        "i want ",
        "choose ",
        "with ",
        "keep ",
        "just ",
        "pick ",
        "use ",
        "try ",
        "ask ",
    ] {
        if lower.starts_with(cue) {
            let cut = part
                .char_indices()
                .nth(cue.chars().count())
                .map(|(i, _)| i)
                .unwrap_or(part.len());
            part = part[cut..].trim();
            matched_cue = true;
            break;
        }
    }
    if requires_explicit_cue && !matched_cue {
        return None;
    }
    loop {
        let lower_tail = part.to_ascii_lowercase();
        let trimmed = [", please", " please", ", instead", " instead"]
            .iter()
            .find_map(|suffix| {
                lower_tail
                    .strip_suffix(*suffix)
                    .map(|_| part[..part.len() - suffix.len()].trim())
            });
        match trimmed {
            Some(next) if next.len() < part.len() => part = next,
            _ => break,
        }
    }
    if part.is_empty() {
        return None;
    }
    let mut out = Vec::new();
    for segment in part
        .split([',', '+', '&'])
        .flat_map(|p| p.split(" and "))
        .flat_map(|p| p.split(" AND "))
        .flat_map(|p| p.split(" And "))
    {
        let name = segment.trim().trim_start_matches('@');
        if name.is_empty() {
            continue;
        }
        let id = bare_choice(name, agents)?;
        if !out.contains(&id) {
            out.push(id);
        }
    }
    (!out.is_empty()).then_some(out)
}

/// Agents the human explicitly rejected or excluded ("don't use Methos",
/// "not Methos", "without Methos", "skip agent Methos", "leave Methos out").
/// Thread-framed mentions ("not in the Methos thread", "don't add it to the
/// Methos thread", "keep it out of the Methos thread") are excluded.
pub fn negated_workers(text: &str, agents: &[Named]) -> Vec<String> {
    let clean = super::language::strip_quoted_speech(text);
    let folded = fold(&clean);
    let tokens = tokenize(&folded);
    let mut out = Vec::<String>::new();
    let mut negated = false;
    let mut index = 0;
    while index < tokens.len() {
        let (word, _) = &tokens[index];
        if let Some((id, used)) = agent_at(&tokens, index, agents) {
            let followed_by_thread = tokens
                .get(index + used)
                .is_some_and(|(w, _)| matches!(w.as_str(), "thread" | "conversation" | "chat" | "room"));
            let preceded_by_thread_cue = index > 0
                && matches!(
                    tokens[index - 1].0.as_str(),
                    "called" | "named" | "titled" | "thread" | "conversation" | "chat" | "room"
                );
            let left_out = tokens
                .get(index + used)
                .is_some_and(|(w, _)| w == "out")
                && tokens[index.saturating_sub(4)..index]
                    .iter()
                    .any(|(w, _)| matches!(w.as_str(), "leave" | "leaving" | "keep" | "keeping"));
            if (negated || left_out)
                && !followed_by_thread
                && !preceded_by_thread_cue
                && !out.contains(&id)
            {
                out.push(id);
            }
            index += used;
            continue;
        }
        if NEGATE.contains(&word.as_str())
            || matches!(word.as_str(), "drop" | "dropping" | "remove" | "removing" | "omit" | "omitting")
        {
            negated = true;
        } else if ASSIGN.contains(&word.as_str())
            || matches!(
                word.as_str(),
                "agent"
                    | "agents"
                    | "worker"
                    | "workers"
                    | "assistant"
                    | "assistants"
                    | "give"
                    | "hand"
                    | "send"
                    | "pass"
                    | "delegate"
                    | "route"
                    | "leave"
                    | "leaving"
                    | "out"
                    | "it"
                    | "this"
                    | "that"
                    | "the"
            )
        {
            // Negation carries through assignment framing ("don't use Methos",
            // "don't assign it to Methos", "skip agent Methos", "leave out Methos").
        } else if word == "," {
            let after_no = index > 0
                && matches!(tokens[index - 1].0.as_str(), "no" | "nope" | "nah");
            let continues_list = !after_no
                && tokens.get(index + 1).is_some_and(|(w, _)| {
                    matches!(w.as_str(), "or" | "nor" | "and" | "&")
                        || agent_at(&tokens, index + 1, agents).is_some()
                });
            if !continues_list {
                negated = false;
            }
        } else if JOIN.contains(&word.as_str()) || matches!(word.as_str(), "or" | "nor") {
            // Compound exclusion ("not Methos or Negron", "not Opussy, Methos, or Negron").
        } else {
            negated = false;
        }
        index += 1;
    }
    for agent in agents {
        let name = fold(&agent.name);
        if name.is_empty() || out.contains(&agent.id) {
            continue;
        }
        let excluded = folded.match_indices(&name).any(|(at, found)| {
            let end = at + found.len();
            let before = folded[..at].chars().next_back();
            let after = folded[end..].chars().next();
            before.is_none_or(|c| !c.is_alphanumeric())
                && after.is_none_or(|c| !c.is_alphanumeric())
                && !explicitly_thread_framed(&folded, at, end)
                && !thread_framed(&folded, at, end)
                && is_negated_before(&folded, at)
        });
        if excluded {
            out.push(agent.id.clone());
        }
    }
    out
}

/// Existing threads explicitly excluded ("not in the Methos thread",
/// "don't reuse the Methos thread", "don't post it in the Methos thread").
#[cfg(test)]
pub fn negated_threads(text: &str, threads: &[Named]) -> Vec<String> {
    thread_intent(text, threads).excluded_threads
}

/// Projects explicitly excluded ("not in hem", "instead of hem").
/// Strips thread titles first and ignores explicit thread references
/// ("not in the hem thread"), while keeping bare "not in hem".
pub fn negated_projects(text: &str, projects: &[Named]) -> Vec<String> {
    let clean = strip_title_spans(text, projects);
    let folded = fold(&clean);
    let mut out = Vec::new();
    for project in projects {
        let name = fold(project.name.trim());
        if name.is_empty() || out.contains(&project.id) {
            continue;
        }
        let excluded = folded.match_indices(&name).any(|(at, found)| {
            let end = at + found.len();
            let before = folded[..at].chars().next_back();
            let after = folded[end..].chars().next();
            before.is_none_or(|c| !c.is_alphanumeric())
                && after.is_none_or(|c| !c.is_alphanumeric())
                && !explicitly_thread_framed(&folded, at, end)
                && is_negated_before(&folded, at)
        });
        if excluded {
            out.push(project.id.clone());
        }
    }
    out
}

/// Words with a flag for a leading "@". Commas are their own token.
fn tokenize(text: &str) -> Vec<(String, bool)> {
    let mut out = Vec::new();
    let mut word = String::new();
    let mut at = false;
    let flush = |word: &mut String, at: &mut bool, out: &mut Vec<(String, bool)>| {
        if !word.is_empty() {
            out.push((std::mem::take(word), *at));
        }
        *at = false;
    };
    for c in text.chars() {
        if c.is_alphanumeric() || c == '\'' || c == '_' || c == '-' {
            word.push(c);
        } else if c == '@' && word.is_empty() {
            at = true;
        } else {
            flush(&mut word, &mut at, &mut out);
            if matches!(c, ',' | '&' | '+') {
                out.push((c.to_string(), false));
            } else if matches!(c, '.' | ';' | ':' | '!' | '?' | '\n') {
                out.push((".".into(), false));
            }
        }
    }
    flush(&mut word, &mut at, &mut out);
    out.iter_mut().for_each(|(w, _)| *w = w.trim_matches(['\'', '-']).to_owned());
    out.retain(|(w, _)| !w.is_empty());
    out
}

/// The agent whose (possibly multi-word) name starts at `index`, and how many
/// tokens it used. Current display names win; an id only counts when no
/// display name already claims that word.
fn agent_at(tokens: &[(String, bool)], index: usize, agents: &[Named]) -> Option<(String, usize)> {
    let mut best: Option<(String, usize)> = None;
    for agent in agents {
        let name = tokenize(&fold(&agent.name)).into_iter().map(|(w, _)| w).collect::<Vec<_>>();
        if !name.is_empty() && tokens.len() >= index + name.len()
            && tokens[index..index + name.len()].iter().map(|(w, _)| w).eq(name.iter())
        {
            if best.as_ref().is_some_and(|(_, used)| name.len() < *used) {continue}
            if let Some((id, used)) = &mut best {
                if *used == name.len() && *id != agent.id { id.clear(); continue; }
            }
            best = Some((agent.id.clone(), name.len()));
        }
    }
    if best.is_some() {
        return best.filter(|(id,_)| !id.is_empty());
    }
    let word = &tokens[index].0;
    let by_id = agents.iter().filter(|a| fold(&a.id) == *word).collect::<Vec<_>>();
    let shadowed = agents.iter().any(|a| fold(&a.name) == *word);
    (by_id.len() == 1 && !shadowed).then(|| (by_id[0].id.clone(), 1))
}

#[derive(Debug, Clone)]
struct ExistingRef {
    span: (usize, usize),
    thread_id: Option<String>,
    negated: bool,
}

fn overlaps_any(span: (usize, usize), claimed: &[(usize, usize)]) -> bool {
    claimed.iter().any(|&(s, e)| span.0 < e && s < span.1)
}

fn exact_thread_id(candidate: &str, threads: &[Named]) -> Option<String> {
    let want = fold(candidate.trim());
    if want.is_empty() {
        return None;
    }
    let found = threads
        .iter()
        .filter(|t| fold(&t.name) == want)
        .collect::<Vec<_>>();
    (found.len() == 1).then(|| found[0].id.clone())
}

fn match_existing_unquoted_after_cue(raw: &str, threads: &[Named]) -> Option<(String, usize)> {
    const CONTINUATIONS: &[&str] = &[
        "in", "into", "inside", "under", "for", "with", "using", "without", "instead", "rather",
        "and", "but", "or", "please", "not", "no", "don't", "dont",
    ];
    let folded = fold(raw.trim_start());
    let mut matches: Vec<(&Named, usize)> = Vec::new();
    for t in threads {
        let name = fold(&t.name);
        if name.is_empty() {
            continue;
        }
        let Some(rest) = folded.strip_prefix(&name) else {
            continue;
        };
        if rest.is_empty() {
            matches.push((t, name.len()));
            continue;
        }
        if rest.chars().next().is_some_and(char::is_alphanumeric) {
            continue;
        }
        let next_word = rest
            .split(|c: char| !c.is_alphanumeric() && c != '\'')
            .find(|w| !w.is_empty());
        if next_word.is_none_or(|w| CONTINUATIONS.contains(&w)) {
            matches.push((t, name.len()));
        }
    }
    let longest = matches.iter().map(|(_, len)| *len).max()?;
    let best = matches
        .into_iter()
        .filter(|(_, len)| *len == longest)
        .collect::<Vec<_>>();
    (best.len() == 1).then(|| (best[0].0.id.clone(), best[0].1))
}

fn is_new_thread_noun_prefix(before: &str) -> bool {
    let clause = before
        .rsplit(['.', ';', '!', '?', '\n', ','])
        .next()
        .unwrap_or(before);
    let words: Vec<&str> = clause
        .split(|c: char| !c.is_alphanumeric() && c != '\'')
        .filter(|w| !w.is_empty())
        .collect();
    let Some(&last) = words.last() else {
        return false;
    };
    matches!(last, "new" | "fresh" | "separate" | "own" | "another" | "a" | "an")
}

fn is_new_thread_title_prefix(before: &str) -> bool {
    let clause = before
        .rsplit(['.', ';', '!', '?', '\n', ','])
        .next()
        .unwrap_or(before);
    let words: Vec<&str> = clause
        .split(|c: char| !c.is_alphanumeric() && c != '\'')
        .filter(|w| !w.is_empty())
        .collect();
    if words.len() >= 2
        && words[words.len() - 1] == "it"
        && matches!(words[words.len() - 2], "call" | "name" | "title")
    {
        return true;
    }
    let Some(cue_idx) = words
        .len()
        .checked_sub(1)
        .filter(|&i| matches!(words[i], "called" | "named" | "titled"))
    else {
        return false;
    };
    let prev = &words[..cue_idx];
    if prev
        .last()
        .is_some_and(|w| matches!(*w, "thread" | "conversation" | "chat" | "room" | "one"))
    {
        let mods = &prev[prev.len().saturating_sub(4)..prev.len() - 1];
        return mods
            .iter()
            .any(|w| matches!(*w, "new" | "fresh" | "separate" | "own" | "another" | "a" | "an"));
    }
    false
}

fn has_destination_cue_before_noun(before: &str) -> bool {
    let clause = before
        .rsplit(['.', ';', '!', '?', '\n', ','])
        .next()
        .unwrap_or(before);
    let words: Vec<&str> = clause
        .split(|c: char| !c.is_alphanumeric() && c != '\'')
        .filter(|w| !w.is_empty())
        .collect();
    let Some(&last) = words.last() else {
        return false;
    };
    let tail = &words[words.len().saturating_sub(4)..];
    if matches!(
        last,
        "in" | "into" | "inside" | "use" | "using" | "reuse" | "reusing" | "continue" | "continuing"
    ) {
        return true;
    }
    if matches!(
        last,
        "the" | "that" | "this" | "existing" | "same" | "other" | "previous" | "original" | "older" | "our" | "my"
    ) {
        return tail.iter().any(|w| {
            matches!(
                *w,
                "in" | "into"
                    | "inside"
                    | "use"
                    | "using"
                    | "reuse"
                    | "reusing"
                    | "continue"
                    | "continuing"
                    | "to"
            )
        });
    }
    false
}

fn find_matching_open_quote(before: &str, close_ch: char) -> Option<usize> {
    let open_ch = match close_ch {
        '”' => '“',
        '’' => '‘',
        '"' | '\'' | '`' => close_ch,
        _ => return None,
    };
    let without_close = &before[..before.len() - close_ch.len_utf8()];
    without_close.char_indices().rev().find_map(|(i, c)| {
        if c != open_ch {
            return None;
        }
        if matches!(open_ch, '\'' | '‘')
            && without_close[..i]
                .chars()
                .next_back()
                .is_some_and(char::is_alphanumeric)
        {
            return None;
        }
        Some(i)
    })
}

fn extract_existing_thread_refs(clean: &str, folded: &str, threads: &[Named]) -> Vec<ExistingRef> {
    const DETERMINERS: &[&str] = &[
        "the", "that", "this", "these", "those", "a", "an", "my", "our", "your", "its",
        "existing", "same", "other", "another", "previous", "original", "older",
        "current", "active", "prior", "earlier", "old", "last", "next",
        "first", "second", "third", "new", "fresh", "separate", "own", "brand",
    ];
    const PRE_MATCH_CUES: &[&str] = &[
        "the", "that", "this", "existing", "same", "other", "previous", "original", "older",
        "old", "our", "my", "in", "into", "inside", "to", "on", "at", "use", "using", "reuse",
        "reusing", "continue", "continuing", "avoid", "avoiding", "skip", "skipping", "keep",
        "not", "no", "never", "without", "called", "named", "titled",
    ];
    const TECHNICAL_THREAD_TERMS: &[&str] = &[
        "main", "ui", "worker", "background", "render", "rendering", "event", "io",
        "network", "audio", "single", "multi", "parent", "child", "helper", "daemon",
        "host", "pool", "local", "global", "blocking", "async",
    ];
    const UNQUOTED_AFTER_NOUN_STOPS: &[&str] = &[
        "in", "into", "inside", "under", "for", "with", "using", "without", "to", "on", "at",
        "of", "from", "about", "and", "or", "but", "not", "no", "instead", "rather", "that",
        "which", "when", "where", "if", "as", "by", "is", "was", "are", "were", "be", "has",
        "have", "had", "will", "would", "should", "could", "can", "called", "named", "titled",
        "history", "summary", "list", "safety", "pool", "id", "title", "name",
    ];

    let mut refs: Vec<ExistingRef> = Vec::new();
    let mut claimed: Vec<(usize, usize)> = Vec::new();

    // Pattern 2b: "[existing/the/...] (thread|conversation|chat|room|one) (called|named|titled) <TITLE>"
    for cue in ["called ", "named ", "titled "] {
        for (at, _) in folded.match_indices(cue) {
            if folded[..at].ends_with(|c: char| c.is_alphanumeric())
                || !is_existing_thread_prefix(&folded[..at])
            {
                continue;
            }
            let after = &folded[at + cue.len()..];
            let trimmed = after.trim_start();
            let val_start = at + cue.len() + (after.len() - trimmed.len());
            let negated = is_negated_before(folded, at);
            if let Some((inner, tail)) = super::language::quoted(trimmed) {
                let span_end = folded.len() - tail.len();
                let span = (at, span_end);
                let thread_id = exact_thread_id(inner, threads);
                claimed.push(span);
                if thread_id.is_some() || !negated {
                    refs.push(ExistingRef { span, thread_id, negated });
                }
            } else {
                let clause_end = trimmed
                    .char_indices()
                    .find(|(i, c)| {
                        matches!(c, ',' | ';' | '\n' | '!' | '?')
                            || *c == '.'
                                && trimmed[i + 1..]
                                    .chars()
                                    .next()
                                    .is_none_or(char::is_whitespace)
                    })
                    .map(|(i, _)| i)
                    .unwrap_or(trimmed.len());
                let raw = trimmed[..clause_end].trim_end();
                if raw.is_empty() {
                    continue;
                }
                let matched = match_existing_unquoted_after_cue(raw, threads);
                let span_end = val_start + matched.as_ref().map_or(raw.len(), |(_, len)| *len);
                let span = (at, span_end);
                claimed.push(span);
                let thread_id = matched.map(|(id, _)| id);
                if thread_id.is_some() || !negated {
                    refs.push(ExistingRef { span, thread_id, negated });
                }
            }
        }
    }

    // Pattern 2c: "(thread|conversation|chat|room) “<TITLE>”" or "in (thread|conversation|chat|room) <Title>"
    for noun in ["thread", "conversation", "chat", "room"] {
        for (noun_at, found) in folded.match_indices(noun) {
            let noun_end = noun_at + found.len();
            if overlaps_any((noun_at, noun_end), &claimed)
                || folded[..noun_at].chars().next_back().is_some_and(char::is_alphanumeric)
                || folded[noun_end..].chars().next().is_some_and(char::is_alphanumeric)
                || is_new_thread_noun_prefix(&folded[..noun_at])
            {
                continue;
            }
            let after = &folded[noun_end..];
            let trimmed = after.trim_start_matches([' ', '\t']);
            if trimmed.starts_with("called ")
                || trimmed.starts_with("named ")
                || trimmed.starts_with("titled ")
            {
                continue;
            }
            let val_start = noun_end + (after.len() - trimmed.len());
            if let Some((inner, tail)) = super::language::quoted(trimmed) {
                let span_end = folded.len() - tail.len();
                let span = (noun_at, span_end);
                let negated = is_negated_before(folded, noun_at);
                let thread_id = exact_thread_id(inner, threads);
                claimed.push(span);
                if thread_id.is_some() || !negated {
                    refs.push(ExistingRef { span, thread_id, negated });
                }
                continue;
            }
            if has_destination_cue_before_noun(&folded[..noun_at]) {
                let clause_end = trimmed
                    .char_indices()
                    .find(|(i, c)| {
                        matches!(c, ',' | ';' | '\n' | '!' | '?')
                            || *c == '.'
                                && trimmed[i + 1..]
                                    .chars()
                                    .next()
                                    .is_none_or(char::is_whitespace)
                    })
                    .map(|(i, _)| i)
                    .unwrap_or(trimmed.len());
                let raw = trimmed[..clause_end].trim_end();
                if raw.is_empty() {
                    continue;
                }
                if let Some((id, matched_len)) = match_existing_unquoted_after_cue(raw, threads) {
                    let span = (noun_at, val_start + matched_len);
                    let negated = is_negated_before(folded, noun_at);
                    claimed.push(span);
                    refs.push(ExistingRef { span, thread_id: Some(id), negated });
                    continue;
                }
                let first_word = raw
                    .split(|c: char| !c.is_alphanumeric() && c != '\'' && c != '-')
                    .next()
                    .unwrap_or_default();
                if !first_word.is_empty() && !UNQUOTED_AFTER_NOUN_STOPS.contains(&first_word) {
                    // Check for a capitalized title word immediately after the noun in original case
                    // (e.g. "in thread Missing in apex-deck").
                    let clean_lower = clean.to_ascii_lowercase();
                    let has_capitalized_after_noun = clean_lower.match_indices(noun).any(|(pos, f)| {
                        let rest = clean[pos + f.len()..].trim_start_matches([' ', '\t']);
                        let word = rest
                            .split(|c: char| !c.is_alphanumeric() && c != '\'' && c != '-')
                            .next()
                            .unwrap_or_default();
                        word.eq_ignore_ascii_case(first_word)
                            && word.chars().next().is_some_and(char::is_uppercase)
                    });
                    if has_capitalized_after_noun {
                        let span = (noun_at, val_start + raw.len());
                        let negated = is_negated_before(folded, noun_at);
                        claimed.push(span);
                        if !negated {
                            refs.push(ExistingRef { span, thread_id: None, negated: false });
                        }
                    }
                }
            }
        }
    }

    // Pattern 2a: "[cue/determiner] <TITLE> (thread|conversation|chat|room)"
    for noun in ["thread", "conversation", "chat", "room"] {
        for (noun_at, found) in folded.match_indices(noun) {
            let noun_end = noun_at + found.len();
            if overlaps_any((noun_at, noun_end), &claimed)
                || folded[..noun_at].chars().next_back().is_some_and(char::is_alphanumeric)
                || folded[noun_end..].chars().next().is_some_and(char::is_alphanumeric)
            {
                continue;
            }
            let clause_start = folded[..noun_at]
                .rfind(['.', '!', '?', '\n', ',', ';'])
                .map_or(0, |i| i + 1);
            let clause = &folded[clause_start..noun_at];
            let before_trimmed = clause.trim_end();
            if before_trimmed.is_empty() {
                continue;
            }

            // Subcase 2a-quoted: e.g. `in the “Missing” thread`, `in the “Methos” thread`
            if let Some(close_ch) = before_trimmed
                .chars()
                .next_back()
                .filter(|c| matches!(c, '”' | '’' | '"' | '\'' | '`'))
            {
                if let Some(open_rel) = find_matching_open_quote(before_trimmed, close_ch) {
                    let open_abs = clause_start + open_rel;
                    let open_ch = before_trimmed[open_rel..].chars().next().unwrap();
                    let inner = &before_trimmed
                        [open_rel + open_ch.len_utf8()..before_trimmed.len() - close_ch.len_utf8()];
                    if !inner.trim().is_empty() && !is_new_thread_noun_prefix(&folded[..open_abs]) {
                        let span = (open_abs, noun_end);
                        let negated = is_negated_before(folded, open_abs);
                        let thread_id = exact_thread_id(inner, threads);
                        claimed.push(span);
                        if thread_id.is_some() || !negated {
                            refs.push(ExistingRef { span, thread_id, negated });
                        }
                        continue;
                    }
                }
            }

            // Collect word spans in the clause before `noun_at`.
            let mut word_spans: Vec<(usize, usize, &str)> = Vec::new();
            let mut word_start: Option<usize> = None;
            for (i, ch) in clause.char_indices() {
                if ch.is_alphanumeric() || ch == '\'' || ch == '-' || ch == '_' || ch == '#' {
                    if word_start.is_none() {
                        word_start = Some(i);
                    }
                } else if let Some(s) = word_start.take() {
                    let w = clause[s..i].trim_matches(['\'', '-']);
                    if !w.is_empty() {
                        word_spans.push((clause_start + s, clause_start + i, w));
                    }
                }
            }
            if let Some(s) = word_start {
                let w = clause[s..].trim_matches(['\'', '-']);
                if !w.is_empty() {
                    word_spans.push((clause_start + s, clause_start + clause.len(), w));
                }
            }
            if word_spans.is_empty() {
                continue;
            }

            // Subcase 2a-i: Check known threads ending right at `before_trimmed`,
            // preceded immediately by a determiner/cue (not an unrelated title word
            // like "Methos" in "Methos follow-up" or "or" in "Methos or Cedar Work").
            let mut known_matches: Vec<(&Named, usize)> = Vec::new();
            for t in threads {
                let name = fold(&t.name);
                if name.is_empty() || !before_trimmed.ends_with(&name) {
                    continue;
                }
                let rel_start = before_trimmed.len() - name.len();
                let match_start = clause_start + rel_start;
                if before_trimmed[..rel_start]
                    .chars()
                    .next_back()
                    .is_some_and(char::is_alphanumeric)
                {
                    continue;
                }
                let prev_word = word_spans
                    .iter()
                    .rev()
                    .find(|(_, e, _)| *e <= match_start)
                    .map(|(_, _, w)| *w);
                if prev_word.is_none_or(|w| PRE_MATCH_CUES.contains(&w)) {
                    known_matches.push((t, match_start));
                }
            }
            if let Some(longest_len) = known_matches.iter().map(|(t, _)| t.name.len()).max() {
                let best = known_matches
                    .into_iter()
                    .filter(|(t, _)| t.name.len() == longest_len)
                    .collect::<Vec<_>>();
                let match_start = best[0].1;
                let span = (match_start, noun_end);
                let negated = is_negated_before(folded, match_start);
                claimed.push(span);
                let thread_id = (best.len() == 1).then(|| best[0].0.id.clone());
                if thread_id.is_some() || !negated {
                    refs.push(ExistingRef { span, thread_id, negated });
                }
                continue;
            }

            // Subcase 2a-ii: Unmatched explicit destination before noun
            // (e.g. "in the Missing thread", "in the Methos follow-up thread",
            // "in the Methos or Cedar Work thread").
            // If the word immediately before the noun is a generic determiner
            // ("new thread", "the thread", "existing thread"), there is no title
            // before this noun.
            if word_spans
                .last()
                .is_some_and(|(_, _, w)| DETERMINERS.contains(w))
            {
                continue;
            }
            let prev_noun_pos = word_spans
                .iter()
                .rposition(|(_, _, w)| matches!(*w, "thread" | "conversation" | "chat" | "room"));
            let has_prior_dest_cue = prev_noun_pos.is_some_and(|p| {
                word_spans[..p].iter().any(|(_, _, w)| {
                    matches!(
                        *w,
                        "in" | "into"
                            | "inside"
                            | "use"
                            | "using"
                            | "reuse"
                            | "reusing"
                            | "continue"
                            | "continuing"
                            | "to"
                    )
                })
            });
            let seg = match prev_noun_pos {
                Some(p) => &word_spans[p + 1..],
                None => &word_spans[..],
            };
            let cue_pos = seg
                .iter()
                .rposition(|(_, _, w)| {
                    matches!(
                        *w,
                        "in" | "into"
                            | "inside"
                            | "use"
                            | "using"
                            | "reuse"
                            | "reusing"
                            | "continue"
                            | "continuing"
                    ) || (has_prior_dest_cue && matches!(*w, "or" | "and"))
                })
                .or_else(|| {
                    seg.iter().rposition(|(_, _, w)| *w == "to").filter(|&pos| {
                        seg[..pos].iter().rev().take(4).any(|(_, _, w)| {
                            matches!(
                                *w,
                                "add"
                                    | "adding"
                                    | "move"
                                    | "moving"
                                    | "append"
                                    | "attach"
                                    | "back"
                                    | "switch"
                                    | "switching"
                                    | "change"
                                    | "changing"
                            )
                        })
                    })
                });
            let Some(cue_pos) = cue_pos else {
                continue;
            };
            let after_cue = &seg[cue_pos + 1..];
            if after_cue.is_empty()
                || !matches!(
                    after_cue[0].2,
                    "the"
                        | "that"
                        | "this"
                        | "existing"
                        | "same"
                        | "other"
                        | "previous"
                        | "original"
                        | "older"
                        | "our"
                        | "my"
                )
            {
                continue;
            }
            let Some(first_title_idx) = after_cue.iter().position(|(_, _, w)| !DETERMINERS.contains(w))
            else {
                continue;
            };
            let title_words: Vec<&str> = after_cue[first_title_idx..]
                .iter()
                .map(|(_, _, w)| *w)
                .collect();
            if title_words.is_empty() || title_words.len() > 6 {
                continue;
            }
            if noun == "thread"
                && title_words.len() == 1
                && TECHNICAL_THREAD_TERMS.contains(&title_words[0])
            {
                continue;
            }
            let title_start = after_cue[first_title_idx].0;
            let span = (title_start, noun_end);
            let negated = is_negated_before(folded, title_start);
            claimed.push(span);
            if !negated {
                refs.push(ExistingRef { span, thread_id: None, negated: false });
            }
        }
    }

    // Pattern 2d: Preposition + known thread title without thread noun
    // (e.g. "add it to bug #4", "in Methos", "not in Methos").
    for t in threads {
        let name = fold(&t.name);
        if name.is_empty() {
            continue;
        }
        for (at, found) in folded.match_indices(&name) {
            let end = at + found.len();
            if overlaps_any((at, end), &claimed) {
                continue;
            }
            let before = folded[..at].chars().next_back();
            let after = folded[end..].chars().next();
            if before.is_some_and(char::is_alphanumeric)
                || after.is_some_and(char::is_alphanumeric)
                || is_new_thread_title_prefix(&folded[..at])
                || !thread_framed(folded, at, end)
            {
                continue;
            }
            let negated = is_negated_before(folded, at);
            refs.push(ExistingRef {
                span: (at, end),
                thread_id: Some(t.id.clone()),
                negated,
            });
        }
    }

    // Span-local subsumption only: a longer span subsumes a shorter overlapping
    // span of the same polarity (e.g. "Bug #4" subsumes "Bug"), while distinct
    // non-overlapping references ("Methos" and "Cedar Work") both survive.
    let mut kept: Vec<ExistingRef> = Vec::with_capacity(refs.len());
    for (i, r) in refs.iter().enumerate() {
        let r_len = r.span.1 - r.span.0;
        let subsumed = refs.iter().enumerate().any(|(j, other)| {
            i != j
                && other.negated == r.negated
                && other.span.0 < r.span.1
                && r.span.0 < other.span.1
                && (other.span.1 - other.span.0) > r_len
        });
        if !subsumed {
            kept.push(r.clone());
        }
    }
    kept
}

/// Structurally match new-conversation references in `folded` without relying on
/// a brittle phrase allowlist:
/// - `(new|fresh|separate|dedicated|standalone|brand-new) [clean|empty] (thread[s]|conversation[s]|chat[s]|room[s]|one[s])`
/// - `(its|their|his|her|my|our|a) own (thread[s]|conversation[s]|chat[s]|room[s])`
/// - `a (thread|conversation|chat|room) (called|named|titled)`
/// Never matches `"separate copy"` / `"own copy"` (since `"copy"` is not a conversation noun).
fn scan_new_thread_mentions(folded: &str) -> (bool, bool) {
    let mut words: Vec<(usize, usize, &str)> = Vec::new();
    let mut start: Option<usize> = None;
    for (i, c) in folded.char_indices() {
        if c.is_alphanumeric() || c == '\'' {
            if start.is_none() {
                start = Some(i);
            }
        } else if let Some(s) = start.take() {
            let w = folded[s..i].trim_matches('\'');
            if !w.is_empty() {
                words.push((s, i, w));
            }
        }
    }
    if let Some(s) = start {
        let w = folded[s..].trim_matches('\'');
        if !w.is_empty() {
            words.push((s, folded.len(), w));
        }
    }
    let is_conv_noun = |w: &str| {
        matches!(
            w,
            "thread"
                | "threads"
                | "conversation"
                | "conversations"
                | "chat"
                | "chats"
                | "room"
                | "rooms"
        )
    };
    let is_new_mod = |w: &str| {
        matches!(w, "new" | "fresh" | "separate" | "dedicated" | "standalone")
    };
    let same_clause = |a_end: usize, b_start: usize| -> bool {
        !folded[a_end..b_start].contains(['.', '!', '?', '\n', ',', ';', ':', '(', ')'])
    };

    let mut positive = false;
    let mut excluded = false;
    let mut i = 0;
    while i < words.len() {
        let (span_start, matched_next) = if is_new_mod(words[i].2) {
            let mut j = i + 1;
            if j < words.len()
                && same_clause(words[j - 1].1, words[j].0)
                && matches!(words[j].2, "clean" | "empty")
            {
                j += 1;
            }
            if j < words.len()
                && same_clause(words[j - 1].1, words[j].0)
                && (is_conv_noun(words[j].2) || matches!(words[j].2, "one" | "ones"))
            {
                // Include preceding "brand" in "brand new thread" for negation span.
                let start = if i > 0
                    && words[i].2 == "new"
                    && words[i - 1].2 == "brand"
                    && same_clause(words[i - 1].1, words[i].0)
                {
                    words[i - 1].0
                } else {
                    words[i].0
                };
                (Some(start), j + 1)
            } else {
                (None, i + 1)
            }
        } else if words[i].2 == "own"
            && i > 0
            && same_clause(words[i - 1].1, words[i].0)
            && matches!(
                words[i - 1].2,
                "its" | "their" | "his" | "her" | "my" | "our" | "a"
            )
            && i + 1 < words.len()
            && same_clause(words[i].1, words[i + 1].0)
            && is_conv_noun(words[i + 1].2)
        {
            (Some(words[i - 1].0), i + 2)
        } else if words[i].2 == "a"
            && i + 2 < words.len()
            && same_clause(words[i].1, words[i + 1].0)
            && same_clause(words[i + 1].1, words[i + 2].0)
            && matches!(words[i + 1].2, "thread" | "conversation" | "chat" | "room")
            && matches!(words[i + 2].2, "called" | "named" | "titled")
        {
            (Some(words[i].0), i + 3)
        } else {
            (None, i + 1)
        };

        if let Some(at) = span_start {
            if is_negated_before(folded, at) {
                excluded = true;
            } else {
                positive = true;
            }
        }
        i = matched_next;
    }
    (positive, excluded)
}

/// Complete thread routing analysis: positive target (`Absent`, `Unresolved`,
/// or `Picked`) plus explicit thread/new-thread exclusions kept separately.
pub fn thread_intent(text: &str, threads: &[Named]) -> ThreadIntent {
    let clean = super::language::strip_quoted_speech(text);
    if clean.trim().is_empty() {
        return ThreadIntent {
            target: ThreadTarget::Absent,
            excluded_threads: vec![],
            excluded_new_thread: false,
        };
    }
    let folded = fold(&clean);

    let (mut positive_new, excluded_new_thread) = scan_new_thread_mentions(&folded);
    let title = new_title(&clean);
    if title.is_some() {
        positive_new = true;
    }

    let existing_refs = extract_existing_thread_refs(&clean, &folded, threads);
    let mut excluded_threads = Vec::new();
    let mut positive_existing = Vec::new();
    let mut has_unresolved_positive = false;
    for r in existing_refs {
        if r.negated {
            if let Some(id) = r.thread_id {
                if !excluded_threads.contains(&id) {
                    excluded_threads.push(id);
                }
            }
        } else {
            match r.thread_id {
                Some(id) => {
                    if !positive_existing.contains(&id) {
                        positive_existing.push(id);
                    }
                }
                None => has_unresolved_positive = true,
            }
        }
    }

    let target = if has_unresolved_positive
        || (positive_new && excluded_new_thread)
        || (positive_new && !positive_existing.is_empty())
        || positive_existing.iter().any(|id| excluded_threads.contains(id))
    {
        ThreadTarget::Unresolved
    } else if positive_new {
        ThreadTarget::Picked(ThreadPick::New { title })
    } else if positive_existing.len() == 1 {
        ThreadTarget::Picked(ThreadPick::Existing(positive_existing[0].clone()))
    } else if positive_existing.len() > 1 {
        ThreadTarget::Unresolved
    } else {
        ThreadTarget::Absent
    };

    ThreadIntent {
        target,
        excluded_threads,
        excluded_new_thread,
    }
}

/// "new thread", "call it X", an existing thread referenced in a thread role,
/// or an explicit destination that could not be resolved.
pub fn thread_target(text: &str, threads: &[Named]) -> ThreadTarget {
    thread_intent(text, threads).target
}

/// "new thread", "call it X", or an existing thread referenced in a thread role.
pub fn thread_pick(text: &str, threads: &[Named]) -> Option<ThreadPick> {
    match thread_target(text, threads) {
        ThreadTarget::Picked(pick) => Some(pick),
        ThreadTarget::Absent | ThreadTarget::Unresolved => None,
    }
}

/// The text names this listed thread in a thread role, even beside other
/// threads or "new thread". A title inside a longer named one, or shared by
/// two, doesn't count.
pub fn names_thread(text: &str, threads: &[Named], id: &str) -> bool {
    let clean = super::language::strip_quoted_speech(text);
    if clean.trim().is_empty() {
        return false;
    }
    let folded = fold(&clean);
    extract_existing_thread_refs(&clean, &folded, threads)
        .into_iter()
        .any(|r| !r.negated && r.thread_id.as_deref() == Some(id))
}

fn is_existing_thread_prefix(before: &str) -> bool {
    let clause = before
        .rsplit(['.', ';', '!', '?', '\n', ','])
        .next()
        .unwrap_or(before);
    let words: Vec<String> = clause
        .split_whitespace()
        .map(|w| w.trim_matches(['(', ')', '"', '\'', '“', '”']).to_ascii_lowercase())
        .filter(|w| !w.is_empty())
        .collect();
    let Some(noun) = words.last().map(String::as_str) else {
        return false;
    };
    if !matches!(noun, "thread" | "conversation" | "chat" | "room" | "one") {
        return false;
    }
    let mods = &words[words.len().saturating_sub(4)..words.len() - 1];
    if mods
        .iter()
        .any(|w| matches!(w.as_str(), "new" | "fresh" | "separate" | "own" | "another" | "a" | "an"))
    {
        return false;
    }
    mods.iter().any(|w| {
        matches!(
            w.as_str(),
            "existing" | "the" | "that" | "this" | "same" | "other" | "previous" | "original" | "older"
        )
    })
}

/// True when a `call it / name it / title it` cue is actually a deferred naming
/// statement ("I'll name it in a moment", "we'll call it something later") rather
/// than supplying a concrete thread title.
fn is_deferred_title_cue(cue: &str, before: &str, after: &str) -> bool {
    if !matches!(cue, "call it " | "name it " | "title it ") {
        return false;
    }
    let trimmed_after = after.trim_start();
    if super::language::quoted(trimmed_after).is_some() {
        return false;
    }
    let clause = before
        .rsplit(['.', ';', '!', '?', '\n', ',', '—', '–'])
        .next()
        .unwrap_or(before);
    let prev_words: Vec<String> = clause
        .split(|c: char| !c.is_alphanumeric() && c != '\'' && c != '’')
        .map(|w| w.replace('’', "'").to_ascii_lowercase())
        .filter(|w| !w.is_empty())
        .collect();
    let deferred_modal = prev_words.last().is_some_and(|w| {
        matches!(
            w.as_str(),
            "i'll" | "we'll" | "will" | "gonna" | "might" | "may" | "ll"
        )
    }) || (prev_words.len() >= 2
        && matches!(
            (
                prev_words[prev_words.len() - 2].as_str(),
                prev_words[prev_words.len() - 1].as_str()
            ),
            ("going", "to") | ("about", "to") | ("can", "still")
        ));
    if deferred_modal {
        return true;
    }
    let lower_after = trimmed_after.to_ascii_lowercase();
    [
        "in a sec",
        "in a second",
        "in a moment",
        "in a bit",
        "in a minute",
        "in a while",
        "later",
        "soon",
        "shortly",
        "afterward",
        "after ",
        "next",
        "something ",
    ]
    .iter()
    .any(|p| {
        lower_after.strip_prefix(p).is_some_and(|rest| {
            p.ends_with(' ') || rest.chars().next().is_none_or(|c| !c.is_alphanumeric())
        })
    })
}

fn is_valid_title_cue(cue: &str, before: &str, after: &str) -> bool {
    if is_deferred_title_cue(cue, before, after) {
        return false;
    }
    if !matches!(cue, "title:" | "title ") {
        return true;
    }
    let trimmed_before = before.trim_end();
    let before_ok = trimmed_before.is_empty()
        || trimmed_before.ends_with(|c: char| {
            matches!(c, ',' | ';' | ':' | '(' | '[' | '-' | '–' | '—' | '\n' | '.' | '!' | '?')
        })
        || trimmed_before
            .split_whitespace()
            .next_back()
            .map(|w| w.trim_matches(['(', ')', '"', '\'', '“', '”', ':', ',']))
            .is_some_and(|w| {
                matches!(
                    w,
                    "with" | "new" | "thread" | "conversation" | "chat" | "room"
                )
            });
    if !before_ok {
        return false;
    }
    let trimmed_after = after.trim_start();
    if trimmed_after.is_empty() {
        return false;
    }
    if cue == "title:" || super::language::quoted(trimmed_after).is_some() {
        return true;
    }
    let first_word = trimmed_after
        .split(|c: char| !c.is_alphanumeric() && c != '\'' && c != '’')
        .next()
        .unwrap_or_default()
        .replace('’', "'")
        .to_ascii_lowercase();
    !first_word.is_empty()
        && !matches!(
            first_word.as_str(),
            "it" | "to"
                | "of"
                | "is"
                | "was"
                | "are"
                | "were"
                | "be"
                | "should"
                | "will"
                | "would"
                | "can"
                | "could"
                | "must"
                | "may"
                | "might"
                | "needs"
                | "has"
                | "have"
                | "does"
                | "do"
                | "in"
                | "on"
                | "for"
                | "from"
                | "at"
                | "by"
                | "with"
                | "as"
                | "later"
                | "soon"
                | "yet"
                | "first"
                | "bar"
                | "case"
                | "text"
                | "field"
                | "label"
                | "bug"
                | "issue"
                | "error"
                | "change"
                | "changes"
                | "update"
                | "and"
                | "or"
                | "but"
                | "then"
                | "that"
                | "which"
        )
}

fn find_title_cue(text: &str, existing_only: Option<bool>) -> Option<&str> {
    // ASCII lowercasing keeps byte offsets, so the title is cut from the text as typed.
    let lower = text.to_ascii_lowercase();
    let mut matches = Vec::new();
    for cue in TITLE_CUES {
        let always_new = matches!(*cue, "call it " | "name it " | "title it " | "new title ");
        for (at, _) in lower.match_indices(cue) {
            if lower[..at].ends_with(|c: char| c.is_alphanumeric()) {
                continue;
            }
            let after = &text[at + cue.len()..];
            if !is_valid_title_cue(cue, &lower[..at], after) {
                continue;
            }
            let existing = !always_new && is_existing_thread_prefix(&lower[..at]);
            if existing_only.is_some() && is_negated_before(&lower, at) {
                continue;
            }
            if existing_only.is_none_or(|want| want == existing) {
                matches.push((at, cue.len()));
            }
        }
    }
    matches
        .into_iter()
        .min_by_key(|(at, _)| *at)
        .map(|(at, len)| &text[at + len..])
}

/// Extract a concrete title from an explicit rename/retitle cue ("rename it to
/// Avatar Check", "retitle it to QA-émoji 🎯", "change the title to Pixel Audit"),
/// skipping negated cues and trimming any trailing `in/for/under <project>`.
pub(in crate::personal_handoff) fn rename_title_in(
    text: &str,
    projects: &[Named],
) -> Option<String> {
    let lower = text.to_ascii_lowercase();
    let mut matches = Vec::new();
    for cue in RENAME_CUES {
        for (at, _) in lower.match_indices(cue) {
            if lower[..at].ends_with(|c: char| c.is_alphanumeric())
                || is_negated_before(&lower, at)
            {
                continue;
            }
            let after = &text[at + cue.len()..];
            if is_deferred_title_cue(cue, &lower[..at], after) {
                continue;
            }
            matches.push((at, cue.len()));
        }
    }
    let (at, len) = matches.into_iter().min_by_key(|(at, _)| *at)?;
    let raw = &text[at + len..];
    if let Some(title) = super::language::title_value(raw) {
        return Some(title.to_owned());
    }
    tidy_title(raw).and_then(|title| trim_project_tail(&title, projects))
}

fn title_value_spans(text: &str, projects: &[Named], quoted_only: bool) -> Vec<(usize, usize)> {
    // ASCII lowercasing preserves UTF-8 byte offsets 1:1.
    let lower = text.to_ascii_lowercase();
    let mut spans: Vec<(usize, usize)> = Vec::new();
    for cue in TITLE_CUES.iter().chain(RENAME_CUES.iter()) {
        for (at, _) in lower.match_indices(cue) {
            if lower[..at].ends_with(|c: char| c.is_alphanumeric()) {
                continue;
            }
            let val_start = at + cue.len();
            let rest = &text[val_start..];
            if !is_valid_title_cue(cue, &lower[..at], rest) {
                continue;
            }
            let trimmed = rest.trim_start();
            let start = val_start + (rest.len() - trimmed.len());
            if let Some((_, tail)) = super::language::quoted(trimmed) {
                let end = text.len() - tail.len();
                if start < end && text.is_char_boundary(start) && text.is_char_boundary(end) {
                    spans.push((start, end));
                }
                continue;
            }
            if quoted_only {
                continue;
            }
            let clause_end = trimmed
                .char_indices()
                .find(|(i, c)| {
                    matches!(c, ',' | ';' | '\n' | '!' | '?')
                        || *c == '.'
                            && trimmed[i + 1..]
                                .chars()
                                .next()
                                .is_none_or(char::is_whitespace)
                })
                .map(|(i, _)| i)
                .unwrap_or(trimmed.len());
            let mut end_rel = trimmed[..clause_end].trim_end().len();
            let lower_raw = trimmed[..end_rel].to_ascii_lowercase();
            for stop in [
                " and ",
                " with ",
                " for ",
                " then ",
                " in /",
                " in ~/",
                " under /",
                " at /",
            ] {
                if let Some(cut) = lower_raw.find(stop) {
                    end_rel = end_rel.min(cut);
                }
            }
            if !projects.is_empty() {
                let candidate = &trimmed[..end_rel];
                for (pos, ch) in candidate.char_indices() {
                    if ch != ' ' {
                        continue;
                    }
                    let tail = fold(&candidate[pos..]);
                    let matches_project = projects.iter().any(|p| {
                        let name = fold(p.name.trim());
                        !name.is_empty()
                            && (tail == format!(" in {name}")
                                || tail == format!(" for {name}")
                                || tail == format!(" under {name}"))
                    });
                    if matches_project {
                        end_rel = pos;
                        break;
                    }
                }
            }
            let end_rel = trimmed[..end_rel].trim_end().len();
            let end = start + end_rel;
            if start < end && text.is_char_boundary(start) && text.is_char_boundary(end) {
                spans.push((start, end));
            }
        }
    }
    spans.sort_unstable();
    let mut merged: Vec<(usize, usize)> = Vec::new();
    for (s, e) in spans {
        if let Some(last) = merged.last_mut() {
            if s <= last.1 {
                last.1 = last.1.max(e);
                continue;
            }
        }
        merged.push((s, e));
    }
    merged
}

fn replace_spans_with_space(text: &str, spans: &[(usize, usize)]) -> String {
    if spans.is_empty() {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;
    for &(s, e) in spans {
        if s > cursor {
            out.push_str(&text[cursor..s]);
        }
        if !out.ends_with(char::is_whitespace) {
            out.push(' ');
        }
        cursor = e;
    }
    if cursor < text.len() {
        out.push_str(&text[cursor..]);
    }
    out
}

/// Strip quoted titles after title/rename cues while preserving UTF-8 boundaries.
pub(in crate::personal_handoff) fn strip_quoted_title_spans(text: &str) -> String {
    let spans = title_value_spans(text, &[], true);
    replace_spans_with_space(text, &spans)
}

/// Strip all quoted and unquoted titles after title/rename cues in a single
/// UTF-8-safe pass, keeping trailing `in/for/under <project>` scope intact.
pub(in crate::personal_handoff) fn strip_title_spans(text: &str, projects: &[Named]) -> String {
    let stripped = super::language::strip_quoted_speech(text);
    let spans = title_value_spans(&stripped, projects, false);
    replace_spans_with_space(&stripped, &spans)
}

/// The title after "call it", "called", "named" or "titled" for a new thread,
/// kept as typed. Ignores references to an existing thread ("the existing
/// conversation called X").
pub fn new_title(text: &str) -> Option<String> {
    tidy_title(title_after_cue(text)?)
}

pub(super) fn title_after_cue(text: &str) -> Option<&str> {
    find_title_cue(text, Some(false))
}

/// `new_title`, with a trailing " in <project>", " for <project>" or
/// " under <project>" cut when one of `projects` is named at the end.
pub fn new_title_in(text: &str, projects: &[Named]) -> Option<String> {
    if let Some(title) = title_after_cue(text).and_then(super::language::title_value) {
        return Some(title.to_owned());
    }
    new_title(text).and_then(|title| trim_project_tail(&title, projects))
}

/// Cut a trailing " in <project>", " for <project>" or " under <project>"
/// (case-insensitive) from a thread title so "called Avatar under apex-deck"
/// doesn't repeat the project.
pub fn trim_project_tail(title: &str, projects: &[Named]) -> Option<String> {
    let trimmed = title.trim().trim_matches(['"', '\'', '“', '”', '`']).trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut best: Option<&str> = None;
    for (at, ch) in trimmed.char_indices() {
        if ch != ' ' {
            continue;
        }
        let head = trimmed[..at].trim().trim_matches(['"', '\'', '“', '”', '`']).trim();
        if head.is_empty() {
            continue;
        }
        let tail = fold(&trimmed[at..]);
        let matches_project = projects.iter().any(|p| {
            let name = fold(p.name.trim());
            !name.is_empty()
                && (tail == format!(" in {name}")
                    || tail == format!(" for {name}")
                    || tail == format!(" under {name}"))
        });
        if matches_project {
            best = Some(head);
            break;
        }
    }
    Some(best.unwrap_or(trimmed).to_owned())
}

/// What the work is "on", for a new thread with no title: "get opussy on
/// bug #4 in a new thread" → "Bug #4".
pub fn topic_title(text: &str) -> Option<String> {
    let lower = text.to_ascii_lowercase();
    let at = lower.find(" on ")? + 4;
    let rest = &text[at..];
    let lower_rest = &lower[at..];
    let end = [" in a ", " in the ", " in ", " with ", " using "].iter().filter_map(|cue| lower_rest.find(cue)).min().unwrap_or(rest.len());
    let mut title = tidy_title(&rest[..end])?;
    if ["it", "this", "that", "them"].contains(&title.to_lowercase().as_str()) {
        return None;
    }
    if let Some(first) = title.chars().next() {
        title = first.to_uppercase().chain(title.chars().skip(1)).collect();
    }
    Some(title)
}

fn tidy_title(raw: &str) -> Option<String> {
    if let Some(title) = super::language::title_value(raw) { return Some(title.to_owned()); }
    let end = raw.char_indices().find(|(i,c)| matches!(c, ',' | ';' | '\n' | '!' | '?') ||
        *c == '.' && raw[i+1..].chars().next().is_none_or(char::is_whitespace))
        .map(|(i,_)|i).unwrap_or(raw.len());
    let mut title = raw[..end].trim().trim_matches(['"', '\'', '“', '”', '`']).trim().to_owned();
    for stop in [" and ", " with ", " for ", " then ", " in /", " in ~/", " under /", " at /"] {
        if let Some(cut) = title.to_ascii_lowercase().find(stop) {
            title.truncate(cut);
        }
    }
    let title = title.trim().trim_matches(['"', '\'', '“', '”', '`']).trim().to_owned();
    (!title.is_empty()).then_some(title)
}

/// "in apex-deck", "for hem", "on tiles": a project the human named.
/// Ignores negated scopes ("not in hem", "instead of hem") and explicit
/// thread-noun phrases ("in hem thread").
pub fn project_pick(text: &str, projects: &[Named]) -> Option<String> {
    let folded = fold(text);
    let found = projects.iter().filter(|p| {
        let name = fold(p.name.trim());
        if name.is_empty() { return false; }
        let starts_scope = folded.trim_start().strip_prefix(&name)
            .is_some_and(|tail| tail.starts_with([',', ':', '/', '\\']));
        starts_scope || ["in ", "for ", "on ", "to ", "at ", "project ", "under ", "inside "].iter().any(|cue| {
            folded.match_indices(cue).any(|(offset, cue)| {
                if !folded[..offset].chars().next_back().is_none_or(|c| c.is_whitespace() || matches!(c, '(' | ',' | ';' | ':')) {
                    return false;
                }
                let val_offset = offset + cue.len();
                if is_negated_before(&folded, val_offset) {
                    return false;
                }
                let raw_scope = folded[val_offset..].trim_start();
                let (scope, require_project_noun) = if let Some(after_the) = raw_scope.strip_prefix("the ") {
                    (after_the.trim_start(), true)
                } else {
                    (raw_scope, false)
                };
                let tail = if let Some((quoted, rest)) = super::language::quoted(scope) {
                    if quoted.trim() != name {
                        return false;
                    }
                    rest
                } else if let Some(rest) = scope.strip_prefix(&name) {
                    let ok = rest.is_empty()
                        || rest.starts_with(char::is_whitespace)
                        || rest.starts_with([',', ':', ';', '!', '?', ')', '/', '\\'])
                        || rest.strip_prefix('.').is_some_and(|r| r.is_empty() || r.starts_with(char::is_whitespace));
                    if !ok {
                        return false;
                    }
                    rest
                } else {
                    return false;
                };
                let next_word = tail.trim_start();
                if require_project_noun {
                    return ["project", "repo", "repository", "workspace", "folder"]
                        .iter()
                        .any(|noun| {
                            next_word
                                .strip_prefix(noun)
                                .is_some_and(|r| r.chars().next().is_none_or(|c| !c.is_alphanumeric()))
                        });
                }
                !["thread", "conversation", "chat", "room"].iter().any(|noun| {
                    next_word
                        .strip_prefix(noun)
                        .is_some_and(|r| r.chars().next().is_none_or(|c| !c.is_alphanumeric()))
                })
            })
        })
    }).collect::<Vec<_>>();
    (found.len() == 1).then(|| found[0].id.clone())
}

/// A whole-message answer that names exactly one of `choices` ("apex-deck",
/// "the new one", "Bug #4").
pub fn bare_choice(text: &str, choices: &[Named]) -> Option<String> {
    let answer = fold(text).trim().trim_end_matches(['.', '!']).trim_start_matches("the ").trim().to_owned();
    let found = choices.iter().filter(|c| fold(&c.name) == answer || fold(&c.id) == answer).collect::<Vec<_>>();
    (found.len() == 1).then(|| found[0].id.clone())
}

/// A short yes to the plan on screen. Only meaningful while a plan waits.
pub fn confirms(text: &str) -> bool {
    let answer = fold(text).trim().trim_end_matches(['.', '!']).trim().to_owned();
    matches!(answer.as_str(), "yes" | "y" | "yep" | "yeah" | "yup" | "sure" | "ok" | "okay" | "go" | "go ahead" | "start"
        | "start it" | "do it" | "yes please" | "yes, please" | "yes go ahead" | "yes, go ahead" | "please do" | "sounds good" | "go for it" | "ship it" | "👍")
}

fn phrase_occurs(text: &str, phrase: &str) -> bool {
    if phrase.is_empty() {
        return false;
    }
    text.match_indices(phrase).any(|(at, found)| {
        let before = text[..at].chars().next_back();
        let after = text[at + found.len()..].chars().next();
        before.is_none_or(|c| !c.is_alphanumeric()) && after.is_none_or(|c| !c.is_alphanumeric())
    })
}

/// True only when the span is explicitly framed by a thread noun
/// ("<name> thread", "thread <name>", "thread called <name>"), never by a bare
/// location preposition like "in hem".
fn explicitly_thread_framed(text: &str, mut at: usize, mut end: usize) -> bool {
    let before_char = text[..at].chars().next_back();
    let after_char = text[end..].chars().next();
    let wrapped = matches!(
        (before_char, after_char),
        (Some('"'), Some('"'))
            | (Some('\''), Some('\''))
            | (Some('`'), Some('`'))
            | (Some('“'), Some('”'))
            | (Some('‘'), Some('’'))
    );
    if wrapped {
        at -= before_char.unwrap().len_utf8();
        end += after_char.unwrap().len_utf8();
    }
    let after = text[end..].trim_start();
    if ["thread", "conversation", "chat", "room"].iter().any(|noun| {
        after
            .strip_prefix(noun)
            .is_some_and(|rest| rest.chars().next().is_none_or(|c| !c.is_alphanumeric()))
    }) {
        return true;
    }
    let before = text[..at].trim_end();
    let clause = before
        .rsplit(['.', ';', '!', '?', '\n', ','])
        .next()
        .unwrap_or(before);
    let mut words: Vec<&str> = clause
        .split_whitespace()
        .map(|w| w.trim_matches(['(', ')', ':']))
        .filter(|w| !w.is_empty())
        .collect();
    if words
        .last()
        .is_some_and(|w| matches!(*w, "called" | "named" | "titled"))
    {
        words.pop();
    }
    while words.last().is_some_and(|w| {
        matches!(
            *w,
            "the" | "existing" | "that" | "this" | "same" | "our" | "my" | "other" | "previous" | "original" | "older"
        )
    }) {
        words.pop();
    }
    words
        .last()
        .is_some_and(|w| matches!(*w, "thread" | "conversation" | "chat" | "room"))
}

pub(in crate::personal_handoff) fn thread_framed(text: &str, mut at: usize, mut end: usize) -> bool {
    let before_char = text[..at].chars().next_back();
    let after_char = text[end..].chars().next();
    let wrapped = matches!(
        (before_char, after_char),
        (Some('"'), Some('"'))
            | (Some('\''), Some('\''))
            | (Some('`'), Some('`'))
            | (Some('“'), Some('”'))
            | (Some('‘'), Some('’'))
    );
    if wrapped {
        at -= before_char.unwrap().len_utf8();
        end += after_char.unwrap().len_utf8();
    }
    if is_new_thread_title_prefix(&text[..at]) {
        return false;
    }
    if explicitly_thread_framed(text, at, end) {
        return true;
    }
    let before = text[..at].trim_end();
    let clause = before
        .rsplit(['.', ';', '!', '?', '\n', ','])
        .next()
        .unwrap_or(before);
    let mut words: Vec<&str> = clause
        .split_whitespace()
        .map(|w| w.trim_matches(['(', ')', ':']))
        .filter(|w| !w.is_empty())
        .collect();
    if words
        .last()
        .is_some_and(|w| matches!(*w, "called" | "named" | "titled"))
    {
        words.pop();
    }
    while words.last().is_some_and(|w| {
        matches!(
            *w,
            "the" | "existing" | "that" | "this" | "same" | "our" | "my" | "other" | "previous" | "original" | "older"
        )
    }) {
        words.pop();
    }
    let Some(cue) = words.last().copied() else {
        return false;
    };
    if matches!(
        cue,
        "in" | "into" | "inside" | "on" | "thread" | "conversation" | "chat" | "room"
    ) {
        return true;
    }
    if cue == "to" {
        return words[..words.len() - 1]
            .iter()
            .rev()
            .take(4)
            .any(|w| matches!(*w, "add" | "adding" | "move" | "moving" | "append" | "attach" | "back"));
    }
    false
}

/// True when `negator` + the words before a location preposition (`in`/`into`/
/// `under`/`on`/`at`) form a self-contained access/mode restriction like
/// "without editing in ...", "no file changes in ...", "without a separate copy
/// in ...", or "do not edit in ...", so the destination after the preposition
/// stays positive instead of being excluded.
/// Structural access-restriction scope check: when a negation marker (`no`,
/// `without`, `don't`, `not`, ...) precedes a location preposition (`in`, `into`,
/// `inside`, `under`, `on`, `at`) and the intervening span expresses an access or
/// tool restriction (without any routing verb or destination noun), the negation
/// scopes to access only and leaves the destination positive.
fn is_access_restriction_before_location(negator: &str, between: &[&str]) -> bool {
    let Some(prep_idx) = between
        .iter()
        .position(|w| matches!(*w, "in" | "into" | "inside" | "under" | "on" | "at"))
    else {
        return false;
    };
    if prep_idx == 0 {
        return false;
    }
    if !matches!(
        negator,
        "no" | "without"
            | "not"
            | "don't"
            | "dont"
            | "never"
            | "cannot"
            | "can't"
            | "cant"
            | "won't"
            | "wont"
            | "shouldn't"
            | "shouldnt"
            | "wouldn't"
            | "wouldnt"
    ) {
        return false;
    }
    let action = &between[..prep_idx];
    let has_separate_copy = action
        .windows(2)
        .any(|w| matches!(w, ["separate", "copy"] | ["own", "copy"]));
    let has_tool_or_cmd = action.iter().any(|w| {
        w.starts_with("tool")
            || w.starts_with("command")
            || matches!(*w, "shell" | "script" | "scripts" | "bash" | "terminal")
    });
    let has_access_concept = has_separate_copy
        || has_tool_or_cmd
        || action.iter().any(|w| {
            w.starts_with("edit")
                || w.starts_with("modif")
                || w.starts_with("writ")
                || w.starts_with("chang")
                || w.starts_with("touch")
                || matches!(*w, "worktree" | "worktrees")
        });
    if !has_access_concept {
        return false;
    }
    let has_task_object = action
        .iter()
        .any(|w| matches!(*w, "it" | "this" | "that" | "task" | "job" | "work"));
    let has_routing_or_target = action.iter().any(|w| {
        if matches!(*w, "run" | "running") {
            return !has_tool_or_cmd || has_task_object;
        }
        matches!(
            *w,
            "put" | "putting"
                | "post"
                | "posting"
                | "add"
                | "adding"
                | "reuse"
                | "reusing"
                | "start"
                | "starting"
                | "open"
                | "opening"
                | "send"
                | "sending"
                | "move"
                | "moving"
                | "place"
                | "placing"
                | "continue"
                | "continuing"
                | "work"
                | "working"
                | "spin"
                | "spinning"
                | "launch"
                | "launching"
                | "delegate"
                | "delegating"
                | "assign"
                | "assigning"
                | "route"
                | "routing"
                | "keep"
                | "keeping"
                | "stay"
                | "staying"
                | "leave"
                | "leaving"
                | "thread"
                | "threads"
                | "conversation"
                | "conversations"
                | "chat"
                | "chats"
                | "room"
                | "rooms"
                | "project"
                | "projects"
                | "workspace"
                | "folder"
                | "agent"
                | "agents"
                | "worker"
                | "workers"
        )
    });
    !has_routing_or_target
}

pub(in crate::personal_handoff) fn is_negated_before(text: &str, at: usize) -> bool {
    const SINGLE_NEGATORS: &[&str] = &[
        "not", "no", "never", "neither", "nor", "without", "avoid", "avoiding", "skip",
        "skipping", "don't", "dont", "cannot", "can't", "cant", "doesn't", "doesnt", "won't",
        "wont", "shouldn't", "shouldnt", "wouldn't", "wouldnt", "except", "excluding", "exclude",
        "besides", "omit", "omitting", "ignore", "ignoring", "outside",
    ];
    const DIRECT_OBJECT_NEGATORS: &[&str] = &[
        "avoid", "avoiding", "skip", "skipping", "exclude", "excluding", "omit", "omitting",
        "ignore", "ignoring",
    ];
    const NO_IMPERATIVE_FOLLOW: &[&str] = &[
        "put", "use", "have", "ask", "send", "move", "add", "start", "create", "open", "run",
        "call", "name", "rename", "retitle", "switch", "keep", "do", "make", "let", "give",
        "hand",
    ];
    const EXCLUSION_BEFORE_BUT: &[&str] = &[
        "anywhere", "anything", "anyone", "anybody", "everyone", "everybody", "all", "else",
        "everywhere", "nothing", "someone",
    ];
    if at > text.len() || !text.is_char_boundary(at) {
        return false;
    }
    let before = &text[..at];
    let punct_cut = before
        .rfind(['.', '!', '?', '\n', ',', ';', '—', '–', ':', '(', ')'])
        .map_or(0, |i| i + before[i..].chars().next().unwrap().len_utf8());
    // Also treat spaced hyphen (" - ", including folded em/en-dash) as a clause boundary.
    let dash_cut = before
        .rfind(" - ")
        .map_or(0, |i| i + " - ".len());
    let clause = &before[punct_cut.max(dash_cut)..];
    let folded_clause = clause.to_lowercase().replace(['’', '‘'], "'");
    let words = folded_clause
        .split(|c: char| !c.is_alphanumeric() && c != '\'')
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>();
    // A positive contrast ("not in hem but in slice") starts a fresh polarity scope,
    // whereas an exclusion-but ("anywhere but the Methos chat") stays in the same scope.
    let sub_start = words
        .iter()
        .enumerate()
        .rev()
        .find_map(|(i, w)| {
            if *w == "however" {
                Some(i + 1)
            } else if *w == "but" {
                let is_excl_but =
                    i > 0 && EXCLUSION_BEFORE_BUT.contains(&words[i - 1]);
                (!is_excl_but).then_some(i + 1)
            } else {
                None
            }
        })
        .unwrap_or(0);
    let sub = &words[sub_start..];
    /// True when `between` already completed a negated conversation object
    /// ("instead of the Methos thread in ...", "don't reuse the thread called
    /// Methos in ...") before a trailing project-scope preposition (`in`, `under`, `for`).
    fn ended_negated_conversation_before_scope(between: &[&str]) -> bool {
        let Some(noun_idx) = between.iter().position(|w| {
            matches!(
                *w,
                "thread" | "threads" | "conversation" | "conversations" | "chat" | "chats" | "room" | "rooms"
            )
        }) else {
            return false;
        };
        let tail = &between[noun_idx + 1..];
        if tail
            .first()
            .is_some_and(|w| matches!(*w, "in" | "under" | "for"))
        {
            return true;
        }
        if tail
            .first()
            .is_some_and(|w| matches!(*w, "called" | "named" | "titled"))
        {
            if let Some(prep_pos) = tail
                .iter()
                .rposition(|w| matches!(*w, "in" | "under" | "for"))
            {
                let title_words = &tail[1..prep_pos];
                let after_prep = &tail[prep_pos + 1..];
                if !title_words
                    .iter()
                    .any(|w| matches!(*w, "or" | "and" | "nor"))
                    && after_prep
                        .iter()
                        .all(|w| matches!(*w, "the" | "project" | "workspace" | "repo"))
                {
                    return true;
                }
            }
        }
        false
    }

    for idx in 0..sub.len() {
        if idx + 1 < sub.len() {
            let pair = (sub[idx], sub[idx + 1]);
            let is_pair_exclusion = matches!(
                pair,
                ("instead", "of")
                    | ("rather", "than")
                    | ("other", "than")
                    | ("apart", "from")
                    | ("aside", "from")
                    | ("outside", "of")
                    | ("out", "of")
                    | ("away", "from")
                    | ("clear", "of")
            ) || (pair.1 == "but" && EXCLUSION_BEFORE_BUT.contains(&pair.0));
            let between = &sub[idx + 2..];
            if is_pair_exclusion
                && between.len() <= 10
                && !ended_negated_conversation_before_scope(between)
            {
                return true;
            }
        }
        let w = sub[idx];
        if !SINGLE_NEGATORS.contains(&w) {
            continue;
        }
        // Ignore 3rd-person / modal negators inside a subordinate bug description
        // ("fix why it doesn't load in apex-deck").
        if matches!(w, "doesn't" | "doesnt" | "won't" | "wont" | "can't" | "cant" | "cannot")
            && sub[idx.saturating_sub(3)..idx].iter().any(|p| {
                matches!(*p, "why" | "if" | "when" | "where" | "which" | "because" | "since" | "that")
            })
        {
            continue;
        }
        let between = &sub[idx + 1..];
        if between.len() > 10 {
            continue;
        }
        if is_access_restriction_before_location(w, between)
            || ended_negated_conversation_before_scope(between)
        {
            continue;
        }
        // "No use Opussy" / "No call it QA" (missing comma after rejecting prior offer).
        if w == "no"
            && between
                .first()
                .is_some_and(|first| NO_IMPERATIVE_FOLLOW.contains(first))
        {
            continue;
        }
        // Direct-object exclusions ("skip the flaky test in apex-deck") only exclude
        // their own object, not a location after a separate task noun phrase.
        if DIRECT_OBJECT_NEGATORS.contains(&w) {
            if let Some(prep_idx) = between
                .iter()
                .position(|b| matches!(*b, "in" | "into" | "inside" | "under" | "on" | "at"))
            {
                let before_prep = &between[..prep_idx];
                if !before_prep.is_empty()
                    && !before_prep.iter().all(|b| {
                        matches!(
                            *b,
                            "it" | "this" | "that" | "them" | "work" | "job" | "task"
                                | "using" | "posting" | "putting" | "adding" | "running"
                                | "starting" | "working" | "continuing" | "replying"
                        )
                    })
                {
                    continue;
                }
            }
        }
        return true;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agents() -> Vec<Named> {
        [("jigga", "Opussy"), ("mythos", "Methos"), ("forge", "Negron"), ("null", "Null"), ("thadious", "Thadious")]
            .into_iter().map(|(id, name)| Named { id: id.into(), name: name.into() }).collect()
    }

    #[test]
    fn contextual_handoff_distinguishes_the_task_from_a_named_object() {
        for words in ["We’ll pass that off to an agent.", "Hand this over", "Delegate it.", "Assign that to someone"] {
            assert!(refers_to_task(words), "{words}");
        }
        for words in ["Don't pass that off", "Delegate this report", "Pass that test", "Reassign it to someone"] {
            assert!(!refers_to_task(words), "{words}");
        }
    }

    #[test]
    fn natural_requests_are_work() {
        for text in [
            "lets get opussy and methos on bug #4 in a new thread",
            "Lets create a new thread but with opussy",
            "create a new thread with opussy. Build the #2 option",
            "I think we need a new dev reload in tiles/features",
            "In tiles/features we need a new dev reload",
            "Lets start a new thread with opussy and methos",
            "get opussy on the attachment previews",
            "put negron on bug #5",
            "can you get thadious to fix the tests?",
            "In apex-deck, start a review of PR #208",
        ] {
            assert!(requests_work(text), "{text}");
        }
    }

    #[test]
    fn questions_thanks_quotes_and_negations_are_not_work() {
        for text in [
            "Thanks", "Looks good", "Please give me a status update", "What's the latest on Bug #4?",
            "Why", "Yes", "have you fixed it?", "tell me what opussy did", "\"run the tests\" is what he said",
            "don't start anything", "is opussy still working?", "a new dev reload", "Call it bug#4",
            // A discourse lead-in doesn't turn a bare noun phrase into work.
            "So a quick note on bug #4", "Ok a couple thoughts", "And another thing, the PR looks close",
            "Now an update on the build", "Okay a question", "Then a break",
        ] {
            assert!(!requests_work(text), "{text}");
        }
    }

    #[test]
    fn title_cues_are_whole_words() {
        assert_eq!(new_title("Fix the renamed migration in Checkout fix"), None);
        assert_eq!(new_title("look at the untitled draft"), None);
        assert_eq!(new_title("the recalled build, call it Bug #6"), Some("Bug #6".into()));
        assert_eq!(new_title("a new thread named Bug #7"), Some("Bug #7".into()));
    }

    #[test]
    fn new_title_cuts_trailing_named_project_in_or_for() {
        let projects = vec![
            Named { id: "p1".into(), name: "apex-deck".into() },
            Named { id: "p1".into(), name: "Apex Deck".into() },
            Named { id: "p2".into(), name: "hem".into() },
        ];
        assert_eq!(
            new_title_in("put negron on a new thread called WDA bug 6 in apex-deck, just say hi", &projects),
            Some("WDA bug 6".into()),
        );
        assert_eq!(
            new_title_in("put opussy on a new thread called WDA bug 6 in APEX-DECK, just say hi", &projects),
            Some("WDA bug 6".into()),
        );
        assert_eq!(
            new_title_in("start a new thread named \"WDA bug 6\" in Apex Deck", &projects),
            Some("WDA bug 6".into()),
        );
        assert_eq!(
            new_title_in("create a new thread called WDA bug 6 for apex-deck", &projects),
            Some("WDA bug 6".into()),
        );
        assert_eq!(
            trim_project_tail("WDA bug 6 for APEX-DECK", &projects),
            Some("WDA bug 6".into()),
        );
        // An unrelated "in <word>" inside the title is kept untouched.
        assert_eq!(
            new_title_in("start a new thread called sign in modal in Safari", &projects),
            Some("sign in modal in Safari".into()),
        );
    }

    #[test]
    fn only_assigned_agents_are_named() {
        let a = agents();
        assert_eq!(named_workers("lets get opussy and methos on bug #4", &a, false), ["jigga", "mythos"]);
        assert_eq!(named_workers("create a new thread with opussy", &a, false), ["jigga"]);
        assert_eq!(named_workers("Lets create a new thread but with opussy", &a, false), ["jigga"]);
        assert_eq!(named_workers("Use Opussy, not Negron", &a, false), ["jigga"]);
        assert_eq!(named_workers("Have Opussy fix what Negron broke", &a, false), ["jigga"]);
        assert!(named_workers("fix the null check in apex-deck", &a, false).is_empty());
        assert_eq!(named_workers("don't use negron, use thadious", &a, false), ["thadious"]);
        assert_eq!(named_workers("@opussy please take bug 4", &a, false), ["jigga"]);
        assert_eq!(named_workers("Opussy + Methos", &a, true), ["jigga", "mythos"]);
        assert!(named_workers("Opussy + Methos", &a, false).is_empty());
        assert!(named_workers("I see the earlier feedback written by Methos.", &a, false).is_empty());
        assert!(named_workers("Notes by Opussy and according to Negron.", &a, false).is_empty());
        assert_eq!(named_workers("Any chance of a quick review by Methos?", &a, false), ["mythos"]);
    }

    #[test]
    fn an_old_id_counts_only_when_no_current_name_claims_it() {
        let a = agents();
        assert_eq!(named_workers("with forge", &a, false), ["forge"]);
        let clash = vec![Named { id: "forge".into(), name: "Negron".into() }, Named { id: "x".into(), name: "Forge".into() }];
        assert_eq!(named_workers("with forge", &clash, false), ["x"]);
    }

    #[test]
    fn threads_titles_and_projects() {
        let threads = vec![Named { id: "t4".into(), name: "Bug #4".into() }, Named { id: "tb".into(), name: "Bug".into() }];
        assert_eq!(thread_pick("add it to bug #4", &threads), Some(ThreadPick::Existing("t4".into())));
        assert_eq!(thread_pick("new one, call it bug #5", &threads), Some(ThreadPick::New { title: Some("bug #5".into()) }));
        assert_eq!(thread_pick("Call it bug#4", &threads), Some(ThreadPick::New { title: Some("bug#4".into()) }));
        assert_eq!(thread_pick("lets get opussy on it in a new thread", &threads), Some(ThreadPick::New { title: None }));
        assert_eq!(thread_pick("get opussy on the attachment previews", &threads), None);
        let colliding = vec![Named { id: "tm".into(), name: "Methos".into() }];
        assert_eq!(thread_pick("Give it to Methos instead.", &colliding), None);
        assert_eq!(thread_pick("Have Methos review the icons", &colliding), None);
        assert_eq!(thread_pick("Methos", &colliding), None);
        assert_eq!(thread_pick("The worker said \"put it in Methos\"", &colliding), None);
        assert_eq!(thread_pick("Put it in the existing conversation called Methos.", &colliding), Some(ThreadPick::Existing("tm".into())));
        assert_eq!(thread_pick("Have Methos do it in the existing thread called Methos.", &colliding), Some(ThreadPick::Existing("tm".into())));
        assert_eq!(thread_pick("Put it in the Methos thread.", &colliding), Some(ThreadPick::Existing("tm".into())));
        assert_eq!(thread_pick("Have Methos review it, not in the Methos thread.", &colliding), None);
        assert_eq!(thread_pick("Have Methos review it, not in the existing conversation called Methos.", &colliding), None);
        assert_eq!(thread_pick("Put it in the Methos thread, not a new one.", &colliding), Some(ThreadPick::Existing("tm".into())));
        assert_eq!(thread_pick("Put it in the existing conversation called Unknown.", &colliding), None);
        assert_eq!(new_title("Put it in the existing conversation called Methos."), None);
        assert_eq!(new_title("Start a new thread called Methos"), Some("Methos".into()));
        assert!(!names_thread("Have Methos review login", &colliding, "tm"));
        assert!(names_thread("Have Methos review login in Methos", &colliding, "tm"));
        let projects = vec![Named { id: "p1".into(), name: "apex-deck".into() }, Named { id: "p2".into(), name: "hem".into() }];
        assert_eq!(new_title_in("Start a new conversation called Avatar under apex-deck.", &projects), Some("Avatar".into()));
        assert_eq!(new_title_in("Start a new conversation called QA Beta in apex-deck.", &projects), Some("QA Beta".into()));
        assert_eq!(new_title_in("Start a new conversation called QA Beta for hem.", &projects), Some("QA Beta".into()));
        assert_eq!(project_pick("In apex-deck, start a review", &projects), Some("p1".into()));
        assert_eq!(project_pick("fix them in hem", &projects), Some("p2".into()));
        assert_eq!(project_pick("get opussy on the previews", &projects), None);
        assert_eq!(bare_choice("apex-deck", &projects), Some("p1".into()));
        assert_eq!(topic_title("lets get opussy and methos on bug #4 in a new thread"), Some("Bug #4".into()));
        assert_eq!(topic_title("put negron on it"), None);
    }

    #[test]
    fn yes_is_not_clearly_off_topic_but_questions_are() {
        assert!(!clearly_not_work("Yes"));
        assert!(!clearly_not_work("go ahead"));
        assert!(clearly_not_work("What's the latest on Bug #4?"));
        assert!(clearly_not_work("Thanks"));
        assert!(clearly_not_work("don't start anything"));
    }

    #[test]
    fn a_project_is_an_explicit_scope_not_a_substring_of_a_file_path() {
        let choices = vec![
            Named { id: "app".into(), name: "app".into() },
            Named { id: "tools".into(), name: "app-tools".into() },
        ];
        for text in ["Review snapapp/page", "look at /srv/app/source", "read docs/app/intro", "on app.md", "in app_dev", "in app2/"] {
            assert_eq!(project_pick(text, &choices), None, "{text}");
        }
        for text in ["In app/src check the icon", "app/icons needs a review", "under “app”", "the project app. Please review it."] {
            assert_eq!(project_pick(text, &choices).as_deref(), Some("app"), "{text}");
        }
        for text in ["In app-tools, check docs/app/intro", "on app-tools/icon", "for app-tools read /tmp/app/file"] {
            assert_eq!(project_pick(text, &choices).as_deref(), Some("tools"), "{text}");
        }
    }

    #[test]
    fn only_a_short_yes_confirms() {
        assert!(confirms("Yes"));
        assert!(confirms("go"));
        assert!(confirms("do it!"));
        assert!(!confirms("yes but use thadious"));
        assert!(!confirms("why"));
    }

    #[test]
    fn negation_scoping_and_unresolved_thread_targets() {
        let colliding = vec![
            Named { id: "tm".into(), name: "Methos".into() },
            Named { id: "tc".into(), name: "Checkout fix".into() },
        ];
        // Access restrictions ("without editing", "no file changes", "don't edit")
        // scope to editing and must not negate the destination thread.
        assert_eq!(
            thread_pick("Have Methos review the avatar without editing in the Methos thread in apex-deck.", &colliding),
            Some(ThreadPick::Existing("tm".into())),
        );
        assert_eq!(
            thread_pick("Have Opussy review without editing in the Checkout fix thread.", &colliding),
            Some(ThreadPick::Existing("tc".into())),
        );
        assert_eq!(
            thread_pick("Have Opussy review with no file changes in the Checkout fix thread.", &colliding),
            Some(ThreadPick::Existing("tc".into())),
        );
        assert_eq!(
            thread_pick("Have Opussy review without a separate copy in the Methos thread.", &colliding),
            Some(ThreadPick::Existing("tm".into())),
        );
        assert_eq!(
            thread_pick("Do not edit in the Checkout fix thread.", &colliding),
            Some(ThreadPick::Existing("tc".into())),
        );
        // Contrast ("instead of a new thread called QA") negates the new-thread title too.
        assert_eq!(
            new_title("Should I use the existing Methos thread instead of a new thread called QA?"),
            None,
        );
        assert_eq!(
            thread_pick("Should I use the existing Methos thread instead of a new thread called QA?", &colliding),
            Some(ThreadPick::Existing("tm".into())),
        );
        // Unresolved explicit thread mentions stay distinct from Absent.
        assert_eq!(
            thread_target("Put it in the existing conversation called Unknown.", &colliding),
            ThreadTarget::Unresolved,
        );
        assert_eq!(
            thread_target("Have Opussy review it in the Missing thread.", &colliding),
            ThreadTarget::Unresolved,
        );
        assert_eq!(
            thread_target("Have Opussy fix the freeze on the main thread.", &colliding),
            ThreadTarget::Absent,
        );
        assert_eq!(
            thread_target("Have Opussy review it, not in the Missing thread.", &colliding),
            ThreadTarget::Absent,
        );
        // Negated workers catch explicit rejections while skipping thread-framed mentions.
        let a = agents();
        assert_eq!(negated_workers("Yes, but don't use Methos, call it QA.", &a), ["mythos"]);
        assert_eq!(negated_workers("Yes, call it QA, skip Methos.", &a), ["mythos"]);
        assert!(negated_workers("Have Methos review it, not in the Methos thread.", &a).is_empty());
        assert!(negated_workers("Don't add it to the Methos thread.", &a).is_empty());

        // General negation without brittle verb allowlists, separate exclusions,
        // quoted destinations, ambiguous multi-thread mentions, and partial names.
        let threads = vec![
            Named { id: "tm".into(), name: "Methos".into() },
            Named { id: "tc".into(), name: "Cedar Work".into() },
            Named { id: "tp".into(), name: "Prior review".into() },
        ];
        assert_eq!(
            thread_intent("Have Opussy review the avatar in apex-deck, but don't reuse the Methos thread.", &threads),
            ThreadIntent {
                target: ThreadTarget::Absent,
                excluded_threads: vec!["tm".into()],
                excluded_new_thread: false,
            }
        );
        assert_eq!(
            thread_intent("Have Opussy review the avatar in apex-deck, but don't post it in the Methos thread.", &threads),
            ThreadIntent {
                target: ThreadTarget::Absent,
                excluded_threads: vec!["tm".into()],
                excluded_new_thread: false,
            }
        );
        assert_eq!(
            thread_intent("Have Opussy review the avatar in apex-deck, not in the Methos thread.", &threads),
            ThreadIntent {
                target: ThreadTarget::Absent,
                excluded_threads: vec!["tm".into()],
                excluded_new_thread: false,
            }
        );
        assert_eq!(
            thread_intent("Have Methos review the avatar in the Methos thread in apex-deck. No need for a new thread.", &threads),
            ThreadIntent {
                target: ThreadTarget::Picked(ThreadPick::Existing("tm".into())),
                excluded_threads: vec![],
                excluded_new_thread: true,
            }
        );
        assert_eq!(
            thread_intent("Have Methos review the avatar in the Methos thread in apex-deck instead of creating a brand new thread.", &threads),
            ThreadIntent {
                target: ThreadTarget::Picked(ThreadPick::Existing("tm".into())),
                excluded_threads: vec![],
                excluded_new_thread: true,
            }
        );
        assert_eq!(
            thread_target("Have Methos review the avatar in the “Missing” thread in apex-deck.", &threads),
            ThreadTarget::Unresolved,
        );
        assert_eq!(
            thread_target("Have Methos review the avatar in thread “Missing” in apex-deck.", &threads),
            ThreadTarget::Unresolved,
        );
        assert_eq!(
            thread_target("Have Methos review the avatar in the existing thread called “Missing” in apex-deck.", &threads),
            ThreadTarget::Unresolved,
        );
        assert_eq!(
            thread_target("Have Opussy review the avatar without editing in the “Methos” thread in apex-deck.", &threads),
            ThreadTarget::Picked(ThreadPick::Existing("tm".into())),
        );
        assert_eq!(
            thread_target("Have Opussy review the avatar in the Methos thread or the Cedar Work thread in apex-deck.", &threads),
            ThreadTarget::Unresolved,
        );
        assert_eq!(
            thread_target("Have Opussy review the avatar in the Methos or Cedar Work thread in apex-deck.", &threads),
            ThreadTarget::Unresolved,
        );
        assert_eq!(
            thread_target("Have Opussy review the avatar in the Methos follow-up thread in apex-deck.", &threads),
            ThreadTarget::Unresolved,
        );
        assert_eq!(
            thread_target("Have Opussy review the avatar in the Prior review thread in apex-deck.", &threads),
            ThreadTarget::Picked(ThreadPick::Existing("tp".into())),
        );
        assert_eq!(negated_threads("Don't reuse the Methos thread.", &threads), ["tm"]);

        // Negated project exclusion, rename stripping, and multibyte UTF-8 title spans.
        let projects = vec![
            Named { id: "w1".into(), name: "slice".into() },
            Named { id: "w2".into(), name: "hem".into() },
        ];
        assert_eq!(project_pick("Yes, but not in hem, call it QA.", &projects), None);
        assert_eq!(negated_projects("Yes, but not in hem, call it QA.", &projects), ["w2"]);
        assert_eq!(project_pick("Have Opussy review it without editing in hem.", &projects).as_deref(), Some("w2"));
        assert!(negated_projects("Have Opussy review it without editing in hem.", &projects).is_empty());
        assert_eq!(new_title("Yes, don't call it 日本語, call it QA."), Some("QA".into()));
        let stripped_utf8 = strip_title_spans("Yes, don't call it 日本語, call it QA.", &projects);
        assert!(!stripped_utf8.contains("日本語") && !stripped_utf8.contains("QA"), "{stripped_utf8}");
        let stripped_rename = strip_title_spans("Should I rename the thread to hem?", &projects);
        assert_eq!(project_pick(&stripped_rename, &projects), None, "{stripped_rename}");
        let stripped_rename_with_proj = strip_title_spans("Should I rename the thread to QA in hem?", &projects);
        assert_eq!(project_pick(&stripped_rename_with_proj, &projects).as_deref(), Some("w2"), "{stripped_rename_with_proj}");

        // Structural new-thread recognition, deferred naming rejection, general
        // exclusion idioms, access-restriction scope, conversation-before-project
        // boundary, rename cues, and Unicode/Turkish case safety.
        assert_eq!(
            thread_intent(
                "Could we spin up a separate conversation in slice for Methos to look over login? Hold on, I'll name it in a moment — read-only.",
                &threads,
            ),
            ThreadIntent {
                target: ThreadTarget::Picked(ThreadPick::New { title: None }),
                excluded_threads: vec![],
                excluded_new_thread: false,
            }
        );
        assert_eq!(
            named_workers(
                "Could we spin up a separate conversation in slice for Methos to look over login?",
                &a,
                false,
            ),
            ["mythos"]
        );
        assert_eq!(
            thread_intent(
                "Have Methos review the avatar in its own conversation under slice. I'll name it later.",
                &threads,
            ),
            ThreadIntent {
                target: ThreadTarget::Picked(ThreadPick::New { title: None }),
                excluded_threads: vec![],
                excluded_new_thread: false,
            }
        );
        assert_eq!(
            thread_intent("Have Opussy edit in a separate copy of slice.", &threads),
            ThreadIntent {
                target: ThreadTarget::Absent,
                excluded_threads: vec![],
                excluded_new_thread: false,
            }
        );
        for text in [
            "Have Methos review the avatar with no edits or tool calls in the Methos thread in slice.",
            "Have Methos review the avatar without making any file changes or edits in the Methos thread in slice.",
            "Have Methos review the avatar — zero edits, read only — in the Methos thread in slice.",
        ] {
            assert_eq!(
                thread_pick(text, &threads),
                Some(ThreadPick::Existing("tm".into())),
                "{text}"
            );
        }
        assert_eq!(
            thread_intent(
                "Have Opussy review the avatar, don't edit or post in the Methos thread in slice.",
                &threads,
            ),
            ThreadIntent {
                target: ThreadTarget::Absent,
                excluded_threads: vec!["tm".into()],
                excluded_new_thread: false,
            }
        );
        for text in [
            "Have Methos review the avatar in the Methos thread in slice — don't spin up a separate conversation.",
            "Have Methos review the avatar in the Methos thread in slice, avoiding a fresh chat.",
            "Have Methos review the avatar in the Methos thread in slice, please don't open its own thread.",
        ] {
            assert_eq!(
                thread_intent(text, &threads),
                ThreadIntent {
                    target: ThreadTarget::Picked(ThreadPick::Existing("tm".into())),
                    excluded_threads: vec![],
                    excluded_new_thread: true,
                },
                "{text}"
            );
        }
        for text in [
            "Have Opussy review the avatar in slice — keep it out of the Methos thread.",
            "Have Opussy review the avatar in slice, staying away from the Methos conversation.",
            "Have Opussy review the avatar in slice, anywhere but the Methos chat.",
        ] {
            assert_eq!(
                thread_intent(text, &threads),
                ThreadIntent {
                    target: ThreadTarget::Absent,
                    excluded_threads: vec!["tm".into()],
                    excluded_new_thread: false,
                },
                "{text}"
            );
        }
        // Negated conversation before trailing project scope keeps the project positive.
        assert_eq!(
            project_pick(
                "Have Opussy review the avatar in Cedar Work instead of the Methos thread in slice.",
                &projects,
            )
            .as_deref(),
            Some("w1")
        );
        assert!(negated_projects(
            "Have Opussy review the avatar in Cedar Work instead of the Methos thread in slice.",
            &projects,
        )
        .is_empty());
        assert_eq!(
            project_pick(
                "Have Opussy review the avatar, don't reuse the Methos thread in hem.",
                &projects,
            )
            .as_deref(),
            Some("w2")
        );
        assert_eq!(
            negated_workers("Sure, call it Icon Pass, definitely leave Methos out.", &a),
            ["mythos"]
        );
        assert_eq!(
            rename_title_in("Don't name it مرحبا, retitle it to QA-émoji 🎯", &projects),
            Some("QA-émoji 🎯".into())
        );
        assert_eq!(
            rename_title_in("Don't rename it to İstanbul, rename the title to QA-中文 in hem", &projects),
            Some("QA-中文".into())
        );
        assert_eq!(
            new_title("Yes, skip calling it 日本語🚀, name it Café — résumé #2"),
            Some("Café — résumé #2".into())
        );

        // Repo/tool/command access restrictions preserve explicit destinations,
        // while routing prohibitions ("don't run it / the edit task in ...") still exclude.
        for text in [
            "Have Methos review the avatar with no repo changes in the Methos thread in slice.",
            "Have Methos review the avatar without touching the repo in the Methos thread in slice.",
            "Have Methos review the avatar without running commands in the Methos thread in slice.",
            "Have Methos review the avatar without running tools in the Methos thread in slice.",
        ] {
            assert_eq!(
                thread_pick(text, &threads),
                Some(ThreadPick::Existing("tm".into())),
                "{text}"
            );
        }
        for text in [
            "Have Opussy review the avatar, don't run it in the Methos thread in slice.",
            "Have Opussy review the avatar, don't run the edit task in the Methos thread in slice.",
        ] {
            assert_eq!(
                thread_intent(text, &threads),
                ThreadIntent {
                    target: ThreadTarget::Absent,
                    excluded_threads: vec!["tm".into()],
                    excluded_new_thread: false,
                },
                "{text}"
            );
        }
        // Negated "thread called <Name> in <project>" excludes the thread while keeping the project positive.
        assert_eq!(
            project_pick(
                "Have Opussy review the avatar, don't reuse the thread called Methos in hem.",
                &projects,
            )
            .as_deref(),
            Some("w2")
        );
        assert!(negated_projects(
            "Have Opussy review the avatar, don't reuse the thread called Methos in hem.",
            &projects,
        )
        .is_empty());
        assert_eq!(
            thread_intent(
                "Have Opussy review the avatar, don't reuse the thread called Methos in hem.",
                &threads,
            ),
            ThreadIntent {
                target: ThreadTarget::Absent,
                excluded_threads: vec!["tm".into()],
                excluded_new_thread: false,
            }
        );
        assert_eq!(
            project_pick(
                "Have Opussy review the avatar instead of the conversation named Cedar Work in the hem project.",
                &projects,
            )
            .as_deref(),
            Some("w2")
        );
        let multi_threads = vec![
            Named { id: "tm".into(), name: "Methos".into() },
            Named { id: "tc".into(), name: "Cedar Work".into() },
        ];
        assert_eq!(
            thread_intent(
                "Have Opussy review the avatar, don't put it in the Methos thread or in the Cedar Work thread.",
                &multi_threads,
            ),
            ThreadIntent {
                target: ThreadTarget::Absent,
                excluded_threads: vec!["tm".into(), "tc".into()],
                excluded_new_thread: false,
            }
        );

        // Explicit `title <Name>` / `title: <Name>` with trailing brief sentence keeps the explicit title
        // without false-matching ordinary noun phrases like "the title bar" or "the title of the form".
        assert_eq!(
            new_title_in(
                "Start a new thread with Methos in slice, title Login polish. I want a remember-me checkbox on the sign-in form.",
                &projects,
            ),
            Some("Login polish".into()),
        );
        assert_eq!(
            new_title_in(
                "Start a new thread with Methos in slice, title: Login polish. I want a remember-me checkbox on the sign-in form.",
                &projects,
            ),
            Some("Login polish".into()),
        );
        assert_eq!(
            new_title_in(
                "Start a new thread with Methos in slice with title Login polish. Check the sign-in form.",
                &projects,
            ),
            Some("Login polish".into()),
        );
        assert_eq!(
            new_title_in("Fix the title bar in slice with Methos.", &projects),
            None,
        );
        assert_eq!(
            new_title_in("What about the title of the sign-in form in slice?", &projects),
            None,
        );
        assert_eq!(
            new_title_in("Fix the title: Login polish wraps on mobile in slice with Methos.", &projects),
            None,
        );
        let stripped_title_proj = strip_title_spans(
            "Start a new thread with Methos in slice, title hem. Check the sign-in form.",
            &projects,
        );
        assert_eq!(
            project_pick(&stripped_title_proj, &projects).as_deref(),
            Some("w1"),
            "{stripped_title_proj}"
        );

        // Casual worker corrections work only in bare follow-up mode, never on bare=false initial coding prompts.
        let agents_with_null = vec![
            Named { id: "jigga".into(), name: "Opussy".into() },
            Named { id: "mythos".into(), name: "Methos".into() },
            Named { id: "null".into(), name: "Null".into() },
        ];
        assert_eq!(
            named_workers("actually, make that Methos", &agents_with_null, true),
            vec!["mythos"]
        );
        assert_eq!(
            named_workers("wait, make it Opussy and Methos", &agents_with_null, true),
            vec!["jigga", "mythos"]
        );
        assert_eq!(
            named_workers("actually, Methos instead", &agents_with_null, true),
            vec!["mythos"]
        );
        assert!(named_workers("make it null in slice", &agents_with_null, false).is_empty());

        // Comma negation reset & refusal-lead safety: "no, use Negron" and "Not Methos, use Opussy"
        // assign the positive worker without falsely negating it, while bare "no, Opussy" never assigns.
        let agents_all = vec![
            Named { id: "jigga".into(), name: "Opussy".into() },
            Named { id: "mythos".into(), name: "Methos".into() },
            Named { id: "forge".into(), name: "Negron".into() },
        ];
        assert_eq!(named_workers("no, use Negron", &agents_all, true), vec!["forge"]);
        assert!(negated_workers("no, use Negron", &agents_all).is_empty());
        assert_eq!(named_workers("Not Methos, use Opussy", &agents_all, true), vec!["jigga"]);
        assert_eq!(negated_workers("Not Methos, use Opussy", &agents_all), vec!["mythos"]);
        assert_eq!(
            negated_workers("not Opussy, Methos, or Negron", &agents_all),
            vec!["jigga", "mythos", "forge"]
        );
        assert!(named_workers("not Opussy, Methos, or Negron", &agents_all, false).is_empty());
        assert_eq!(bare_assignment_workers("no, Opussy", &agents_all), None);
        assert_eq!(bare_assignment_workers("no, don't use Methos", &agents_all), None);
        assert_eq!(
            bare_assignment_workers("no, I want Negron", &agents_all),
            Some(vec!["forge".into()])
        );
        assert_eq!(
            bare_assignment_workers("actually, switch back to Negron", &agents_all),
            Some(vec!["forge".into()])
        );
        assert!(references_prior_context(
            "ok now have him check the sign-in form for accessibility problems in that thread, no file changes"
        ));
        assert!(!references_prior_context("fix the login bug"));
        assert!(!references_prior_context("don't use that thread"));
    }
}
