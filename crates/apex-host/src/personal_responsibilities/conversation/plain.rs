//! Watches asked for in everyday words, and which thread the words name.
use super::language::{normalized, quoted};
use crate::personal_responsibilities::WatchCondition;
use crate::personal_worker::rooms;

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Plain {
    pub topic: String,
    /// The agent in "when Coder finishes ...".
    pub agent: Option<String>,
    pub condition: WatchCondition,
    /// The part that may carry "through Friday".
    pub head: String,
}

impl Plain {
    /// Only "watch X through Friday" with no condition is the older release watch.
    pub fn timed(&self) -> bool {
        normalized(&self.head)
            .split(' ')
            .any(|w| matches!(w, "through" | "until" | "thru" | "by"))
    }
}

const WATCH: &[&str] = &["watch ", "monitor ", "keep an eye on ", "keep tabs on ", "keep track of "];
const NOTIFY: &[&str] = &[
    "ping me", "tell me", "notify me", "message me", "alert me", "text me", "let me know",
];
const STATES: &[(WatchCondition, &[&str])] = &[
    (
        WatchCondition::Blocked,
        &["is blocked", "gets blocked", "is stuck", "gets stuck", "needs me", "needs my input", "needs my approval", "needs my ok", "blocked", "stuck", "blocks"],
    ),
    (
        WatchCondition::Finished,
        &["is done", "is finished", "is ready", "is complete", "gets done", "gets finished", "finishes", "completes", "wraps up", "done", "finished", "ready", "complete"],
    ),
    (
        WatchCondition::Failed,
        &["fails", "breaks", "errors out", "errors", "goes wrong", "failed"],
    ),
    (WatchCondition::Any, &["changes", "has any change", "has news", "has an update"]),
];

fn strip_states(clause: &str) -> Option<(&str, WatchCondition, &'static str)> {
    STATES.iter().find_map(|(condition, states)| {
        states.iter().find_map(|state| {
            let rest = clause.strip_suffix(state)?;
            (rest.is_empty() || rest.ends_with(' ')).then(|| (rest.trim_end(), *condition, *state))
        })
    }).filter(|(rest, _, _)| !negated(rest))
}

/// "It is not", "no longer", "never" right before a state asks for its opposite,
/// which is no watch this module knows.
fn negated(before: &str) -> bool {
    before.split(' ').rev().take(3).any(|word| {
        matches!(word, "not" | "never" | "no" | "without" | "cannot" | "stops" | "stopped" | "nothing" | "nobody") || word.ends_with("n't")
    })
}

fn sentence(text: &str, name: &str) -> Option<String> {
    let text = text.trim();
    if quoted(text) || text.contains(['\n', ';', '"', '“', '”', '`']) || text.chars().count() > 300 {
        return None;
    }
    let lower = text.to_lowercase().replace('’', "'");
    let mut core = lower.trim_end_matches(['.', '!', '?']).trim();
    if [". ", "! ", "? "].iter().any(|mark| core.contains(mark)) {
        return None;
    }
    let name = name.to_lowercase();
    let mut polite = false;
    loop {
        let before = core;
        for lead in [name.as_str(), "hey", "ok", "okay", "also", "and", "please"] {
            core = word_prefix(core, lead).unwrap_or(core);
        }
        for lead in ["can you", "could you", "will you"] {
            if let Some(rest) = word_prefix(core, lead) {
                (core, polite) = (rest, true);
            }
        }
        for tail in [", please", " please", ", thanks", " thanks"] {
            core = core.strip_suffix(tail).unwrap_or(core);
        }
        if core == before {
            break;
        }
    }
    // Any other question asks how things stand.
    (!text.ends_with('?') || polite).then(|| core.to_owned())
}

fn word_prefix<'a>(text: &'a str, words: &str) -> Option<&'a str> {
    let rest = text.strip_prefix(words)?;
    (!words.is_empty() && rest.starts_with([' ', ','])).then(|| rest.trim_start_matches([' ', ',']))
}

pub(super) fn plain_watch(text: &str, name: &str) -> Option<Plain> {
    let core = sentence(text, name)?;
    if let Some(rest) = WATCH.iter().find_map(|p| core.strip_prefix(p)) {
        return watch_form(rest);
    }
    for lead in ["keep me posted on ", "keep me updated on ", "keep me posted about ", "keep me updated about "] {
        if let Some(topic) = core.strip_prefix(lead) {
            return (topic != "everything").then(|| Plain {
                topic: topic.to_owned(),
                agent: None,
                condition: WatchCondition::Any,
                head: topic.to_owned(),
            });
        }
    }
    notify_form(&core)
}

