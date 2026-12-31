//! Reads one whole settings sentence. Anything else in the message means no
//! match, so a request is never swallowed and nothing is ever loosened here.

use super::Change;
use crate::alfred::policy::{Ask, Attention};

/// The change this message asks for, when the message asks for nothing else.
/// `after_reply` marks a message that follows something the assistant wrote.
pub(super) fn recognise(text: &str, name: &str, after_reply: bool) -> Option<Change> {
    let text = text.trim();
    if text.chars().count() > 300
        || text.starts_with(['>', '\'', '‘'])
        || text.contains(['\n', '?', ';', ':', '"', '“', '”', '`'])
    {
        return None;
    }
    let lower = text.to_lowercase().replace('’', "'");
    let lower = lower.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut core = lower.trim_end_matches(['.', '!']).trim_end();
    if [". ", "! ", " - ", " — ", "—"].iter().any(|mark| core.contains(mark)) {
        return None;
    }
    let name = name.to_lowercase();
    let mut standing = false;
    loop {
        let before = core;
        for lead in ["from now on", "going forward"] {
            if let Some(rest) = leading(core, lead) {
                (core, standing) = (rest, true);
            }
            if let Some(rest) = trailing(core, lead) {
                (core, standing) = (rest, true);
            }
        }
        for lead in [
            name.as_str(), "hey", "ok", "okay", "so", "also", "please", "can you please",
            "could you please", "i want you to", "i'd like you to", "i would like you to",
            "i need you to", "you should", "you must", "you need to",
        ] {
            core = leading(core, lead).unwrap_or(core);
        }
        for tail in [name.as_str(), "please", "thanks", "thank you", "ok", "okay"] {
            // In "without my OK", the last word is part of the approval condition.
            if !core.ends_with("without my ok") && !core.ends_with("without my okay") {
                core = trailing(core, tail).unwrap_or(core);
            }
        }
        if core == before {
            break;
        }
    }
    if let Some(attention) = attention(core, standing, after_reply) {
        return Some(Change::Attention { attention });
    }
    rule(core, standing, text)
}

/// A plain yes or no to the offer just before it. "Stop" and "cancel" aren't
/// answers here, because they may be about work that is running.
pub(super) fn answer(text: &str) -> Option<bool> {
    let line = text.trim().trim_end_matches(['.', '!']).trim_end().replace(',', "").to_lowercase();
    match line.strip_prefix("yes ").unwrap_or(&line) {
        "lock it in" | "lock that in" | "save it" | "save that" => Some(true),
        "cancel" | "cancel that" | "cancel it" => None,
        _ => crate::personal::controls::worker_reply(text, None),
    }
}

fn leading<'a>(text: &'a str, words: &str) -> Option<&'a str> {
    let rest = text.strip_prefix(words)?;
    (!words.is_empty() && rest.starts_with([' ', ','])).then(|| rest.trim_start_matches([' ', ',']))
}

fn trailing<'a>(text: &'a str, words: &str) -> Option<&'a str> {
    let rest = text.strip_suffix(words)?;
    (!words.is_empty() && rest.ends_with([' ', ','])).then(|| rest.trim_end_matches([' ', ',']))
}

const REACH: &[&str] = &["message", "write to", "write", "text", "ping", "contact", "bother", "notify", "interrupt", "tell"];

