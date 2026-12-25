//! What a planned step would do, judged by the action itself and never by how the request was worded.
//!
//! Three answers only. `Routine` steps look around, select, open something, or draft text. `Ask` is everything that
//! sends, deletes, pays, installs, grants, overwrites, or whose effect the Host can't tell: it always waits for ⌘↵,
//! Autopilot included. `Never` is what the person ruled out, and fields the person must fill in themselves.
//! Word lists here can only make a step ask more. A word nobody listed is unclear, and unclear asks.
use super::{fold_keys, is_neg, is_return, is_text_box, label_words, submits, Element, Observation, Verb};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Risk {
    Routine,
    Ask,
    /// Refused, with what to tell the planner.
    Never(&'static str),
}

impl Risk {
    pub(super) fn worst(self, other: Risk) -> Risk {
        match (self, other) {
            (Risk::Never(why), _) | (_, Risk::Never(why)) => Risk::Never(why),
            (Risk::Ask, _) | (_, Risk::Ask) => Risk::Ask,
            _ => Risk::Routine,
        }
    }
}

/// Where the keyboard is, as far as this task has proved. The helper confirms typing by reading the box back, and
/// nothing else says where the cursor is: a click into a box, a selected row or an arrow key comes back unconfirmed.
/// So only confirmed typing sets it. Any other act, a takeover and Continue make it `Unknown`, and an unknown cursor
/// never types over anything, sends or steers by itself.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) enum Caret {
    #[default]
    Unknown,
    /// This task just typed into a box that only looks things up.
    Lookup,
    /// Right after the text this task just typed in this box ([`box_key`]).
    Text(String),
}

pub(super) fn box_key(e: &Element) -> String { format!("{}\u{1f}{}", e.role, e.label) }

impl Caret {
    /// Where a confirmed act leaves the keyboard. `self` is where it was before.
    pub(super) fn after(self, verb: &Verb, target: Option<&Element>) -> Caret {
        match (verb, target) {
            // Aimed at a box, so the helper proved the text went there.
            (Verb::TypeText { .. } | Verb::ReplaceField { .. }, Some(e)) if lookup_box(e) => Caret::Lookup,
            (Verb::TypeText { .. } | Verb::ReplaceField { .. }, Some(e)) => Caret::Text(box_key(e)),
            (Verb::TypeText { target: None, .. }, _) if matches!(self, Caret::Text(_)) => self,
            (Verb::Scroll { .. }, _) => self,
            _ => Caret::Unknown,
        }
    }
}

/// Keys that move a cursor or a selection. On a slider, a menu or a set of choices the same keys change it.
fn moves(keys: &str) -> bool {
    keys.split('+').all(|k| matches!(k, "shift" | "option" | "cmd" | "up" | "down" | "left" | "right" | "home" | "end"))
        && !matches!(keys, "shift" | "option" | "cmd")
}

/// Whole words that name something hard to take back, public, paid or granted.
const HEAVY: &[&str] = &[
    "send", "sent", "submit", "post", "publish", "reply", "share", "tweet", "pay", "buy", "order", "checkout", "tip", "bid",
    "run", "call", "join", "book", "apply", "allow", "agree", "grant", "accept", "sign", "log", "login", "logout", "ban",
    "clear", "empty", "reset", "leave", "block", "report", "merge", "push", "commit", "quit", "restart", "shut", "trash",
    "format", "eject", "ok", "yes", "continue", "proceed", "done", "finish", "connect", "renew", "redeem", "claim", "refund",
    "exchange", "convert", "vote", "upvote", "downvote", "activate", "register", "enroll", "enrol", "opt", "verify", "trial",
    "unblock", "unlock", "unban", "untrash", "cut", "paste", "signin", "signout", "signup", "logon", "logoff",
];
/// Heavy only as the first word, where it is what the control does ("Like", never "More like this"). They are everyday
/// words in a request too, so the person having said them somewhere proves nothing.
const HEAVY_FIRST: &[&str] = &["like", "unlike", "follow", "unfollow", "react", "rate", "record", "answer", "stream"];
/// "Cancel", "Close" and "End" by themselves put something away. With more words they may end it ("Cancel booking",
/// "Close account"), unless every other word is a piece of the window.
const ENDS: &[&str] = &["cancel", "close", "end"];
const PIECES: &[&str] = &["tab", "tabs", "window", "windows", "panel", "pane", "menu", "dialog", "sidebar", "search", "popup",
    "preview", "banner", "player", "details", "image", "video", "ad"];
/// What may stand around a switch's name when the person says which way it goes. Any other word may be part of another
/// switch's name ("turn off Wi-Fi calling" is not about "Wi-Fi").
const AROUND: &[&str] = &["turn", "switch", "toggle", "enable", "disable", "tick", "untick", "check", "uncheck", "on", "off", "please",
    "can", "could", "would", "you", "i", "want", "need", "me", "now", "again", "back", "in", "is", "be", "so", "setting", "settings",
    "option", "box", "checkbox", "mac", "computer", "here", "just"];
/// First words that say a link or other content does something rather than shows it.
const ACTS: &[&str] = &["add", "save", "create", "edit", "change", "rename", "move", "copy", "duplicate", "download", "upload",
    "import", "export", "pair", "link", "pin", "star", "mark", "snooze", "extend", "request", "print", "decline", "reject", "deny",
    "flag", "assign", "resolve", "reopen", "complete", "restore", "revert", "undo", "redo", "start", "stop", "begin", "turn",
    "switch", "set", "use", "return", "unlink", "unpair", "unpin", "unstar", "unsave", "keep", "make", "mute",
    "unmute", "hide", "unhide", "forget", "lock"];
/// The same, by how the word begins ("delete", "deleting", "deletion").
const HEAVY_STEMS: &[&str] = &[
    "delet", "remov", "eras", "discard", "wip", "destroy", "purg", "purchas", "subscri", "unsubscri", "donat", "transfer",
    "withdr", "deposit", "install", "uninstall", "updat", "upgrad", "approv", "authori", "confirm", "permi", "overwrit",
    "replac", "revok", "disconnect", "deploy", "releas", "execut", "invit", "schedul", "reserv", "disabl", "enabl",
    "submit", "publish", "logout", "reboot", "terminat", "deactivat", "archiv",
];
/// Of the words below, those that change how something plays or is laid out: not for "without changing anything".
const ADJUSTS: &[&str] = &["play", "pause", "mute", "unmute", "volume", "replay", "captions", "hide", "sort", "filter", "filters",
    "zoom", "full", "fullscreen", "grid", "list", "columns", "gallery", "icons"];
/// Words a control may be named with and still only look around.
const LOOK: &[&str] = &[
    "back", "forward", "next", "previous", "prev", "up", "down", "left", "right", "top", "bottom", "first", "last", "page",
    "pages", "more", "less", "show", "hide", "view", "details", "detail", "info", "expand", "collapse", "open", "menu",
    "sidebar", "navigation", "tab", "tabs", "section", "search", "find", "filter", "filters", "sort", "zoom", "in", "out",
    "play", "pause", "mute", "unmute", "volume", "replay", "full", "screen", "fullscreen", "captions", "home", "library",
    "history", "results", "result", "list", "grid", "columns", "icons", "gallery", "all", "help", "today", "day", "week",
    "month", "year", "refresh", "reload", "settings", "preferences",
];
const FILLER: &[&str] = &["the", "a", "an", "of", "and", "or", "to", "for", "by", "with", "on", "at", "it", "this", "that",
    "your", "my", "&", "button"];
