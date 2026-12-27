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

/// Openers that make the message a question, a quote, a negation or a status
/// ask. These never start work, however the rest reads.
const NOT_WORK: &[&str] = &[
    "tell me ", "explain ", "summarize ", "describe ", "what ", "what's ", "why ", "how ", "when ", "where ",
    "who ", "which ", "is ", "are ", "was ", "were ", "did ", "does ", "do you ", "have you ", "has ", "if ",
    "suppose ", "imagine ", "don't ", "do not ", "never ", "wait", "stop", "cancel", "update me ", "thanks",
    "thank you", "get me ", "give me ", "show me ", "remind me ", "no ", "not ", "looks ",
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
    if NOT_WORK.iter().any(|p| rest.starts_with(p)) {
        return false;
    }
    let mut framed = false;
    while let Some((frame, next)) = FRAMES.iter().find_map(|p| rest.strip_prefix(p).map(|n| (*p, n))) {
        framed |= DESIRE.contains(&frame);
        rest = next.trim_start().to_owned();
        if NOT_WORK.iter().any(|p| rest.starts_with(p)) {
            return false;
        }
    }
    // "a new dev reload" or "a thread for…" only counts after a frame like
    // "we need"; on its own a bare noun phrase is just talk.
    WORK.iter().any(|p| rest.starts_with(p) && (framed || !matches!(*p, "a " | "an " | "a new " | "an new " | "another ")))
}

/// A question, quote, thanks or negation: never a reason to offer Start,
/// whatever Alfred proposed.
pub fn clearly_not_work(text: &str) -> bool {
    let scoped = fold(crate::assistant_conversation::strip_leading_scope(text).trim());
    let mut rest = scoped.as_str();
    while let Some(next) = FRAMES.iter().find_map(|p| rest.strip_prefix(p)) {
        rest = next.trim_start();
    }
    scoped.is_empty() || scoped.starts_with(['"', '\'', '`', '“', '>'])
        || (scoped.trim_end().ends_with('?') && !asks_for_action(&scoped))
        || NOT_WORK.iter().any(|p| scoped.starts_with(p) || rest.starts_with(p))
        || matches!(scoped.trim_end_matches(['.', '!']), "ok" | "okay" | "cool" | "nice" | "great" | "got it" | "lol" | "hmm")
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
const NEGATE: &[&str] = &["not", "never", "without", "except", "dont", "don't", "no"];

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
            && best.as_ref().is_none_or(|(_, used)| name.len() > *used)
        {
            best = Some((agent.id.clone(), name.len()));
        }
    }
    if best.is_some() {
        return best;
    }
    let word = &tokens[index].0;
    let by_id = agents.iter().filter(|a| fold(&a.id) == *word).collect::<Vec<_>>();
    let shadowed = agents.iter().any(|a| fold(&a.name) == *word);
    (by_id.len() == 1 && !shadowed).then(|| (by_id[0].id.clone(), 1))
}

/// "new thread", "call it X", or an existing thread's exact title.
pub fn thread_pick(text: &str, threads: &[Named]) -> Option<ThreadPick> {
    let folded = fold(text);
    let title = new_title(text);
    let new = ["new thread", "new chat", "a thread called", "a thread named", "new one", "fresh thread", "separate thread"]
        .iter().any(|p| folded.contains(p));
    if new || title.is_some() {
        if let Some(title) = &title {
            // "call it Bug #4" with an existing Bug #4 still means a new thread.
            return Some(ThreadPick::New { title: Some(title.clone()) });
        }
        return Some(ThreadPick::New { title: None });
    }
    let found = threads.iter().filter(|t| phrase_occurs(&folded, &fold(&t.name))).collect::<Vec<_>>();
    // A title inside another title ("Bug" in "Bug #4") must not pick both.
    let longest = found.iter().map(|t| t.name.len()).max()?;
    let best = found.iter().filter(|t| t.name.len() == longest).collect::<Vec<_>>();
    (best.len() == 1).then(|| ThreadPick::Existing(best[0].id.clone()))
}

/// The text names this listed thread, even beside other threads or "new
/// thread". A title inside a longer named one, or shared by two, doesn't count.
pub fn names_thread(text: &str, threads: &[Named], id: &str) -> bool {
    let text = fold(text);
    let Some(title) = threads.iter().find(|t| t.id == id).map(|t| fold(&t.name)) else { return false };
    phrase_occurs(&text, &title) && !threads.iter().any(|t| {
        let other = fold(&t.name);
        t.id != id && phrase_occurs(&text, &other) && phrase_occurs(&other, &title)
    })
}