fn attention(core: &str, standing: bool, after_reply: bool) -> Option<Attention> {
    if matches!(core, "keep me posted" | "keep me updated" | "keep me informed" | "keep me in the loop" | "keep me posted on everything" | "tell me more often") {
        return Some(Attention::Posted);
    }
    // Right after a reply these ask for more detail on it, not for a new habit.
    if matches!(core, "tell me more" | "tell me everything") {
        return (standing || !after_reply).then_some(Attention::Posted);
    }
    if matches!(core, "stop bothering me" | "stop messaging me" | "stop pinging me" | "stop texting me") {
        return Some(Attention::Asked);
    }
    for reach in REACH {
        if let Some(when) = core.strip_prefix(&format!("only {reach} me ")) {
            if matches!(
                when,
                "if i ask" | "when i ask" | "if/when i ask" | "if or when i ask" | "if asked" | "when asked"
                    | "if i ask you" | "when i ask you" | "if i ask you to" | "when i ask you to" | "if/when i ask you to"
            ) {
                return Some(Attention::Asked);
            }
            if matches!(
                when,
                "when you need me" | "if you need me" | "when you need me to" | "when you need something from me"
                    | "if you need something from me" | "when you need me to do something" | "when you actually need me"
            ) {
                return Some(Attention::Needed);
            }
        }
        for never in ["don't", "do not"] {
            if let Some(unless) = core.strip_prefix(&format!("{never} {reach} me unless ")) {
                if matches!(unless, "i ask" | "i ask you" | "i ask you to" | "asked") {
                    return Some(Attention::Asked);
                }
                if matches!(unless, "you need me" | "you need to" | "you actually need me") {
                    return Some(Attention::Needed);
                }
            }
        }
    }
    None
}

fn rule(core: &str, standing: bool, said: &str) -> Option<Change> {
    let action = before_form(core, standing).or_else(|| without_form(core))?;
    let action = narrow(action)?;
    let preference = || Some(Change::Preference { text: said.to_owned() });
    let listed = action.replace(" or ", ",").replace(" and ", ",").replace(" & ", ",").replace('/', ",");
    let mut verb = "";
    let mut asks = Vec::new();
    for item in listed.split(',').map(str::trim).filter(|item| !item.is_empty()) {
        let item = item.trim_start_matches("or ").trim_start_matches("and ");
        match ask_for(item) {
            Some(ask) => {
                verb = item.split(' ').next().unwrap_or("");
                asks.push(ask);
            }
            // "editing files or code" shares its verb.
            None => match ask_for(&format!("{verb} {item}")) {
                Some(ask) => asks.push(ask),
                // A second clause may be a second request.
                None if action.contains(',') || action.contains(" and ") || action.contains(" & ") => return None,
                None => return preference(),
            },
        }
    }
    let first = *asks.first()?;
    if asks.iter().all(|ask| *ask == first) {
        Some(Change::Rule { ask: first })
    } else {
        preference()
    }
}

fn before_form(core: &str, standing: bool) -> Option<&str> {
    let rest = match core.strip_prefix("always ") {
        Some(rest) => rest,
        None if standing => core,
        None => return None,
    };
    let rest = ["ask me", "ask", "check with me", "confirm with me", "get my ok", "get my okay", "get my approval", "get my permission"]
        .iter()
        .find_map(|verb| rest.strip_prefix(verb)?.strip_prefix(' '))?;
    rest.strip_prefix("first ").unwrap_or(rest).strip_prefix("before ")
}

fn without_form(core: &str) -> Option<&str> {
    let rest = ["never ", "don't ", "do not "].iter().find_map(|no| core.strip_prefix(no))?;
    let (action, tail) = rest.rsplit_once(" without ")?;
    let tail = tail.strip_suffix(" first").unwrap_or(tail);
    matches!(
        tail,
        "asking" | "asking me" | "checking" | "checking with me" | "confirming" | "confirming with me"
            | "my ok" | "my okay" | "my permission" | "my approval" | "my go-ahead" | "my go ahead" | "permission"
    )
    .then_some(action)
}

/// The thing to hold, or `None` when the words carry a condition, a loosening,
/// another request or only point at something said earlier.
fn narrow(mut action: &str) -> Option<&str> {
    loop {
        let before = action;
        for lead in ["you're about to", "you are about to", "you're going to", "you", "ever", "just"] {
            action = leading(action, lead).unwrap_or(action);
        }
        for tail in ["first", "ever", "yourself", "for me", "on my behalf", "in any thread", "in every thread", "in any project", "anywhere"] {
            action = trailing(action, tail).unwrap_or(action);
        }
        if action == before {
            break;
        }
    }
    let words: Vec<_> = action.split([' ', ',', '/']).filter(|w| !w.is_empty()).collect();
    let refused = [
        "unless", "except", "but", "if", "when", "until", "without", "before", "after", "ask", "asking", "then",
        "also", "instead", "anymore", "so", "because", "always", "never", "not", "no", "don't",
        "otherwise", "though", "although", "however",
    ];
    let loosening = ["mind", "hesitate", "worry", "bother", "be", "feel", "wait", "need", "have", "want", "forget"];
    let points_back = words.len() <= 3
        && words.iter().any(|w| ["that", "this", "it", "those", "these", "them", "one"].contains(w));
    (!words.is_empty()
        && words.len() <= 10
        && !loosening.contains(&words[0])
        && !words.iter().any(|w| refused.contains(w))
        && !points_back)
        .then_some(action)
}

