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
];

/// Words earlier in the same sentence that make the phrase a denial, a
/// condition or a plan rather than a report.
const NOT_A_REPORT: &[&str] = &[
    "no", "not", "nothing", "never", "nobody", "hasn't", "haven't", "isn't", "aren't", "didn't", "won't", "can't", "cannot",
    "if", "once", "when", "whether", "after", "until", "before", "unless",
];

/// True when `reply` reports, as fact, that work started or was handed over.
pub(super) fn claims_start(reply: &str) -> bool {
    let folded = reply.to_lowercase().replace(['’', '‘'], "'");
    folded.split_inclusive(['.', '!', '?', '\n']).any(|sentence| {
        if sentence.trim_end().ends_with('?') {
            return false;
        }
        let bare = sentence.trim().trim_end_matches(['.', '!']).trim();
        if matches!(bare, "on it" | "starting" | "started") {
            return true;
        }
        CLAIMS.iter().any(|claim| {
            sentence.match_indices(claim).any(|(at, found)| {
                let whole = !sentence[..at].chars().next_back().is_some_and(char::is_alphanumeric)
                    && !sentence[at + found.len()..].chars().next().is_some_and(char::is_alphanumeric);
                whole && !sentence[..at].split(|c: char| !c.is_alphanumeric() && c != '\'').any(|word| NOT_A_REPORT.contains(&word))
            })
        })
    })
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
