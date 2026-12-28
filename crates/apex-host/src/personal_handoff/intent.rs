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

/// "Can you…/could we…?" asks for action even with a question mark.
fn asks_for_action(text: &str) -> bool {
    ["can you ", "could you ", "can we ", "could we ", "will you ", "would you "].iter().any(|p| text.starts_with(p))
}

/// Words that put the agents after them on the job.
const ASSIGN: &[&str] = &["with", "use", "using", "have", "ask", "get", "put", "assign", "to", "by", "let", "add", "include", "tell"];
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
            if (listing || *at_sign) && !negated && !out.contains(&id) {
                out.push(id);
            }
            negated = false;
            index += used;
            continue;
        }
        if NEGATE.contains(&word.as_str()) {
            negated = true;
            listing = false;
        } else if ASSIGN.contains(&word.as_str()) {
            listing = !negated;
            // "don't use Negron": the negation carries through the verb.
        } else if JOIN.contains(&word.as_str()) || word == "," {
            // Keeps the current list (or negation) going.
        } else {
            listing = false;
            negated = false;
        }
        index += 1;
    }
    out
}

/// Agents the human explicitly rejected or excluded ("don't use Methos",
/// "not Methos", "without Methos", "skip agent Methos"). Thread-framed mentions
/// ("not in the Methos thread", "don't add it to the Methos thread") are excluded.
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
            if negated && !followed_by_thread && !preceded_by_thread_cue && !out.contains(&id) {
                out.push(id);
            }
            index += used;
            continue;
        }
        if NEGATE.contains(&word.as_str()) {
            negated = true;
        } else if ASSIGN.contains(&word.as_str())
            || matches!(word.as_str(), "agent" | "agents" | "worker" | "workers" | "assistant" | "assistants" | "give" | "hand" | "send" | "pass" | "delegate" | "route" | "it" | "this" | "that" | "the")
        {
            // Negation carries through assignment framing ("don't use Methos",
            // "don't assign it to Methos", "skip agent Methos").
        } else if JOIN.contains(&word.as_str()) || word == "or" {
            // Compound exclusion ("not Methos or Negron").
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
                && !thread_framed(&folded, at, end)
                && is_negated_before(&folded, at)
        });
        if excluded {
            out.push(agent.id.clone());
        }
    }
    out
}

/// Existing threads explicitly excluded ("not in the Methos thread").
pub fn negated_threads(text: &str, threads: &[Named]) -> Vec<String> {
    let clean = super::language::strip_quoted_speech(text);
    let folded = fold(&clean);
    let mut out = Vec::new();
    for thread in threads {
        let name = fold(&thread.name);
        if name.is_empty() || out.contains(&thread.id) {
            continue;
        }
        let excluded = folded.match_indices(&name).any(|(at, found)| {
            let end = at + found.len();
            let before = folded[..at].chars().next_back();
            let after = folded[end..].chars().next();
            before.is_none_or(|c| !c.is_alphanumeric())
                && after.is_none_or(|c| !c.is_alphanumeric())
                && thread_framed(&folded, at, end)
                && is_negated_before(&folded, at)
        });
        if excluded {
            out.push(thread.id.clone());
        }
    }
    out
}