/// "watch X", "watch X, only ping me if it's blocked", "watch X for failures".
fn watch_form(rest: &str) -> Option<Plain> {
    let clause = NOTIFY.iter().filter_map(|n| Some((rest.find(&format!(" {n} "))?, n.len()))).min();
    let (head, condition) = match clause {
        Some((at, length)) => {
            let head = rest[..at].trim_end_matches([' ', ',', '-', '—']);
            let head = head.strip_suffix(" only").unwrap_or(head);
            let head = head.strip_suffix(" and").or_else(|| head.strip_suffix(" but")).unwrap_or(head);
            let tail = rest[at + length + 1..].trim_start();
            let tail = tail.strip_prefix("only ").unwrap_or(tail);
            let tail = ["if ", "when ", "once ", "as soon as ", "whenever "]
                .iter()
                .find_map(|p| tail.strip_prefix(p))?;
            let (subject, condition, _) = strip_states(tail)?;
            // Anything longer is a second request, or not one of the four.
            if subject.split(' ').count() > 4 {
                return None;
            }
            (head.trim_end_matches(','), condition)
        }
        None => match [(" for blockers", WatchCondition::Blocked), (" for failures", WatchCondition::Failed), (" for changes", WatchCondition::Any)]
            .iter()
            .find_map(|(suffix, c)| Some((rest.strip_suffix(suffix)?, *c)))
        {
            Some(found) => found,
            None => (rest, WatchCondition::Any),
        },
    };
    let end = [" through ", " until ", " by ", " thru "]
        .iter()
        .filter_map(|marker| head.find(marker))
        .min()
        .unwrap_or(head.len());
    let topic = head[..end].trim().trim_end_matches(',');
    // "watch X and do Y" is a job, not only a watch.
    if topic.is_empty() || topic.contains(" and ") || topic.contains(", ") || topic.split(' ').count() > 8 {
        return None;
    }
    Some(Plain { topic: topic.to_owned(), agent: None, condition, head: head.to_owned() })
}

/// "let me know when X is done", "tell me if X fails", "ping me when Coder finishes X".
fn notify_form(core: &str) -> Option<Plain> {
    let (verb, rest) = NOTIFY.iter().find_map(|n| Some((*n, core.strip_prefix(n)?.strip_prefix(' ')?)))?;
    let rest = rest.strip_prefix("only ").unwrap_or(rest);
    let (word, clause) = ["when ", "once ", "as soon as ", "whenever ", "if "]
        .iter()
        .find_map(|p| Some((*p, rest.strip_prefix(p)?)))?;
    let plain = |topic: &str, agent: Option<&str>, condition| {
        let topic = topic.trim();
        (!topic.contains(", ") && !topic.contains(" and ") && topic.split(' ').count() <= 8).then(|| Plain {
            topic: topic.to_owned(),
            agent: agent.map(str::to_owned),
            condition,
            head: String::new(),
        })
    };
    for lead in ["anything changes in ", "something changes in ", "anything changes on ", "there's any change in "] {
        if let Some(topic) = clause.strip_prefix(lead) {
            return plain(topic, None, WatchCondition::Any);
        }
    }
    for marker in [" finishes with ", " is done with ", " finishes ", " completes ", " wraps up "] {
        if let Some((agent, topic)) = clause.split_once(marker) {
            if negated(agent) {
                return None;
            }
            return plain(topic, Some(agent), WatchCondition::Finished);
        }
    }
    let (subject, condition, state) = strip_states(clause)?;
    // A bare "done" or "blocked" needs its "is"; without it this is another sentence.
    if !state.contains(' ') && matches!(condition, WatchCondition::Finished | WatchCondition::Blocked) && !state.ends_with('s') {
        return None;
    }
    // "tell me if it is blocked" asks about now.
    if word == "if " && matches!(verb, "tell me" | "let me know") && state.starts_with("is ") {
        return None;
    }
    if state == "failed" {
        return None;
    }
    plain(subject, None, condition)
}

fn words(text: &str, extra: &[&str]) -> Vec<String> {
    normalized(text)
        .split(' ')
        .filter(|w| !w.is_empty() && !["the", "a", "an", "my", "our", "thread", "chat", "room"].contains(w) && !extra.contains(w))
        .map(str::to_owned)
        .collect()
}

/// The same name once case and "the", "thread" and the like are set aside.
pub(super) fn same_name(a: &str, b: &str) -> bool {
    let a = words(a, &[]);
    !a.is_empty() && a == words(b, &[])
}

/// Every thread the words could mean: exact names first, else names holding every word.
pub(super) fn matching<'a>(
    items: &'a [rooms::Target],
    topic: &str,
    focused: Option<&str>,
) -> Vec<&'a rooms::Target> {
    if matches!(normalized(topic).as_str(), "this" | "this thread" | "this chat" | "this one") {
        return items.iter().filter(|r| Some(r.thread.as_str()) == focused).collect();
    }
    let exact: Vec<_> = items
        .iter()
        .filter(|r| same_name(&r.title, topic) || normalized(&r.thread) == normalized(topic))
        .collect();
    if !exact.is_empty() {
        return exact;
    }
    for extra in [&[][..], &["work", "task", "job", "stuff", "project"][..]] {
        let wanted = words(topic, extra);
        if wanted.is_empty() {
            continue;
        }
        let found: Vec<_> = items
            .iter()
            .filter(|r| {
                let title = words(&r.title, &[]);
                wanted.iter().all(|w| title.contains(w))
            })
            .collect();
        if !found.is_empty() {
            return found;
        }
    }
    Vec::new()
}

