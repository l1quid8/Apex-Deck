//! Alfred's own words may not say a job has started when Deck saved none.
//!
//! This is a last check on a reply the model wrote by itself. It fails
//! closed: a wrong match costs one plain "I haven't started any work" line,
//! a miss would show the person a start that never happened.

/// What Deck says in place of an unbacked start claim. Same wording the
/// handoff resolver already uses when nothing was started.
pub(super) const NOT_STARTED: &str = "I haven’t started any work. Did you want me to hand this off or just talk it through?";

/// Phrases that say work is under way or was just handed over.
const CLAIMS: &[&str] = &[
    "has started", "have started", "i've started", "i started", "is starting", "are starting", "i'm starting", "i am starting",
    "starting that now", "starting it now", "starting this now", "starting now", "has begun", "is underway", "is under way",
    "kicked off", "kicking off", "is working on", "are working on", "is now working", "is on it", "are on it", "i'm on it", "he's on it", "she's on it", "they're on it",
    "handed that", "handed it", "handed this", "i've asked", "i have asked", "i asked", "i've sent", "i have sent", "i sent", "i've told", "i told",
    "just started", "started on it", "started on that", "started on this", "got it started", "on the case", "taking care of",
    "working on it", "working on that", "working on this", "is handling", "are handling", "picked it up", "picked that up", "picked this up",
    "passed it", "passed that", "passed this", "sent it over", "sent that over", "sent this over",
    "handing it to", "handing that to", "handing this to", "handing it over", "handing that over", "handing this over",
    "i've assigned", "i assigned", "assigned to", "i've delegated", "i delegated", "delegated to", "i've dispatched", "i dispatched", "dispatched to",
    "i've queued", "i queued", "queued up", "i've opened", "i opened", "i've created", "i created", "i've put", "i've got it",
    "in progress", "hands now", "in good hands", "taking a look", "looking into it", "looking into that", "looking into this",
    "consider it done", "will report back", "that's with", "it's with", "this is with",
];

/// A whole sentence that is nothing but one of these is a claim too.
const BARE_CLAIMS: &[&str] = &["on it", "starting", "started", "will do", "done", "underway", "under way", "handled", "sorted"];

/// Words earlier in the same sentence that make the phrase a denial, a
/// condition or a plan rather than a report.
const NOT_A_REPORT: &[&str] = &[
    "no", "not", "nothing", "never", "nobody", "hasn't", "haven't", "isn't", "aren't", "didn't", "won't", "can't", "cannot",
    "if", "once", "when", "whether", "after", "until", "before", "unless",
    "could", "would", "can", "should", "might", "may", "either",
];

/// Anywhere in the sentence, these make it an offer that waits for the person.
const WAITS_FOR_YOU: &[&str] = &["if you", "once you", "when you", "after you", "until you", "as soon as", "say the word", "let me know"];

/// "I started out assuming…" is about Alfred's thinking, not about work.
const NOT_AFTER_STARTED: &[&str] = &["out", "by", "to", "off", "from", "as", "assuming", "thinking"];

/// A promise counts only when it says the hand-over is happening right now.
const PROMISES: &[&str] = &["i'll", "i will", "i'm going to", "let me"];
const HAND_OVER: &[&str] = &["get", "have", "hand", "ask", "pass", "send", "put", "assign", "delegate", "kick", "start"];
const RIGHT_NOW: &[&str] = &["now", "right away", "straight away", "immediately", "at once"];

/// "I have Methos on it", "I've got Methos working on that".
const I_PUT: &[&str] = &["i have", "i've got", "i got", "i put"];
const ON_THE_JOB: &[&str] = &["on it", "on that", "on this", "onto it", "working on"];

fn word_edge(c: Option<char>) -> bool {
    !c.is_some_and(|c| c.is_alphanumeric() || c == '\'')
}

/// Where `phrase` stands as whole words in `sentence`.
fn whole<'a>(sentence: &'a str, phrase: &'a str) -> impl Iterator<Item = usize> + 'a {
    sentence.match_indices(phrase).filter(move |(at, found)| word_edge(sentence[..*at].chars().next_back()) && word_edge(sentence[at + found.len()..].chars().next())).map(|(at, _)| at)
}

fn has(sentence: &str, phrases: &[&str]) -> bool {
    phrases.iter().any(|phrase| whole(sentence, phrase).next().is_some())
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_alphanumeric() && c != '\'').filter(|word| !word.is_empty())
}