/// Projects explicitly excluded ("not in hem", "instead of hem").
pub fn negated_projects(text: &str, projects: &[Named]) -> Vec<String> {
    let clean = super::language::routing_words(text);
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
                && !thread_framed(&folded, at, end)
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

/// "new thread", "call it X", an existing thread referenced in a thread role,
/// or an explicit destination that could not be resolved.
pub fn thread_target(text: &str, threads: &[Named]) -> ThreadTarget {
    let clean = super::language::strip_quoted_speech(text);
    if clean.trim().is_empty() {
        return ThreadTarget::Absent;
    }
    let folded = fold(&clean);
    let title = new_title(&clean);
    let new = ["new thread", "new chat", "new conversation", "a thread called", "a thread named", "new one", "fresh thread", "separate thread"]
        .iter().any(|p| unnegated_phrase(&folded, p));
    if new || title.is_some() {
        if let Some(title) = &title {
            // "call it Bug #4" with an existing Bug #4 still means a new thread.
            return ThreadTarget::Picked(ThreadPick::New { title: Some(title.clone()) });
        }
        return ThreadTarget::Picked(ThreadPick::New { title: None });
    }
    if let Some(after) = existing_title_after_cue(&clean) {
        return match match_existing_after_cue(after, threads) {
            Some(id) => ThreadTarget::Picked(ThreadPick::Existing(id)),
            None => ThreadTarget::Unresolved,
        };
    }
    let found = threads
        .iter()
        .filter(|t| thread_phrase_occurs(&folded, &fold(&t.name)))
        .collect::<Vec<_>>();
    if let Some(longest) = found.iter().map(|t| t.name.len()).max() {
        let best = found.iter().filter(|t| t.name.len() == longest).collect::<Vec<_>>();
        return if best.len() == 1 {
            ThreadTarget::Picked(ThreadPick::Existing(best[0].id.clone()))
        } else {
            ThreadTarget::Unresolved
        };
    }
    if has_unresolved_existing_thread_mention(&folded) {
        ThreadTarget::Unresolved
    } else {
        ThreadTarget::Absent
    }
}

/// "new thread", "call it X", or an existing thread referenced in a thread role.
pub fn thread_pick(text: &str, threads: &[Named]) -> Option<ThreadPick> {
    match thread_target(text, threads) {
        ThreadTarget::Picked(pick) => Some(pick),
        ThreadTarget::Absent | ThreadTarget::Unresolved => None,
    }
}

/// Detects an explicit unnegated destination thread mention (e.g.
/// "in the Missing thread" or "in the Checkout fix conversation") that did not
/// match any listed thread in the current project.
fn has_unresolved_existing_thread_mention(folded: &str) -> bool {
    const DETERMINERS: &[&str] = &[
        "the", "that", "this", "these", "those", "a", "an", "my", "our", "your", "its",
        "existing", "same", "other", "another", "previous", "original", "older",
        "current", "active", "prior", "earlier", "old", "last", "next",
        "first", "second", "third", "new", "fresh", "separate", "own",
    ];
    const TECHNICAL_THREAD_TERMS: &[&str] = &[
        "main", "ui", "worker", "background", "render", "rendering", "event", "io",
        "network", "audio", "single", "multi", "parent", "child", "helper", "daemon",
        "host", "pool", "local", "global", "blocking", "async",
    ];
    for noun in ["thread", "conversation", "chat", "room"] {
        for (at, found) in folded.match_indices(noun) {
            let end = at + found.len();
            if folded[..at].chars().next_back().is_some_and(char::is_alphanumeric)
                || folded[end..].chars().next().is_some_and(char::is_alphanumeric)
            {
                continue;
            }
            let clause_start = folded[..at]
                .rfind(['.', '!', '?', '\n', ',', ';'])
                .map_or(0, |i| i + 1);
            let clause = &folded[clause_start..at];
            let mut word_spans: Vec<(usize, &str)> = Vec::new();
            let mut word_start: Option<usize> = None;
            for (i, ch) in clause.char_indices() {
                if ch.is_alphanumeric() || ch == '\'' || ch == '-' || ch == '_' || ch == '#' {
                    if word_start.is_none() {
                        word_start = Some(i);
                    }
                } else if let Some(s) = word_start.take() {
                    let w = clause[s..i].trim_matches(['\'', '-']);
                    if !w.is_empty() {
                        word_spans.push((clause_start + s, w));
                    }
                }
            }
            if let Some(s) = word_start {
                let w = clause[s..].trim_matches(['\'', '-']);
                if !w.is_empty() {
                    word_spans.push((clause_start + s, w));
                }
            }
            // Locate the nearest destination cue before the thread noun.
            let cue_pos = word_spans.iter().rposition(|(_, w)| {
                matches!(*w, "in" | "into" | "inside" | "use" | "using" | "continue" | "continuing")
            }).or_else(|| {
                word_spans.iter().rposition(|(_, w)| *w == "to").filter(|&pos| {
                    word_spans[..pos].iter().rev().take(4).any(|(_, w)| {
                        matches!(*w, "add" | "adding" | "move" | "moving" | "append" | "attach" | "back" | "switch" | "switching" | "change" | "changing")
                    })
                })
            });
            let Some(cue_pos) = cue_pos else {
                continue;
            };
            let after_cue = &word_spans[cue_pos + 1..];
            if after_cue.is_empty() {
                continue;
            }
            // Require a specific determiner ("the", "that", "this", "existing", etc.)
            // immediately after the cue so general phrases like "in chat" or
            // "use conversation history" don't count as unresolved named threads.
            if !matches!(
                after_cue[0].1,
                "the" | "that" | "this" | "existing" | "same" | "other" | "previous" | "original" | "older" | "our" | "my"
            ) {
                continue;
            }
            let first_title_idx = after_cue
                .iter()
                .position(|(_, w)| !DETERMINERS.contains(w));
            let Some(first_title_idx) = first_title_idx else {
                continue;
            };
            let title_words: Vec<&str> = after_cue[first_title_idx..]
                .iter()
                .map(|(_, w)| *w)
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
            let title_offset = after_cue[first_title_idx].0;
            if is_negated_before(folded, title_offset) {
                continue;
            }
            return true;
        }
    }
    false
}

/// The text names this listed thread in a thread role, even beside other
/// threads or "new thread". A title inside a longer named one, or shared by
/// two, doesn't count.
pub fn names_thread(text: &str, threads: &[Named], id: &str) -> bool {
    let clean = super::language::strip_quoted_speech(text);
    let text = fold(&clean);
    let Some(title) = threads.iter().find(|t| t.id == id).map(|t| fold(&t.name)) else { return false };
    thread_phrase_occurs(&text, &title) && !threads.iter().any(|t| {
        let other = fold(&t.name);
        t.id != id && thread_phrase_occurs(&text, &other) && phrase_occurs(&other, &title)
    })
}

fn match_existing_after_cue(after: &str, threads: &[Named]) -> Option<String> {
    let trimmed = after.trim_start();
    if let Some((quoted_name, _)) = super::language::quoted(trimmed) {
        let want = fold(quoted_name.trim());
        let found = threads.iter().filter(|t| fold(&t.name) == want).collect::<Vec<_>>();
        return (found.len() == 1).then(|| found[0].id.clone());
    }
    let folded = fold(trimmed);
    let found = threads
        .iter()
        .filter(|t| {
            let name = fold(&t.name);
            !name.is_empty()
                && folded
                    .strip_prefix(&name)
                    .is_some_and(|rest| rest.chars().next().is_none_or(|c| !c.is_alphanumeric()))
        })
        .collect::<Vec<_>>();
    let longest = found.iter().map(|t| t.name.len()).max()?;
    let best = found.iter().filter(|t| t.name.len() == longest).collect::<Vec<_>>();
    (best.len() == 1).then(|| best[0].id.clone())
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

fn find_title_cue(text: &str, existing_only: Option<bool>) -> Option<&str> {
    // ASCII lowercasing keeps byte offsets, so the title is cut from the text as typed.
    let lower = text.to_ascii_lowercase();
    let mut matches = Vec::new();
    for cue in ["call it ", "name it ", "title it ", "called ", "named ", "titled "] {
        let always_new = matches!(cue, "call it " | "name it " | "title it ");
        for (at, _) in lower.match_indices(cue) {
            if lower[..at].ends_with(|c: char| c.is_alphanumeric()) {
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

/// The title after "call it", "called", "named" or "titled" for a new thread,
/// kept as typed. Ignores references to an existing thread ("the existing
/// conversation called X").
pub fn new_title(text: &str) -> Option<String> {
    tidy_title(title_after_cue(text)?)
}

pub(super) fn title_after_cue(text: &str) -> Option<&str> {
    find_title_cue(text, Some(false))
}

fn existing_title_after_cue(text: &str) -> Option<&str> {
    find_title_cue(text, Some(true))
}

pub(super) fn any_title_after_cue(text: &str) -> Option<&str> {
    find_title_cue(text, None)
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
                let scope = folded[offset + cue.len()..].trim_start();
                if let Some((quoted, _)) = super::language::quoted(scope) {
                    return quoted.trim() == name;
                }
                scope.strip_prefix(&name).is_some_and(|tail| {
                    tail.is_empty() || tail.starts_with(char::is_whitespace)
                        || tail.starts_with([',', ':', ';', '!', '?', ')', '/', '\\'])
                        || tail.strip_prefix('.').is_some_and(|rest| rest.is_empty() || rest.starts_with(char::is_whitespace))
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

pub(in crate::personal_handoff) fn thread_framed(text: &str, mut at: usize, mut end: usize) -> bool {
    let before_char = text[..at].chars().next_back();
    let after_char = text[end..].chars().next();
    let wrapped = match (before_char, after_char) {
        (Some('"'), Some('"'))
        | (Some('\''), Some('\''))
        | (Some('`'), Some('`'))
        | (Some('“'), Some('”')) => true,
        _ => false,
    };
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

pub(in crate::personal_handoff) fn is_negated_before(text: &str, at: usize) -> bool {
    const SINGLE_NEGATORS: &[&str] = &[
        "not", "no", "never", "without", "avoid", "avoiding", "skip", "skipping",
        "don't", "dont", "cannot", "can't", "cant", "doesn't", "doesnt",
        "won't", "wont", "shouldn't", "shouldnt", "wouldn't", "wouldnt", "except",
    ];
    // Words that can bridge a noun-phrase determiner ("no") to its target.
    const NO_BRIDGE: &[&str] = &[
        "a", "an", "the", "this", "that", "these", "those", "any", "another", "other",
        "my", "our", "your", "its", "same", "existing", "previous", "original", "older",
        "new", "fresh", "separate", "own", "more", "extra", "second", "additional",
        "thread", "conversation", "chat", "room", "one", "called", "named", "titled",
        "agent", "agents", "worker", "workers", "assistant", "assistants", "reviewer",
        "project", "repo", "repository", "workspace", "folder",
    ];
    // Words that can bridge a clause/verb/contrast negator ("not", "don't",
    // "without", "instead of", "rather than") to a negated thread/worker/project.
    // Unrelated action/object words ("editing", "changes", "files", "copy") are
    // intentionally excluded so "without editing in the Methos thread" scopes
    // negation to "editing" rather than dropping the destination.
    const NEGATION_BRIDGE: &[&str] = &[
        "a", "an", "the", "this", "that", "these", "those", "any", "another", "other",
        "my", "our", "your", "its", "same", "existing", "previous", "original", "older",
        "new", "fresh", "separate", "own", "more", "extra", "second", "additional",
        "thread", "conversation", "chat", "room", "one", "called", "named", "titled",
        "agent", "agents", "worker", "workers", "assistant", "assistants", "reviewer",
        "project", "repo", "repository", "workspace", "folder",
        "in", "into", "inside", "on", "to", "for", "with", "by", "of", "at", "under",
        "it", "them", "work", "job", "task", "request",
        "be", "just", "only", "even", "actually", "still", "again", "back", "over", "out", "up",
        "use", "using", "want", "wanting", "need", "needing",
        "put", "putting", "place", "placing", "add", "adding", "include", "including",
        "move", "moving", "send", "sending", "run", "running", "do", "doing",
        "start", "starting", "open", "opening", "create", "creating", "make", "making",
        "launch", "launching", "spin", "spinning", "continue", "continuing",
        "keep", "keeping", "stay", "staying", "go", "going",
        "switch", "switching", "pick", "picking", "choose", "choosing", "try", "trying",
        "have", "having", "ask", "asking", "assign", "assigning", "reassign", "reassigning",
        "give", "giving", "hand", "handing", "pass", "passing",
        "delegate", "delegating", "route", "routing", "let", "letting", "tell", "telling",
        "get", "getting", "call", "calling", "name", "naming", "title", "titling",
    ];
    let clause = text[..at]
        .rsplit(['.', '!', '?', '\n', ',', ';'])
        .next()
        .unwrap_or(&text[..at]);
    let folded_clause = clause.to_lowercase().replace(['’', '‘'], "'");
    let words = folded_clause
        .split(|c: char| !c.is_alphanumeric() && c != '\'')
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>();
    for idx in 0..words.len() {
        if idx + 1 < words.len()
            && matches!((words[idx], words[idx + 1]), ("instead", "of") | ("rather", "than"))
        {
            let between = &words[idx + 2..];
            if between.len() <= 8 && between.iter().all(|w| NEGATION_BRIDGE.contains(w)) {
                return true;
            }
        }
        let w = words[idx];
        if SINGLE_NEGATORS.contains(&w) {
            let between = &words[idx + 1..];
            if w == "no" {
                if between.len() <= 6 && between.iter().all(|b| NO_BRIDGE.contains(b)) {
                    return true;
                }
            } else if between.len() <= 8 && between.iter().all(|b| NEGATION_BRIDGE.contains(b)) {
                return true;
            }
        }
    }
    false
}

fn unnegated_phrase(text: &str, phrase: &str) -> bool {
    if phrase.is_empty() {
        return false;
    }
    text.match_indices(phrase).any(|(at, found)| {
        let before = text[..at].chars().next_back();
        let rest = &text[at + found.len()..];
        let after_ok = rest.chars().next().is_none_or(|c| !c.is_alphanumeric())
            || rest
                .strip_prefix('s')
                .is_some_and(|after_s| after_s.chars().next().is_none_or(|c| !c.is_alphanumeric()));
        before.is_none_or(|c| !c.is_alphanumeric())
            && after_ok
            && !is_negated_before(text, at)
    })
}

fn thread_phrase_occurs(text: &str, phrase: &str) -> bool {
    if phrase.is_empty() {
        return false;
    }
    text.match_indices(phrase).any(|(at, found)| {
        let end = at + found.len();
        let before = text[..at].chars().next_back();
        let after = text[end..].chars().next();
        before.is_none_or(|c| !c.is_alphanumeric())
            && after.is_none_or(|c| !c.is_alphanumeric())
            && thread_framed(text, at, end)
            && !is_negated_before(text, at)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agents() -> Vec<Named> {
        [("jigga", "Opussy"), ("mythos", "Methos"), ("forge", "Negron"), ("null", "Null"), ("thadious", "Thadious")]
            .into_iter().map(|(id, name)| Named { id: id.into(), name: name.into() }).collect()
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
    }
}