/// The title after "call it", "called", "named" or "titled", kept as typed.
pub fn new_title(text: &str) -> Option<String> {
    // ASCII lowercasing keeps byte offsets, so the title is cut from the text as typed.
    let lower = text.to_ascii_lowercase();
    // A cue counts only as a whole word: "renamed", "untitled" and
    // "recalled" don't name a thread.
    let (at, cue) = ["call it ", "called ", "named ", "titled ", "name it ", "title it "]
        .iter().filter_map(|cue| lower.match_indices(cue).map(|(at, _)| at)
            .find(|&at| !lower[..at].ends_with(|c: char| c.is_alphanumeric())).map(|at| (at, cue.len())))
        .min_by_key(|(at, _)| *at)?;
    tidy_title(&text[at + cue..])
}

/// `new_title`, with a trailing " in <project>" or " for <project>" cut when
/// one of `projects` is named at the end of the title.
pub fn new_title_in(text: &str, projects: &[Named]) -> Option<String> {
    new_title(text).and_then(|title| trim_project_tail(&title, projects))
}

/// Cut a trailing " in <project>" or " for <project>" (case-insensitive) from a
/// thread title so "called WDA bug 6 in apex-deck" doesn't repeat the project.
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
            !name.is_empty() && (tail == format!(" in {name}") || tail == format!(" for {name}"))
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
    let end = raw.find(['.', ',', ';', '\n', '!', '?']).unwrap_or(raw.len());
    let mut title = raw[..end].trim().trim_matches(['"', '\'', '“', '”', '`']).trim().to_owned();
    for stop in [" and ", " with ", " for ", " then "] {
        if let Some(cut) = title.to_ascii_lowercase().find(stop) {
            title.truncate(cut);
        }
    }
    let title = title.trim().trim_matches(['"', '\'', '“', '”', '`']).trim().chars().take(100).collect::<String>();
    (!title.is_empty()).then_some(title)
}

/// A linked machine that the human may name in a request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MachineCandidate {
    pub host_id: String,
    pub name: String,
    pub os: Option<String>,
}

/// Which linked machine the human's words selected, if any.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MachineChoice {
    None,
    One(String),
    Ambiguous(Vec<String>),
}

/// True when the human explicitly picks this server/machine (as opposed to a linked machine).
pub fn picks_local_machine(text: &str, bare: bool) -> bool {
    let folded = fold(text);
    let explicit = [
        "this machine",
        "this server",
        "this computer",
        "this host",
    ]
    .iter()
    .any(|cue| phrase_occurs(&folded, cue));
    if explicit {
        return true;
    }
    if !bare {
        return false;
    }
    let trimmed = folded
        .trim()
        .trim_end_matches(['.', '!'])
        .trim_start_matches("on ")
        .trim();
    matches!(trimmed, "local" | "locally" | "here" | "this one" | "local machine" | "the local machine" | "local server" | "the local server")
}

/// Find every unshadowed link-name match: a shorter name is dropped ONLY if
/// every one of its occurrences sits strictly inside a longer matched name's span
/// (e.g., "MacBook" inside "MacBook Pro"), never across separate mentions like
/// "on PC and on MacBook".
fn matched_machine_names<'a>(
    folded: &str,
    machines: &'a [MachineCandidate],
) -> Vec<(&'a MachineCandidate, Vec<(usize, usize)>)> {
    let name_hits: Vec<(&MachineCandidate, Vec<(usize, usize)>)> = machines
        .iter()
        .filter_map(|m| {
            let name = fold(m.name.trim());
            let spans = phrase_spans(folded, &name);
            (!name.is_empty() && !spans.is_empty()).then_some((m, spans))
        })
        .collect();
    let all_spans: Vec<(usize, usize)> = name_hits
        .iter()
        .flat_map(|(_, spans)| spans.iter().copied())
        .collect();
    name_hits
        .into_iter()
        .filter_map(|(m, spans)| {
            let unshadowed: Vec<(usize, usize)> = spans
                .into_iter()
                .filter(|&(s, e)| {
                    !all_spans
                        .iter()
                        .any(|&(os, oe)| os <= s && oe >= e && (oe - os) > (e - s))
                })
                .collect();
            (!unshadowed.is_empty()).then_some((m, unshadowed))
        })
        .collect()
}