/// Lower case, plain apostrophes, one line, and without what the reply only
/// quotes: quoted words are someone's wording, not Alfred's report.
fn folded(reply: &str) -> String {
    let mut out = String::new();
    let mut closing = None;
    for c in reply.chars() {
        match (closing, c) {
            (Some(end), c) if c == end => { closing = None; out.push(' '); }
            (Some(_), _) => {}
            (None, '“') => closing = Some('”'),
            (None, '"') => closing = Some('"'),
            (None, '‘') => closing = Some('’'),
            (None, '’') => out.push('\''),
            (None, '\n') => out.push(' '),
            (None, c) => out.extend(c.to_lowercase()),
        }
    }
    out
}

/// A friendly opener, not a denial of what follows it.
const POLITE: &[&str] = &["no problem", "no worries", "not a problem", "no sweat", "no trouble", "not at all"];

fn sentence_claims(sentence: &str) -> bool {
    let mut plain = sentence.to_owned();
    for opener in POLITE {
        loop {
            let found = whole(&plain, opener).next();
            let Some(at) = found else { break };
            plain.replace_range(at..at + opener.len(), "");
        }
    }
    let sentence = plain.as_str();
    if sentence.trim_end().ends_with('?') || has(sentence, WAITS_FOR_YOU) {
        return false;
    }
    let bare = sentence.trim().trim_end_matches(['.', '!']).trim();
    if BARE_CLAIMS.contains(&bare) {
        return true;
    }
    let report = |at: usize| !words(&sentence[..at]).any(|word| NOT_A_REPORT.contains(&word));
    let phrase = CLAIMS.iter().any(|claim| {
        whole(sentence, claim).any(|at| {
            let next = words(&sentence[at + claim.len()..]).next();
            report(at) && !(claim.ends_with("started") && next.is_some_and(|word| NOT_AFTER_STARTED.contains(&word)))
        })
    });
    let promised = has(sentence, RIGHT_NOW) && PROMISES.iter().any(|promise| {
        whole(sentence, promise).any(|at| report(at) && words(&sentence[at + promise.len()..]).next().is_some_and(|verb| HAND_OVER.contains(&verb)))
    });
    let put = has(sentence, ON_THE_JOB) && I_PUT.iter().any(|lead| whole(sentence, lead).any(report));
    let holds = ["has it", "has it now", "has this", "has that"].iter().any(|end| bare.ends_with(end) && whole(bare, end).any(report));
    phrase || promised || put || holds
}

/// True when `reply` reports, as fact, that work started or was handed over.
pub(super) fn claims_start(reply: &str) -> bool {
    folded(reply).split_inclusive(['.', '!', '?']).any(sentence_claims)
}

/// The part of a draft before its first start claim. A reply still being
/// written may show only this while no job is known to be saved.
pub(super) fn before_claim(draft: &str) -> &str {
    let mut start = 0;
    for (at, c) in draft.char_indices() {
        if matches!(c, '.' | '!' | '?' | '\n') {
            let end = at + c.len_utf8();
            if claims_start(&draft[start..end]) {
                return draft[..start].trim_end();
            }
            start = end;
        }
    }
    if claims_start(&draft[start..]) { draft[..start].trim_end() } else { draft }
}

#[cfg(test)]
mod tests {
    use super::claims_start;

    #[test]
    fn reports_of_a_start_are_claims() {
        for reply in [
            "Sure, starting that now.",
            "On it.",
            "Methos has started the dark mode work.",
            "Methos is starting on that now in Login polish.",
            "I’ve handed that to Methos and he’s on it.",
            "Kicked off. Opussy is working on it now.",
            "Done deal, I’ve started Methos on it.",
            "Got it! I asked Negron to take a look.",
            "No problem, Methos is working on it.",
            "No worries! Kicked off.",
        ] {
            assert!(claims_start(reply), "{reply}");
        }
    }

    #[test]
    fn denials_questions_conditions_and_plain_talk_are_not_claims() {
        for reply in [
            "I haven’t started any work. Did you want me to hand this off or just talk it through?",
            "Nothing has started yet. Should I hand it to Methos?",
            "No work has started.",
            "Once Methos has started I’ll tell you.",
            "Do you want me to check whether Methos has started?",
            "Happy to. Which project is the login bug in?",
            "I can start that for you. Who should take it?",
            "The restarting loop is the bug; a fix is working once the cache clears.",
            "It’s 9:40 in the evening in Tokyo.",
        ] {
            assert!(!claims_start(reply), "{reply}");
        }
    }
}