const SWITCHES: &[&str] = &["AXCheckBox", "AXSwitch", "AXToggle"];
const DIALS: &[&str] = &["AXSlider", "AXIncrementor", "AXStepper", "AXColorWell", "AXDateField", "AXTimeField"];
/// One of several: pressing it picks it. Browser tabs are radio buttons too.
const CHOICES: &[&str] = &["AXRadioButton", "AXMenuItem", "AXSegmentedControl"];
const OPENERS: &[&str] = &["AXPopUpButton", "AXMenuButton", "AXMenuBarItem", "AXDisclosureTriangle"];
const SELECTS: &[&str] = &["AXRow", "AXCell", "AXOutlineRow", "AXTab"];
const CONTENT: &[&str] = &["AXLink", "AXStaticText", "AXImage", "AXHeading"];
/// Prohibited on words that carry no object of their own ("don't click Save" forbids Save, not clicking).
const PLAIN_VERBS: &[&str] = &["press", "click", "type", "hit", "tap", "do", "anything", "something", "button", "key", "yet",
    "me", "them", "any", "else", "is", "be", "have", "make", "let", "forget"];
/// Fields only the person fills in, whatever the app calls their role.
const SECRET: &[&str] = &["password", "passcode", "passphrase", "pin", "cvv", "cvc", "ssn", "otp", "iban"];
const SECRET_PAIRS: &[(&str, &str)] = &[("card", "number"), ("credit", "card"), ("debit", "card"), ("security", "code"),
    ("verification", "code"), ("social", "security"), ("account", "number"), ("routing", "number"), ("one", "time"),
    ("recovery", "key"), ("api", "key"), ("secret", "key"), ("digit", "code"), ("sms", "code"), ("auth", "code"),
    ("authentication", "code"), ("access", "code"), ("confirmation", "code"), ("login", "code"), ("card", "details")];
/// Secret when a box is named by nothing else ("Enter code", never "Postal code").
const SECRET_ALONE: &[&str] = &["code", "card"];

/// One word without its ending, so "saving" and "save" or "deleted" and "delete" compare equal.
fn stem(word: &str) -> &str {
    ["ing", "ed", "es", "s", "e"].iter()
        .find_map(|end| word.strip_suffix(end).filter(|rest| rest.len() >= 3))
        .unwrap_or(word)
}

fn heavy_word(word: &str) -> bool {
    word.split(|c: char| !c.is_alphanumeric()).any(|w| {
        HEAVY.contains(&w) || HEAVY_STEMS.iter().any(|s| w.starts_with(s))
    })
}

/// Every word only looks around, or is a number.
fn looks_only(words: &[String]) -> bool {
    !words.is_empty() && !acts(words) && words.iter().all(|w| {
        LOOK.contains(&w.as_str()) || FILLER.contains(&w.as_str()) || w.bytes().all(|b| b.is_ascii_digit())
    }) || matches!(words, [one] if matches!(one.as_str(), "cancel" | "dismiss"))
}

/// A word split where a name may be written either way ("Text-Edit").
fn pieces(word: &str) -> impl Iterator<Item = String> + '_ {
    word.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_string)
}

/// The window's own list of pages: picking one only shows it. A button that does something is neither.
fn page_item(e: &Element, words: &[String]) -> bool {
    e.sidebar && !words.is_empty() && !acts(words) && (matches!(e.role.as_str(), "AXButton" | "AXStaticText") || SELECTS.contains(&e.role.as_str()))
}

/// The name starts like something that happens, not something to look at.
fn acts(words: &[String]) -> bool {
    words.first().is_some_and(|w| ACTS.contains(&w.as_str()) || ENDS.contains(&w.as_str()) && words.len() > 1)
}

/// Heavy words that are as often a noun in a title ("Quarterly report", "Blog post", "Audio book").
const NOUNS: &[&str] = &["report", "post", "call", "book", "run", "format", "share", "block", "log", "update"];

/// A row named like a file ("Report Final (old).pdf"). A noun it starts with is then its title, not an action. Rows only:
/// a click selects them, while a link or picture with such a name may do what it says ("Share report.pdf").
fn file_name(label: &str) -> bool {
    !label.contains('@') && label.trim().rsplit_once('.').is_some_and(|(name, end)| {
        name.chars().any(char::is_alphanumeric) && (2..=5).contains(&end.len()) && end.bytes().all(|b| b.is_ascii_alphanumeric())
            && end.bytes().any(|b| b.is_ascii_alphabetic())
    })
}

/// Whether a control with this name does something consequential. A row or other content with a long name is a title or
/// a message: its first two words can name an action, and so can one after "to" or "and" ("Click here to confirm and place
/// your order"). In content, a word that is also a noun counts only where an action would stand: first.
pub(super) fn heavy(role: &str, label: &str) -> bool {
    let words = label_words(label);
    let Some(first) = words.first().map(String::as_str) else { return false };
    if HEAVY_FIRST.contains(&first) { return true }
    if ENDS.contains(&first) && words.len() > 1
        && !words[1..].iter().all(|w| PIECES.contains(&w.as_str()) || FILLER.contains(&w.as_str())) { return true }
    let selects = SELECTS.contains(&role);
    let content = CONTENT.contains(&role) || selects;
    let long = words.len() > if selects { 3 } else { 6 };
    let file = selects && file_name(label);
    let noun = |w: &str| NOUNS.contains(&w) || file && w.split_once('.').is_some_and(|(name, _)| NOUNS.contains(&name));
    words.iter().enumerate().any(|(i, w)| {
        let led = i > 0 && matches!(words[i - 1].as_str(), "to" | "and" | "please" | "now" | "then" | "&");
        heavy_word(w) && (!content || !long && !noun(w) || i == 0 && !(file && noun(w)) || long && i == 1 && !noun(w) || led && !selects)
    })
}

/// A box where Return only looks something up: a search, find or filter box, a browser's address bar among them ("Address
/// and search bar"). Never one that also takes messages, and never part of a form ("Address line 1", "Webhook URL").
pub(super) fn lookup_box(e: &Element) -> bool {
    let words = label_words(&e.label);
    let has = |list: &[&str]| words.iter().any(|w| list.contains(&w.as_str()));
    is_text_box(e) && (e.role == "AXSearchField" || has(&["search", "find", "filter"]))
        && !has(&["message", "messages", "reply", "comment", "chat", "post", "send", "ask", "prompt", "note", "email", "street",
            "shipping", "billing", "delivery", "home"])
        && (!has(&["address"]) || has(&["bar", "search"]))
}

fn secret_box(e: &Element) -> bool {
    // Split at hyphens too: a "6-digit code" is a digit code.
    let words: Vec<String> = label_words(&e.label).iter()
        .flat_map(|w| w.split(|c: char| !c.is_alphanumeric())).filter(|w| !w.is_empty() && !w.bytes().all(|b| b.is_ascii_digit()))
        .map(str::to_string).collect();
    is_text_box(e) && (words.iter().any(|w| SECRET.contains(&w.as_str()))
        || words.windows(2).any(|p| SECRET_PAIRS.contains(&(p[0].as_str(), p[1].as_str())))
        || matches!(words.iter().filter(|w| !FILLER.contains(&w.as_str()) && w.as_str() != "enter").collect::<Vec<_>>().as_slice(),
            [one] if SECRET_ALONE.contains(&one.as_str())))
}