fn has_unconsumed_cue(folded: &str, cue: &str, consumed_spans: &[(usize, usize)]) -> bool {
    phrase_spans(folded, cue).into_iter().any(|(s, e)| {
        // Beside a machine's own name, "Windows" or "Mac" alone is more likely the
        // subject ("fix the Windows build on my MacBook") than a second machine.
        let before = &folded[..s];
        let placed = before.ends_with("my ")
            || (cue != "windows" && (before.ends_with("on ") || before.ends_with("on the ")));
        (consumed_spans.is_empty() || placed)
            && !consumed_spans.iter().any(|&(cs, ce)| s < ce && cs < e)
    })
}

/// Match a machine from the human's own words: the link's name, plus "Mac",
/// "MacBook" and "laptop" for macOS ("laptop" counts ONLY when exactly one Mac
/// is linked), and "PC", "Windows" and "Windows machine" for Windows.
pub fn machine_pick(text: &str, machines: &[MachineCandidate]) -> MachineChoice {
    if machines.is_empty() {
        return MachineChoice::None;
    }
    let folded = fold(text);
    // 1. Exact link name matches (unshadowed by a longer containing link name).
    let kept_hits = matched_machine_names(&folded, machines);
    let kept_spans: Vec<(usize, usize)> = kept_hits
        .iter()
        .flat_map(|(_, spans)| spans.iter().copied())
        .collect();

    // 2. OS cues evaluated ONLY on spans not already consumed by a matched link name,
    //    so exact link names win over generic OS cues ("MacBook" won't also pull in
    //    "Studio Mac") while separate cues ("on my PC and on MacBook") still match both.
    let mac_count = machines
        .iter()
        .filter(|m| m.os.as_deref().is_some_and(|os| os.eq_ignore_ascii_case("macos")))
        .count();
    let wants_mac = has_unconsumed_cue(&folded, "mac", &kept_spans)
        || has_unconsumed_cue(&folded, "macbook", &kept_spans)
        || (mac_count == 1 && has_unconsumed_cue(&folded, "laptop", &kept_spans));
    let wants_windows = has_unconsumed_cue(&folded, "windows machine", &kept_spans)
        || has_unconsumed_cue(&folded, "windows", &kept_spans)
        || has_unconsumed_cue(&folded, "pc", &kept_spans);

    let mut matched: Vec<&MachineCandidate> = kept_hits.iter().map(|(m, _)| *m).collect();
    for m in machines {
        if matched.iter().any(|x| x.host_id == m.host_id) {
            continue;
        }
        let is_mac = m.os.as_deref().is_some_and(|os| os.eq_ignore_ascii_case("macos"));
        let is_win = m.os.as_deref().is_some_and(|os| os.eq_ignore_ascii_case("windows"));
        if (wants_mac && is_mac) || (wants_windows && is_win) {
            matched.push(m);
        }
    }
    match matched.as_slice() {
        [] => MachineChoice::None,
        [one] => MachineChoice::One(one.host_id.clone()),
        many => MachineChoice::Ambiguous(many.iter().map(|m| m.name.clone()).collect()),
    }
}

/// What "Windows" or "Mac" describes when it is about the work and not about where to do it.
const SUBJECT: [&str; 12] = [
    "build", "builds", "version", "installer", "app", "release", "test", "tests", "bug", "crash", "port", "support",
];

fn next_word(folded: &str, end: usize) -> String {
    folded[end..]
        .split(|c: char| !c.is_alphanumeric())
        .find(|w| !w.is_empty())
        .unwrap_or("")
        .to_owned()
}