/// Exactly one of the things Deck can hold. Anything narrower is `None`.
fn ask_for(item: &str) -> Option<Ask> {
    const TABLE: &[(Ask, &str, &str)] = &[
        (Ask::Send, "send sending publish publishing deploy deploying email emailing post posting",
         "|anything|something|things|stuff|anything out|anything publicly|anything online|online|email|emails|an email|any email|any emails|message|messages|a message|any message|any messages"),
        (Ask::Tidy, "trash trashing", "thread|threads|a thread|any thread|any threads|my threads|chat|chats|a chat"),
        (Ask::Delete, "delete deleting erase erasing remove removing trash trashing",
         "|anything|something|things|stuff|file|files|a file|any file|any files|my files|thread|threads|a thread|any thread|any threads|folder|folders|a folder|any folder"),
        (Ask::Commands, "run running execute executing",
         "|anything|commands|a command|any command|any commands|terminal commands|a terminal command|shell commands|scripts|a script|any script|any scripts|code|anything in the terminal"),
        (Ask::Commands, "use using open opening", "the terminal|a terminal|my terminal|terminal"),
        (Ask::Files, "edit editing", ""),
        (Ask::Files, "edit editing modify modifying write writing change changing touch touching",
         "files|a file|any file|any files|my files|code|the code|my code|any code|to files|to my files"),
        (Ask::Browser, "use using open opening", "the browser|a browser|my browser|browser|a web browser|the web browser"),
        (Ask::Browser, "browse browsing", "|the web"),
        (Ask::Apps, "use using control controlling open opening",
         "apps|my apps|an app|any app|any apps|apps on my mac|apps on my computer|computer|my computer|the computer|my mac"),
        (Ask::Reading, "read reading", "|anything|files|a file|any file|any files|my files|documents|my documents"),
        (Ask::Reading, "look looking", "at files|at my files|at any files|at a file"),
        (Ask::Reading, "open opening", "files|a file|any file|any files|my files"),
        (Ask::Tidy, "archive archiving rename renaming",
         "|anything|thread|threads|a thread|any thread|any threads|my threads|chat|chats|a chat"),
        (Ask::Work, "start starting stop stopping",
         "|anything|work|any work|new work|a task|tasks|new tasks|any task|any tasks|agents|an agent"),
        (Ask::Work, "assign assigning", "|agents|an agent|work|tasks|a task|work to agents|agents to work"),
        (Ask::Approve, "approve approving", "|anything|something|things|requests|a request|any request|any requests|approvals"),
        (Ask::Deck, "change changing edit editing",
         "settings|my settings|your settings|the settings|your own settings|deck settings|deck's settings|agents|an agent|any agent|any agents|my agents"),
        (Ask::Deck, "add adding create creating remove removing", "agents|an agent|a new agent|new agents"),
    ];
    let (verb, object) = item.split_once(' ').unwrap_or((item, ""));
    TABLE
        .iter()
        .find(|(_, verbs, objects)| verbs.split(' ').any(|v| v == verb) && objects.split('|').any(|o| o == object))
        .map(|(ask, _, _)| *ask)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_clause_is_never_kept_or_enforced() {
        for line in [
            "always ask before deleting otherwise carry on",
            "always ask before sending emails though drafts are fine",
            "never delete files or folders however old without asking me",
        ] {
            assert_eq!(recognise(line, "Juno", false), None, "{line}");
        }
    }
}