/// What the person's own words allow and rule out. Read once from the request with quoted text masked.
#[derive(Clone, Debug, Default)]
pub(super) struct Rules {
    /// The person's own words outside quotes: what they ask for.
    spoken: Vec<String>,
    /// Those and the quoted ones, which may be a control's name or only text to type.
    words: Vec<String>,
    /// The request in the smallest pieces that say one thing, for which switch goes which way.
    clauses: Vec<Vec<String>>,
    /// The person wants to know something. Nothing they name is then a thing to change.
    question: bool,
    forbidden: Vec<String>,
    /// What was asked for and what was ruled out, word by word in order. An empty word parts one stretch from the next.
    asked: Vec<String>,
    denied: Vec<String>,
    no_send: bool,
    no_change: bool,
}

impl Rules {
    /// `masked`: the request with quoted text as handles. `quoted`: the quoted text, which names things ("click
    /// “Archive”") and never rules anything out.
    pub(super) fn read(masked: &str, quoted: &[String]) -> Self {
        let folded = fold_keys(masked);
        let mut rules = Self::default();
        rules.spoken = folded.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_string).collect();
        rules.words = rules.spoken.clone();
        rules.words.extend(quoted.iter().flat_map(|q| label_words(q)));
        for clause in folded.split([',', ';', '.', '!', '?', ':', '(', ')']) {
            let words: Vec<String> = clause.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_string).collect();
            rules.clauses.extend(words.split(|w| matches!(w.as_str(), "and" | "then" | "but" | "also")).map(<[String]>::to_vec));
        }
        let spoken: Vec<&str> = rules.spoken.iter().map(String::as_str).collect();
        let pair = |a: &[&str], b: &[&str]| spoken.windows(2).any(|p| a.contains(&p[0]) && b.contains(&p[1]));
        rules.question = spoken.contains(&"whether") || pair(&["tell"], &["me"])
            || pair(&["check", "see", "out", "know"], &["if", "what", "which", "how", "who", "when", "that"])
            || spoken.first().is_some_and(|w| matches!(*w, "is" | "are" | "does" | "did" | "has" | "was" | "were" | "what" | "whats"
                | "which" | "who" | "whos" | "when" | "how" | "where" | "wheres" | "why"));
        // Each clause, and whether it goes on a list the one before it began: "don't use Safari, Mail or Notes".
        let clauses = folded.split([';', '.', '!', '?', ':', '(', ')']).flat_map(|sentence| {
            let parts: Vec<&str> = sentence.split(',').collect();
            (0..parts.len()).map(move |i| {
                let short = parts[i..].iter().map(|p| p.split_whitespace().collect::<Vec<_>>()).take_while(|w| w.len() <= 3);
                (parts[i], i > 0 && short.into_iter().any(|w| w.contains(&"or") || w.contains(&"nor")))
            }).collect::<Vec<_>>()
        });
        let mut denying = false;
        for (clause, listed) in clauses {
            let words: Vec<&str> = clause.split_whitespace().collect();
            // "if it isn't playing" is a condition for the planner to check, not a prohibition.
            let first = words.iter().find(|w| !matches!(**w, "and" | "but" | "then" | "so"));
            if first.is_some_and(|w| matches!(*w, "if" | "when" | "unless" | "while" | "where")) { continue }
            let mut on = denying && listed;
            for list in [&mut rules.asked, &mut rules.denied] { list.push(String::new()) }
            for (i, word) in words.iter().enumerate() {
                if matches!(*word, "but" | "then") { on = false; rules.asked.push(String::new()); continue }
                if *word == "unsent" { rules.no_send = true; continue }
                if matches!(*word, "not" | "never" | "without" | "avoid" | "dont" | "cannot") || word.ends_with("n't") {
                    // "don't forget to send it" asks for it.
                    on = words.get(i + 1) != Some(&"forget");
                    for list in [&mut rules.asked, &mut rules.denied] { list.push(String::new()) }
                    continue;
                }
                if on { &mut rules.denied } else { &mut rules.asked }.extend(pieces(word));
                let word = word.trim_matches(|c: char| !c.is_alphanumeric());
                if !on || word.is_empty() || FILLER.contains(&word) || PLAIN_VERBS.contains(&word) || is_neg(word) { continue }
                rules.forbidden.push(stem(word).to_string());
            }
            denying = on;
        }
        let any = |list: &[&str]| rules.forbidden.iter().any(|w| list.contains(&w.as_str()));
        rules.no_send |= any(&["send", "submit", "submitt", "post", "publish", "return", "enter", "deliver", "shar", "reply"]);
        rules.no_change = any(&["chang", "modify", "edit", "alter", "touch"]);
        rules
    }

    /// What this message says about working in an app at all. "Don't change any settings" rules nothing out about System
    /// Settings for someone who asked for it, here or in an `earlier` message; "don't open Chrome" does for Google Chrome.
    pub(super) fn app(&self, app: &str, earlier: &[Rules]) -> Risk {
        const NO: Risk = Risk::Never("the person said not to do that");
        if !self.rules_out(app) { return Risk::Routine }
        let name: Vec<String> = label_words(app).iter().flat_map(|w| pieces(w)).collect();
        if name.is_empty() { return NO }
        // The word before it, past "the" and "my", tells an app ("in Notes") from a thing ("my notes").
        let before = |list: &[String], at: usize| list[..at].iter().rev().find(|w| !matches!(w.as_str(), "the" | "my")).cloned().unwrap_or_default();
        let opened = |list: &[String], at: usize| matches!(before(list, at).as_str(), "open" | "opening" | "launch" | "start" | "use" | "using" | "to");
        let inside = |list: &[String], at: usize| matches!(before(list, at).as_str(), "in" | "inside" | "within" | "into" | "from");
        let asks = |r: &Rules| (0..r.asked.len()).any(|at| r.asked[at..].starts_with(&name) && (opened(&r.asked, at) || inside(&r.asked, at)));
        let ruled = |w: &String| self.forbidden.iter().any(|f| f == stem(w));
        let part = |at: usize| name.contains(&self.denied[at]) && ruled(&self.denied[at]);
        let (own, d) = (asks(self), &self.denied);
        // The app itself is ruled out: by its whole name, or by part of it where only an app can stand.
        if (0..d.len()).any(|at| d[at..].starts_with(&name) && !inside(d, at) || part(at) && opened(d, at)) { return if own { Risk::Ask } else { NO } }
        // "Don't move anything in Finder" is about what happens there, for someone who asked for Finder.
        if own || earlier.iter().any(asks) { return Risk::Routine }
        if (0..d.len()).any(|at| part(at) && inside(d, at)) { return NO }
        // Part of its name was asked for as well as ruled out ("open Settings, don't change any settings").
        let said = |w: &String| self.asked.contains(w) || earlier.iter().any(|r| r.asked.contains(w));
        if name.iter().filter(|w| ruled(w)).all(said) { Risk::Ask } else { NO }
    }

    /// Every word of the app's name was said by the person, outside quotes.
    pub(super) fn names(&self, app: &str) -> bool {
        let words = label_words(app);
        !words.is_empty() && words.iter().all(|w| self.spoken.contains(w))
    }

    /// Adds what newer words rule out. Never what they allow, so a correction can't widen the task.
    pub(super) fn forbid(&mut self, later: &Rules) {
        self.forbidden.extend(later.forbidden.iter().cloned());
        self.no_send |= later.no_send;
        self.no_change |= later.no_change;
    }

    /// The words turn something down ("no, leave it off"). Then they are a correction, whatever they answer.
    pub(super) fn declines(&self) -> bool {
        !self.forbidden.is_empty() || self.no_send || self.no_change
            || self.spoken.iter().any(|w| is_neg(w) || matches!(w.as_str(), "no" | "nope" | "not" | "dont" | "leave" | "keep" | "stop"
                | "off" | "wait" | "cancel" | "neither" | "none" | "nothing" | "never"))
    }

    /// Escape can throw a draft away: it asks while this task has unsaved typing (`typed`), or any box that does more
    /// than look things up holds text.
    pub(super) fn escape(&self, obs: &Observation, caret: &Caret, typed: bool) -> Risk {
        let draft = obs.elements.iter().any(|e| {
            is_text_box(e) && !lookup_box(e) && e.value.as_deref().is_some_and(|v| !v.trim().is_empty())
        });
        if typed || matches!(caret, Caret::Text(_)) || draft { Risk::Ask } else { Risk::Routine }
    }

    fn says(&self, words: &[&str]) -> bool {
        self.spoken.iter().any(|w| words.contains(&w.as_str()))
    }

    /// Which way the person asked for this switch to go, when one clause says both.
    fn wanted(&self, label: &str) -> Option<bool> {
        let name: Vec<String> = label_words(label).into_iter().filter(|w| !FILLER.contains(&w.as_str())).collect();
        if name.is_empty() { return None }
        let mut ways = self.clauses.iter().filter_map(|c| {
            let has = |w: &str| c.iter().any(|x| x == w);
            // Fold a hyphenated name the same way the clause was split.
            if !name.iter().flat_map(|w| w.split(|c: char| !c.is_alphanumeric())).all(|w| w.is_empty() || has(w)) { return None }
            let named = |w: &str| name.iter().any(|n| n.split(|c: char| !c.is_alphanumeric()).any(|p| p == w));
            if !c.iter().all(|w| named(w) || AROUND.contains(&w.as_str()) || FILLER.contains(&w.as_str())) { return None }
            let turn = has("turn") || has("switch");
            match (turn && has("on") || has("enable") || has("tick"), turn && has("off") || has("disable") || has("untick") || has("uncheck")) {
                (true, false) => Some(true),
                (false, true) => Some(false),
                _ => None,
            }
        });
        let way = ways.next()?;
        ways.all(|w| w == way).then_some(way)
    }

    /// The person ruled this name out.
    pub(super) fn rules_out(&self, label: &str) -> bool {
        label_words(label).iter().flat_map(|w| w.split(|c: char| !c.is_alphanumeric())).any(|w| {
            self.forbidden.iter().any(|f| f == stem(w))
                || self.no_send && matches!(stem(w), "send" | "submit" | "post" | "publish" | "shar" | "reply")
        })
    }

    /// Every word of the name is the person's own, a filler, a number, or (for a plain button) one that only looks.
    fn named(&self, label: &str, look: bool) -> bool {
        let words = label_words(label);
        if look && matches!(words.as_slice(), [one] if matches!(one.as_str(), "cancel" | "dismiss")) { return true }
        !words.is_empty() && words.iter().all(|w| {
            let known = |w: &str| FILLER.contains(&w) || self.words.iter().any(|s| s == w)
                || look && LOOK.contains(&w) || w.bytes().all(|b| b.is_ascii_digit());
            known(w) || w.contains(|c: char| !c.is_alphanumeric())
                && w.split(|c: char| !c.is_alphanumeric()).all(|p| !p.is_empty() && known(p))
        })
    }

    fn click(&self, e: &Element) -> Risk {
        if self.rules_out(&e.label) { return Risk::Never("the person said not to do that") }
        let role = e.role.as_str();
        if secret_box(e) { return Risk::Never("the person fills in passwords, codes and payment details") }
        if is_text_box(e) { return Risk::Routine }
        if self.no_change && (SWITCHES.contains(&role) || DIALS.contains(&role)) {
            return Risk::Never("the person said not to change anything");
        }
        if heavy(role, &e.label) || DIALS.contains(&role) { return Risk::Ask }
        if SWITCHES.contains(&role) {
            // Pressing flips it, so alone only when the person said which way and it isn't that way yet.
            let now = match e.value.as_deref().map(str::trim) {
                Some("1" | "true" | "on") => Some(true),
                Some("0" | "false" | "off") => Some(false),
                _ => None,
            };
            return match (self.wanted(&e.label).filter(|_| !self.question), now) {
                (Some(want), Some(now)) if want == now => Risk::Never("that switch is already the way the person asked"),
                (Some(_), Some(_)) => Risk::Routine,
                _ => Risk::Ask,
            };
        }
        let words = label_words(&e.label);
        if CHOICES.contains(&role) {
            return if !self.no_change && !self.question && self.named(&e.label, true) { Risk::Routine } else { Risk::Ask };
        }
        // While nothing may change, only a page the person named.
        if page_item(e, &words) {
            return if !self.no_change || self.named(&e.label, false) { Risk::Routine } else { Risk::Ask };
        }
        // "Did I already save this?" names a button and asks for nothing: a control that isn't content must only look.
        if self.question && !OPENERS.contains(&role) && !SELECTS.contains(&role) && (!CONTENT.contains(&role) || acts(&words)) {
            return if looks_only(&words) { Risk::Routine } else { Risk::Ask };
        }
        if self.no_change {
            // Looking around only: no row that may be a setting, nothing that plays, hides or rearranges.
            let looks = OPENERS.contains(&role) || role == "AXTab" || SELECTS.contains(&role) && file_name(&e.label) || role == "AXLink" && !acts(&words)
                || !words.is_empty() && words.iter().all(|w| LOOK.contains(&w.as_str()) && !ADJUSTS.contains(&w.as_str()));
            return if looks { Risk::Routine } else { Risk::Ask };
        }
        let routine = OPENERS.contains(&role) || SELECTS.contains(&role) || self.named(&e.label, !acts(&words))
            // A link or a longer piece of content opens, unless it starts like an action; a short bare word may be a
            // button in disguise.
            || (role == "AXLink" && !words.is_empty() || CONTENT.contains(&role) && words.len() > 3) && !acts(&words);
        if routine { Risk::Routine } else { Risk::Ask }
    }

    /// Plain words where a row is pressed: they say nothing about the press unless they name an action.
    pub(super) fn beside(&self, e: &Element) -> Risk {
        let words = super::carry::says(e);
        if self.rules_out(words) { return Risk::Never("the person said not to do that") }
        if heavy(&e.role, words) || acts(&label_words(words)) { Risk::Ask } else { Risk::Routine }
    }

    /// A second click on something with this name. Opening, selecting and
    /// looking again do no harm; anything else could happen twice (two in the cart, two copies).
    pub(super) fn repeat(&self, e: &Element) -> Risk {
        let (role, words) = (e.role.as_str(), label_words(&e.label));
        let harmless = is_text_box(e) || page_item(e, &words) || OPENERS.contains(&role) || SELECTS.contains(&role) || CHOICES.contains(&role)
            || looks_only(&words) || CONTENT.contains(&role) && !acts(&words);
        if harmless { Risk::Routine } else { Risk::Ask }
    }

    fn key(&self, keys: &str, browser: bool, finder: bool, caret: &Caret) -> Risk {
        if submits(keys).is_some() || is_return(keys) {
            if self.no_send { return Risk::Never("the person said not to send or press Return") }
            return if keys == "return" && *caret == Caret::Lookup { Risk::Routine } else { Risk::Ask };
        }
        let bare = keys.rsplit('+').next().unwrap_or(keys);
        if matches!(bare, "delete" | "forwarddelete") {
            return if self.no_change || self.forbidden.iter().any(|w| matches!(w.as_str(), "delet" | "remov")) {
                Risk::Never("the person said not to change that")
            } else { Risk::Ask };
        }
        let typing = matches!(caret, Caret::Text(_) | Caret::Lookup);
        if moves(keys) {
            // In Finder this opens what is selected.
            let opens = finder && keys == "cmd+down";
            return if typing && !opens { Risk::Routine } else { Risk::Ask };
        }
        // Tab right after typing can take a suggestion nobody asked for.
        if matches!(keys, "tab" | "shift+tab") { return if typing { Risk::Ask } else { Risk::Routine } }
        if matches!(keys, "pageup" | "pagedown" | "escape") { return Risk::Routine }
        let edits = matches!(keys, "cmd+z" | "cmd+shift+z" | "cmd+s" | "cmd+v" | "cmd+x");
        if edits && self.no_change { return Risk::Never("the person said not to change anything") }
        // A question names a shortcut's effect without asking for it.
        let asked = |words: &[&str]| !self.question && self.says(words);
        let routine = match keys {
            "cmd+a" | "cmd+f" | "cmd+comma" | "ctrl+tab" | "ctrl+shift+tab" => true,
            "cmd+t" | "cmd+leftbracket" | "cmd+rightbracket" => browser || finder,
            "cmd+l" | "cmd+g" | "cmd+shift+leftbracket" | "cmd+shift+rightbracket" => browser,
            "cmd+z" => asked(&["undo"]),
            "cmd+shift+z" => asked(&["redo"]),
            "cmd+s" => asked(&["save"]),
            "cmd+c" => asked(&["copy"]),
            "cmd+n" | "cmd+shift+n" => asked(&["new", "create", "add", "make"]),
            "cmd+w" => asked(&["close"]),
            "cmd+r" => asked(&["refresh", "reload"]),
            _ => browser && keys.strip_prefix("cmd+").is_some_and(|k| k.len() == 1 && k.as_bytes()[0].is_ascii_digit()),
        };
        if routine { Risk::Routine } else { Risk::Ask }
    }

    /// `target`: the control the step lands on, already resolved from a ref or a pixel. `caret`: where this task has
    /// proved the keyboard is.
    pub(super) fn judge(&self, verb: &Verb, target: Option<&Element>, bundle: Option<&str>, caret: &Caret) -> Risk {
        let browser = bundle.is_some_and(super::super::navigation::browser_bundle);
        let finder = bundle == Some("com.apple.finder");
        match (verb, target) {
            (Verb::Click { .. } | Verb::ClickAt { .. }, Some(e)) => self.click(e),
            (Verb::Scroll { .. } | Verb::ScrollAt { .. }, _) => Risk::Routine,
            (Verb::PressKey { keys }, _) => self.key(keys, browser, finder, caret),
            (Verb::TypeText { .. } | Verb::TypeTextAt { .. } | Verb::ReplaceField { .. }, e) => {
                if e.is_some_and(secret_box) { return Risk::Never("the person fills in passwords, codes and payment details") }
                let looks = e.map_or(*caret == Caret::Lookup, lookup_box);
                if self.no_change && !looks { return Risk::Never("the person said not to change anything") }
                // Typing replaces whatever is selected, and focusing a box keeps its selection. So a box that already
                // holds text, or one that can't be read, is only added to after this task put a plain cursor in it.
                let safe = looks || match e {
                    Some(e) if e.value.as_deref().is_some_and(|v| v.trim().is_empty()) => true,
                    Some(e) => !matches!(verb, Verb::ReplaceField { .. }) && *caret == Caret::Text(box_key(e)),
                    None => matches!(caret, Caret::Text(_)),
                };
                if safe { Risk::Routine } else { Risk::Ask }
            }
            _ => Risk::Ask,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn el(role: &str, label: &str, value: Option<&str>) -> Element {
        Element { element_ref: "e1".into(), role: role.into(), label: label.into(), enabled: true, frame: [0, 0, 9, 9],
                  value: value.map(Into::into), actions: vec![], sidebar: false }
    }
    fn click(request: &str, role: &str, label: &str) -> Risk {
        Rules::read(request, &[]).judge(&Verb::Click { target: "e1".into() }, Some(&el(role, label, None)), None, &Caret::Unknown)
    }
    fn key(request: &str, keys: &str, bundle: Option<&str>, caret: Caret) -> Risk {
        Rules::read(request, &[]).judge(&Verb::PressKey { keys: keys.into() }, None, bundle, &caret)
    }

    #[test]
    fn a_file_whose_name_starts_with_a_noun_is_only_selected() {
        for (role, label, asks) in [
            ("AXRow", "Report Final (old).pdf", false), ("AXRow", "report.pdf", false), ("AXRow", "delete.pdf", true),
            ("AXButton", "report.pdf", true), ("AXCell", "Report Draft.docx", false), ("AXLink", "report old.txt", true),
            ("AXLink", "Block bob@example.com", true), ("AXImage", "Share report.pdf", true), ("AXLink", "Run build.sh", true), ("AXRow", "Block bob@example.com", true),
            ("AXRow", "Report", true), ("AXButton", "Report message.pdf", true), ("AXMenuItem", "Report spam", true),
            ("AXRow", "Delete old.pdf", true), ("AXStaticText", "Send now.txt", true), ("AXLink", "Report user", true),
        ] {
            assert_eq!(heavy(role, label), asks, "{role} {label}");
        }
    }

    #[test]
    fn anything_consequential_or_unclear_asks_however_it_was_requested() {
        for label in ["Send", "Delete", "Delete Draft", "Pay now", "Buy it now", "Place order", "Post", "Publish", "Install",
            "Allow", "Confirm", "Move to Trash", "Sign out", "Subscribe", "Replace", "OK", "Continue", "Remove…", "Uninstall",
            "Archive"] {
            for role in ["AXButton", "AXLink", "AXMenuItem", "AXStaticText", "AXImage", "AXRow"] {
                assert_eq!(click(&format!("{label} it right now"), role, label), Risk::Ask, "{role} {label}");
            }
        }
        for (role, label) in [("AXButton", ""), ("AXButton", "Frobnicate"), ("AXImage", ""), ("AXCheckBox", "Wi-Fi"),
            ("AXStaticText", "Weiter"), ("AXMystery", "Panel")] {
            assert_eq!(click("tidy this up", role, label), Risk::Ask, "{role} {label}");
        }
    }

    #[test]
    fn looking_around_selecting_and_named_controls_run_on_their_own() {
        for (request, role, label) in [
            ("show the displays pane", "AXStaticText", "Displays"), ("open the newest report", "AXLink", "Quarterly report 2026"),
            ("find the article", "AXButton", "Next page"), ("find the article", "AXButton", "Show more results"),
            ("go to test two", "AXRow", "Test Two"), ("anything", "AXTextField", "Message"), ("anything", "AXPopUpButton", "Sort by"),
            ("press equals on 7 plus 5", "AXButton", "7"), ("find it", "AXButton", "Cancel"),
            ("find the blog", "AXLink", "Blog post list"), ("read about boats", "AXLink", "The long history of how people order boats online today"),
        ] {
            assert_eq!(click(request, role, label), Risk::Routine, "{request}: {role} {label}");
        }
        // "Cancel" alone closes something; with more words it may end something.
        assert_eq!(click("show my subscription", "AXButton", "Cancel subscription"), Risk::Ask);
    }

    #[test]
    fn a_switch_moves_alone_only_when_a_change_was_asked_and_quoted_text_asks_for_nothing() {
        let switch = |request: &str, label: &str, value: &str| Rules::read(request, &[])
            .judge(&Verb::Click { target: "e1".into() }, Some(&el("AXCheckBox", label, Some(value))), None, &Caret::Unknown);
        assert_eq!(switch("turn on dark mode", "Dark mode", "0"), Risk::Routine);
        assert_eq!(switch("disable Wi-Fi", "Wi-Fi", "1"), Risk::Routine);
        // Already there: pressing would undo what was asked.
        assert!(matches!(switch("turn on dark mode", "Dark mode", "1"), Risk::Never(_)));
        // Another switch's instruction, or none, or an unreadable state.
        assert_eq!(switch("turn off Bluetooth and check Wi-Fi", "Wi-Fi", "1"), Risk::Ask);
        assert_eq!(switch("tell me whether to turn on Wi-Fi", "Wi-Fi", "0"), Risk::Ask);
        // A longer name than this switch has is another switch.
        for (request, label) in [("turn off Wi-Fi calling", "Wi-Fi"), ("turn off Bluetooth sharing", "Bluetooth"),
            ("turn off notifications for Slack", "Slack"), ("turn off personal hotspot", "Hotspot")] {
            assert_eq!(switch(request, label, "1"), Risk::Ask, "{request}: {label}");
        }
        for request in ["please turn off the Wi-Fi", "can you switch Wi-Fi off now", "open Settings and turn Wi-Fi off"] {
            assert_eq!(switch(request, "Wi-Fi", "1"), Risk::Routine, "{request}");
        }
        assert_eq!(click("turn on dark mode", "AXCheckBox", "Dark mode"), Risk::Ask);
        for looking in ["is dark mode on", "check whether dark mode is on", "show me dark mode"] {
            assert_eq!(click(looking, "AXCheckBox", "Dark mode"), Risk::Ask, "{looking}");
        }
        let rules = Rules::read("put v1 in the note", &["save and copy this".into()]);
        for keys in ["cmd+s", "cmd+c"] {
            assert_eq!(rules.judge(&Verb::PressKey { keys: keys.into() }, None, None, &Caret::Unknown), Risk::Ask, "{keys}");
        }
    }

    #[test]
    fn what_the_person_ruled_out_never_runs() {
        let never = |r: Risk| matches!(r, Risk::Never(_));
        assert!(never(click("archive it but don't delete it", "AXButton", "Delete")));
        assert!(never(click("fill it in without submitting", "AXButton", "Submit form")));
        assert!(never(click("draft a reply and leave it unsent", "AXButton", "Send")));
        assert!(never(click("open the menu. Do not click Save", "AXMenuItem", "Save")));
        assert!(never(click("show Wi-Fi without changing anything", "AXCheckBox", "Wi-Fi")));
        assert!(never(key("type hi and don't press enter", "return", None, Caret::Unknown)));
        assert!(never(key("type hi and don't press enter", "return", None, Caret::Lookup)));
        assert!(never(key("draft it, never send it", "cmd+return", None, Caret::Unknown)));
        assert!(never(key("look but don't delete anything", "delete", None, Caret::Unknown)));
        // A reminder is a request and a condition is a check. Neither is a prohibition.
        assert_eq!(click("don't forget to send it", "AXButton", "Send"), Risk::Ask);
        assert_eq!(click("if it isn't playing, press play", "AXButton", "Play"), Risk::Routine);
    }

    #[test]
    fn return_runs_alone_only_in_a_box_that_looks_things_up() {
        let safari = Some("com.apple.Safari");
        assert_eq!(key("search for jazz", "return", safari, Caret::Lookup), Risk::Routine);
        assert_eq!(key("search for jazz", "return", safari, Caret::Unknown), Risk::Ask);
        assert_eq!(key("search for jazz", "cmd+return", safari, Caret::Lookup), Risk::Ask);
        assert!(lookup_box(&el("AXTextField", "Address and search bar", None)));
        assert!(lookup_box(&el("AXSearchField", "", None)));
        for label in ["Message the room", "Search or send a message", "Ask or search", "Shipping address", "Email address", "Note",
            "Address line 1", "Webhook URL", "Find your address"] {
            assert!(!lookup_box(&el("AXTextField", label, None)), "{label}");
        }
    }

    #[test]
    fn shortcuts_ask_unless_they_only_look_or_the_person_named_them() {
        let (safari, notes) = (Some("com.apple.Safari"), Some("com.apple.Notes"));
        for keys in ["tab", "escape", "cmd+f", "cmd+a", "pagedown"] { assert_eq!(key("x", keys, notes, Caret::Unknown), Risk::Routine, "{keys}") }
        for keys in ["cmd+v", "cmd+w", "cmd+s", "delete", "cmd+delete", "space", "a", "cmd+l", "cmd+shift+f", "f5", "down", "end", "cmd+down", "cmd+tab"] {
            assert_eq!(key("tidy up", keys, notes, Caret::Unknown), Risk::Ask, "{keys}");
        }
        assert_eq!(key("open a page", "cmd+l", safari, Caret::Unknown), Risk::Routine);
        assert_eq!(key("undo that", "cmd+z", notes, Caret::Unknown), Risk::Routine);
        assert_eq!(key("save the note", "cmd+s", notes, Caret::Unknown), Risk::Routine);
        for (request, keys) in [("did I already save this?", "cmd+s"), ("tell me what undo does", "cmd+z"), ("is there a new note?", "cmd+n")] {
            assert_eq!(key(request, keys, notes, Caret::Unknown), Risk::Ask, "{request}");
        }
        assert_eq!(key("copy the title", "cmd+v", notes, Caret::Unknown), Risk::Ask, "a paste carries text the person didn't type");
    }

    #[test]
    fn typing_drafts_freely_but_never_overwrites_silently_or_fills_secrets() {
        let judge = |request: &str, verb: &Verb, e: &Element| Rules::read(request, &[]).judge(verb, Some(e), None, &Caret::Unknown);
        let (add, replace) = (Verb::TypeText { target: Some("e1".into()), value: "v1".into() },
            Verb::ReplaceField { target: "e1".into(), value: "v1".into() });
        assert_eq!(judge("x", &add, &el("AXTextArea", "Message", Some(""))), Risk::Routine);
        // What is selected there would be typed over.
        assert_eq!(judge("x", &add, &el("AXTextArea", "Message", Some("draft"))), Risk::Ask);
        assert_eq!(judge("x", &replace, &el("AXTextArea", "Message", Some(""))), Risk::Routine);
        assert_eq!(judge("x", &replace, &el("AXTextArea", "Message", Some("draft"))), Risk::Ask);
        assert_eq!(judge("x", &replace, &el("AXTextArea", "Message", None)), Risk::Ask, "an unreadable value may be a draft");
        assert_eq!(judge("x", &replace, &el("AXSearchField", "Search", Some("old"))), Risk::Routine);
        for label in ["Password", "Card number", "Security code", "PIN", "API key"] {
            assert!(matches!(judge("fill it in", &add, &el("AXTextField", label, None)), Risk::Never(_)), "{label}");
        }
        assert!(matches!(judge("look without changing anything", &add, &el("AXTextField", "Name", None)), Risk::Never(_)));
    }

    #[test]
    fn keys_and_typing_run_alone_only_where_the_cursor_is_proved() {
        let note = el("AXTextArea", "Note", Some("a long draft"));
        let (add, at_cursor) = (Verb::TypeText { target: Some("e1".into()), value: "v1".into() }, Verb::TypeText { target: None, value: "v1".into() });
        let judge = |verb: &Verb, e: Option<&Element>, caret: &Caret| Rules::read("add it to my note", &[]).judge(verb, e, None, caret);
        let typed = Caret::Unknown.after(&add, Some(&note));
        assert_eq!((judge(&add, Some(&note), &typed), judge(&at_cursor, None, &typed)), (Risk::Routine, Risk::Routine));
        // Select all, or extend a selection, and the same typing would replace the draft. A click proves no cursor.
        for verb in ["cmd+a", "shift+down", "cmd+shift+up", "down", ""] {
            let act = if verb.is_empty() { Verb::Click { target: "e1".into() } } else { Verb::PressKey { keys: verb.into() } };
            let (keys, selected) = (verb, typed.clone().after(&act, verb.is_empty().then_some(&note)));
            assert_eq!(selected, Caret::Unknown, "{keys}");
            assert_eq!((judge(&add, Some(&note), &selected), judge(&at_cursor, None, &selected)), (Risk::Ask, Risk::Ask), "{keys}");
        }
        assert_eq!(judge(&at_cursor, None, &Caret::Unknown), Risk::Ask);
        // A cursor in one box says nothing about another.
        assert_eq!(judge(&add, Some(&el("AXTextArea", "Title", Some("old"))), &typed), Risk::Ask);
        // Only typing into a search box frees Return: not clicking it, not the find shortcut, not typing elsewhere.
        let search = el("AXSearchField", "Search", Some("jazz"));
        assert_eq!(Caret::Unknown.after(&add, Some(&search)), Caret::Lookup);
        for caret in [Caret::Unknown.after(&Verb::Click { target: "e1".into() }, Some(&search)), Caret::Lookup.after(&add, Some(&note)),
            Caret::Lookup.after(&Verb::PressKey { keys: "cmd+f".into() }, None), Caret::Lookup.after(&Verb::PressKey { keys: "tab".into() }, None)] {
            assert_eq!(key("search for jazz", "return", None, caret.clone()), Risk::Ask, "{caret:?}");
        }
        // Arrows move a cursor known to be in text. On anything else they may change a setting.
        assert_eq!(key("add it to my note", "down", None, typed.clone()), Risk::Routine);
        assert_eq!(key("add it to my note", "down", None, Caret::Unknown), Risk::Ask);
        assert_eq!(key("rename it", "cmd+down", Some("com.apple.finder"), typed.clone()), Risk::Ask, "opens the selected item");
        assert_eq!(key("fill in the form", "tab", None, typed), Risk::Ask, "may take a suggestion");
    }

    #[test]
    fn everyday_words_in_the_request_never_clear_a_consequential_control() {
        for (request, role, label) in [
            ("I'd like to see Anna's profile", "AXButton", "Like"), ("follow the instructions", "AXButton", "Follow"),
            ("see my plans", "AXLink", "Unfollow"), ("see my plans", "AXLink", "Close account"), ("see my plans", "AXLink", "Cancel booking"),
            ("start my trial", "AXLink", "Start trial"), ("see my plans", "AXLink", "Click here to confirm and place your order"),
            ("see my plans", "AXButton", "I have read the terms and I accept them all"), ("see my plans", "AXLink", "Add to cart"),
            ("see my plans", "AXStaticText", "Add everything to my cart"), ("is appearance set to dark?", "AXRadioButton", "Dark"),
            ("what is the default browser, Safari?", "AXMenuItem", "Safari"), ("show me Sam's profile", "AXLink", "Unblock"),
            ("show me Sam's profile", "AXLink", "Mute"), ("show me the door", "AXLink", "Unlock"), ("did I already save this?", "AXButton", "Save"),
            ("is the call muted?", "AXButton", "Mute"),
            ("tell me what add to cart does", "AXLink", "Add to cart"),
        ] {
            assert_eq!(click(request, role, label), Risk::Ask, "{request}: {role} {label}");
        }
        for (request, role, label) in [("choose the dark appearance", "AXRadioButton", "Dark"), ("close the tab", "AXButton", "Close tab"),
            ("find songs", "AXLink", "More like this"), ("mute the video", "AXButton", "Mute"), ("find mail", "AXRow", "Sam please confirm the order today"),
            ("download the invoice", "AXLink", "Download invoice"), ("what is on the next page?", "AXButton", "Next page"),
            ("what does the spring report say?", "AXLink", "Spring report"), ("tell me what Sam wrote", "AXRow", "Sam")] {
            assert_eq!(click(request, role, label), Risk::Routine, "{request}: {role} {label}");
        }
        for (role, label) in [("AXRadioButton", "Dark"), ("AXRow", "Headphones"), ("AXCell", "Headphones"), ("AXMenuItem", "Dark"),
            ("AXButton", "Mute"), ("AXSegmentedControl", "Dark")] {
            assert_eq!(click("tell me if dark or headphones is set, without changing anything", role, label), Risk::Ask, "{role} {label}");
        }
        assert_eq!(click("read it without changing anything", "AXButton", "Next page"), Risk::Routine);
    }

    #[test]
    fn a_second_click_that_could_happen_twice_asks() {
        let again = |role: &str, label: &str| Rules::read("add AA batteries to my cart", &[]).repeat(&el(role, label, None));
        for (role, label) in [("AXButton", "Add to Cart"), ("AXLink", "Add to cart"), ("AXButton", "New note"), ("AXButton", "")] {
            assert_eq!(again(role, label), Risk::Ask, "{role} {label}");
        }
        for (role, label) in [("AXButton", "Next page"), ("AXButton", "7"), ("AXLink", "Spring report"), ("AXRow", "Sam"), ("AXTextField", "Name")] {
            assert_eq!(again(role, label), Risk::Routine, "{role} {label}");
        }
    }

    #[test]
    fn a_consequential_control_asks_on_every_role_even_when_named() {
        for label in ["Send", "Submit", "Delete", "Delete Immediately", "Move to Trash", "Empty Trash", "Pay", "Pay now", "Buy",
            "Purchase", "Install", "Sign in", "Sign In", "Signin", "Sign out", "Log in", "Log out", "Logout", "Grant access",
            "Allow", "Paste", "Paste and Match Style", "Cut"] {
            for role in ["AXButton", "AXMenuItem", "AXMenuBarItem", "AXMenuButton", "AXPopUpButton", "AXLink", "AXStaticText",
                "AXImage", "AXRow", "AXCell", "AXTab", "AXRadioButton", "AXCheckBox"] {
                assert_eq!(click(&format!("please {label} for me"), role, label), Risk::Ask, "{role} {label}");
            }
        }
    }

    #[test]
    fn consequential_keys_ask_even_when_named() {
        let request = "paste, cut, delete it, move it to the Trash, submit and press return";
        for bundle in [None, Some("com.apple.Safari"), Some("com.apple.finder")] {
            for keys in ["cmd+v", "cmd+shift+v", "cmd+option+shift+v", "cmd+x", "delete", "cmd+delete", "cmd+option+delete",
                "cmd+shift+delete", "return", "cmd+return"] {
                for caret in [Caret::Unknown, Caret::Text("AXTextArea\u{1f}Note".into())] {
                    assert_eq!(key(request, keys, bundle, caret), Risk::Ask, "{keys} {bundle:?}");
                }
            }
        }
    }

    #[test]
    fn secret_fields_are_never_clicked_or_typed_into() {
        let rules = Rules::read("type my password, passcode, PIN, code and card", &[]);
        let add = Verb::TypeText { target: Some("e1".into()), value: "v1".into() };
        for label in ["Password", "Passcode", "PIN", "Code", "Enter the code", "Verification code", "6-digit code", "Card",
            "Card number", "Card details", "CVV"] {
            for role in ["AXTextField", "AXTextArea", "AXComboBox", "AXSearchField"] {
                let e = el(role, label, None);
                for verb in [&Verb::Click { target: "e1".into() }, &add] {
                    assert!(matches!(rules.judge(verb, Some(&e), None, &Caret::Unknown), Risk::Never(_)), "{role} {label}");
                }
            }
        }
    }

    #[test]
    fn apps_run_alone_only_when_known_and_not_ruled_out() {
        let rules = Rules::read("open Google Chrome but don't open Mail", &["Notes".into()]);
        assert!(rules.names("Google Chrome"));
        assert!(!rules.names("Notes") && !rules.names("Chrome Canary") && !rules.names(""));
        assert_eq!(rules.app("Notes", &[]), Risk::Routine);
        assert!(matches!(rules.app("Mail", &[]), Risk::Never(_)));
        let mut merged = Rules::read("tidy up", &[]);
        merged.forbid(&rules);
        assert!(matches!(merged.app("Mail", &[]), Risk::Never(_)));
        assert!(!merged.names("Google Chrome"), "newer words add no permission");
    }

    /// Live on 2026-12-22: "Open System Settings … Don't change any settings or files" never opened System Settings.
    #[test]
    fn ruling_out_changes_does_not_rule_out_the_app_that_was_asked_for() {
        let app = |request: &str, app: &str| Rules::read(request, &[]).app(app, &[]);
        for (request, name) in [
            ("Open System Settings and show the Displays page. Then go to Finder and select Report Final 2.pdf in the Finder test window. Don't change any settings or files.", "System Settings"),
            ("Open System Settings and show Displays, but don't touch any settings", "System Settings"),
            ("Without changing any settings, open System Settings", "System Settings"),
            ("Select notes.txt in Finder. Don't move anything in the Finder window.", "Finder"),
        ] {
            assert_eq!(app(request, name), Risk::Routine, "{request}");
        }
        // Asked for in one breath and ruled out in the next: the person decides.
        for (request, name) in [
            ("Open Settings and show Displays. Don't change any settings.", "System Settings"),
            ("Open Mail and find the invoice. Don't use Mail for anything else.", "Mail"),
            ("Open Mail Merge Pro. Don't open Mail.", "Mail"),
            ("Open Mail Merge Pro. Don't open Mail.", "Mail Merge Pro"),
        ] {
            assert_eq!(app(request, name), Risk::Ask, "{request}");
        }
        for (request, name) in [
            ("Show me the Displays page but don't open System Settings", "System Settings"),
            ("Pick notes.txt. Don't open Settings.", "System Settings"),
            ("Pick notes.txt. Don't change settings or use Mail.", "Mail"),
            ("Pick notes.txt, and don't do anything in Mail", "Mail"),
            ("Open Safari, not Chrome", "Google Chrome"),
            // Its name is only a word in what they want.
            ("Find the Google Chrome download page in Safari. Don't open Chrome.", "Google Chrome"),
            ("Find my Microsoft Word receipt in Mail but don't open Word", "Microsoft Word"),
            ("Find my meeting notes in Obsidian. Don't look in Notes.", "Notes"),
            ("Find my meeting notes in Obsidian. Don't open Notes.", "Notes"),
            ("Find the mail from Bob in Outlook and don't do anything in Mail", "Mail"),
            // Every one of a list.
            ("Find a flight. Don't use Safari, Mail or Notes.", "Safari"),
            ("Find a flight. Don't use Safari, Mail or Notes.", "Mail"),
            ("Find a flight. Don't use Safari, Mail or Notes.", "Notes"),
            ("Find a flight. Don't use Safari, Mail, or Notes.", "Mail"),
        ] {
            assert!(matches!(app(request, name), Risk::Never(_)), "{request}: {name}");
        }
        // The list ends where the person asks for something again.
        assert_eq!(app("Don't use Safari, open Mail and look for red or blue shoes", "Mail"), Risk::Routine);
    }

    #[test]
    fn a_later_message_about_an_app_is_read_with_the_request() {
        let first = [Rules::read("Open System Settings and show Displays", &[])];
        let later = |words: &str| Rules::read(words, &[]).app("System Settings", &first);
        assert_eq!(later("but don't change any settings"), Risk::Routine);
        assert!(matches!(later("Actually don't open System Settings"), Risk::Never(_)));
        assert!(matches!(later("don't use Settings"), Risk::Never(_)));
    }

    #[test]
    fn a_page_picked_in_the_sidebar_is_looking_and_a_control_beside_it_is_not() {
        let pick = |request: &str, role: &str, label: &str, sidebar: bool| {
            let e = Element { sidebar, ..el(role, label, None) };
            Rules::read(request, &[]).judge(&Verb::Click { target: "e1".into() }, Some(&e), None, &Caret::Unknown)
        };
        let show = "Open System Settings and show these pages: Appearance, Desktop & Dock, Displays. Don't change any settings.";
        for label in ["Appearance", "Desktop & Dock", "Displays"] {
            assert_eq!(pick(show, "AXButton", label, true), Risk::Routine, "{label}");
            assert_eq!(pick(show, "AXButton", label, false), Risk::Ask, "{label} in the page itself");
        }
        // Not asked for, while nothing may change.
        assert_eq!(pick(show, "AXButton", "Sound", true), Risk::Ask);
        assert_eq!(pick("Make the text on my Mac bigger", "AXButton", "Accessibility", true), Risk::Routine);
        assert_eq!(pick("Is Bluetooth on?", "AXButton", "Bluetooth", true), Risk::Routine);
        // A switch in the sidebar is still a switch, the first time and the second.
        let switch = Element { sidebar: true, ..el("AXCheckBox", "Work", Some("1")) };
        assert_ne!(Rules::read("Show my Work calendar", &[]).repeat(&Element { sidebar: true, ..el("AXSwitch", "Work", Some("1")) }), Risk::Routine);
        assert_eq!(Rules::read("Turn off the Work calendar", &[]).click(&switch), Rules::read("Turn off the Work calendar", &[]).click(&Element { sidebar: false, ..switch.clone() }));
        for (role, label) in [("AXButton", "Eject"), ("AXButton", "Add List"), ("AXButton", "Empty Trash"), ("AXButton", ""),
            ("AXCheckBox", "Displays"), ("AXSlider", "Displays"), ("AXPopUpButton", "Delete")] {
            assert_ne!(pick("show Displays", role, label, true), Risk::Routine, "{role} {label}");
        }
        assert!(matches!(pick("open Sound but don't open Displays", "AXButton", "Displays", true), Risk::Never(_)));
    }

    #[test]
    fn selecting_a_file_changes_nothing() {
        let pick = |role: &str, label: &str| click("Select report.pdf. Don't change any files.", role, label);
        assert_eq!(pick("AXRow", "report.pdf"), Risk::Routine);
        assert_eq!(pick("AXRow", "HomePod"), Risk::Ask);
        assert_eq!(pick("AXButton", "report.pdf"), Risk::Ask);
    }

    #[test]
    fn escape_asks_when_it_could_throw_text_away() {
        let rules = Rules::read("close that", &[]);
        let look = |elements: Vec<Element>| Observation { view: 1, scene: 1, app: "Notes".into(), window_title: "Notes".into(),
            image_size: [9, 9], elements, image: None, withheld: None };
        let empty = look(vec![el("AXSearchField", "Search", Some("jazz")), el("AXTextArea", "Note", Some("  "))]);
        assert_eq!(rules.escape(&empty, &Caret::Unknown, false), Risk::Routine);
        assert_eq!(rules.escape(&empty, &Caret::Lookup, false), Risk::Routine);
        assert_eq!(rules.escape(&empty, &Caret::Unknown, true), Risk::Ask);
        assert_eq!(rules.escape(&empty, &Caret::Text("x".into()), false), Risk::Ask);
        assert_eq!(rules.escape(&look(vec![el("AXTextArea", "Note", Some("draft"))]), &Caret::Unknown, false), Risk::Ask);
    }
}