/// `text` says where NOT to work ("not on Studio Mac", "anywhere but the PC", "don't use this
/// machine"), so the computer it names was never chosen.
pub fn leaves_out_a_machine(text: &str, machines: &[MachineCandidate]) -> bool {
    if machines.is_empty() {
        return false;
    }
    let folded = fold(text);
    let left_out = |start: usize| {
        let clause = folded[..start].rsplit([',', '.', ';', ':', '!', '?', '\n']).next().unwrap_or("");
        let mut words = clause
            .split(|c: char| !(c.is_alphanumeric() || c == '\''))
            .filter(|word| !word.is_empty())
            .rev()
            .skip_while(|word| {
                matches!(
                    *word,
                    "on" | "in" | "at" | "to" | "the" | "my" | "your" | "use" | "using" | "run" | "running" | "start" | "put"
                        | "do" | "pick" | "choose" | "it" | "this" | "that" | "them" | "anything" | "ever"
                )
            });
        match words.next() {
            Some("not" | "never" | "no" | "without" | "except" | "excluding" | "dont" | "don't" | "besides" | "than" | "avoid" | "skip" | "nor" | "neither") => true,
            Some("but") => matches!(words.next(), Some("anywhere" | "everywhere" | "anything" | "everything" | "any" | "nothing" | "nowhere")),
            _ => false,
        }
    };
    let names = matched_machine_names(&folded, machines).into_iter().flat_map(|(_, spans)| spans);
    let cues = ["windows", "pc", "mac", "macbook", "laptop"]
        .iter()
        .flat_map(|cue| phrase_spans(&folded, cue))
        .filter(|(_, end)| !SUBJECT.contains(&next_word(&folded, *end).as_str()));
    let here = ["this machine", "this server", "this computer", "this host", "here"].iter().flat_map(|cue| phrase_spans(&folded, cue));
    names.chain(cues).chain(here).any(|(start, _)| left_out(start))
}

/// A question, or a sentence with a "not" anywhere in it, picks nothing.
pub fn asks_or_denies(text: &str) -> bool {
    let folded = fold(text);
    folded.contains('?') || folded.split(|c: char| !(c.is_alphanumeric() || c == '\'')).any(denies)
}

fn denies(word: &str) -> bool {
    matches!(
        word,
        "not" | "never" | "without" | "except" | "excluding" | "dont" | "but" | "anything" | "anywhere"
            | "everything" | "everywhere" | "other" | "besides" | "than" | "neither" | "nor" | "avoid"
    ) || word.ends_with("n't")
}

/// True when the only sign of a machine is a word like "Windows" that may just as well be
/// about the work ("fix the Windows build", "the Mac version crashes") as about where to do it.
pub fn machine_cue_is_loose(text: &str, machines: &[MachineCandidate]) -> bool {
    let folded = fold(text);
    if !matched_machine_names(&folded, machines).is_empty() {
        return false;
    }
    ["windows", "pc", "mac", "macbook", "laptop"].iter().all(|cue| {
        phrase_spans(&folded, cue).into_iter().all(|(start, end)| {
            let next = next_word(&folded, end);
            if folded[..start].ends_with("my ") && !SUBJECT.contains(&next.as_str()) {
                return false;
            }
            if *cue == "windows" {
                return !matches!(next.as_str(), "machine" | "pc" | "computer" | "laptop" | "box");
            }
            SUBJECT.contains(&next.as_str())
        })
    })
}

/// True when `text` unambiguously names `host_id` in the context of ALL linked `machines`
/// (and `local_host_id` for this server). Generic OS cues ("Mac", "laptop", "PC") only
/// identify a specific linked machine when it is the ONLY machine with that OS.
pub fn host_explicitly_named(
    text: &str,
    host_id: &str,
    local_host_id: &str,
    machines: &[MachineCandidate],
) -> bool {
    if host_id == local_host_id {
        return picks_local_machine(text, false);
    }
    let Some(target) = machines.iter().find(|m| m.host_id == host_id) else {
        return false;
    };
    let folded = fold(text);
    let kept_hits = matched_machine_names(&folded, machines);
    if kept_hits.iter().any(|(m, _)| m.host_id == host_id) {
        return true;
    }
    let kept_spans: Vec<(usize, usize)> = kept_hits
        .iter()
        .flat_map(|(_, spans)| spans.iter().copied())
        .collect();
    let is_mac = target
        .os
        .as_deref()
        .is_some_and(|os| os.eq_ignore_ascii_case("macos"));
    if is_mac {
        let mac_count = machines
            .iter()
            .filter(|m| m.os.as_deref().is_some_and(|os| os.eq_ignore_ascii_case("macos")))
            .count();
        if mac_count == 1
            && (has_unconsumed_cue(&folded, "mac", &kept_spans)
                || has_unconsumed_cue(&folded, "macbook", &kept_spans)
                || has_unconsumed_cue(&folded, "laptop", &kept_spans))
        {
            return true;
        }
    }
    let is_win = target
        .os
        .as_deref()
        .is_some_and(|os| os.eq_ignore_ascii_case("windows"));
    if is_win {
        let win_count = machines
            .iter()
            .filter(|m| m.os.as_deref().is_some_and(|os| os.eq_ignore_ascii_case("windows")))
            .count();
        if win_count == 1
            && (has_unconsumed_cue(&folded, "windows machine", &kept_spans)
                || has_unconsumed_cue(&folded, "windows", &kept_spans)
                || has_unconsumed_cue(&folded, "pc", &kept_spans))
        {
            return true;
        }
    }
    false
}