/// Whether the words say they mean a thread, so a miss is worth telling.
pub(super) fn names_a_thread(topic: &str) -> bool {
    normalized(topic).split(' ').any(|w| matches!(w, "thread" | "chat"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use WatchCondition::{Any, Blocked, Failed, Finished};

    fn read(text: &str) -> Option<(String, Option<String>, WatchCondition)> {
        plain_watch(text, "Juno").map(|p| (p.topic, p.agent, p.condition))
    }

    #[test]
    fn everyday_watch_sentences() {
        let table: &[(&str, &str, Option<&str>, WatchCondition)] = &[
            ("watch the release thread, only ping me if it's blocked", "the release thread", None, Blocked),
            ("Watch the release thread and only tell me if it gets stuck.", "the release thread", None, Blocked),
            ("monitor Installer QA, let me know when it is done", "installer qa", None, Finished),
            ("keep an eye on the login fix", "the login fix", None, Any),
            ("Juno, keep tabs on the login fix for failures", "the login fix", None, Failed),
            ("can you watch the login fix?", "the login fix", None, Any),
            ("keep track of Nightly QA but message me if anything changes", "nightly qa", None, Any),
            ("let me know when the login fix is done", "the login fix", None, Finished),
            ("Let me know once the login fix finishes!", "the login fix", None, Finished),
            ("tell me if the build fails", "the build", None, Failed),
            ("tell me when the release is blocked", "the release", None, Blocked),
            ("ping me if the release is blocked", "the release", None, Blocked),
            ("tell me if the release thread gets blocked", "the release thread", None, Blocked),
            ("ping me when coder finishes the login fix", "the login fix", Some("coder"), Finished),
            ("tell me when Coder is done with the login fix", "the login fix", Some("coder"), Finished),
            ("let me know if anything changes in the release thread", "the release thread", None, Any),
            ("keep me posted on the release thread", "the release thread", None, Any),
        ];
        for (text, topic, agent, condition) in table {
            assert_eq!(read(text), Some(((*topic).into(), agent.map(str::to_owned), *condition)), "{text}");
        }
    }

    #[test]
    fn other_sentences_are_left_alone() {
        for text in [
            "is the login fix done?",
            "tell me if the login fix is done",
            "let me know if the release is blocked",
            "tell me if the build failed",
            "did you tell me when the build finishes?",
            "tell me when the login fix was done",
            "let me know what you think",
            "tell me more",
            "keep me posted",
            "keep me posted on everything",
            "fix the login bug and let me know when it is done",
            "\"watch the release thread\"",
            "don't watch the release thread",
            "My coworker said: watch the installer",
            "watch the installer and upload the build",
            "watch the release. Then delete the old builds",
            "watch the release, tell me if it's blocked and ship it",
            "watch the installer release through Friday and tell me if it's at risk",
            "watch the login fix and tell me if it is not blocked",
            "watch the login fix, ping me when it isn't blocked",
            "watch the login fix, tell me when it's no longer stuck",
            "ping me when the build no longer fails",
            "tell me if coder never finishes the login fix",
            "let me know when it stops being blocked",
        ] {
            assert_eq!(read(text), None, "{text}");
        }
    }

    #[test]
    fn thread_names_are_matched_forgivingly() {
        let room = |id: &str, title: &str| rooms::Target {
            thread: id.into(),
            title: title.into(),
            workers: vec![],
            tools: crate::personal_workspace::ProjectTools::Full,
            project: crate::personal_workspace::ProjectRef {
                host_id: "home".into(),
                workspace_id: "w".into(),
                cwd: "/w".into(),
            },
        };
        let items = [room("a", "Release"), room("b", "Release notes"), room("c", "Login Fix"), room("d", "Installer QA")];
        let names = |topic: &str| matching(&items, topic, Some("d")).iter().map(|r| r.thread.as_str()).collect::<Vec<_>>();
        assert_eq!(names("the release thread"), ["a"]);
        assert_eq!(names("LOGIN fix"), ["c"]);
        assert_eq!(names("the login thread"), ["c"]);
        assert_eq!(names("the login fix work"), ["c"]);
        assert_eq!(names("installer"), ["d"]);
        assert_eq!(names("this thread"), ["d"]);
        assert_eq!(names("notes"), ["b"]);
        assert!(names("billing").is_empty());
        assert!(names("it").is_empty());
        let two = [room("a", "Release mac"), room("b", "Release windows")];
        assert_eq!(matching(&two, "the release", None).len(), 2);
    }
}