/// Every distinct project id named in `text` ("in apex-deck", "for hem", "on tiles").
pub fn project_picks(text: &str, projects: &[Named]) -> Vec<String> {
    let folded = fold(text);
    let mut ids = Vec::new();
    for p in projects {
        let name = fold(&p.name);
        if name.is_empty() {
            continue;
        }
        let matched = ["in ", "for ", "on ", "to ", "at "]
            .iter()
            .any(|cue| phrase_occurs(&folded, &format!("{cue}{name}")))
            || folded.trim_start().starts_with(&format!("{name},"))
            || folded.trim_start().starts_with(&format!("{name}:"))
            || folded.contains(&format!("{name}/"));
        if matched && !ids.contains(&p.id) {
            ids.push(p.id.clone());
        }
    }
    ids
}

/// Projects whose name appears anywhere in `text`. Only for the answer to "which project?":
/// elsewhere a name can be an ordinary word.
pub fn projects_mentioned(text: &str, projects: &[Named]) -> Vec<String> {
    let folded = fold(text);
    projects
        .iter()
        .filter(|p| !fold(&p.name).is_empty() && phrase_occurs(&folded, &fold(&p.name)))
        .map(|p| p.id.clone())
        .collect()
}

/// The first project named comes after a "stop" or a "not", so it wasn't chosen.
pub fn turns_down(text: &str, projects: &[Named]) -> bool {
    let folded = fold(text);
    let Some(at) = projects
        .iter()
        .flat_map(|p| phrase_spans(&folded, &fold(&p.name)))
        .map(|(start, _)| start)
        .min()
    else {
        return false;
    };
    let before: Vec<&str> = folded[..at]
        .split(|c: char| !(c.is_alphanumeric() || c == '\''))
        .filter(|word| !word.is_empty() && *word != "please")
        .collect();
    before.first().is_some_and(|word| matches!(*word, "stop" | "cancel" | "pause" | "skip"))
        || before.iter().any(|word| denies(word))
}

/// Nothing in `text` but the names of projects and computers, and words that only choose one.
/// A project named in any other sentence may be a question, or a project to leave out.
pub fn only_chooses(text: &str, projects: &[Named], machines: &[MachineCandidate]) -> bool {
    let folded = fold(text);
    if folded.contains('?') {
        return false;
    }
    let mut rest = folded.clone().into_bytes();
    for name in projects.iter().map(|p| &p.name).chain(machines.iter().map(|m| &m.name)) {
        for (start, end) in phrase_spans(&folded, &fold(name)) {
            rest[start..end].fill(b' ');
        }
    }
    // Names begin and end between words, so what is left is still whole words.
    let rest = String::from_utf8(rest).unwrap_or(folded);
    rest.split(|c: char| !(c.is_alphanumeric() || c == '\'' || c == '’'))
        .filter(|word| !word.is_empty())
        .all(|word| {
            matches!(
                word,
                "the" | "project" | "folder" | "repo" | "one" | "in" | "on" | "for" | "to" | "at" | "of" | "with" | "please"
                    | "use" | "go" | "pick" | "choose" | "take" | "try" | "do" | "run" | "start" | "put" | "make" | "it"
                    | "it's" | "its" | "that" | "that's" | "this" | "my" | "i" | "i'd" | "i'll" | "mean" | "meant" | "want" | "say"
                    | "let's" | "lets" | "yes" | "yeah" | "yep" | "ok" | "okay" | "sure" | "thanks" | "machine" | "computer"
                    | "pc" | "mac" | "macbook" | "laptop" | "desktop" | "windows" | "linux" | "s" | "should" | "be"
                    | "here" | "local" | "locally" | "server" | "host"
            )
        })
}

/// "in apex-deck", "for hem", "on tiles": a project the human named.
pub fn project_pick(text: &str, projects: &[Named]) -> Option<String> {
    let found = project_picks(text, projects);
    (found.len() == 1).then(|| found[0].clone())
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
        | "start it" | "do it" | "yes please" | "please do" | "sounds good" | "go for it" | "ship it" | "👍")
}

fn phrase_spans(text: &str, phrase: &str) -> Vec<(usize, usize)> {
    if phrase.is_empty() {
        return Vec::new();
    }
    text.match_indices(phrase)
        .filter_map(|(at, found)| {
            let before = text[..at].chars().next_back();
            let after = text[at + found.len()..].chars().next();
            (before.is_none_or(|c| !c.is_alphanumeric())
                && after.is_none_or(|c| !c.is_alphanumeric()))
            .then_some((at, at + found.len()))
        })
        .collect()
}

fn phrase_occurs(text: &str, phrase: &str) -> bool {
    !phrase_spans(text, phrase).is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_project_named_after_a_stop_or_a_not_was_not_chosen() {
        let projects = [Named { id: "h".into(), name: "Helius".into() }, Named { id: "a".into(), name: "Atlas".into() }];
        for text in ["stop Helius", "please stop Helius", "Don’t use Helius", "not in Atlas", "anything but not Helius", "anything but Helius", "anywhere other than in Atlas"] {
            assert!(turns_down(text, &projects), "{text}");
        }
        for text in ["Helius", "Helius, not Atlas", "in Helius, and don't push", "no, in Helius", "never mind"] {
            assert!(!turns_down(text, &projects), "{text}");
        }
        let machines = [MachineCandidate { host_id: "m".into(), name: "Studio Mac".into(), os: None }];
        for text in ["Helius", "the Helius one please", "Let’s use Atlas", "Helius on Studio Mac", "I meant Atlas."] {
            assert!(only_chooses(text, &projects, &machines), "{text}");
        }
        for text in ["anything but Helius", "Helius?", "why Helius", "Helius is broken", "no Helius", "leave Atlas out of it"] {
            assert!(!only_chooses(text, &projects, &machines), "{text}");
        }
    }

    #[test]
    fn a_computer_named_after_a_not_was_not_chosen() {
        let machines = [
            MachineCandidate { host_id: "m".into(), name: "Studio Mac".into(), os: Some("macos".into()) },
            MachineCandidate { host_id: "w".into(), name: "Tower".into(), os: Some("windows".into()) },
        ];
        for text in [
            "Not on Studio Mac", "not on Studio Mac.", "Don’t use the PC", "anywhere but Tower", "anything but the Mac", "never on my laptop",
            "not this machine", "not here", "Helius, not on Studio Mac", "Have Coder fix the tests in Helius, but not on Tower", "any computer other than the Mac",
        ] {
            assert!(leaves_out_a_machine(text, &machines), "{text}");
        }
        for text in [
            "Studio Mac", "on the PC", "this machine", "Don't touch the tests, fix the build on Tower", "Fix the login in Helius, but on my Mac",
            "Fix what doesn't work on my Mac", "not the Windows build, the Linux one", "no, Studio Mac",
        ] {
            assert!(!leaves_out_a_machine(text, &machines), "{text}");
        }
        assert!(!leaves_out_a_machine("not on Studio Mac", &[]));
        for text in ["Studio Mac", "On Studio Mac please", "the PC", "here", "locally", "this server", "use my laptop"] {
            assert!(only_chooses(text, &[], &machines), "{text}");
        }
        for text in ["Studio Mac is asleep", "why Studio Mac", "is Studio Mac on?", "Tower keeps crashing"] {
            assert!(!only_chooses(text, &[], &machines), "{text}");
        }
        assert!(asks_or_denies("is the Mac faster?") && asks_or_denies("it isn’t on the Mac") && !asks_or_denies("use Coder on the Mac"));
    }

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
        let projects = vec![Named { id: "p1".into(), name: "apex-deck".into() }, Named { id: "p2".into(), name: "hem".into() }];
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
    fn only_a_short_yes_confirms() {
        assert!(confirms("Yes"));
        assert!(confirms("go"));
        assert!(confirms("do it!"));
        assert!(!confirms("yes but use thadious"));
        assert!(!confirms("why"));
    }
}
