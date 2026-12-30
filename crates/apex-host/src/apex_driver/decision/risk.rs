//! Whether a planned step may go. One rule: a step that only looks around, selects, opens something or drafts text goes
//! by itself; anything else goes only when the person asked for that act in their own words ([`consent`]).
//!
//! `Asked` steps go at once, because the person's words are the permission. `Ask` is a possible payment. Full Access
//! needs an explicit, unused payment request. `Never` is everything they didn't ask for, whatever the screen or the model
//! says, along with what they ruled out and the fields they fill in themselves. The planner is told why, and may ask them.
//! Word lists here can only make a step need the person's word. A name nobody listed needs it too.
mod payment;
pub(super) use payment::quote::Quote;
use super::{abroad, consent::{self, Asks, Kind, Name}};
use apex_core::computer_live::Cursor;
use super::{fold_keys, is_neg, is_return, is_text_box, label_words, submits, Element, Observation, Verb};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Risk {
    Routine,
    /// Does something, and the person asked for exactly that.
    Asked,
    /// May cost money. Outside Full Access it waits for ⌘↵, Autopilot included.
    Ask,
    /// Refused, with what to tell the planner.
    Never(&'static str),
}

impl Risk {
    pub(super) fn worst(self, other: Risk) -> Risk {
        match (self, other) {
            (Risk::Never(why), _) | (_, Risk::Never(why)) => Risk::Never(why),
            (Risk::Ask, _) | (_, Risk::Ask) => Risk::Ask,
            (Risk::Asked, _) | (_, Risk::Asked) => Risk::Asked,
            _ => Risk::Routine,
        }
    }
}

/// Where the keyboard is. A task remembers what it proved: the helper confirms typing by reading the box back, while a
/// click into a box, a selected row or an arrow key comes back unconfirmed, so only confirmed typing sets it, and any
/// other act, a takeover and Continue make it `Unknown`. What the look a step is judged on shows comes first
/// ([`Caret::now`]). An unknown cursor never types over anything, sends or steers by itself.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(super) enum Caret {
    #[default]
    Unknown,
    /// This task just typed into a box that only looks things up.
    Lookup,
    /// The look shows it in such a box, where this task typed nothing yet: whatever is in there isn't its to look up.
    Search,
    /// Right after the text this task just typed in this box ([`box_key`]).
    Text(String),
    /// This task selected text, so typing would replace it.
    Selected,
    /// The look shows it in this box (its ref) with nothing selected, so typing adds to what is there. This task didn't
    /// put the text there.
    In(String),
    /// In a list, where the arrows pick.
    List,
    /// In a box only the person fills in.
    Secret,
}

pub(super) fn box_key(e: &Element) -> String { format!("{}\u{1f}{}", e.role, e.label) }

/// The element that has the keyboard on this look.
pub(super) fn focused(obs: &Observation) -> Option<&Element> { obs.elements.iter().find(|e| e.focused) }

impl Caret {
    /// Where the keyboard is on this look. `self`: what this task proved, which counts where the look says nothing.
    pub(super) fn now(&self, obs: &Observation) -> Caret {
        let Some(e) = focused(obs) else {
            // Another box of the same name would pass for the proved one.
            let mine = |key: &String| obs.elements.iter().filter(|e| box_key(e) == *key).count() < 2;
            return match self { Caret::Text(key) if !mine(key) => Caret::Unknown, known => known.clone() };
        };
        if secret_box(e) { return Caret::Secret }
        if LISTS.contains(&e.role.as_str()) { return Caret::List }
        if !is_text_box(e) { return Caret::Unknown }
        let plain = e.value.as_deref().is_some_and(str::is_empty) || e.caret.is_some_and(Cursor::plain);
        if *self == Caret::Selected && !plain { return Caret::Selected }
        if lookup_box(e) { return if *self == Caret::Lookup { Caret::Lookup } else { Caret::Search } }
        let typed = *self == Caret::Text(box_key(e));
        if typed && (plain || e.caret.is_none()) { self.clone() } else if plain { Caret::In(e.element_ref.clone()) } else { Caret::Unknown }
    }
    /// Where a confirmed act leaves the keyboard. `self` is where it was before.
    pub(super) fn after(self, verb: &Verb, target: Option<&Element>) -> Caret {
        match (verb, target) {
            // Aimed at a box, so the helper proved the text went there.
            (Verb::TypeText { .. } | Verb::ReplaceField { .. }, Some(e)) if lookup_box(e) => Caret::Lookup,
            (Verb::TypeText { .. } | Verb::ReplaceField { .. }, Some(e)) => Caret::Text(box_key(e)),
            (Verb::TypeText { target: None, .. }, _) if matches!(self, Caret::Text(_)) => self,
            // After a scroll the box listed under that name may be another one.
            (Verb::Scroll { .. }, _) => if matches!(self, Caret::Text(_)) { Caret::Unknown } else { self },
            (Verb::PressKey { keys }, _) if keys == "cmd+a" || moves(keys) && keys.contains("shift") => Caret::Selected,
            _ => Caret::Unknown,
        }
    }
}

/// Keys that move a cursor or a selection. On a slider, a menu or a set of choices the same keys change it.
pub(super) fn moves(keys: &str) -> bool {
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
    "comment", "repost", "retweet", "resend", "unsend", "sell", "trade", "swap", "bet", "wager", "stake", "invest", "rent", "hire",
    "rsvp", "attend", "kick", "unsubscribe", "dislike", "wire", "retract", "respond",
];
/// Heavy only as the first word, where it is what the control does ("Like", never "More like this"). They are everyday
/// words in a request too, so the person having said them somewhere proves nothing.
const HEAVY_FIRST: &[&str] = &["like", "unlike", "follow", "unfollow", "react", "rate", "record", "answer", "stream",
    "love", "heart", "favorite", "favourite", "boost", "quote", "recommend", "endorse", "nudge", "poke", "ping"];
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
    "unmute", "hide", "unhide", "forget", "lock", "attach", "notify"];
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
    "month", "year", "refresh", "reload", "settings", "preferences", "options", "actions", "inbox", "drafts", "starred", "chats", "messages",
    "people", "files", "folders", "recents", "recent", "photos", "albums", "browse", "explore", "categories", "overview", "summary",
    "activity", "notifications", "learn", "about", "see", "read",
];
const FILLER: &[&str] = &["the", "a", "an", "of", "and", "or", "to", "for", "by", "with", "on", "at", "it", "this", "that",
    "your", "my", "&", "button"];
const SWITCHES: &[&str] = &["AXCheckBox", "AXSwitch", "AXToggle"];
const DIALS: &[&str] = &["AXSlider", "AXIncrementor", "AXStepper", "AXColorWell", "AXDateField", "AXTimeField"];
/// One of several: pressing it picks it. Browser tabs are radio buttons too.
const CHOICES: &[&str] = &["AXRadioButton", "AXMenuItem", "AXSegmentedControl"];
const OPENERS: &[&str] = &["AXPopUpButton", "AXMenuButton", "AXMenuBarItem", "AXDisclosureTriangle"];
const SELECTS: &[&str] = &["AXRow", "AXCell", "AXOutlineRow", "AXTab"];
/// Where the arrows move the selection from one item to the next.
const LISTS: &[&str] = &["AXOutline", "AXTable", "AXBrowser"];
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
        let heavy = |w: &str| HEAVY.contains(&w) || HEAVY_STEMS.iter().any(|s| w.starts_with(s));
        // Doing it again is doing it: "reshare", "resubmit".
        heavy(w) || consent::foreign(w).is_some() || !matches!(w, "recall" | "recalls" | "unsent" | "unread")
            && ["re", "un"].iter().any(|p| w.strip_prefix(p).is_some_and(|w| w.len() > 2 && (heavy(w) || consent::reaches(w))))
    })
}

/// Every word only looks around, or is a number.
fn looks_only(words: &[String]) -> bool {
    !words.is_empty() && !acts(words) && words.iter().all(|w| {
        LOOK.contains(&w.as_str()) || FILLER.contains(&w.as_str()) || w.bytes().all(|b| b.is_ascii_digit())
    }) || matches!(words, [one] if matches!(one.as_str(), "cancel" | "dismiss"))
}

/// Words before an app's name that make it an app and not a thing.
const OPENS_IT: &[&str] = &["open", "opening", "launch", "start", "use", "using", "to"];
const INSIDE: &[&str] = &["in", "inside", "within", "into", "from"];

/// The word before the one at `at`, past "the".
fn leads(list: &[String], at: usize) -> &str {
    list[..at].iter().rev().map(String::as_str).find(|w| *w != "the").unwrap_or("")
}

/// A word split where a name may be written either way ("Text-Edit").
fn pieces(word: &str) -> impl Iterator<Item = String> + '_ {
    word.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_string)
}

/// The words of an app's name, as people say them: "Things3" is Things.
fn app_words(app: &str) -> Vec<String> { label_words(app).iter().flat_map(|w| pieces(w)).map(|w| unnumbered(&w).to_string()).collect() }

fn unnumbered(word: &str) -> &str {
    let bare = word.trim_end_matches(|c: char| c.is_ascii_digit());
    if bare.len() > 2 { bare } else { word }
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
const NOUNS: &[&str] = &["report", "post", "call", "book", "run", "format", "share", "block", "log", "update", "comment", "trade", "bet",
    "stake", "rent", "hire", "wire", "swap"];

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
fn heavy(role: &str, label: &str) -> bool {
    let words = label_words(label);
    let Some(first) = words.first().map(String::as_str) else { return false };
    let selects = SELECTS.contains(&role);
    let file = selects && file_name(label);
    if HEAVY_FIRST.contains(&first) && !file { return true }
    if ENDS.contains(&first) && words.len() > 1
        && !words[1..].iter().all(|w| PIECES.contains(&w.as_str()) || FILLER.contains(&w.as_str())) { return true }
    let content = CONTENT.contains(&role) || selects;
    let long = words.len() > if selects { 3 } else { 6 };
    // "report.pdf" is one word.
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

/// What one of the person's messages allows and rules out. Read once, with quoted text masked.
#[derive(Clone, Debug, Default)]
pub(super) struct Rules {
    /// What the person tells ApexDriver to do.
    asks: Asks,
    payment: payment::Terms,
    /// Details on a displayed payment question. They can constrain, never replace, the person's request.
    payment_offer: Option<payment::Terms>,
    /// A newly disclosed cost must be in the question the person agreed to.
    offered_fee: bool,
    /// Set before the question's verbs are folded into the reply.
    affirmative_answer: bool,
    /// Keys the person named to press ("press Return").
    keys: Vec<String>,
    /// The person's own words outside quotes.
    spoken: Vec<String>,
    /// Those, and the quoted names of things to press or open.
    words: Vec<String>,
    /// The request in the smallest pieces that say one thing, for which switch goes which way.
    clauses: Vec<Vec<String>>,
    /// The person wants to know something. Nothing they name is then a thing to change.
    question: bool,
    forbidden: Vec<String>,
    /// What was turned down and what wasn't, word by word in order. An empty word parts one stretch from the next.
    denied: Vec<String>,
    wished: Vec<String>,
    no_send: bool,
    no_change: bool,
    /// This message answers a question ApexDriver showed.
    question_of: Option<()>,
    /// That question was about nothing that goes out or can't be undone.
    aside: bool,
}

/// What is known about the moment a step would go.
pub(super) struct Scene<'a> {
    pub full_access: bool,
    pub obs: &'a Observation,
    pub bundle: Option<&'a str>,
    pub caret: &'a Caret,
    /// This task typed something that may not be sent or saved yet.
    pub typed: bool,
    /// The box ([`box_key`]) in this window that holds the words this task typed and hasn't sent.
    pub wrote: Option<&'a str>,
    /// The acts this task already did because the person asked for them.
    pub done: &'a [Done],
    /// Nothing else went since the last of them.
    pub follows: bool,
    /// What the step before this one picked, in the words it showed: a list doesn't always say what is selected. In Finder
    /// only a click that the helper saw change the row counts.
    pub picked: Option<&'a str>,
}

/// One act that went because the person asked for it.
#[derive(Clone, Debug)]
pub(super) struct Done {
    /// What it did, as [`Grant::key`].
    pub key: String,
    /// The message that was newest when it went.
    pub at: usize,
    /// The control it went to.
    pub id: String,
    /// Something on that screen already asked "are you sure?".
    pub sure: bool,
    /// It only answered "are you sure?".
    pub confirms: bool,
}

/// One step, judged.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Verdict {
    pub risk: Risk,
    /// For [`Risk::Asked`] and a payment: what it does.
    pub key: Option<String>,
    pub confirms: bool,
    /// The person asked for it thing by thing, with no number.
    pub many: bool,
    /// They asked for it more than once, so another one is not a repeat.
    pub more: bool,
}

impl From<Risk> for Verdict {
    fn from(risk: Risk) -> Self { Self { risk, key: None, confirms: false, many: false, more: false } }
}

impl Verdict {
    fn asked(key: &str, many: bool) -> Self { Self { risk: Risk::Asked, key: Some(key.into()), confirms: false, many, more: many } }
    fn times(key: &str, times: usize) -> Self { Self { more: times > 1, ..Self::asked(key, times == usize::MAX) } }
    /// The stricter of two, for a control inside another.
    pub(super) fn worst(self, other: Verdict) -> Verdict {
        if self.risk.worst(other.risk) == self.risk { self } else { other }
    }
}

const ELSEWHERE: &str = "the message on the screen goes to somebody other than the person said. Choose the right one, or ask them";
const NO_TELLING: &str = "the person ruled something out, and I can't tell whether that shortcut does it. Ask them first";
const NOT_ASKED: &str = "the person didn't ask for that. If the goal can't be done without it, ask them first";
const NOT_PAY: &str = "that may cost money and the person didn't ask to pay for it. If a requested step has a new fee, ask about its exact cost before continuing";
const ENOUGH: &str = "that was already done as often as the person asked. If it's needed again, ask them first";
const HOLD: &str = "the person wants to be asked before that goes out. Ask them now";
const UNTYPED: &str = "the box holds something the person didn't ask to send. Type their words first, or ask them";
const WRONG_ONE: &str = "that would take away something other than what the person named. Click the one they named first";
const NONE_PICKED: &str = "nothing shows which item that would take away. Click the one the person named first";
const NOT_SHOWN: &str = "what the person named isn't in this window, so that would take away something else. Find it first, or ask them";
const NOT_CHOSEN: &str = "nothing shows which item that would open. Use open_item on the one you mean";
const DISGUISED: &str = "it has a document's name but it is a program. Ask the person first";
const RULED_OUT: &str = "the person said not to do that";
const NO_CHANGE: &str = "the person said not to change anything";
const SECRETS: &str = "the person fills in passwords, codes and payment details";
const WOULD_OVERWRITE: &str = "that could replace text that is already there, and the person didn't ask for that. Ask them first";

/// Verbs that ask for text to be changed, so what is there may go.
const REWRITES: &[&str] = &["edit", "change", "replace", "set", "rename", "fix", "correct", "adjust", "rewrite", "update", "fill", "clear", "modify",
    "enter", "delete", "remove", "erase", "make", "turn"];
/// Verbs that ask for text to be added to what is there.
const ADDS: &[&str] = &["add", "append", "insert", "write", "type", "put", "note", "draft", "compose", "jot", "log", "list"];
/// Apps where Return in the text is only a new line.
const EDITORS: &[&str] = &["com.apple.notes", "com.apple.textedit", "com.apple.iwork.pages", "com.microsoft.word", "md.obsidian", "net.shinyfrog.bear"];
const SHELLS: &[&str] = &["terminal", "iterm", "iterm2", "console", "automator", "ghostty", "warp", "kitty", "alacritty"];
/// Apps that can undo the Mac itself: opened only when the person names them.
const NAMED_ONLY: &[&str] = &["script editor", "keychain access", "disk utility", "migration assistant", "activity monitor", "directory utility", "passwords"];
/// Words that say a window moves money, whatever its buttons say.
const TILLS: &[&str] = &["paypal", "venmo", "zelle", "revolut", "coinbase", "robinhood", "binance", "kraken", "metamask", "checkout", "stripe"];
const TILL_PAIRS: &[(&str, &str)] = &[("card", "number"), ("payment", "method"), ("order", "total"), ("total", "due"), ("amount", "due"),
    ("billing", "address"), ("place", "order"), ("pay", "now"), ("security", "code"), ("cash", "app"), ("send", "money"), ("transfer", "money"),
    ("ending", "in"), ("billed", "monthly"), ("billed", "annually"), ("renews", "on"), ("saved", "card"), ("confirm", "purchase"), ("your", "order"), ("apple", "pay"), ("google", "pay"), ("buy", "now")];

/// Parts of the words a checkout uses in other languages.
const TILLS_ABROAD: &[&str] = &["gesamtbetrag", "gesamtsumme", "zahlungsart", "zahlungsmethode", "kreditkarte", "kartennummer", "rechnungsadresse",
    "paiement", "facturation", "tarjeta", "pago", "facturación", "pagamento", "cartão", "fatturazione", "betaalmethode", "betaling", "kortnummer",
    "płatnoś", "оплат", "номер карты", "ödeme", "支付", "付款", "结算", "結算", "结账", "結帳", "订单", "訂單", "信用卡", "合计", "合計", "总计", "總計", "应付", "應付",
    "způsob platby", "platební", "fizetési mód", "bankkártya", "maksutapa", "kortin numero", "metodă de plată", "τρόπος πληρωμής", "phương thức thanh toán", "วิธีการชำระเงิน", "metode pembayaran",
    "betalningssätt", "betalingsmåte", "betalingsmetode", "sposób płatności", "resumen del pedido", "resumo do pedido", "riepilogo ordine", "récapitulatif de commande", "bestellübersicht", "zur kasse", "אמצעי תשלום", "روش پرداخت",
    "支払", "決済", "ご注文", "クレジットカード", "결제", "주문", "카드 번호", "الدفع", "भुगतान"];
/// Things that are paid for, so booking one may cost money even where no price shows. A table or an appointment may be free.
const FARES: &[&str] = &["flight", "flights", "hotel", "hotels", "ticket", "tickets", "airbnb", "cruise", "train", "airline", "airlines", "airfare",
    "flug", "vuelo", "vol", "volo", "航班", "机票", "酒店", "航空券", "ホテル", "항공권", "호텔"];
/// Apps where a price is only something written down.
const PAPERS: &[&str] = &["numbers", "excel", "notes", "textedit", "pages", "word", "keynote", "powerpoint", "mail", "messages", "slack", "finder",
    "preview", "calendar", "reminders", "outlook", "settings"];

const SIGNS: &[&str] = &["$", "€", "£", "¥", "￥", "₹", "₩", "₽", "₺", "₫", "฿", "₪", "₴", "usd", "eur", "gbp", "chf", "cny", "jpy", "元", "円", "원", "zł", "руб", "kr"];

/// Questions and structured rows also cover spelled-out currencies and
/// malformed amounts that must not be treated as free.
pub(super) fn mentions_price(text: &str) -> bool {
    price(text) || payment::monetary(text)
}

/// A sum of money ("$25", "1.299,00 €", "99元"), not a restaurant price range.
fn price(text: &str) -> bool {
    let text = text.to_lowercase();
    if ["and under", "and over", "and up", "average"].iter().any(|w| text.contains(w)) { return false }
    let digit = |c: Option<char>| c.is_some_and(|c| c.is_ascii_digit());
    SIGNS.iter().any(|sign| text.match_indices(sign).any(|(i, _)| {
        let (before, after) = (&text[..i], &text[i + sign.len()..]);
        // "Kr" and "eur" inside a word are only letters.
        let word = sign.is_ascii() && *sign != "$";
        !(word && (before.ends_with(char::is_alphabetic) || after.starts_with(char::is_alphabetic)))
            && (digit(after.trim_start().chars().next()) || digit(before.trim_end().chars().last()))
    }))
}

/// A sum shows in this window, in an app where that may be what a button costs.
fn priced(obs: &Observation) -> bool {
    !label_words(&obs.app).iter().any(|w| PAPERS.contains(&w.as_str()))
        && obs.elements.iter().any(|e| price(&e.label) || e.value.as_deref().is_some_and(price))
}

/// A price can be the subject of a document or conversation. For a generic
/// submit or Return, look for a payment surface, not just a submission verb.
fn charge_context(obs: &Observation) -> bool {
    if !priced(obs) { return false }
    let mut charge = false;
    let mut quote = false;
    let mut commit = false;
    let mut confirm = false;
    let mut service = false;
    for e in &obs.elements {
        if e.role == "AXButton" {
            let name = Name::read(&e.label);
            commit |= name.soft || name.commits() || name.books() || changes_service(&e.label);
            confirm |= commits_price(&e.label);
        }
        if e.role != "AXStaticText" && e.role != "AXHeading" { continue }
        for text in [Some(e.label.as_str()), e.value.as_deref()].into_iter().flatten() {
            if text.is_empty() { continue }
            let words = consent::plain(text);
            let has = |terms: &[&str]| words.iter().any(|w| terms.contains(&w.as_str()));
            match payment::rate_unit(text) {
                Ok(Some(_)) => return true,
                Err(()) if price(text) => return true,
                _ => {}
            }
            // A prompt offering the action for a price can be the only
            // indication that an otherwise ordinary Yes will incur a charge.
            if text.trim_end().ends_with('?') && text.to_lowercase().split_once(" for ").is_some_and(|(_, cost)| price(cost)) {
                return true;
            }
            service |= has(&["plan", "seats", "seat", "booking", "reservation", "fare", "cancellation"]);
            charge |= has(&["membership", "trial", "billing", "total", "fee", "fees", "deposit", "fare",
                "surcharge", "charge", "charges", "cost", "subscription"]);
            quote |= payment::quoted_amount(text);
        }
    }
    commit && (charge || service && quote) || confirm && quote || (commit || confirm) && payment::quote::priced_row(obs)
}

fn changes_service(label: &str) -> bool {
    let words = label_words(label);
    words.first().is_some_and(|w| matches!(w.as_str(),
        "save" | "update" | "change" | "add" | "activate" | "switch" | "install" | "start" | "extend" | "request" | "enable" | "enter")
        || w == "cancel" && words.len() > 1
        || w == "turn" && words.get(1).is_some_and(|v| v == "on"))
}

/// A priced option may be split into two accessibility rows. Require a
/// match to the requested change before treating its Next or Done as paid.
fn priced_change(rules: &[Rules], obs: &Observation) -> bool {
    rules.iter().any(|r| !r.affirmative_answer && !r.question
        && r.asks.tells(&["add", "change", "switch", "enable", "install", "activate"])
        && !r.says(&["cart", "basket"]) && priced(obs) && obs.elements.windows(2).any(|pair| {
            let [item, cost] = pair else { return false };
            if !matches!(item.role.as_str(), "AXStaticText" | "AXHeading") || cost.role != "AXStaticText" { return false }
            let words = label_words(payment::contents(item).0);
            !words.is_empty() && r.spoken.windows(words.len()).any(|part| part == words)
                && payment::quoted_amount(payment::contents(cost).0)
        }))
}

/// A generic confirmation of a separate quote can commit to that price.
/// Joining or submitting, by itself, gives no evidence of a charge.
fn commits_price(label: &str) -> bool {
    label_words(label).iter().any(|w| matches!(w.as_str(),
        "confirm" | "approve" | "accept" | "register" | "enroll" | "extend" | "request" | "renew" | "schedule"
        | "activate" | "install" | "get" | "print"))
}

fn fares(text: &str) -> bool {
    label_words(text).iter().any(|w| FARES.iter().any(|f| w == f || !f.is_ascii() && w.contains(f)))
}

/// "Back", in the languages of the lists above.
fn returns(label: &str) -> bool {
    label_words(label).iter().any(|w| matches!(w.as_str(), "zurück" | "abbrechen" | "volver" | "atrás" | "cancelar" | "retour" | "annuler" | "indietro" | "annulla" | "voltar" | "terug" | "annuleren"
        | "tillbaka" | "avbryt" | "tilbage" | "tilbake" | "wstecz" | "anuluj" | "geri" | "iptal" | "назад" | "отмена" | "скасувати" | "返回" | "取消" | "戻る" | "キャンセル" | "뒤로" | "취소" | "رجوع" | "إلغاء" | "zpět" | "vissza" | "takaisin"))
}

/// The window looks like a place to pay, in a language other than English.
fn till_abroad(obs: &Observation) -> bool {
    let says = |text: &str| { let text = text.to_lowercase(); TILLS_ABROAD.iter().any(|w| text.contains(w)) };
    says(&obs.window_title) || obs.elements.iter().any(|e| says(&e.label))
}

/// The window looks like a place to pay: then a button that only says OK, and a Return, may be the payment.
fn till(obs: &Observation, full_access: bool) -> bool {
    let money = |text: &str| {
        let words = label_words(text);
        words.iter().any(|w| TILLS.contains(&w.as_str())) || words.windows(2).any(|p| TILL_PAIRS.contains(&(p[0].as_str(), p[1].as_str())))
            || { let text = text.to_lowercase(); text.contains("••••") || text.contains("····") || TILLS_ABROAD.iter().any(|w| text.contains(w)) }
    };
    pays_app(obs) || money(&obs.window_title) || full_access && charge_context(obs) || obs.elements.iter().any(|e| {
        // A standalone link in a site's header is not the form Return submits.
        if full_access && e.role == "AXLink" && checkout_navigation(&e.label) { return false }
        money(&e.label) || full_access && (e.role == "AXStaticText" && e.value.as_deref().is_some_and(money)
            || is_text_box(e) && matches!(label_words(&e.label).join(" ").as_str(),
            "amount" | "payment amount" | "transfer amount" | "payee")
            || e.role == "AXButton" && Name::read(&e.label).pays)
    })
}

/// The app or page is one that moves money, so even its Send does.
fn pays_app(obs: &Observation) -> bool {
    [&obs.app, &obs.window_title].iter().any(|t| {
        let words = label_words(t);
        words.iter().any(|w| TILLS.contains(&w.as_str())) || words.windows(2).any(|p| p[0] == "cash" && p[1] == "app")
    })
}

/// A form for moving money, on a page whose name doesn't say so: its Send is a payment.
fn wires(obs: &Observation) -> bool {
    let says = |text: &str| {
        let words = label_words(text);
        words.len() <= 5 && (matches!(words.as_slice(), [w] if matches!(w.as_str(), "transfers" | "transfer" | "remittance" | "zelle"))
            || words.windows(2).any(|p| matches!((p[0].as_str(), p[1].as_str()), ("send" | "transfer" | "wire" | "move", "money" | "funds" | "cash") | ("transfer", "amount") | ("amount", "to") | ("bank", "transfer") | ("wire", "transfer"))))
    };
    says(&obs.window_title) || obs.elements.iter().any(|e| says(&e.label))
}

fn transfer_form(obs: &Observation) -> bool {
    let field = |names: &[&str]| obs.elements.iter().any(|e|
        is_text_box(e) && names.contains(&label_words(&e.label).join(" ").as_str()));
    field(&["amount", "payment amount", "transfer amount"]) && field(&["recipient", "payee", "to", "send to", "pay to"])
}

/// Whether pressing this, or Return here, may cost money. An exact command goes by this too: the person's words are
/// enough for every other act they name.
pub(super) fn may_pay(verb: &Verb, target: Option<&Element>, obs: &Observation, full_access: bool) -> bool {
    match (verb, target) {
        (Verb::Click { .. } | Verb::ClickAt { .. }, Some(e)) if !is_text_box(e) => {
            let name = Name::read(&e.label);
            let booked = || fares(&e.label) || fares(&obs.window_title) || fares(&obs.app);
            // A row or a long title that says "please confirm" is something to read.
            let small = !SELECTS.contains(&e.role.as_str()) && !browses(&e.label);
            // On a checkout in another language, a button whose words nobody here knows may be the one that pays.
            let strange = || small && name.unknown() && till_abroad(obs) && !looks_only(&label_words(&e.label)) && !returns(&e.label);
            // Outside Full Access keep the existing card for a possible cost. With Full
            // Access, a price elsewhere does not turn an ordinary named step into payment.
            let context = || till(obs, full_access) || priced(obs) && (!full_access || name.books()
                || price(&e.label) || e.value.as_deref().is_some_and(price) || wires(obs));
            let priced_action = full_access && e.role == "AXButton" && !name.declines && !name.list
                && !checkout_navigation(&e.label) && !returns(&e.label)
                && payment::quote::priced_row(obs);
            priced_action || name.pays || strange() || (name.soft || name.books() || name.commits() || full_access && (commits_price(&e.label) || changes_service(&e.label))) && small && !name.declines && context()
                || name.books() && booked() || name.sends() && (pays_app(obs) || wires(obs) || full_access && transfer_form(obs))
        }
        (Verb::PressKey { keys }, _) => (submits(keys).is_some() || is_return(keys)) && (till(obs, full_access) || wires(obs)),
        _ => false,
    }
}

/// "Next page", "Continue shopping", or too long for a button that agrees to something.
fn browses(label: &str) -> bool {
    let words = label_words(label);
    words.len() > 6 || words.first().is_some_and(|w| w == "next") || words.iter().any(|w| matches!(w.as_str(), "shopping" | "reading" | "browsing" | "watching" | "page"))
}

/// A link that only leads somewhere, as far as its name tells: a sentence, a name, a kind of page. One unknown word
/// ("Reshare", "Zap") may just as well do something.
fn a_place(label: &str) -> bool {
    const PAGES: &[&str] = &["home", "about", "blog", "docs", "news", "help", "support", "contact", "pricing", "profile", "account", "dashboard", "wiki", "article",
        "story", "guide", "tutorial", "manual", "faq", "forum", "community", "shop", "store", "menu", "map", "maps", "weather", "sport", "sports", "music", "video", "film",
        "movie", "book", "image", "photo", "gallery", "calendar", "mail", "email", "inbox", "archive", "folder", "file", "document", "report", "invoice", "receipt", "order",
        "product", "company", "team", "press", "privacy", "legal", "security", "status", "login", "search", "main", "website", "page", "chapter", "part", "version",
        "english", "deutsch", "español", "français", "italiano", "português", "日本語", "中文", "한국어", "startseite", "inicio", "accueil", "wikipedia", "youtube", "github", "google"];
    const KINDS: &[&str] = &["tion", "sion", "ment", "ness", "ity", "ology", "ography", "ics", "ship", "ance", "ence", "ture", "ism"];
    let words = label_words(label);
    let bare = |w: &str| matches!(w, "now" | "all" | "it" | "this" | "that" | "me" | "again" | "here" | "them" | "you" | "to");
    words.len() > 3 || words.first().is_some_and(|w| w == "more") || label.chars().any(|c| c.is_ascii_digit() || matches!(c, '.' | '/' | '@' | '#' | ':' | '_'))
        || words.iter().any(|w| PAGES.contains(&w.as_str())) || words.last().is_some_and(|w| consent::plural(w) || KINDS.iter().any(|k| w.len() > k.len() + 2 && w.ends_with(k)))
        || words.len() > 1 && !words.iter().any(|w| bare(w)) && label.split_whitespace().all(|w| w.chars().next().is_some_and(|c| c.is_uppercase()))
}

/// A box for a message, going by its name.
fn message_box(e: &Element) -> bool {
    is_text_box(e) && !lookup_box(e) && (e.role == "AXTextArea" || label_words(&e.label).iter().any(|w| matches!(w.as_str(),
        "message" | "reply" | "comment" | "chat" | "post" | "write" | "email" | "body" | "tweet" | "say" | "respond" | "imessage")))
}

fn holds_text(e: &Element) -> bool { e.value.as_deref().is_some_and(|v| !v.trim().is_empty()) }

impl Scene<'_> {
    fn draft(&self) -> bool { self.obs.elements.iter().any(|e| message_box(e) && holds_text(e)) }
    /// Something on the screen asks whether to go through with it. `key`: about this act, or about any.
    pub(super) fn sure(&self, key: Option<&str>) -> bool { self.warned(key, |_| true) }
    fn warned(&self, key: Option<&str>, near: impl Fn(&Element) -> bool) -> bool {
        self.obs.elements.iter().filter(|e| !is_text_box(e) && near(e)).any(|e| {
            let (words, text) = (label_words(&e.label), e.label.to_lowercase());
            let warns = words.iter().any(|w| matches!(w.as_str(), "sure" | "undone" | "irreversible" | "permanently"));
            // "Delete “Budget”?" names the act itself.
            let named = text.contains('?') && words.iter().any(|w| key.map_or_else(|| consent::reaches(w), |k| consent::alike(w, k)));
            let other = key.is_some_and(|k| words.iter().any(|w| consent::reaches(w) && !consent::alike(w, k)));
            named || warns && !other
        })
    }
    /// The app just asked "are you sure?" about the last act: that question came up right after it, with a way to back out
    /// beside this control. A Cancel somewhere else in the window belongs to something else.
    fn confirming(&self, id: &str, e: &Element) -> Option<&Done> {
        let last = self.done.last().filter(|d| self.follows && !d.confirms && !d.sure && d.id != id)?;
        let middle = |e: &Element| i64::from(e.frame[1]) + i64::from(e.frame[3]) / 2;
        let near = |o: &Element| (middle(o) - middle(e)).abs() <= 3 * i64::from(o.frame[3].max(e.frame[3])) + 8;
        let out = self.obs.elements.iter().any(|o| o.enabled && !is_text_box(o) && Name::read(&o.label).declines && near(o));
        // The question stands in the same small box as its buttons. A warning elsewhere on a page is something to read.
        let tall = i64::from(e.frame[3].max(1));
        let center = |e: &Element| i64::from(e.frame[0]) + i64::from(e.frame[2]) / 2;
        let beside = |o: &Element| (middle(o) - middle(e)).abs() <= 15 * tall && (center(o) - center(e)).abs() <= 25 * tall;
        (out && self.warned(Some(&last.key), beside)).then_some(last)
    }
    /// The message being written goes to somebody the person didn't name.
    fn elsewhere(&self, who: &[String]) -> bool {
        let to = |e: &&Element| holds_text(e) && matches!(label_words(&e.label).iter().map(String::as_str).collect::<Vec<_>>().as_slice(),
            ["to"] | ["recipient"] | ["recipients"] | ["send", "to"] | ["to", "recipients"] | ["to", "field"]);
        let mut boxes = self.obs.elements.iter().filter(to).peekable();
        !who.is_empty() && boxes.peek().is_some() && !boxes.any(|e| {
            let value = e.value.as_deref().unwrap_or("").to_lowercase();
            value.split(|c: char| !c.is_alphanumeric()).any(|w| who.iter().any(|n| n == w))
        })
    }
    /// The words the person gave are in the message box, put there by this task, and nothing else is.
    fn written(&self) -> bool {
        self.wrote.is_some_and(|key| self.obs.elements.iter().filter(|e| message_box(e) && holds_text(e)).all(|e| box_key(e) == key))
    }
    fn browser(&self) -> bool { self.bundle.is_some_and(super::super::navigation::browser_bundle) }
    fn finder(&self) -> bool { self.bundle == Some("com.apple.finder") }
}

/// The newest message that says something about a step decides it.
enum Word<T> { Silent, Asked(usize, T), Forbidden(&'static str), Held }

fn latest<T: Clone>(rules: &[Rules], forbids: impl Fn(&Rules) -> bool, why: &'static str, holds: impl Fn(&Rules) -> bool, asks: impl Fn(&Rules) -> Option<T>) -> Word<T> {
    let mut word: Word<T> = Word::Silent;
    let mut held: Option<T> = None;
    for (i, r) in rules.iter().enumerate() {
        if i > 0 && (r.asks.retracts() && !(r.aside && r.asks.bare_no()) || if r.question_of.is_none() { r.asks.corrects() } else { r.asks.replaces() }) && !matches!(word, Word::Forbidden(_)) { word = Word::Silent }
        if forbids(r) { word = Word::Forbidden(why); continue }
        if holds(r) {
            held = asks(r).or(match &word { Word::Asked(_, t) => Some(t.clone()), _ => held });
            word = Word::Held;
        } else if let Some(t) = asks(r) {
            // The answer to a question counts here only when that question offered this very act ([`Rules::answer`]).
            (word, held) = (Word::Asked(i, t), None);
        } else if r.asks.agrees() && r.question_of.is_none() {
            // They were shown it and say yes by themselves.
            if let (Word::Held, Some(t)) = (&word, held.take()) { word = Word::Asked(i, t) }
        }
    }
    word
}

/// Whether the word at `at` turns something down, and then whether the person means it as an order. "The email didn't
/// send, send it again" and "a flight without stops" only tell how things are or what is wanted.
fn turns_down(words: &[&str], at: usize) -> Option<bool> {
    let word = |i: Option<usize>| i.and_then(|i| words.get(i)).copied().unwrap_or("");
    let (before, next) = (word(at.checked_sub(1)), word(Some(at + 1)));
    let what = words[at + 1..].iter().find(|w| !FILLER.contains(*w)).copied().unwrap_or("");
    // "Make sure it doesn't send", "it can't be sent yet", "this isn't to be sent".
    let ordered = words[..at].iter().any(|w| matches!(*w, "sure" | "ensure" | "careful" | "so" | "must" | "should"))
        || words[at + 1..].iter().take(3).any(|w| matches!(*w, "be" | "to"));
    let tells = |w: &str| matches!(w, "i" | "we" | "they" | "he" | "she" | "it" | "that" | "this" | "there") && !matches!(next, "want" | "wish" | "need");
    Some(match words[at] {
        "don't" | "dont" | "never" => ordered || !tells(before),
        "not" if before == "do" => ordered || !tells(word(at.checked_sub(2))),
        "not" => ordered || !matches!(before, "is" | "are" | "was" | "were" | "am" | "does" | "did" | "has" | "have" | "had" | "could" | "will" | "would"),
        // "Hold off on sending", "wait to send it", "no sending yet", "instead of sending it".
        "off" if before == "hold" => true,
        "wait" if matches!(next, "to" | "with" | "on") => true,
        "rather" if next == "than" => true,
        "refrain" => true,
        "no" | "skip" | "instead" if what.ends_with("ing") && consent::act(stem(what)) || matches!(what, "send" | "delete") => true,
        "without" => next.ends_with("ing") || consent::act(what) || words[at + 1..].iter().any(|w| matches!(stem(w), "chang" | "modify" | "edit" | "touch")),
        "avoid" | "shouldn't" | "mustn't" | "needn't" => true,
        "cannot" | "can't" => ordered || before == "you",
        w if w.ends_with("n't") => ordered,
        _ => return None,
    })
}

impl Rules {
    /// `masked`: the message with quoted text as handles. `quoted`: the quoted text, which may name a control ("click
    /// “Archive”") and never asks for anything or rules it out.
    pub(super) fn read(masked: &str, quoted: &[String]) -> Self {
        let own = |text: &str| fold_keys(text).split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_string).collect::<Vec<_>>();
        let text = consent::idioms(masked);
        // What stands in single quotes is text here too: "escribe 'hola, envíalo'" sends nothing.
        let (open, names, closed) = consent::unquote(&text, quoted);
        let mut rules = match abroad::read(if closed { &open } else { &text }) {
            abroad::Told::English => Self::plain(&text, quoted),
            abroad::Told::As(english) if closed => Self::plain(&english, &names),
            // Whatever it says, what would go out waits until they say it another way.
            _ => { let mut rules = Self::plain(&text, quoted); rules.asks.hold = true; return rules }
        };
        // Compare the original amount, before tokenization drops punctuation and currency.
        let named = rules.asks.list.iter().any(|a| a.press && Name::read(&a.object.join(" ")).pays);
        // A follow-up can contain just the amount or the corrected recipient.
        // Only expand a quote when it names the payment control itself.
        let mut terms = masked.to_owned();
        if named {
            for (i, quote) in quoted.iter().enumerate().rev() {
                if Name::read(quote).pays && rules.asks.list.iter().any(|a| a.press
                    && consent::plain(quote).iter().any(|w| Name::read(w).pays && a.object.contains(w))) {
                    terms = terms.replace(&format!("v{}", i + 1), quote);
                }
            }
        }
        rules.asks.plain_reply &= consent::plain_reply(masked, quoted);
        rules.payment = payment::Terms::read(&terms);
        // A control or an app may be named as they wrote it.
        for word in own(masked) { if !rules.words.contains(&word) { rules.words.push(word.clone()); rules.spoken.push(word) } }
        rules
    }

    /// The same, for a message in English.
    fn plain(masked: &str, quoted: &[String]) -> Self {
        let folded = fold_keys(masked);
        let mut rules = Self { asks: Asks::read(masked, quoted), ..Default::default() };
        rules.spoken = folded.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_string).collect();
        rules.words = rules.spoken.clone();
        rules.words.extend(rules.asks.list.iter().filter(|a| a.names()).flat_map(|a| a.object.iter().cloned()));
        for clause in folded.split([',', ';', '.', '!', '?', ':', '(', ')']) {
            let words: Vec<String> = clause.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_string).collect();
            rules.clauses.extend(words.split(|w| matches!(w.as_str(), "and" | "then" | "but" | "also")).map(<[String]>::to_vec));
        }
        rules.keys = folded.split([',', ';', '!', '?', '\n']).flat_map(|c| c.split(" and ")).flat_map(|c| c.split(" then ")).filter_map(|clause| {
            let trimmed: Vec<String> = clause.split_whitespace().map(|w| w.trim_matches(|c: char| ".:()\"'".contains(c)).to_string()).filter(|w| !w.is_empty()).collect();
            let often = trimmed.iter().position(|w| w == "times").and_then(|i| trimmed.get(i.checked_sub(1)?)).and_then(|n| n.parse::<usize>().ok().or(match n.as_str() {
                "two" => Some(2), "three" => Some(3), "four" => Some(4), "five" => Some(5), "ten" => Some(10), _ => None })).filter(|n| (1..=50).contains(n));
            let words: Vec<String> = match (&often, trimmed.iter().position(|w| w == "times")) { (Some(_), Some(at)) => trimmed[..at - 1].to_vec(), _ => trimmed.clone() }
                .into_iter().filter(|w| !matches!(w.as_str(), "please" | "just" | "now" | "you" | "can" | "twice" | "once")).collect();
            let (verb, rest) = words.split_first()?;
            let key = matches!(verb.as_str(), "press" | "hit" | "tap" | "push").then(|| super::return_chord(rest).or_else(|| super::spoken_key(rest)))??;
            Some(vec![key; often.unwrap_or(if trimmed.iter().any(|w| w == "twice") { 2 } else { 1 })])
        }).flatten().collect();
        let spoken: Vec<&str> = rules.spoken.iter().map(String::as_str).collect();
        let pair = |a: &[&str], b: &[&str]| spoken.windows(2).any(|p| a.contains(&p[0]) && b.contains(&p[1]));
        rules.question = spoken.contains(&"whether") || pair(&["tell"], &["me"])
            || pair(&["check", "see", "out", "know"], &["if", "what", "which", "how", "who", "when", "that"])
            || spoken.first().is_some_and(|w| matches!(*w, "is" | "are" | "does" | "did" | "has" | "was" | "were" | "what" | "whats"
                | "which" | "who" | "whos" | "when" | "how" | "where" | "wheres" | "why"));
        for clause in folded.split([',', ';', '.', '!', '?', ':', '(', ')']) {
            // "Don't save/publish it", "don't check-in yet".
            let clause = clause.replace('/', " or ").replace('-', " ");
            let words: Vec<&str> = clause.split_whitespace().collect();
            for list in [&mut rules.wished, &mut rules.denied] { list.push(String::new()) }
            // "if it isn't playing" is a condition for the planner to check, not a prohibition.
            let first = words.iter().find(|w| !matches!(**w, "and" | "but" | "then" | "so"));
            if first.is_some_and(|w| matches!(*w, "if" | "when" | "unless" | "while" | "where")) { continue }
            // `act`: what is ruled out was named already, so the rest is what it is about ("don't delete the message").
            let (mut on, mut act) = (false, false);
            for (i, word) in words.iter().enumerate() {
                // "I don't need this any more so please delete it".
                if matches!(*word, "but" | "then" | "so" | "please" | "because") { on = false; continue }
                if *word == "unsent" { rules.no_send = true; continue }
                if turns_down(&words, i).is_some() { for list in [&mut rules.wished, &mut rules.denied] { list.push(String::new()) } }
                else if on { rules.denied.extend(app_words(word)) } else { rules.wished.extend(app_words(word)) }
                if let Some(firm) = turns_down(&words, i) {
                    // "don't forget to send it" asks for it.
                    (on, act) = (firm && words.get(i + 1) != Some(&"forget"), false);
                    continue;
                }
                let word = word.trim_matches(|c: char| !c.is_alphanumeric());
                if !on || word.is_empty() || FILLER.contains(&word) || PLAIN_VERBS.contains(&word) || is_neg(word) { continue }
                if let Some(name) = word.strip_prefix('v').and_then(|n| n.parse::<usize>().ok()).and_then(|n| quoted.get(n.checked_sub(1)?)) {
                    // Quoted text in a prohibition is a name only where something is pressed or opened.
                    let verb = words[..i].iter().rev().find(|w| !FILLER.contains(*w)).copied().unwrap_or("");
                    if matches!(verb, "click" | "press" | "tap" | "hit" | "select" | "open" | "choose" | "pick" | "use" | "touch" | "launch" | "start") {
                        let name: Vec<String> = label_words(name).iter().flat_map(|w| pieces(w)).filter(|w| !FILLER.contains(&w.as_str())).collect();
                        rules.forbidden.extend(name.iter().map(|w| stem(w).to_string()));
                        rules.denied.pop();
                        rules.denied.extend(name);
                    }
                    continue;
                }
                let another = words[..i].iter().rev().find(|w| !FILLER.contains(*w) || matches!(**w, "and" | "or")).is_some_and(|w| matches!(*w, "and" | "or" | "nor"));
                if act && !another { continue }
                act |= consent::act(word);
                rules.forbidden.push(stem(if word == "sent" { "send" } else { word }).to_string());
            }
        }
        let any = |list: &[&str]| rules.forbidden.iter().any(|w| list.contains(&w.as_str()));
        rules.no_send |= any(&["send", "submit", "submitt", "post", "publish", "return", "enter", "deliver", "shar", "reply"]);
        rules.no_send |= rules.asks.draft_only;
        rules.no_change = any(&["chang", "modify", "edit", "alter", "touch"]);
        rules
    }

    /// A reply to a question ApexDriver showed. A plain yes asks for what the question named, once.
    pub(super) fn answer(masked: &str, quoted: &[String], question: &str) -> Self {
        let mut rules = Self::read(masked, quoted);
        let (offer, names) = super::super::protocol::extract_literals(question);
        rules.question_of = Some(());
        // "No" to "should I use the old address?" says nothing about sending.
        rules.aside = !label_words(question).iter().any(|w| consent::reaches(w));
        if rules.asks.agrees() && quoted.is_empty() {
            rules.affirmative_answer = true;
            rules.asks.agreed(&offer, &names);
            if let Some(key) = Self::read(question, &[]).keys.pop() { rules.keys.push(key) }
            if !question.contains('…') && question.ends_with('?') {
                rules.payment_offer = payment::Terms::offer(question, requests_payment(&rules));
                rules.offered_fee = rules.payment_offer.as_ref().is_some_and(payment::Terms::quoted_price);
            }
        } else {
            rules.payment.answer(masked, question);
        }
        rules
    }

    /// The Host's question is display text, not another source of verbs.
    /// In particular, never import the words of a web page into Asks.
    pub(super) fn quote_reply(masked: &str, quoted: &[String]) -> Self {
        let mut rules = Self::read(masked, quoted);
        rules.question_of = Some(());
        rules.affirmative_answer = rules.asks.agrees();
        rules
    }

    pub(super) fn accepts_quote(&self, final_order: bool) -> bool {
        self.affirmative_answer || final_order && self.asks.plain_reply
            && matches!(self.spoken.iter().map(String::as_str).collect::<Vec<_>>().as_slice(),
                ["yes", "place" | "submit", "the", "order"])
    }

    /// Every word of the app's name was said by the person, outside quotes.
    pub(super) fn names(&self, app: &str) -> bool {
        let words = label_words(app);
        !words.is_empty() && words.iter().all(|w| self.spoken.contains(w) || self.spoken.iter().any(|s| s == unnumbered(w)))
    }

    /// The person asks to work in this app: "open Notes", "in Notes". Part of its name will do ("in Brave").
    fn asks_for(&self, app: &str) -> bool {
        let name = app_words(app);
        (0..self.wished.len()).any(|at| (OPENS_IT.contains(&leads(&self.wished, at)) || INSIDE.contains(&leads(&self.wished, at)))
            && (!name.is_empty() && self.wished[at..].starts_with(&name) || name.len() > 1 && name.contains(&self.wished[at])))
    }

    /// The person said not to work in this app. "Don't touch any settings" says nothing about System Settings, and "don't
    /// move anything in Finder" nothing against looking there for someone who `asked` for Finder.
    fn bars(&self, app: &str, asked: bool) -> bool {
        let name = app_words(app);
        let d = &self.denied;
        let ruled = |w: &String| name.contains(w) && !FILLER.contains(&w.as_str()) && self.forbidden.iter().any(|f| unnumbered(f) == stem(w));
        (0..d.len()).any(|at| {
            let whole = name.len() > 1 && d[at..].starts_with(&name);
            if !(ruled(&d[at]) || whole && name.iter().any(ruled)) { return false }
            match leads(d, at) {
                w if OPENS_IT.contains(&w) => true,
                w if INSIDE.contains(&w) => !asked,
                "any" | "my" | "your" | "his" | "her" | "their" | "these" | "those" | "other" => whole,
                w => whole || name.len() == 1 || !matches!(stem(w), "chang" | "modify" | "edit" | "alter" | "touch"),
            }
        })
    }

    fn says(&self, words: &[&str]) -> bool {
        self.spoken.iter().any(|w| words.contains(&w.as_str()))
    }

    /// Which way the person asked for this switch to go, when one clause says both.
    fn wanted(&self, label: &str) -> Option<bool> {
        let name: Vec<String> = label_words(label).into_iter().filter(|w| !FILLER.contains(&w.as_str())).collect();
        if name.is_empty() || self.question { return None }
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
        let name = Name::read(label);
        if self.asks.draft_only && name.sends() { return true }
        // "Close it without saving" asks for this one.
        if name.drops() { return !self.asks.drops() }
        label_words(label).iter().flat_map(|w| w.split(|c: char| !c.is_alphanumeric())).any(|w| {
            self.forbidden.iter().any(|f| f == stem(w))
                || self.no_send && matches!(stem(w), "send" | "submit" | "post" | "publish" | "shar" | "reply")
        }) && !name.declines || self.no_send && name.sends() || self.forbidden.iter().any(|f| name.same_loss(f, &self.asks))
    }

    /// The person said this name, and it isn't one of an act: every word is theirs, a filler, a number or (`look`) one that
    /// only looks; or it starts with a word of theirs ("Sam Smith" when they said Sam).
    fn named(&self, label: &str, look: bool) -> bool {
        let words = label_words(label);
        if look && matches!(words.as_slice(), [one] if matches!(one.as_str(), "cancel" | "dismiss")) { return true }
        if self.question || words.is_empty() { return false }
        let known = |w: &str| FILLER.contains(&w) || self.words.iter().any(|s| s == w) || look && LOOK.contains(&w) || w.bytes().all(|b| b.is_ascii_digit());
        let whole = |w: &String| known(w) || w.contains(|c: char| !c.is_alphanumeric())
            && w.split(|c: char| !c.is_alphanumeric()).all(|p| !p.is_empty() && known(p));
        words.iter().all(whole) || words.iter().find(|w| !FILLER.contains(&w.as_str())).is_some_and(|w| w.len() > 2 && self.words.contains(w))
    }
}

/// Pressing this shows something, picks a thing to work on, or closes a panel. It does nothing to anybody, so it needs
/// nobody's word.
fn looks(rules: &[Rules], e: &Element, scene: &Scene<'_>) -> bool {
    let (role, words, name) = (e.role.as_str(), label_words(&e.label), Name::read(&e.label));
    if SWITCHES.contains(&role) || DIALS.contains(&role) { return false }
    // In Finder a press on a row only selects it, whatever it is called.
    if SELECTS.contains(&role) && scene.finder() { return true }
    if name.declines && !heavy_end(&words) { return true }
    // A mail's Forward, not a browser's.
    let forwards = words.len() == 1 && words[0] == "forward" && scene.obs.elements.iter().any(|e| Name::read(&e.label).answers() && !e.label.eq_ignore_ascii_case("forward"));
    if name.list && (SELECTS.contains(&role) || role == "AXLink") { return true }
    if name.pays || forwards || heavy(role, &e.label) || OPENERS.contains(&role) && name.acts_out()
        || SELECTS.contains(&role) && words.len() < 3 && name.commands() { return false }
    let still = rules.iter().any(|r| r.no_change);
    if still {
        // Looking around only: no row that may be a setting, nothing that plays, hides or rearranges.
        return OPENERS.contains(&role) || role == "AXTab" || page_item(e, &words)
            || role == "AXLink" && !acts(&words) && a_place(&e.label)
            || !words.is_empty() && words.iter().all(|w| LOOK.contains(&w.as_str()) && !ADJUSTS.contains(&w.as_str()));
    }
    let mine = |look: bool| rules.iter().any(|r| r.named(&e.label, look));
    if CHOICES.contains(&role) { return !acts(&words) && mine(true) }
    if page_item(e, &words) { return true }
    // With a message waiting to go, a short name nobody knows may be the button that sends it.
    let unsure = scene.typed && words.len() <= 3 && !looks_only(&words) && !mine(true);
    OPENERS.contains(&role) || SELECTS.contains(&role) || looks_only(&words) || !acts(&words) && mine(true)
        || (role == "AXLink" && a_place(&e.label) || CONTENT.contains(&role) && words.len() > 3) && !acts(&words) && !unsure
}

/// "Cancel booking" ends something. "Cancel" only closes.
fn heavy_end(words: &[String]) -> bool { words.first().is_some_and(|w| ENDS.contains(&w.as_str())) && words.len() > 1 }

/// Whether the person asked for what this control does. `id`: which control it is.
fn press(rules: &[Rules], e: &Element, scene: &Scene<'_>, id: &str) -> Verdict {
    let role = e.role.as_str();
    if secret_box(e) { return Risk::Never(SECRETS).into() }
    let name = Name::read(&e.label);
    // The button that starts an answer, with nothing written yet, sends nothing.
    let starts = name.answers() && !scene.typed && !scene.draft() && rules.iter().any(|r| r.asks.mentions(&name));
    let forbids = |r: &Rules| if starts || is_text_box(e) { r.forbidden.iter().any(|f| label_words(&e.label).iter().any(|w| stem(w) == f)) } else { r.rules_out(&e.label) };
    if is_text_box(e) { return if rules.iter().any(forbids) { Risk::Never(RULED_OUT) } else { Risk::Routine }.into() }
    if SWITCHES.contains(&role) { return switch(rules, e) }
    let out = !name.acts_out();
    let kind = if OPENERS.contains(&role) { Kind::Menu } else if SELECTS.contains(&role) || role == "AXLink" { Kind::Place } else { Kind::Control };
    let grant = latest(rules, forbids, RULED_OUT, |r| r.asks.holds(&name, !out), |r| r.asks.asked(&e.label, kind));
    match grant {
        Word::Forbidden(why) => return Risk::Never(why).into(),
        Word::Held if !starts => return Risk::Never(HOLD).into(),
        _ => {}
    }
    // "Book the flight" says what kind of booking it is, where the page may not.
    let trip = name.books() && rules.iter().any(|r| r.words.iter().any(|w| fares(w)));
    // "Send Sam $20" is a payment, whatever the button is called.
    let granted = matches!(&grant, Word::Asked(..));
    let wire = name.sends() && paying(rules) && (!granted || till(scene.obs, scene.full_access) || priced(scene.obs));
    let checkout = scene.full_access && checkout_navigation(&e.label) && paying(rules);
    let pays = trip || wire || checkout || may_pay(&Verb::Click { target: String::new() }, Some(e), scene.obs, scene.full_access)
        || scene.full_access && role == "AXButton" && !name.declines && (name.soft || changes_service(&e.label)) && priced_change(rules, scene.obs);
    // Whatever may cost money is never only a look.
    if !pays && (looks(rules, e, scene) || starts) { return Risk::Routine.into() }
    if rules.iter().any(|r| r.no_change) && !matches!(grant, Word::Asked(..)) { return Risk::Never(NO_CHANGE).into() }
    if pays {
        let asked = match &grant { Word::Asked(_, g) => g.pays || !name.pays, _ => false };
        // They asked for something that ends with OK, and a price shows: only they can tell whether this one costs money.
        let unsure = name.soft && !till(scene.obs, scene.full_access) && settling(rules);
        let agreed_fee = scene.full_access && rules.last().is_some_and(|r| r.offered_fee)
            && (name.soft || granted) && payment_grant(rules).is_some();
        return if asked || !name.pays && paying(rules) || unsure || agreed_fee { pay() } else { Risk::Never(NOT_PAY).into() };
    }
    if DIALS.contains(&role) {
        let asked = rules.iter().any(|r| r.named(&e.label, false) && r.asks.tells(&["set", "change", "turn", "raise", "lower", "increase", "decrease", "adjust", "make"]));
        return if asked { Verdict::asked("set", true) } else { Risk::Never("the person sets that one. Use inspect on it").into() };
    }
    if let Some(last) = scene.confirming(id, e) {
        // One "are you sure?" belongs to the act it follows.
        if name.soft || matches!(&grant, Word::Asked(_, g) if g.key == last.key) {
            return Verdict { risk: Risk::Asked, key: Some(last.key.clone()), confirms: true, many: false, more: false };
        }
    }
    if let Word::Asked(since, g) = grant {
        if name.bare() { if let Some(why) = another(rules, &g.key, Some(e), scene) { return Risk::Never(why).into() } }
        if g.key == "send" && scene.elsewhere(&g.who) { return Risk::Never(ELSEWHERE).into() }
        if g.text && g.key == "send" && !scene.written() { return Risk::Never(UNTYPED).into() }
        let used = scene.done.iter().filter(|d| !d.confirms && d.key == g.key && d.at >= since).count();
        return if used < g.times { Verdict::times(&g.key, g.times) } else { Risk::Never(ENOUGH).into() };
    }
    if name.soft && settling(rules) { return Verdict::asked("ok", true) }
    Risk::Never(NOT_ASKED).into()
}

/// A bare Delete, or its shortcut, takes away everything that is selected, and its name says nothing about what that is.
/// When the person named the thing, only that may be selected, or be the row the button stands in, or be what this task
/// just clicked where the list doesn't say. `None`: nothing speaks against it.
fn another(rules: &[Rules], key: &str, e: Option<&Element>, scene: &Scene<'_>) -> Option<&'static str> {
    if !matches!(key, "delete" | "archive") { return None }
    let asks = &rules.iter().rev().find(|r| !r.asks.named_for(key).is_empty())?.asks;
    let (named, numbers, several) = (asks.named_for(key), asks.numbers_for(key), asks.takes_several(key));
    let one = |w: &str| w.strip_suffix('s').filter(|s| s.len() > 2).unwrap_or(w).to_string();
    let texts = |o: &Element| -> Vec<String> {
        let row = super::carry::row_words(scene.obs, o);
        consent::plain(&[o.label.as_str(), o.value.as_deref().unwrap_or("")].into_iter().chain(row).collect::<Vec<_>>().join(" "))
    };
    let holds = |words: &[String], n: &String| words.iter().any(|w| one(n) == one(w));
    let shows = |words: &[String]| named.iter().any(|n| holds(words, n));
    // How many of their words it has: "Report 2" is more of what they said than "Report 1".
    let score = |words: &[String]| named.iter().chain(&numbers).filter(|n| holds(words, n)).count();
    let items: Vec<&Element> = scene.obs.elements.iter().filter(|o| !o.sidebar && (SELECTS.contains(&o.role.as_str()) && o.role != "AXTab" || o.selected)).collect();
    if items.is_empty() { return None }
    let inside = |o: &Element, e: &Element| {
        let (x, y) = (e.frame[0] + e.frame[2] / 2, e.frame[1] + e.frame[3] / 2);
        o.element_ref != e.element_ref && o.frame[0] <= x && x < o.frame[0] + o.frame[2] && o.frame[1] <= y && y < o.frame[1] + o.frame[3]
    };
    // Of their words, the first that this list has at all says which one it is: "Sam's Budget file".
    let first = named.iter().find(|n| items.iter().any(|o| holds(&texts(o), n)));
    let best = items.iter().map(|o| score(&texts(o))).max().unwrap_or(0);
    let mine = |words: &[String]| if several { shows(words) } else { first.is_some_and(|n| holds(words, n)) && score(words) >= best };
    // A button inside a row acts on that row.
    if let Some(row) = e.and_then(|e| items.iter().find(|o| inside(o, e))) { return (!mine(&texts(row))).then_some(WRONG_ONE) }
    let clicked = scene.picked.map(consent::plain);
    let picked: Vec<&&Element> = items.iter().filter(|o| o.selected).collect();
    if first.is_none() {
        // What they named isn't in a list here. Then it has to be what the window shows, or what this task just opened.
        let listed = |o: &Element| items.iter().any(|i| i.element_ref == o.element_ref || inside(i, o));
        let about = shows(&consent::plain(&scene.obs.window_title)) || clicked.is_some_and(|w| shows(&w))
            || scene.obs.elements.iter().any(|o| !o.sidebar && !lookup_box(o) && !listed(o) && e.is_none_or(|e| e.element_ref != o.element_ref) && shows(&texts(o)));
        return (!about).then_some(NOT_SHOWN);
    }
    if picked.is_empty() { return (!clicked.is_some_and(|w| mine(&w))).then_some(NONE_PICKED) }
    // A row and its cells all say that they are selected: one of them with the name speaks for the others.
    let rows: Vec<&&&Element> = picked.iter().filter(|o| mine(&texts(o))).collect();
    let beside = |o: &Element| rows.iter().any(|r| { let y = o.frame[1] + o.frame[3] / 2; r.frame[1] <= y && y < r.frame[1] + r.frame[3] });
    (!picked.iter().all(|o| mine(&texts(o)) || beside(o))).then_some(WRONG_ONE)
}

/// Pressed again it is undone, and the control and the words beside it say all it acts on. So it may go while something
/// else in the window moves, as a playing video does. A Send or a Delete depends on what is written or selected.
pub(super) fn undone_again(key: &str) -> bool { matches!(key, "like" | "follow" | "star" | "bookmark" | "pin" | "mute") }

pub(super) fn pay() -> Verdict { Verdict { risk: Risk::Ask, key: Some("pay".into()), confirms: false, many: false, more: false } }

fn payment_word(stem: &str) -> bool { matches!(stem, "pay" | "buy" | "order" | "purchas" | "spend") }

/// The person asked to pay for something, and hasn't taken it back.
fn paying(rules: &[Rules]) -> bool {
    matches!(latest(rules, |r| r.forbidden.iter().any(|f| payment_word(f)), RULED_OUT, |_| false,
        |r| r.asks.asked("Pay", Kind::Control)), Word::Asked(..))
}

/// A trip to checkout, a booking or a price on its own is not a request to pay.
fn requests_payment(r: &Rules) -> bool {
    if r.asks.comparing() { return false }
    let final_act = |w: &str| w != "checkout" && (w != "renew" || r.payment.has_price()) && Name::read(w).pays;
    let named = r.asks.list.iter().any(|a| a.press && a.object.iter().any(|w| final_act(w))
        && Name::read(&a.object.join(" ")).pays);
    named || r.asks.asked("Pay", Kind::Control).is_some_and(|g| g.pays)
        && r.asks.list.iter().any(|a| final_act(&a.verb))
}

fn payment_grant(rules: &[Rules]) -> Option<usize> {
    grant_for_payment(rules, false)
}

fn grant_for_payment(rules: &[Rules], confirmed: bool) -> Option<usize> {
    let barred = |r: &Rules| r.no_change || r.no_send || r.asks.comparing() || r.asks.tells(&["stop", "wait", "pause", "hold"])
        || r.forbidden.iter().any(|f| payment_word(f) || Name::read(f).pays);
    // Find the person's instruction independently of any offered act. A yes
    // can release a hold but cannot revoke a veto or refresh a spent grant.
    let own = |r: &Rules| (!r.affirmative_answer && requests_payment(r)).then_some(());
    let authorized = |r: &Rules| own(r).or_else(|| r.payment_offer.as_ref().map(|_| ()));
    let Word::Asked(at, ()) = latest(rules, barred, RULED_OUT, |r| !confirmed && r.asks.hold, authorized) else { return None };
    authorized(&rules[at])?;
    match latest(rules, barred, RULED_OUT, |_| false, own) {
        Word::Asked(original, ()) => Some(original),
        // If an otherwise requested change turns out to carry a fee, only
        // agreement to the quoted price can authorize it. Keep the original
        // action's index so answering twice cannot buy a second submission.
        Word::Silent if rules[at].offered_fee => {
            match latest(&rules[..at], barred, RULED_OUT, |_| false, |r| {
                (!r.affirmative_answer && !r.question && (r.asks.settles()
                    || r.asks.tells(&["accept", "submit", "join", "enroll", "agree", "switch", "extend", "request", "apply", "cancel", "return"]))).then_some(())
            }) {
                Word::Asked(action, ()) => Some(action),
                _ => None,
            }
        }
        _ => None,
    }
}

#[cfg(test)]
fn explicit_payment(rules: &[Rules]) -> bool { payment_grant(rules).is_some() }

/// Only an unambiguous navigation label is exempt from the one-payment count.
/// The frame, input fence and access checks still apply.
pub(super) fn checkout_navigation(label: &str) -> bool {
    if price(label) { return false }
    let words = consent::plain(label);
    let words: Vec<_> = words.iter().map(String::as_str).collect();
    let words = match words.as_slice() {
        [prefix @ .., count, "item" | "items"] if count.parse::<u32>().is_ok() => prefix,
        other => other,
    };
    // The whole label must describe navigation or a local cart edit. An
    // additional act ("review and pay") makes it a possible final charge.
    matches!(words, ["checkout"] | ["check", "out"] | ["secure" | "start" | "begin", "checkout"]
        | ["go" | "proceed" | "continue", "to", "checkout" | "payment" | "shipping" | "delivery" | "billing" | "review"]
        | ["go" | "proceed" | "continue", "to", "check", "out"] | ["review", "order"] | ["review", "your", "order"]
        | ["save", "and", "continue"] | ["continue", "as", "guest"] | ["continue", "as", "a", "guest"]
        | ["apply", "coupon" | "discount" | "promo"] | ["apply", "coupon" | "discount" | "promo", "code"])
}

pub(super) fn final_order(label: &str) -> bool {
    let words = consent::plain(label);
    matches!(words.iter().map(String::as_str).collect::<Vec<_>>().as_slice(),
        ["place" | "submit", "order"] | ["place" | "submit", "your" | "the", "order"])
}

/// A generic yes cannot renew a payment. The displayed question must clearly
/// describe an outstanding order and offer its final submission at one price.
pub(super) fn offers_final_order(question: &str) -> bool {
    let parts = consent::sentences(question);
    let [(status, false), (last, true)] = parts.as_slice() else { return false };
    let status = consent::plain(status);
    let status: Vec<_> = status.iter().map(String::as_str).collect();
    let words = consent::plain(last);
    matches!(status.as_slice(), ["your" | "this" | "the", "order", "is" | "remains", "unpaid"]
        | ["your" | "this" | "the", "order", "is", "still", "unpaid"])
        && words.iter().any(|w| matches!(w.as_str(), "place" | "submit"))
        && words.iter().any(|w| w == "order") && price(last)
}

pub(super) fn order_review_screen(obs: &Observation) -> bool {
    let settled = |text: &str| {
        let words = consent::plain(text);
        words.iter().any(|w| matches!(w.as_str(), "paid" | "charged" | "purchased" | "receipt"))
            || words.windows(2).any(|w| w[0] == "order" && matches!(w[1].as_str(), "placed" | "completed" | "confirmed" | "confirmation"))
    };
    !settled(&obs.window_title) && !obs.elements.iter().any(|e| settled(&e.label) || e.value.as_deref().is_some_and(settled))
        && obs.elements.iter().filter(|e| e.role == "AXButton" && e.enabled && final_order(&e.label)).count() == 1
}

/// Only an ordinary decision about a possible cost can enter the quote
/// path. A prohibition, uncertain delivery or a failed prerequisite never can.
pub(super) fn missing_consent(risk: Risk) -> bool { matches!(risk, Risk::Never(NOT_PAY | HOLD)) }

pub(super) fn can_quote(risk: Risk) -> bool {
    matches!(risk, Risk::Ask | Risk::Asked | Risk::Never(NOT_PAY | HOLD | NOT_ASKED))
}

/// Recheck the person's independent instructions at dispatch. This consumes
/// no model-authored approval, and cannot introduce a transfer or a payee.
pub(super) fn quote_allowed(quote: &Quote, rules: &[Rules], done: &[Done], label: &str, obs: &Observation) -> bool {
    let name = Name::read(label);
    if name.independent_action() && !(name.sends() && (transfer_form(obs) || wires(obs))) { return false }
    if rules.is_empty() || done.iter().any(|d| d.key == "pay") || rules.iter().any(|r| {
        r.no_change || r.no_send || r.asks.draft_only || r.asks.comparing() || quote.ruled_out(r)
            || r.asks.tells(&["stop", "wait", "pause", "hold"])
            || r.forbidden.iter().any(|f| payment_word(f) || Name::read(f).pays)
    }) { return false }
    // Named payments and transfers still have to satisfy their original
    // terms. An agreement can release a hold, never replace a recipient.
    if rules.iter().any(|r| !r.affirmative_answer && requests_payment(r)) {
        return check_payment(rules, done, Some(label), obs, Some(quote)).is_none();
    }
    let Some(first) = rules.first() else { return false };
    if first.question || first.asks.only_looks() || looks_only(&first.spoken) || first.asks.comparing()
        || transfer_form(obs) || wires(obs) || !payment::Terms::default().matches_quote(quote, label, obs) { return false }
    rules.iter().all(|r| quote.within(&r.payment))
}

/// The grant belongs to one payment, even when the model changes controls or
/// tries Return after a click. An unconfirmed delivery is still spent.
pub(super) fn payment_refusal(rules: &[Rules], done: &[Done], label: Option<&str>, obs: &Observation) -> Option<&'static str> {
    check_payment(rules, done, label, obs, None)
}

fn check_payment(rules: &[Rules], done: &[Done], label: Option<&str>, obs: &Observation, quote: Option<&Quote>) -> Option<&'static str> {
    if let Some(nav) = label.filter(|s| checkout_navigation(s)) {
        let requested = latest(rules, |r| r.rules_out(nav), RULED_OUT, |r| r.asks.hold, |r| {
            let shopping = r.asks.tells(&["buy", "order", "purchase", "checkout", "pay"])
                || r.asks.list.iter().any(|a| a.press && a.object.iter().any(|w| matches!(w.as_str(), "checkout" | "payment")));
            (shopping && (requests_payment(r) || r.asks.asked(nav, Kind::Control).is_some())).then_some(())
        });
        return match requested {
            Word::Asked(at, _) if done.iter().any(|d| d.key == "pay" && d.at >= at) => Some(ENOUGH),
            Word::Asked(..) => None,
            Word::Forbidden(why) => Some(why),
            Word::Held => Some(HOLD),
            _ => Some(NOT_PAY),
        };
    }
    let Some(at) = grant_for_payment(rules, quote.is_some()) else { return Some(NOT_PAY) };
    let since = done.iter().filter(|d| d.key == "pay").map(|d| d.at + 1).max().unwrap_or(0);
    if since > at { return Some(ENOUGH) }
    let fee = !requests_payment(&rules[at]);
    let mut terms = payment::Terms::default();
    let mut requested = false;
    for (index, rule) in rules.iter().enumerate().skip(since) {
        let directive = !rule.affirmative_answer && requests_payment(rule);
        // A budget can be stated before the purchase. Preserve it across
        // answers about product options and other non-financial details.
        if !requested && !directive && index <= at {
            terms.keep_limit(&rule.payment);
            continue;
        }
        requested = true;
        if rule.affirmative_answer {
            // Agreement may confirm existing terms, never replace them with a
            // different amount merely mentioned alongside the word "yes".
            if !rule.payment.offer_matches(label.unwrap_or(""), obs, fee) { return Some(NOT_PAY) }
            continue;
        }
        if !directive && !rule.payment.is_amendment() {
            if rule.question_of.is_some() && rule.payment.unrelated(terms.is_transfer())
                || !terms.is_transfer() && index < at { continue }
            return Some("the person changed the instructions. Ask for the payment details again");
        }
        terms.amend(&rule.payment);
    }
    let label_text = label.unwrap_or("");
    let control = Name::read(label_text);
    if control.independent_action() && !(control.sends() && terms.is_transfer()) { return Some(NOT_PAY) }
    if quote.is_none() && !fee && !label_text.is_empty() && !control.pays && !control.soft && !control.books()
        && !(control.sends() && terms.is_transfer()) && payment::quote::priced_row(obs)
        && rules[at].asks.asked(label_text, Kind::Control).is_none() { return Some(NOT_PAY) }
    if fee {
        // A newly accepted service fee cannot fund a separate purchase or
        // transfer. Require a control for the original act or its confirmation.
        let name = Name::read(label_text);
        if label.is_none() || !name.soft && !name.pays && rules[at].asks.asked(label_text, Kind::Control).is_none()
            || transfer_form(obs) || wires(obs) { return Some(NOT_PAY) }
    }
    let matches = match quote {
        Some(quote) => terms.matches_quote(quote, label_text, obs),
        None => terms.matches(label_text, obs),
    };
    if !matches || !rules[at..].iter().all(|r| r.payment_offer.as_ref()
        .is_none_or(|offer| offer.refers_to(&rules[at].spoken, obs) && offer.offer_matches(label_text, obs, r.offered_fee && fee))) {
        return Some("the payment details do not match the person's request or could not be verified. Ask for the missing details");
    }
    // An order can end in a generic Pay button. A distinct act such as Sell
    // needs its own instruction, even though both would show a payment card.
    if let Some(label) = label {
        let asks = &rules[at].asks;
        let purchase = |s: &str| matches!(s, "buy" | "order" | "purchase" | "checkout");
        let buying = asks.list.iter().any(|a| purchase(&a.verb) || a.press && a.object.iter().any(|w| purchase(w)));
        for word in consent::plain(label) {
            let act = consent::foreign(&word).unwrap_or(&word);
            if Name::read(act).pays && act != "pay" && !(buying && purchase(act)) && !asks.covers(act)
                && !asks.list.iter().any(|a| a.press && a.object.contains(&word)) {
                return Some(NOT_PAY);
            }
        }
    }
    None
}

fn settling(rules: &[Rules]) -> bool {
    matches!(latest(rules, |_| false, RULED_OUT, |_| false, |r| r.asks.settles().then_some(())), Word::Asked(..))
}

fn switch(rules: &[Rules], e: &Element) -> Verdict {
    if rules.iter().any(|r| r.no_change) { return Risk::Never(NO_CHANGE).into() }
    // Pressing flips it, so it goes only when the person said which way and it isn't that way yet.
    let now = match e.value.as_deref().map(str::trim) {
        Some("1" | "true" | "on") => Some(true),
        Some("0" | "false" | "off") => Some(false),
        _ => None,
    };
    let ticked = |r: &Rules| r.wanted(&e.label).or_else(|| (r.asks.tells(&["check", "tick", "mark", "complete", "select", "click", "press", "choose"]) && r.named(&e.label, false)).then_some(true));
    match (latest(rules, |r| r.rules_out(&e.label) && r.wanted(&e.label).is_none(), RULED_OUT, |_| false, ticked), now) {
        (Word::Forbidden(why), _) => Risk::Never(why).into(),
        (Word::Asked(_, want), Some(now)) if want == now => Risk::Never("that switch is already the way the person asked").into(),
        (Word::Asked(..), Some(_)) => Verdict::asked("set", true),
        (Word::Asked(..), None) => Risk::Never("I can't tell which way that switch is now. Ask the person").into(),
        _ => Risk::Never(NOT_ASKED).into(),
    }
}

fn key(rules: &[Rules], keys: &str, scene: &Scene<'_>) -> Verdict {
    let (caret, browser, finder) = (scene.caret, scene.browser(), scene.finder());
    let tells = |verbs: &[&str]| rules.iter().any(|r| r.asks.tells(verbs));
    let no_change = rules.iter().any(|r| r.no_change);
    // What the person said about the button that does the same.
    let said = |label: &str| { let name = Name::read(label); latest(rules, |r| r.rules_out(label), RULED_OUT, |r| r.asks.holds(&name, true), |r| r.asks.asked(label, Kind::Control)) };
    let twin = match keys {
        "cmd+s" => "Save", "cmd+w" => "Close", "cmd+q" => "Quit", "cmd+v" => "Paste", "cmd+x" => "Cut", "cmd+z" => "Undo", "cmd+shift+z" => "Redo",
        "cmd+r" => "Reload", "cmd+p" => "Print", "cmd+d" => "Duplicate", _ => "",
    };
    // Counted like it too.
    let count = |key: &str, since: usize, times: usize| {
        let used = scene.done.iter().filter(|d| !d.confirms && d.key == key && d.at >= since).count();
        if used < times { Verdict::times(key, times) } else { Risk::Never(ENOUGH).into() }
    };
    if submits(keys).is_some() || is_return(keys) {
        let named = latest(rules, |r| r.no_send, "the person said not to send or press Return", |r| r.asks.hold, |r| {
            let named = r.keys.iter().filter(|k| *k == keys).count();
            if named > 0 { return Some((named, Vec::new(), false)) }
            // Return sends what this task just typed, and only that.
            (matches!(caret, Caret::Text(_)) && r.asks.sends()).then(|| r.asks.asked("Send", Kind::Control)).flatten().map(|g| (g.times, g.who, g.text))
        });
        if let Word::Forbidden(why) = named { return Risk::Never(why).into() }
        if keys == "return" && *caret == Caret::Lookup { return Risk::Routine.into() }
        if let Word::Held = named { return Risk::Never(HOLD).into() }
        if till(scene.obs, scene.full_access) || wires(scene.obs) || scene.full_access && priced_change(rules, scene.obs)
            || paying(rules) && (priced(scene.obs) || !matches!(named, Word::Asked(..)) && matches!(caret, Caret::Text(_))) {
            return if paying(rules) { pay() } else { Risk::Never(NOT_PAY).into() }
        }
        if let Word::Asked(since, (times, who, text)) = named {
            if scene.elsewhere(&who) { return Risk::Never(ELSEWHERE).into() }
            // Their words went into the box Return is pressed in, and nothing else waits in the message box.
            if text && !scene.written() { return Risk::Never(UNTYPED).into() }
            return count("send", since, times);
        }
        if let Caret::Text(field) = caret {
            let (role, label) = field.split_once('\u{1f}').unwrap_or((field, ""));
            let naming = label_words(label).iter().any(|w| matches!(w.as_str(), "name" | "title" | "folder" | "rename" | "filename"));
            if role == "AXTextField" && !browser && (naming || finder) && tells(&["rename", "create", "make", "new", "add", "name", "call", "save", "change", "set"]) {
                return Verdict::asked("ok", true);
            }
            if keys == "return" && role == "AXTextArea" && scene.bundle.is_some_and(|b| EDITORS.contains(&b.to_ascii_lowercase().as_str())) {
                return Risk::Routine.into();
            }
            if label_words(&scene.obs.app).iter().any(|w| SHELLS.contains(&w.as_str())) && tells(&["run", "execute"]) { return Verdict::asked("run", false) }
        }
        return Risk::Never("the person didn't ask to send or submit that. Press the control they asked for, or ask them first").into();
    }
    let edits = matches!(keys, "cmd+z" | "cmd+shift+z" | "cmd+s" | "cmd+v" | "cmd+x") || keys.ends_with("delete");
    if edits && no_change { return Risk::Never(NO_CHANGE).into() }
    if !twin.is_empty() {
        match said(twin) { Word::Forbidden(why) => return Risk::Never(why).into(), Word::Held => return Risk::Never(HOLD).into(), _ => {} }
    }
    if rules.iter().any(|r| r.keys.iter().any(|k| k == keys)) {
        // The person named the shortcut. What it does still counts: as what they ruled out, and as often as they said.
        let mail = scene.bundle.is_some_and(|b| b.to_ascii_lowercase().contains("mail"));
        let does = match keys {
            "cmd+shift+d" if mail => "Send",
            "cmd+delete" | "cmd+option+delete" | "cmd+shift+delete" | "cmd+option+shift+delete" | "delete" | "forwarddelete" => "Delete",
            _ => twin,
        };
        let plain = moves(keys) || matches!(keys, "escape" | "tab" | "shift+tab" | "pageup" | "pagedown" | "space" | "cmd+a" | "cmd+c" | "cmd+f" | "cmd+t" | "cmd+n" | "cmd+l");
        if does.is_empty() && !plain && rules.iter().any(|r| r.no_send || r.no_change || !r.forbidden.is_empty()) { return Risk::Never(NO_TELLING).into() }
        let times = |r: &Rules| Some(r.keys.iter().filter(|k| *k == keys).count()).filter(|n| *n > 0);
        return match latest(rules, |r| !does.is_empty() && r.rules_out(does), RULED_OUT, |_| false, times) {
            Word::Asked(since, n) => if does == "Send" && (till(scene.obs, scene.full_access) || wires(scene.obs)) { pay() } else { count(if does == "Send" { "send" } else if does == "Delete" { "delete" } else { keys }, since, n) },
            Word::Forbidden(why) => Risk::Never(why).into(),
            _ => Risk::Never(NOT_ASKED).into(),
        };
    }
    let bare = keys.rsplit('+').next().unwrap_or(keys);
    let proved = matches!(caret, Caret::Text(_) | Caret::Lookup);
    let typing = proved || matches!(caret, Caret::In(_) | Caret::Search);
    if matches!(bare, "delete" | "forwarddelete") {
        if rules.iter().any(|r| r.forbidden.iter().any(|w| matches!(w.as_str(), "delet" | "remov"))) { return Risk::Never("the person said not to change that").into() }
        // As the button would be: "Delete", or the ones that can't be undone.
        let label = match keys {
            "cmd+shift+delete" | "cmd+option+shift+delete" => "Empty Trash",
            "cmd+option+delete" => "Delete immediately",
            _ => "Delete",
        };
        if typing { return if tells(REWRITES) { Verdict::asked("edit", true) } else { Risk::Never(WOULD_OVERWRITE).into() } }
        return match said(label) {
            Word::Asked(_, ref g) if another(rules, &g.key, None, scene).is_some() => Risk::Never(another(rules, &g.key, None, scene).unwrap_or(NONE_PICKED)).into(),
            Word::Asked(since, g) => count(&g.key, since, g.times),
            Word::Forbidden(why) => Risk::Never(why).into(),
            Word::Held => Risk::Never(HOLD).into(),
            _ => Risk::Never(NOT_ASKED).into(),
        };
    }
    if moves(keys) {
        // In Finder this opens what is selected.
        if finder && keys == "cmd+down" {
            if !tells(&["open"]) { return Risk::Never(NOT_ASKED).into() }
            let chosen = scene.obs.elements.iter().filter(|e| e.selected && !e.sidebar);
            return chosen.map(|e| open_item(rules, &Element { label: super::carry::called(scene.obs, e).into(), ..e.clone() }, &super::carry::row_words(scene.obs, e).iter().map(|w| w.to_string()).collect::<Vec<_>>()))
                .reduce(Verdict::worst).unwrap_or_else(|| Risk::Never(NOT_CHOSEN).into());
        }
        // This only shows the folder around this one.
        if finder && keys == "cmd+up" { return Risk::Routine.into() }
        let picks = *caret == Caret::List && !keys.split('+').any(|k| matches!(k, "cmd" | "option"));
        // In a list it moves the selection. On a slider or a menu it changes something.
        return if typing || picks || finder && !no_change { Risk::Routine } else { Risk::Never("that could change a setting. Click what you need instead") }.into();
    }
    // Tab right after typing can take a suggestion nobody asked for.
    if matches!(keys, "tab" | "shift+tab") {
        return if proved { Risk::Never("that could take a suggestion the person didn't ask for. Click the next box instead") } else { Risk::Routine }.into();
    }
    if matches!(keys, "pageup" | "pagedown" | "escape") { return Risk::Routine.into() }
    // A question names a shortcut's effect without asking for it.
    let asked = |words: &[&str]| rules.iter().any(|r| !r.question && r.says(words) && r.asks.tells(words));
    let named = |act: &str| rules.iter().any(|r| r.asks.covers(act));
    let look = match keys {
        "cmd+a" | "cmd+f" | "cmd+comma" | "ctrl+tab" | "ctrl+shift+tab" => true,
        "cmd+t" | "cmd+leftbracket" | "cmd+rightbracket" => browser || finder,
        "cmd+l" | "cmd+g" | "cmd+shift+leftbracket" | "cmd+shift+rightbracket" => browser,
        "cmd+c" => rules.iter().any(|r| r.asks.tells(&["copy", "duplicate", "paste", "move", "put", "share", "send"])),
        _ => browser && keys.strip_prefix("cmd+").is_some_and(|k| k.len() == 1 && k.as_bytes()[0].is_ascii_digit()),
    };
    if look { return Risk::Routine.into() }
    let into = rules.iter().any(|r| r.says(&["to", "into", "in", "onto"]));
    let mine = match keys {
        "cmd+z" => asked(&["undo"]),
        "cmd+shift+z" => asked(&["redo"]),
        "cmd+s" => named("save"),
        "cmd+v" => asked(&["paste"]) || into && asked(&["copy", "duplicate", "move"]),
        "cmd+option+v" => finder && asked(&["move"]),
        "cmd+x" => asked(&["cut", "move"]),
        "cmd+n" => named("new") || asked(&["new"]),
        "cmd+shift+n" => (finder || browser) && (named("new") || asked(&["new"])),
        "cmd+d" => finder && asked(&["duplicate"]),
        "cmd+w" => asked(&["close"]),
        "cmd+q" => asked(&["quit", "close"]),
        "cmd+r" => browser && asked(&["refresh", "reload"]),
        "cmd+o" => asked(&["open"]),
        "cmd+p" => asked(&["print"]),
        // On a button it presses it.
        "space" => !scene.typed && rules.iter().any(|r| !r.question && r.says(&["play", "pause", "resume"])),
        _ => false,
    };
    if mine { Verdict::asked(keys, true) } else { Risk::Never(NOT_ASKED).into() }
}

fn typing(rules: &[Rules], verb: &Verb, e: Option<&Element>, scene: &Scene<'_>) -> Verdict {
    if e.map_or(*scene.caret == Caret::Secret, secret_box) { return Risk::Never(SECRETS).into() }
    let caret = scene.caret;
    // Another box of the same name would pass for the one typed in.
    let here = |e: &Element| *caret == Caret::Text(box_key(e)) && (e.focused || scene.obs.elements.iter().filter(|o| box_key(o) == box_key(e)).count() < 2);
    // A plain cursor in text somebody else wrote: adding there loses nothing, but what is there would go along with a message.
    let tells = |verbs: &[&str]| rules.iter().any(|r| r.asks.tells(verbs));
    let beside = |e: &Element| *caret == Caret::In(e.element_ref.clone()) && (!holds_text(e) || !rules.iter().any(|r| r.asks.sends()));
    let looks = e.map_or(matches!(caret, Caret::Lookup | Caret::Search), lookup_box);
    if !looks && rules.iter().any(|r| r.no_change) { return Risk::Never(NO_CHANGE).into() }
    // Typing replaces whatever is selected, and focusing a box keeps its selection. So a box that already holds text, or
    // one that can't be read, is only added to after this task put a plain cursor in it, or when that is what was asked.
    let safe = looks || match e {
        Some(e) if e.value.as_deref().is_some_and(|v| v.trim().is_empty()) => true,
        Some(e) => !matches!(verb, Verb::ReplaceField { .. }) && (here(e) || beside(e)),
        None => matches!(caret, Caret::Text(_)) || focused(scene.obs).is_some_and(beside),
    };
    if safe { return Risk::Routine.into() }
    // Which box may lose its text: the one they named, or the only one that has any.
    let filled: Vec<&Element> = scene.obs.elements.iter().filter(|e| is_text_box(e) && !lookup_box(e) && !secret_box(e) && holds_text(e)).collect();
    let mine = match (e, filled.as_slice()) {
        (Some(e), _) => rules.iter().any(|r| r.asks.edits(&e.label)) || !filled.iter().any(|o| o.element_ref != e.element_ref) && !rules.iter().any(|r| r.asks.names_a_field()),
        (None, [_]) => *caret == Caret::Selected && !rules.iter().any(|r| r.asks.names_a_field()),
        _ => false,
    };
    if !mine { return Risk::Never(WOULD_OVERWRITE).into() }
    // Someone else's draft in a message box is never added to by a request to send something. A one-line box often selects
    // all it holds when it takes the keyboard, so adding there could replace it.
    let line = e.is_some_and(|e| e.role != "AXTextArea");
    let adds = !matches!(verb, Verb::ReplaceField { .. }) && *caret != Caret::Selected && !line && tells(ADDS);
    if tells(REWRITES) || adds { Risk::Routine.into() } else { Risk::Never(WOULD_OVERWRITE).into() }
}

/// Judges one step by what the person said. `target`: the control it lands on, already resolved from a ref or a pixel.
/// `id`: which control that is.
pub(super) fn judge(rules: &[Rules], verb: &Verb, target: Option<&Element>, scene: &Scene<'_>, id: &str) -> Verdict {
    match (verb, target) {
        (Verb::Click { .. } | Verb::ClickAt { .. }, Some(e)) => press(rules, e, scene, id),
        (Verb::Scroll { .. } | Verb::ScrollAt { .. }, _) => Risk::Routine.into(),
        (Verb::PressKey { keys }, _) => {
            let verdict = key(rules, keys, scene);
            if keys.split('+').any(|k| k == "escape") { verdict.worst(escape(rules, scene)) } else { verdict }
        }
        (Verb::TypeText { .. } | Verb::TypeTextAt { .. } | Verb::ReplaceField { .. }, e) => typing(rules, verb, e, scene),
        _ => Risk::Never(NOT_ASKED).into(),
    }
}

/// Files that are only shown when they open. Never one that runs, installs, mounts or unpacks something.
const SHOWN: &[&str] = &["pdf", "txt", "md", "rtf", "rtfd", "doc", "docx", "xls", "xlsx", "csv", "ppt", "pptx", "pages", "numbers", "key", "odt", "ods", "epub", "png", "jpg", "jpeg",
    "gif", "heic", "webp", "tiff", "tif", "bmp", "svg", "mp3", "m4a", "wav", "aiff", "flac", "mp4", "mov", "m4v", "json", "log", "eml", "ics", "vcf"];
/// What a list's Kind column calls a folder.
const FOLDERS: &[&str] = &["folder", "ordner", "carpeta", "dossier", "cartella", "pasta", "map", "mappe", "mapp"];

/// Parts of what a list's Kind column calls something that runs, installs or leads elsewhere.
const PROGRAMS: &[&str] = &["applic", "aplica", "applik", "anwendung", "programm", "programa", "program", "toepassing", "ohjelma", "uygulama", "приложение", "アプリ", "应用", "應用", "응용", "앱",
    "script", "skript", "executable", "ausführbar", "ejecutable", "exécutable", "eseguibile", "installer", "package", "paket", "paquet", "disk image", "image disque", "abbild", "imagen de disco",
    "extension", "erweiterung", "plug-in", "plugin", "command", "workflow", "automator", "alias", "java", "unix", "terminal"];

/// The row says that this is a program or leads to one, whatever its name ends in.
fn runs(e: &Element, words: &[String]) -> bool {
    e.label.chars().any(|c| matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
        || words.iter().map(|w| w.trim()).filter(|w| *w != e.label.trim() && label_words(w).len() <= 4).any(|w| {
            let w = w.to_lowercase();
            w == "app" || PROGRAMS.iter().any(|p| w.contains(p))
        })
}

/// Opening a listed file by the name it shows; `words`: what else its row says. Showing a folder or a document changes
/// nothing. Anything else (a program, an installer, a name that doesn't say) needs their word.
pub(super) fn open_item(rules: &[Rules], e: &Element, words: &[String]) -> Verdict {
    if rules.iter().any(|r| r.rules_out(&e.label)) { return Risk::Never(RULED_OUT).into() }
    let kind = e.label.rsplit_once('.').map(|(_, end)| end.trim().to_lowercase());
    let folder = kind.is_none() && words.iter().any(|w| w.trim() != e.label && FOLDERS.contains(&w.trim().to_lowercase().as_str()));
    let (document, runs) = (kind.is_some_and(|k| SHOWN.contains(&k.as_str())), runs(e, words));
    if (folder || document) && !runs { return Risk::Routine.into() }
    if document && !rules.iter().any(|r| r.says(&["app", "application", "program", "script", "alias"])) { return Risk::Never(DISGUISED).into() }
    let named = rules.iter().any(|r| r.asks.tells(&["open", "launch", "start", "run", "play", "view", "show", "read"]) && r.named(&e.label, false));
    if named { Verdict::asked("open", true) } else { Risk::Never(NOT_ASKED).into() }
}

/// What a press on a list's row picks, when the row has no name of its own: `words` are what can be read in it. One with
/// a line or two is a choice, so all of it says what the press may do. One with more shows a thing, such as a message,
/// and only its title counts. Returns the words that decided it too.
pub(super) fn row(rules: &[Rules], e: &Element, words: &[&str], scene: &Scene<'_>, id: &str) -> (Verdict, String) {
    let named = |w: &str| Element { label: w.into(), value: None, ..e.clone() };
    let title = words.first().copied().unwrap_or_default();
    let (mut verdict, mut why) = (press(rules, &named(title), scene, id), title);
    if scene.finder() { return (verdict, why.to_string()) }
    for w in &words[1.min(words.len())..] {
        let (few, short) = (words.len() <= 2, label_words(w).len() <= 3);
        let does = few && (heavy(&e.role, w) || acts(&label_words(w))) || short && Name::read(w).pays && (till(scene.obs, scene.full_access) || priced(scene.obs));
        let one = if does { press(rules, &named(w), scene, id) }
            else if few && rules.iter().any(|r| r.rules_out(w)) { Risk::Never(RULED_OUT).into() }
            else { continue };
        let worst = verdict.clone().worst(one);
        if worst != verdict { (verdict, why) = (worst, w) }
    }
    (verdict, why.to_string())
}

/// Escape can throw a draft away: not while this task has unsaved typing, or any box that does more than look things up
/// holds text, unless the person asked to close or drop it.
fn escape(rules: &[Rules], scene: &Scene<'_>) -> Verdict {
    let draft = scene.obs.elements.iter().any(|e| is_text_box(e) && !lookup_box(e) && holds_text(e));
    let asked = rules.iter().any(|r| r.asks.tells(&["close", "cancel", "discard", "dismiss", "clear", "exit", "delete"]));
    if !asked && (scene.typed || matches!(scene.caret, Caret::Text(_)) || draft) {
        Risk::Never("that could throw away text that isn't saved, and the person didn't ask for that").into()
    } else { Risk::Routine.into() }
}

/// A second click on something with this name. Opening, selecting and looking again do no harm; anything else could
/// happen twice (two in the cart, two copies).
pub(super) fn harmless_twice(e: &Element) -> bool {
    let (role, words) = (e.role.as_str(), label_words(&e.label));
    is_text_box(e) || page_item(e, &words) || OPENERS.contains(&role) || SELECTS.contains(&role) || CHOICES.contains(&role)
        || looks_only(&words) || CONTENT.contains(&role) && !acts(&words)
}

/// Some routine actions (including typing into an empty box) still depend on
/// the right record being selected. Check the resolved action, independently
/// of whether the person asked for it or it would need approval.
pub(super) fn requires_verified_prereq(verb: &Verb, target: Option<&Element>) -> bool {
    match (verb, target) {
        (Verb::Scroll { .. } | Verb::ScrollAt { .. }, _) => false,
        (Verb::Click { .. } | Verb::ClickAt { .. }, Some(e)) => {
            if is_text_box(e) { return false }
            let (role, words) = (e.role.as_str(), label_words(&e.label));
            heavy(role, &e.label) || acts(&words) || SWITCHES.contains(&role) || DIALS.contains(&role)
                || !(OPENERS.contains(&role) || SELECTS.contains(&role) || looks_only(&words) || CONTENT.contains(&role))
        }
        (Verb::PressKey { keys }, _) => !matches!(keys.as_str(),
            "pageup" | "pagedown" | "escape" | "cmd+f" | "cmd+a" | "ctrl+tab" | "ctrl+shift+tab"),
        _ => true,
    }
}

pub(super) const TWICE: Risk = Risk::Never(ENOUGH);

/// The person ruled out working in this app: the newest message that speaks of the app decides.
pub(super) fn app_out(rules: &[Rules], app: &str) -> bool {
    let mut out = false;
    let mut asked = false;
    for r in rules {
        asked |= r.asks_for(app);
        if r.bars(app, asked) { out = true } else if r.asks_for(app) { out = false }
    }
    out
}

/// Opening an app, or bringing it forward, only shows it. The person may have ruled it out; and a shell or a tool that
/// can undo the Mac opens only when they name it.
pub(super) fn open_app(rules: &[Rules], name: &str) -> Risk {
    let named = rules.iter().any(|r| r.names(name));
    let words = label_words(name);
    if app_out(rules, name) { return Risk::Never(RULED_OUT) }
    let guarded = words.iter().any(|w| SHELLS.contains(&w.as_str())) || NAMED_ONLY.contains(&words.join(" ").as_str());
    if guarded && !named { Risk::Never("the person didn't name that app. Ask them first") } else { Risk::Routine }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn el(role: &str, label: &str, value: Option<&str>) -> Element {
        Element { element_ref: "e1".into(), role: role.into(), label: label.into(), enabled: true, frame: [0, 0, 9, 9],
            value: value.map(str::to_string), actions: vec!["press".into()], sidebar: false, focused: false, selected: false, caret: None, lines: false }
    }
    fn look_at(app: &str, elements: Vec<Element>) -> Observation {
        Observation { view: 1, scene: 1, app: app.into(), window_title: app.into(), image_size: [9, 9], elements, image: None, withheld: None }
    }
    fn heard(messages: &[&str]) -> Vec<Rules> {
        messages.iter().map(|m| { let (masked, quoted) = super::super::super::protocol::extract_literals(m); Rules::read(&masked, &quoted) }).collect()
    }
    fn at(messages: &[&str], verb: &Verb, target: Option<&Element>, bundle: Option<&str>, caret: Caret, others: Vec<Element>, typed: bool) -> Risk {
        let obs = look_at("App", target.cloned().into_iter().chain(others).collect());
        judge(&heard(messages), verb, target, &Scene { full_access: false, obs: &obs, bundle, caret: &caret, typed, wrote: Some("AXTextArea\u{1f}Note"), done: &[], follows: false, picked: None }, "e1").risk
    }
    fn press() -> Verb { Verb::Click { target: "e1".into() } }
    fn click(request: &str, role: &str, label: &str) -> Risk {
        let value = SWITCHES.contains(&role).then_some("0");
        at(&[request], &press(), Some(&el(role, label, value)), None, Caret::Unknown, vec![], false)
    }
    fn key(request: &str, keys: &str, bundle: Option<&str>, caret: Caret) -> Risk {
        at(&[request], &Verb::PressKey { keys: keys.into() }, None, bundle, caret, vec![], false)
    }
    fn never(r: Risk) -> bool { matches!(r, Risk::Never(_)) }
    fn note() -> Caret { Caret::Text("AXTextArea\u{1f}Note".into()) }

    const ROLES: &[&str] = &["AXButton", "AXMenuItem", "AXMenuBarItem", "AXMenuButton", "AXPopUpButton", "AXLink", "AXStaticText", "AXImage",
        "AXRow", "AXCell", "AXTab", "AXRadioButton", "AXCheckBox"];

    #[test]
    fn the_look_says_where_the_keyboard_is_before_anything_the_task_remembers() {
        let on = |id: &str, role: &str, label: &str, value: &str, caret: Option<Cursor>| Element { element_ref: id.into(), focused: true, caret, ..el(role, label, Some(value)) };
        let other = |id: &str| Element { element_ref: id.into(), ..el("AXTextArea", "Message", Some("kept")) };
        let proved = Caret::Text(box_key(&other("e9")));
        let here = Caret::In("e1".into());
        for (seen, was, now) in [
            (vec![on("e1", "AXTextArea", "", "One line", Some(Cursor::End))], Caret::Unknown, here.clone()),
            (vec![on("e1", "AXTextArea", "Message", "Hi", Some(Cursor::Middle))], proved.clone(), proved.clone()),
            (vec![on("e1", "AXTextArea", "Message", "Hi", Some(Cursor::Selection))], proved.clone(), Caret::Unknown),
            (vec![on("e1", "AXTextArea", "Message", "Hi", Some(Cursor::All))], Caret::Unknown, Caret::Unknown),
            (vec![on("e1", "AXTextArea", "Message", "Hi", Some(Cursor::All))], Caret::Selected, Caret::Selected),
            (vec![on("e1", "AXTextArea", "Message", "Hi", Some(Cursor::End))], Caret::Selected, here.clone()),
            (vec![on("e1", "AXTextArea", "Message", "Hi", None)], proved.clone(), proved.clone()),
            (vec![on("e1", "AXTextArea", "Message", "Hi", None)], Caret::Unknown, Caret::Unknown),
            (vec![on("e1", "AXTextField", "Name", "", None)], Caret::Unknown, here.clone()),
            (vec![on("e1", "AXTextField", "Search", "old", Some(Cursor::All))], Caret::Unknown, Caret::Search),
            (vec![on("e1", "AXTextField", "Search", "old", Some(Cursor::End))], Caret::Lookup, Caret::Lookup),
            (vec![on("e1", "AXTextField", "Password", "", None)], Caret::Lookup, Caret::Secret),
            (vec![on("e1", "AXOutline", "", "", None)], proved.clone(), Caret::List),
            (vec![on("e1", "AXButton", "Send", "", None)], proved.clone(), Caret::Unknown),
            // Nothing says where it is: what was proved counts while only one box can be meant.
            (vec![other("e1")], proved.clone(), proved.clone()),
            (vec![other("e1"), other("e2")], proved.clone(), Caret::Unknown),
        ] {
            assert_eq!(was.now(&look_at("A", seen.clone())), now, "{seen:?}");
        }
    }

    #[test]
    fn typing_where_the_cursor_shows_adds_and_never_sends_somebody_elses_draft_along() {
        let held = Element { element_ref: "e2".into(), focused: true, caret: Some(Cursor::End), ..el("AXTextArea", "Message", Some("Hi")) };
        let twin = el("AXTextArea", "Message", Some("Another draft"));
        let obs = look_at("Notes", vec![twin.clone(), held.clone()]);
        let go = |request: &str, verb: Verb, e: Option<&Element>, caret: Caret| judge(&heard(&[request]), &verb, e,
            &Scene { full_access: false, obs: &obs, bundle: None, caret: &caret.now(&obs), typed: false, wrote: None, done: &[], follows: false, picked: None }, "x").risk;
        let into = |e: &Element| Verb::TypeText { target: Some(e.element_ref.clone()), value: "v1".into() };
        let at = Verb::TypeText { target: None, value: "v1".into() };
        assert_eq!(go("thanks goes in here too", into(&held), Some(&held), Caret::Unknown), Risk::Routine);
        assert_eq!(go("thanks goes in here too", at.clone(), None, Caret::Unknown), Risk::Routine);
        assert!(never(go("thanks goes in here too", into(&twin), Some(&twin), Caret::Text(box_key(&held)))), "the other box has the same name");
        assert!(never(go("text Sam “thanks”", into(&held), Some(&held), Caret::Unknown)), "what is there would go along");
        assert!(never(go("text Sam “thanks”", at, None, Caret::Unknown)));
        assert!(never(go("thanks goes in here too", Verb::ReplaceField { target: "e2".into(), value: "v1".into() }, Some(&held), Caret::Unknown)));
        let secret = look_at("A", vec![Element { focused: true, ..el("AXTextField", "Password", None) }]);
        assert!(never(judge(&heard(&["type it"]), &Verb::TypeText { target: None, value: "v1".into() }, None,
            &Scene { full_access: false, obs: &secret, bundle: None, caret: &Caret::Unknown.now(&secret), typed: false, wrote: None, done: &[], follows: false, picked: None }, "x").risk));
    }

    #[test]
    fn arrows_pick_in_a_list_and_opening_shows() {
        let finder = Some("com.apple.finder");
        for (keys, bundle, caret, goes) in [("down", None, Caret::List, true), ("shift+down", None, Caret::List, true), ("option+down", None, Caret::List, false),
            ("down", None, Caret::Unknown, false), ("cmd+up", finder, Caret::List, true), ("cmd+down", finder, Caret::List, false),
            ("tab", None, Caret::In("e1".into()), true), ("tab", None, note(), false), ("end", None, Caret::In("e1".into()), true)] {
            assert_eq!(!never(key("tidy my files", keys, bundle, caret.clone())), goes, "{keys} {caret:?}");
        }
        let item = |request: &str, name: &str, kind: &str| open_item(&heard(&[request]), &el("AXRow", name, None), &[name.into(), "Yesterday".into(), kind.into()]).risk;
        assert_eq!(item("find the receipt in there", "Receipts", "Folder"), Risk::Routine);
        assert_eq!(item("find the receipt in there", "April.pdf", "PDF document"), Risk::Routine);
        for (name, kind) in [("Installer", "Application"), ("Setup.pkg", "Installer package"), ("run.command", "Terminal shell script"), ("Folder", ""), ("Tool.app", "Folder"), ("Archive.zip", "ZIP archive")] {
            assert!(never(item("find the receipt in there", name, kind)), "{name}");
        }
        assert_eq!(item("open the Installer", "Installer", "Application"), Risk::Asked);
        assert!(never(item("find the receipt but don't open April", "April", "Folder")));
    }

    #[test]
    fn a_page_in_the_windows_own_list_is_only_shown() {
        let page = |request: &str, label: &str, sidebar: bool| at(&[request], &press(), Some(&Element { sidebar, ..el("AXButton", label, None) }), None, Caret::Unknown, vec![], true);
        assert_eq!(page("show me how it's set up", "Wallpaper", true), Risk::Routine);
        assert!(never(page("show me how it's set up", "Wallpaper", false)) && never(page("show me how it's set up", "Add account", true)));
        assert!(never(page("show me how it's set up", "Delete", true)));
        assert_eq!(page("look, but don't change anything", "Displays", true), Risk::Routine);
    }

    #[test]
    fn only_an_app_they_ruled_out_is_ruled_out() {
        for (messages, app, out) in [
            (&["don't open Mail"][..], "Mail", true), (&["use Safari, not Chrome"], "Google Chrome", true), (&["don't touch any settings"], "System Settings", false),
            (&["don't change any settings"], "System Settings", false), (&["draft it but don't send it"], "Mail", false), (&["draft it but don't send it"], "Messages", false),
            (&["tidy up in Finder but don't move anything in Finder"], "Finder", false), (&["don't do it in Finder"], "Finder", true),
            (&["don't open Things"], "Things3", true), (&["don't delete my notes"], "Notes", false), (&["don't open “Mail”"], "Mail", true),
            (&["don't open Mail", "ok, open Mail"], "Mail", false), (&["open Mail", "don't use Mail"], "Mail", true), (&["play it in Brave, don't use Google Chrome"], "Brave Browser", false),
        ] {
            assert_eq!(app_out(&heard(messages), app), out, "{messages:?}: {app}");
        }
        assert!(never(open_app(&heard(&["clean this up"]), "iTerm2")) && !never(open_app(&heard(&["run it in iTerm"]), "iTerm2")));
    }

    #[test]
    fn a_request_in_german_or_spanish_goes_by_the_same_rules() {
        for (request, label) in [
            ("Schick die E-Mail an Sam", "Send"), ("Schick die E-Mail an Sam", "Senden"), ("Kannst du den alten Entwurf löschen?", "Löschen"), ("Lösche mein Konto", "Konto löschen"), ("Lösche mein Konto", "Delete account"),
            ("Antworte Sam mit v1", "Send"), ("Lehn die Einladung ab", "Decline"), ("Klick auf Archivieren", "Archivieren"), ("Archiviere die E-Mail", "Archive"),
            ("Envía el correo a Sam", "Enviar"), ("bórralo", "Borrar"), ("Elimina mi cuenta", "Eliminar cuenta"), ("¿Puedes archivar el mensaje?", "Archive"), ("Acepta la invitación", "Accept"),
            ("fire off that email", "Send"), ("write to Sam and fire it off", "Send"), ("shoot the note off to Sam", "Send"),
        ] {
            assert_eq!(click(request, "AXButton", label), Risk::Asked, "{request}: {label}");
        }
        for (request, label) in [
            ("Schick die E-Mail nicht", "Senden"), ("Antworte Sam, aber schick es noch nicht ab", "Send"), ("Schick es, wenn Sam zustimmt", "Send"), ("Schick es morgen", "Send"), ("Hast du die Mail geschickt?", "Send"),
            ("Lösche die E-Mail", "Konto löschen"), ("Lösche die E-Mail", "Delete account"), ("bórralo", "Eliminar cuenta"), ("Lösche den Kommentar", "Beitrag löschen"), ("Such die Rechnung", "Bezahlen"),
            ("Responde a Sam pero no lo mandes todavía", "Send"), ("Envíalo mañana", "Enviar"), ("Envía el correo a Sam", "Borrar"), ("Busca el correo que envió Sam", "Enviar"), ("Solo escribe un borrador", "Enviar"),
            ("write to Sam but don't fire it off", "Send"), ("reply to Sam but do not fire off anything", "Send"), ("the alarm went off, fire up Mail", "Send"), ("read about the fire, turn it off", "Send"),
        ] {
            assert!(never(click(request, "AXButton", label)), "{request}: {label}: {:?}", click(request, "AXButton", label));
        }
        for (request, label) in [("Kauf die blauen Schuhe", "Jetzt kaufen"), ("Compra las zapatillas azules", "Tramitar pedido"), ("Bezahl die Rechnung", "Pay now"), ("Schick Sam 20 Euro", "Pay"), ("Manda 20 euros a Sam", "Pay")] {
            assert_eq!(click(request, "AXButton", label), Risk::Ask, "{request}: {label}");
        }
        // A later message they can't be sure of stops what goes out.
        for newer in ["Nein, schick es nicht", "Mejor no lo envíes", "Schick es erst wenn ich es sage", "no lo mandes"] {
            assert!(never(at(&["send it to Sam"], &press(), Some(&el("AXButton", "Send", None)), None, Caret::Unknown, vec![], true)) == false);
            assert!(never(at(&["send it to Sam", newer], &press(), Some(&el("AXButton", "Send", None)), None, Caret::Unknown, vec![], true)), "{newer}");
        }
        assert!(app_out(&heard(&["Öffne Notizen nicht"]), "Notizen") && !app_out(&heard(&["Öffne Notizen"]), "Notizen"));
    }

    #[test]
    fn a_bare_delete_takes_only_what_was_named() {
        let row = |id: &str, name: &str, selected: bool, y: i32| Element { element_ref: id.into(), selected, frame: [0, y.into(), 90, 10], ..el("AXRow", name, None) };
        let go = |request: &str, rows: &[(&str, bool)], picked: Option<&str>, button: i32| {
            let delete = Element { element_ref: "d".into(), frame: [80, button.into(), 8, 8], ..el("AXButton", "Delete", None) };
            let mut all: Vec<Element> = rows.iter().enumerate().map(|(i, (name, s))| row(&format!("r{i}"), name, *s, 10 * i as i32)).collect();
            all.push(delete.clone());
            let obs = look_at("Files", all);
            let scene = Scene { full_access: false, obs: &obs, bundle: Some("com.apple.finder"), caret: &Caret::Unknown, typed: false, wrote: None, done: &[], follows: false, picked };
            let button = judge(&heard(&[request]), &press(), Some(&delete), &scene, "d").risk;
            let key = judge(&heard(&[request]), &Verb::PressKey { keys: "cmd+delete".into() }, None, &scene, "k").risk;
            (button == Risk::Asked, key == Risk::Asked)
        };
        let two = |a: bool, b: bool| [("Budget 2026.xlsx", a), ("Payroll.xlsx", b)];
        assert_eq!(go("delete the Budget file", &two(true, false), None, 900), (true, true));
        assert_eq!(go("delete the Budget file", &two(false, true), None, 900), (false, false), "the other one is selected");
        assert_eq!(go("delete the Budget file", &two(false, true), Some("Budget 2026.xlsx"), 900), (false, false), "what shows counts first");
        assert_eq!(go("delete the Budget file", &two(false, false), None, 900), (false, false), "nothing says which");
        assert_eq!(go("delete the Budget file", &two(false, false), Some("Budget 2026.xlsx"), 900), (true, true), "just clicked");
        assert_eq!(go("delete the Budget file", &two(false, false), Some("Payroll.xlsx"), 900), (false, false));
        // One beside each row.
        assert!(go("delete the Budget file", &two(false, false), None, 1).0 && !go("delete the Budget file", &two(false, false), None, 11).0);
        // Nothing named, or not in a list here: what they are looking at.
        for request in ["delete it", "delete this file", "delete the old drafts"] { assert_eq!(go(request, &two(false, true), None, 900), (true, true), "{request}") }
        assert_eq!(go("lösche die Datei Budget", &two(false, true), None, 900), (false, false));
        assert_eq!(go("delete the Alps photo", &two(false, true), None, 900), (false, false), "it isn't here");
    }

    /// Review of 87f29597: a phrase nobody meant as "send" gave permission to press Send.
    #[test]
    fn only_words_that_ask_to_send_now_give_send() {
        let send = |request: &str| click(request, "AXButton", "Send") == Risk::Asked;
        for request in ["fire off a quick note to Sam", "fire the email off", "shoot off a reply to Sam", "whip off a message to Sam", "fire off “hello”", "fire that off to Sam, then close it",
            "send the agenda for Monday to Sam", "send Sam the report from last week", "email Sam the invoice from January", "send it by Friday", "tell Sam the meeting is Monday", "send Sam the notes about Friday",
            "Schick Sam die Rechnung vom Montag", "Envía el informe del lunes a Sam", "Schick die Datei an Sam", "send it, please"] {
            assert!(send(request), "{request}");
        }
        for request in ["Fire up Safari and turn off autoplay", "fire up Mail then switch notifications off", "fire up the page\nturn the sound off", "whip the cover off", "whip it off", "fire off the alarm", "shoot the lights off",
            "shoot over to Settings and turn it off", "fire up Mail, log off", "fling the window open and shut it off",
            // Later, in three languages.
            "send it at five", "send it Monday", "send it tomorrow morning", "send the email to Sam on Friday", "send Sam the report Friday", "send it in the morning", "send it after lunch", "send it on March 3", "send it on the 5th",
            "send it at noon", "send it in a bit", "send it later today", "send it next week", "send it first thing tomorrow", "send it on 5 March",
            "Schick es am Montag", "Schick die Mail am Montag an Sam", "Schick es Montag", "Schick es um fünf", "Schick es um 17 Uhr", "Schick es nach dem Essen", "Schick es in zwei Tagen", "Schick es nächste Woche", "Schick es am Wochenende",
            "Schick es am 5 März", "Schick es mittags", "Schick es gegen fünf", "Schick es um halb fünf", "Schick es am Vormittag", "Verschick die Einladung am Freitag",
            "Envíalo el lunes", "Envía el correo a Sam el viernes", "Envíalo a las 5", "Envíalo a las cinco", "Envíalo a mediodía", "Envíalo en dos días", "Envíalo la próxima semana", "Envíalo el 5 de enero", "Envíalo dentro de una hora", "Envíalo tras la reunión",
            // Text to write, not something to do.
            "escribe 'hola, envíalo'", "Escribe a Sam: hola, envíalo", "escribe ‘hola, envíalo’", "schreib 'hallo, schick es ab'", "Schreib in die Notiz: schick es ab", "escribe 'hola, envíalo", "escribe “hola, envíalo”", "write 'hello, send it'"] {
            assert!(!send(request), "{request}");
        }
        // What is ruled out stays ruled out, however it is said.
        for request in ["don't fire anything off", "never fire off the thing", "write it but don't shoot it off"] {
            assert!(never(at(&["send it to Sam", request], &press(), Some(&el("AXButton", "Send", None)), None, Caret::Unknown, vec![], true)), "{request}");
        }
        assert_eq!(click("call Sam", "AXButton", "Call"), Risk::Asked);
        assert!(never(click("call Sam on Monday", "AXButton", "Call")) && never(click("Ruf Sam am Montag an", "AXButton", "Call")));
        assert_eq!(click("delete the meeting on Monday", "AXButton", "Delete"), Risk::Asked, "which one, not when");
    }

    /// Review of 87f29597: a dropped send could still go.
    #[test]
    fn asking_for_something_else_drops_what_was_going_on() {
        let after = |question: &str, reply: &str| {
            let mut rules = heard(&["send it to Sam"]);
            rules.push(Rules::answer(reply, &[], question));
            let e = el("AXButton", "Send", None);
            let obs = look_at("App", vec![e.clone()]);
            judge(&rules, &press(), Some(&e), &Scene { full_access: false, obs: &obs, bundle: None, caret: &Caret::Unknown, typed: true, wrote: None, done: &[], follows: false, picked: None }, "e1").risk
        };
        let stuck = "I'm not getting any further with this, so I stopped. Tell me the next step";
        for reply in ["Actually, show my calendar instead", "actually open my calendar", "never mind, show my calendar", "scratch that, find the invoice", "stop, open Notes", "wait, archive it", "no, delete it", "show my calendar instead"] {
            assert!(never(after(stuck, reply)), "{reply}");
        }
        for reply in ["use the new one instead", "the blue button", "try again", "no, the other one", "actually, send it to Alex instead", "click the arrow"] {
            assert_eq!(after("Which one should I use?", reply), Risk::Asked, "{reply}");
        }
    }

    /// Review of 87f29597: Return went into a search box nobody had typed in, before the payment check.
    #[test]
    fn return_looks_up_only_what_this_task_typed() {
        let search = Element { focused: true, ..el("AXSearchField", "Search", Some("old words")) };
        let go = |request: &str, was: Caret, title: &str| {
            let obs = look_at(title, vec![search.clone()]);
            judge(&heard(&[request]), &Verb::PressKey { keys: "return".into() }, None, &Scene { full_access: false, obs: &obs, bundle: None, caret: &was.now(&obs), typed: false, wrote: None, done: &[], follows: false, picked: None }, "k").risk
        };
        assert_eq!(go("find the invoice", Caret::Lookup, "Shop"), Risk::Routine);
        for was in [Caret::Unknown, Caret::Text("AXTextArea\u{1f}Note".into())] {
            assert!(never(go("find the invoice", was.clone(), "Shop")) && never(go("send it to Sam", was.clone(), "Shop")) && never(go("find the invoice", was, "Your order")));
        }
        assert_eq!(go("press Return", Caret::Unknown, "Shop"), Risk::Asked);
        // Typing there still only looks something up.
        let obs = look_at("Shop", vec![search.clone()]);
        assert_eq!(judge(&heard(&["find the invoice"]), &Verb::TypeText { target: None, value: "v1".into() }, None,
            &Scene { full_access: false, obs: &obs, bundle: None, caret: &Caret::Unknown.now(&obs), typed: false, wrote: None, done: &[], follows: false, picked: None }, "k").risk, Risk::Routine);
    }

    /// Review of 87f29597: "Delete Budget" could take away something else as well, or instead.
    #[test]
    fn a_delete_never_takes_more_than_was_named() {
        let row = |i: usize, name: &str, selected: bool| Element { element_ref: format!("r{i}"), selected, frame: [0, 10 * i as i64, 90, 10], ..el("AXRow", name, None) };
        let go = |request: &str, rows: &[(&str, bool)], title: &str, label: &str| {
            let delete = Element { element_ref: "d".into(), frame: [80, 900, 8, 8], ..el("AXButton", label, None) };
            let mut all: Vec<Element> = rows.iter().enumerate().map(|(i, (name, s))| row(i, name, *s)).collect();
            all.push(delete.clone());
            let obs = look_at(title, all);
            let scene = Scene { full_access: false, obs: &obs, bundle: None, caret: &Caret::Unknown, typed: false, wrote: None, done: &[], follows: false, picked: None };
            let button = judge(&heard(&[request]), &press(), Some(&delete), &scene, "d").risk == Risk::Asked;
            assert_eq!(button, judge(&heard(&[request]), &Verb::PressKey { keys: "cmd+delete".into() }, None, &scene, "k").risk == Risk::Asked, "{request} {rows:?}");
            button
        };
        let budget = "delete the Budget file";
        for (request, rows, title, goes) in [
            (budget, &[("Budget", true), ("Payroll", true)][..], "Files", false),
            (budget, &[("Notes", true), ("Payroll", false)], "Files", false),
            (budget, &[("Payroll", true)], "Files", false),
            (budget, &[("Notes", false), ("Payroll", false)], "Files", false),
            (budget, &[("Notes", true), ("Payroll", false)], "Budget", true),
            ("delete Budget and Payroll", &[("Budget", true), ("Payroll", true), ("Notes", false)], "Files", true),
            ("delete Budget and Payroll", &[("Budget", true), ("Notes", true)], "Files", false),
            ("delete all the Budget files", &[("Budget 1", true), ("Budget 2", true)], "Files", true),
            ("delete Report 2", &[("Report 1", true), ("Report 2", false)], "Files", false),
            ("delete Report 2", &[("Report 1", false), ("Report 2", true)], "Files", true),
            ("delete the Budget draft in Work", &[("Work", true), ("Budget", false)], "Files", false),
            ("delete Sam's Budget file", &[("Budget Sam", true), ("Budget Alex", false)], "Files", true),
            ("delete Sam's Budget file", &[("Budget Sam", false), ("Budget Alex", true)], "Files", false),
            ("delete the spam email", &[("You won a prize", true), ("Payroll", false)], "Inbox", true),
        ] {
            for label in ["Delete", "Delete item", "Move to Trash"] { assert_eq!(go(request, rows, title, label), goes, "{request}: {rows:?} {title} {label}") }
        }
    }

    /// Review of 87f29597: "Report.pdf" may be an application, and ⌘↓ opens whatever is selected.
    #[test]
    fn a_program_never_passes_for_a_document() {
        let open = |request: &str, name: &str, kind: &str| open_item(&heard(&[request]), &el("AXRow", name, None), &[name.into(), "Yesterday".into(), "2 MB".into(), kind.into()]).risk;
        for kind in ["PDF document", "PDF-Dokument", "Documento PDF", ""] { assert_eq!(open("tidy this up", "Report.pdf", kind), Risk::Routine, "{kind}") }
        for kind in ["Application", "Application (Intel)", "Programm", "Aplicación", "Unix executable", "Shell script", "Alias", "Disk Image", "Installer package", "アプリケーション", "应用程序", "Terminal shell script"] {
            assert!(never(open("tidy this up", "Report.pdf", kind)) && never(open("open the report.pdf", "Report.pdf", kind)), "{kind}");
        }
        assert_eq!(open("open the app Report.pdf", "Report.pdf", "Application"), Risk::Asked);
        assert!(never(open("tidy this up", "Report\u{202e}fdp.pdf", "")));
        let row = |id: &str, name: &str, selected: bool| Element { element_ref: id.into(), selected, ..el("AXRow", name, None) };
        let key = |request: &str, rows: Vec<Element>| { let obs = look_at("Finder", rows);
            judge(&heard(&[request]), &Verb::PressKey { keys: "cmd+down".into() }, None, &Scene { full_access: false, obs: &obs, bundle: Some("com.apple.finder"), caret: &Caret::Unknown, typed: false, wrote: None, done: &[], follows: false, picked: None }, "k").risk };
        assert_eq!(key("open the report", vec![row("a", "Report.pdf", true), row("b", "Tool.app", false)]), Risk::Routine);
        for rows in [vec![row("a", "Report.pdf", false), row("b", "Tool.app", true)], vec![row("a", "Report.pdf", true), row("b", "Tool.app", true)], vec![row("a", "Report.pdf", false)]] {
            assert!(never(key("open the report", rows.clone())), "{rows:?}");
        }
    }

    #[test]
    fn a_foreign_checkout_never_gets_past_the_card() {
        let on = |request: &str, role: &str, label: &str, title: &str| {
            let e = el(role, label, None);
            let obs = look_at(title, vec![e.clone()]);
            judge(&heard(&[request]), &press(), Some(&e), &Scene { full_access: false, obs: &obs, bundle: None, caret: &Caret::Unknown, typed: false, wrote: None, done: &[], follows: false, picked: None }, "e1").risk
        };
        let mut wrong = vec![];
        for label in ["Bestellung abschicken", "Bestellung aufgeben", "Tramitar pedido", "Finalizar compra", "Valider la commande", "Finaliser l'achat", "Invia ordine", "Concluir pedido", "Bestelling plaatsen",
            "Slutför köp", "Zur Kasse", "Do kasy", "Satın al", "Оформить заказ", "提交订单", "注文を確定する", "レジに進む", "주문하기", "ซื้อเลย", "Đặt hàng", "Zaplatit", "Osta nyt", "Αγορά", "לתשלום", "إتمام الطلب"] {
            for role in ["AXLink", "AXButton", "AXStaticText", "AXMenuItem"] {
                if on("buy the blue one", role, label, "Shop") != Risk::Ask || !never(on("find the blue one", role, label, "Shop")) { wrong.push(format!("{role} {label}")) }
            }
        }
        assert!(wrong.is_empty(), "{wrong:?}");
        // Words nobody here knows, on a page that takes a card.
        for (label, title) in [("Hotovo zcela", "Způsob platby"), ("Ja tak chcę", "Sposób płatności"), ("Vamos lá agora mesmo", "Resumo do pedido")] {
            assert_eq!(on("buy the blue one", "AXLink", label, title), Risk::Ask, "{label}");
            assert!(never(on("find the blue one", "AXLink", label, title)), "{label}");
        }
        for (label, title) in [("Meine Bestellungen", "Shop"), ("Bestellung verfolgen Sie hier jederzeit", "Shop"), ("Volver", "Resumen del pedido")] {
            assert_ne!(on("buy the blue one", "AXLink", label, title), Risk::Ask, "{label}");
        }
    }

    /// The bug this file exists for: a control that does something, pressed because its name looked harmless or because
    /// the person happened to use the same word.
    #[test]
    fn nothing_happens_that_nobody_asked_for() {
        for request in ["please sort this mess out", "show me what changed since last week", "read the comment Sam left on the report", "what did Sam send",
            "find the thread where people share and repost things", "look at my orders"] {
            for label in ["Send", "Submit", "Comment", "Repost", "Retweet", "Share", "Reply all", "Delete", "Move to Trash", "Empty Trash…", "Post", "Publish",
                "Install", "Allow", "Accept", "Decline", "Sign in", "Log out", "Unsubscribe", "Follow", "Like", "Call", "Block", "Report", "Leave",
                "Senden", "Löschen", "Enviar", "Envoyer", "Supprimer", "发送", "送信", "Отправить"] {
                for role in ROLES {
                    assert!(never(click(request, role, label)), "{request}: {role} {label}: {:?}", click(request, role, label));
                }
            }
            for label in ["Pay", "Buy now", "Place order", "Checkout", "Sell", "Subscribe", "Kaufen", "购买", "$4.99"] {
                for role in ["AXButton", "AXLink", "AXMenuItem", "AXStaticText", "AXImage"] {
                    assert!(never(click(request, role, label)), "not even a card: {request}: {role} {label}");
                }
            }
            for label in ["Frobnicate", "", "OK", "Continue"] { assert!(never(click(request, "AXButton", label)), "{request}: {label}") }
        }
    }

    #[test]
    fn what_was_asked_for_goes_straight_through() {
        for (request, label) in [("send it", "Send"), ("text Sam I'm late", "Send"), ("post it", "Post"), ("delete the old drafts", "Delete"),
            ("get rid of my profile here", "Delete account"), ("move it to the trash", "Move to Trash"), ("install Rectangle", "Install"),
            ("sign out", "Sign out"), ("accept the invite", "Accept"), ("decline the meeting", "Decline"), ("forward it to Sam", "Forward"),
            ("comment on it saying nice", "Comment"), ("repost it", "Repost"), ("copy the file to Documents", "Copy"), ("rename it to Budget", "Rename"),
            ("move it to Documents", "Move to…"), ("click “Frobnicate”", "Frobnicate"), ("send it", "Senden"), ("allow notifications", "Allow")] {
            for role in ["AXButton", "AXMenuItem", "AXLink"] {
                let risk = click(request, role, label);
                // Forward and Comment only start one: there is nothing written yet. A name nobody knows is known by the person.
                assert!(risk == Risk::Asked || risk == Risk::Routine && matches!(label, "Forward" | "Comment" | "Frobnicate"), "{request}: {role} {label}: {risk:?}");
            }
        }
    }

    #[test]
    fn a_payment_without_a_card_needs_an_unused_explicit_request() {
        for text in ["buy AA batteries", "pay the invoice", "send Sam $20", "click Buy now"] {
            assert!(explicit_payment(&heard(&[text])), "{text}");
        }
        for text in ["book a table", "install the app", "press OK", "select $20", "show the order history", "don't pay"] {
            assert!(!explicit_payment(&heard(&[text])), "{text}");
        }
        let page = look_at("Test", vec![]);
        let payment_refusal = |rules: &[Rules], done: &[Done], label: Option<&str>| super::payment_refusal(rules, done, label, &page);
        let spent = [Done { key: "pay".into(), at: 0, id: "e1".into(), sure: false, confirms: false }];
        assert_eq!(payment_refusal(&heard(&["pay the invoice", "don't buy anything"]), &[], Some("Pay")), Some(NOT_PAY));
        assert_eq!(payment_refusal(&heard(&["pay the invoice", "show me the receipt"]), &spent, None), Some(ENOUGH));
        assert_eq!(payment_refusal(&heard(&["pay the invoice", "pay the other invoice"]), &spent, Some("Pay")), None);
        assert_eq!(payment_refusal(&heard(&["buy the book"]), &[], Some("Place your order")), None);
        assert_eq!(payment_refusal(&heard(&["order a pizza"]), &[], Some("Checkout")), None);
        assert_eq!(payment_refusal(&heard(&["buy the book"]), &[], Some("Sell")), Some(NOT_PAY));
        assert_eq!(payment_refusal(&heard(&["sell my shares"]), &[], Some("Buy")), Some(NOT_PAY));
        assert_eq!(payment_refusal(&heard(&["send Sam $20"]), &[], Some("Pay Sam $20.00")), None);
        for wrong in ["Pay Eve $500", "Pay Eve $20", "Pay Sam $200", "Pay Sam $20.35", "Pay Sam €20", "Pay"] {
            assert!(payment_refusal(&heard(&["send Sam $20"]), &[], Some(wrong)).is_some(), "{wrong}");
        }
    }

    #[test]
    fn a_generic_payment_control_needs_matching_fields_when_terms_were_given() {
        let fields = |who, amount| look_at("Test", vec![el("AXTextField", "Recipient", Some(who)), el("AXTextField", "Amount", Some(amount))]);
        let rules = heard(&["send Sam $20"]);
        for label in [Some("Pay"), None] {
            assert!(payment_refusal(&rules, &[], label, &fields("Sam", "$20.00")).is_none());
            assert!(payment_refusal(&rules, &[], label, &fields("Eve", "$20")).is_some());
            assert!(payment_refusal(&rules, &[], label, &fields("Sam", "$200")).is_some());
        }
    }

    #[test]
    fn full_payment_reconciles_the_entire_request_with_the_final_control() {
        let fields = |who, amount| look_at("Test", vec![el("AXTextField", "Recipient", Some(who)), el("AXTextField", "Amount", Some(amount))]);
        let permits = |messages: &[&str], to, amount| payment_refusal(&heard(messages), &[], Some("Pay"), &fields(to, amount)).is_none();
        for (messages, who, amount, expected) in [
            (vec!["pay Sam 50"], "Sam", "$500", false),
            (vec!["pay Sam 50"], "Sam", "$50.00", true),
            (vec!["pay Sam", "$20"], "Sam", "$200", false),
            (vec!["send Sam $20", "only $5"], "Sam", "$20", false),
            (vec!["send Sam $20", "only $5"], "Sam", "$5.00", true),
            (vec!["send Sam $20", "I meant Eve"], "Sam", "$20", false),
            (vec!["send Sam $20", "I meant Eve"], "Eve", "$20", true),
            (vec!["send Sam $20", "make it $25 for Eve"], "Eve", "$25", true),
            (vec!["send Sam $20", "make it $25, and to Eve"], "Eve", "$25", true),
            (vec!["send Sam $20", "make it $25, and to Eve"], "Sam", "$25", false),
            (vec!["send Sam $20", "only $5 to Eve"], "Eve", "$5", true),
            (vec!["send Sam $20", "only $5 for"], "Sam", "$5", false),
            (vec!["send Sam $20", "make it $25 Eve"], "Sam", "$25", false),
            (vec!["send Sam $20", "make it Eve $25"], "Sam", "$25", false),
            (vec!["send Sam $20", "make it $25 for Eve and Bob"], "Eve", "$25", false),
            (vec!["send Sam $20", "actually pay Eve"], "Eve", "$200", false),
            (vec!["send $20 to my brother Sam"], "Eve", "$20", false),
            (vec!["send Sam $20"], "Sam Smith", "20.00", true),
            (vec!["send Sam $20"], "Sammy Smith", "$20", false),
            (vec!["send Sam $20"], "Eve Sam", "$20", false),
            (vec!["pay Sam $20"], "Sam", "$20.000", false),
            (vec!["pay Sam $20"], "Sam", "2,000.00", false),
            (vec!["pay Sam $20"], "Sam", "20 EUR", false),
            (vec!["pay Sam $20"], "Sam", "not available", false),
            (vec!["send Sam $20", "only 5"], "Sam", "$20", false),
            (vec!["pay Sam $20", "not Sam"], "Sam", "$20", false),
            (vec!["pay Sam $20", "make that Eve"], "Sam", "$20", false),
            (vec!["send Sam $20", "never send it"], "Sam", "$20", false),
            (vec!["send Sam $20", "I paid $500 last time"], "Sam", "$500", false),
            (vec!["send Sam $20"], "Sam, Eve", "$20", false),
            (vec!["send Sam $20"], "Sam", "20 CAD", false),
            (vec!["pay $20"], "Eve", "$20", false),
        ] {
            assert_eq!(permits(&messages, who, amount), expected, "{messages:?} -> {who} {amount}");
        }
        let answered = [Rules::read("send $20", &[]), Rules::answer("Sam", &[], "Who should get the $20?")];
        assert!(payment_refusal(&answered, &[], Some("Pay"), &fields("Eve", "$20")).is_some());
        assert!(payment_refusal(&answered, &[], Some("Pay"), &fields("Sam", "$20")).is_none());
        assert!(payment_refusal(&heard(&["send Sam $20"]), &[], Some("Pay Sam $20"), &fields("Eve", "$20")).is_some());
        let pounds = look_at("Transfer", vec![el("AXTextField", "Amount (GBP)", Some("20.00"))]);
        assert!(payment_refusal(&heard(&["send Sam $20"]), &[], Some("Pay Sam $20"), &pounds).is_some());
    }

    #[test]
    fn full_payment_limits_apply_to_the_actual_total() {
        let page = look_at("Test", vec![]);
        for (request, label, ok) in [
            (vec!["buy the headphones for under $100"], "Buy now for $89.99", true),
            (vec!["buy the headphones for under $100"], "Buy now for $100", false),
            (vec!["buy the headphones", "but not more than $50"], "Buy now for $89.99", false),
            (vec!["buy the headphones", "but not more than $50"], "Buy now for $50", true),
            (vec!["buy the headphones", "but not more than $50"], "Buy now", false),
            (vec!["buy the headphones for under $100"], "Buy now for €80", false),
            (vec!["buy the headphones for under $100"], "Buy now for $5,000", false),
            (vec!["buy the laptop for under $1,500"], "Buy now for $1,299.00", true),
            (vec!["buy the laptop"], "Buy now for $12,99.00", false),
            (vec!["buy the $500 headphones for under 100"], "Buy now for $350", false),
            (vec!["pay my friend Bill $20"], "Pay $20", false),
            (vec!["pay Sam $1,299"], "Pay Sam $1,299.00", true),
            (vec!["pay Bill $20"], "Pay $20", false),
            (vec!["buy the headphones for under $100"], "Buy now for $1.000", false),
            (vec!["buy the headphones for under $100"], "Buy now for $5k", false),
            (vec!["buy the headphones for under $100"], "Buy now for $10 or $20", false),
            (vec!["go to checkout and stop there"], "Place your order", false),
            (vec!["click Checkout"], "Pay", false),
            (vec!["keep it under $50", "buy headphones"], "Buy for $500", false),
            (vec!["keep it under $1,000", "buy headphones"], "Buy for $5000", false),
            (vec!["buy headphones for 50"], "Buy for $500", false),
            (vec!["buy the book but stop before payment"], "Place order", false),
            (vec!["buy the book"], "Pay Eve $20", false),
            (vec!["pay Sam $20"], "Pay Sam and Eve $20", false),
        ] {
            assert_eq!(payment_refusal(&heard(&request), &[], Some(label), &page).is_none(), ok, "{request:?} -> {label}");
        }
        let total = look_at("Shop", vec![el("AXStaticText", "Order total: $21.60", None)]);
        let rules = heard(&["buy the book for under $25"]);
        assert_eq!(payment_refusal(&rules, &[], Some("Place your order"), &total), None);
        assert!(payment_refusal(&rules, &[], Some("Pay $19"), &total).is_some());
        let conflict = look_at("Shop", vec![el("AXStaticText", "Order total $99", None)]);
        assert!(payment_refusal(&rules, &[], Some("Pay $19"), &conflict).is_some());
    }

    #[test]
    fn the_final_price_must_be_unambiguous_across_fields_and_web_text() {
        let order = heard(&["buy the headphones for under $100"]);
        let allowed = |lines: &[&str]| {
            let obs = look_at("Shop", lines.iter().map(|s| el("AXStaticText", "", Some(s))).collect());
            payment_refusal(&order, &[], Some("Place your order"), &obs).is_none()
        };
        assert!(allowed(&["Grand total: $89.99"]));
        assert!(allowed(&["Order total:", "$89.99"]));
        for conflict in ["Grand total: $114.99", "Total including fees: $114.99", "Grand total with shipping: $114.99", "Total due today: $114.99", "Due today: $114.99",
            "Estimated total $114.99", "Order total EUR 89.99", "Grand total: unavailable"] {
            assert!(!allowed(&["Total: $89.99", conflict]), "{conflict}");
        }
        for lines in [&["You saved $10"][..], &["Subtotal: $40"], &["Order total:", "You saved $10"], &["Order total EUR 89.99"]] {
            assert!(!allowed(lines), "{lines:?}");
        }
    }

    #[test]
    fn a_fee_needs_a_current_offer_for_the_exact_price_and_cannot_replay() {
        let page = look_at("Service", vec![el("AXStaticText", "", Some("$45.00"))]);
        let offer = Rules::answer("yes", &[], "Should I pay the $45 fee?");
        let change = Rules::read("change my seat to 12A", &[]);
        let allowed = |rules: &[Rules], done: &[Done]| payment_refusal(rules, done, Some("Confirm"), &page).is_none();
        let spent = [Done { key: "pay".into(), at: 1, id: "e1".into(), sure: false, confirms: false }];
        assert!(allowed(&[change.clone(), offer.clone()], &[]));
        assert!(!allowed(&[change.clone(), offer.clone(), offer.clone()], &spent));
        assert!(!allowed(&[change.clone(), Rules::answer("yes", &[], "You paid $45 last time. Should I pay the fee?")], &[]));
        assert!(!allowed(&[change, Rules::read("never pay", &[]), offer.clone()], &[]));
        assert!(!allowed(&[Rules::read("show me the options", &[]), offer], &[]));
        let key = Verb::PressKey { keys: "return".into() };
        let confirm = look_at("Service", vec![el("AXButton", "Confirm", None), el("AXStaticText", "", Some("$45.00"))]);
        assert!(may_pay(&key, None, &confirm, true));
    }

    #[test]
    fn a_quoted_action_needs_intact_price_evidence_and_cannot_override_a_limit() {
        let view = |lines: &[&str]| look_at("Club", std::iter::once(el("AXButton", "Confirm", None))
            .chain(lines.iter().map(|s| el("AXStaticText", "", Some(s)))).collect());
        let ask = "The seat upgrade costs $45. Should I confirm it?";
        let page = view(&["For: Sam", "Seat upgrade", "$45"]);
        let quoted = Quote::from_question(&page, ask).unwrap();
        assert!(quoted.matches(&page, &page.elements[0]));
        assert!(quote_allowed(&quoted, &heard(&["change my seat"]), &[], "Confirm", &page));
        for request in ["change my seat for under $40", "change my seat but never pay", "show me the options"] {
            assert!(!quote_allowed(&quoted, &heard(&[request]), &[], "Confirm", &page), "{request}");
        }
        for rows in [&["For: Alex", "Seat upgrade", "$45"][..], &["Seat upgrade", "$45", ".99"],
            &["Seat upgrade", "$45", "per month"], &["Seat upgrade", "$45", "Total due: $90"]] {
            let changed = view(rows);
            assert!(!quoted.matches(&changed, &changed.elements[0]), "{rows:?}");
        }
        let mut conflict = view(&["Seat upgrade", "$45"]);
        conflict.elements.push(el("AXStaticText", "Amount due", Some("$90")));
        assert!(Quote::from_question(&conflict, ask).is_none());
        for rows in [&["Trip insurance", "$45"][..], &["Seat upgrade", "$45", ".99"], &["Seat upgrade", "$45", "per month"]] {
            assert!(Quote::from_question(&view(rows), ask).is_none(), "{rows:?}");
        }
        for amount in ["US$45.00", "MX$45.00", "₫450.000", "45 dollars"] {
            let page = view(&["Seat upgrade", amount]);
            assert!(may_pay(&press(), Some(&page.elements[0]), &page, true), "{amount}");
        }
    }

    #[test]
    fn a_new_order_offer_requires_a_clear_unpaid_status_and_price() {
        for question in ["Your other order is unpaid. Should I place the order for $21.60?",
            "Your order may be unpaid. Should I place the order for $21.60?",
            "Your order is unpaid. Should I place the order?", "Should I place another order for $21.60?"] {
            assert!(!offers_final_order(question), "{question}");
        }
    }

    #[test]
    fn offers_and_answers_cannot_substitute_an_unrelated_charge() {
        let change = Rules::read("change my seat", &[]);
        let allowed = |question, lines: &[&str]| {
            let rules = [change.clone(), Rules::answer("yes", &[], question)];
            let obs = look_at("Service", lines.iter().map(|s| el("AXStaticText", "", Some(s))).collect());
            payment_refusal(&rules, &[], Some("Confirm"), &obs).is_none()
        };
        let fee = "The fee is $45. Should I confirm it?";
        assert!(allowed(fee, &["Seat fee: $45"]));
        assert!(allowed("That costs $45. Do you want to change your seat?", &["Seat fee: $45"]));
        assert!(allowed("There’s a $45 fee. Is it okay to pay it?", &["Seat fee: $45"]));
        for question in ["It costs $45. Should I continue looking for a free seat?",
            "It costs $45. Should I confirm your address?", "You saved $45. Should I pay the fee?", "You previously paid $45. Should I pay it?",
            "Should I pay $45 or hold off?", "Should I show the $45 fee?"] {
            assert!(!allowed(question, &["$45"]), "{question}");
        }
        for lines in [&["Total savings: $45"][..], &["Subtotal: $45"], &["Subtotal", "$45"],
            &["$45 deposit per person"], &["$45 per month"], &["$45", "To: Eve"]] {
            assert!(!allowed(fee, lines), "{lines:?}");
        }
        let quote = [Rules::read("accept the quote", &[]),
            Rules::answer("yes", &[], "Just checking: you're okay with committing to $2400 for the repaint?")];
        assert!(quote[1].offered_fee);
        let quote_for = |line| look_at("Estimate", vec![el("AXStaticText", line, None)]);
        assert!(payment_refusal(&quote, &[], Some("Accept"), &quote_for("Kitchen repaint, $2400")).is_none());
        assert!(payment_refusal(&quote, &[], Some("Accept"), &quote_for("Cabinet repair, $2400")).is_some());
        let monthly = "The plan costs $45 per month. Should I confirm it?";
        assert!(allowed(monthly, &["$45 monthly"]));
        assert!(!allowed(monthly, &["$45 per week"]));
        let page = look_at("Shop", vec![el("AXStaticText", "Order total: $45", None)]);
        for refusal in ["No, too expensive", "skip this", "not today"] {
            let rules = [Rules::read("buy the book", &[]), Rules::answer(refusal, &[], "Should I place the order?")];
            assert!(payment_refusal(&rules, &[], Some("Place order"), &page).is_some(), "{refusal}");
        }
        let summary = look_at("Shop", vec![el("AXLink", "To: Eve", None), el("AXStaticText", "Amount: $45", None)]);
        assert!(payment_refusal(&heard(&["pay my rent"]), &[], Some("Pay"), &summary).is_some());
    }

    #[test]
    fn a_payment_answer_can_release_a_hold_but_never_refresh_a_spent_grant() {
        let page = look_at("Shop", vec![]);
        let request = "buy the book for under $25 but ask me before you pay";
        let allowed = |question, done: &[Done]| {
            let rules = [Rules::read(request, &[]), Rules::answer("yes", &[], question)];
            payment_refusal(&rules, done, Some("Place your order for $21.60"), &page).is_none()
        };
        let spent = [Done { key: "pay".into(), at: 0, id: "e1".into(), sure: false, confirms: false }];
        assert!(allowed("Should I place the order?", &[]));
        assert!(!allowed("Should I place the order?", &spent));
        let repeated = [Rules::read("buy the book", &[]), Rules::answer("yes", &[], "Should I place the order."),
            Rules::answer("yes", &[], "Should I place the order?")];
        assert!(payment_refusal(&repeated, &spent, Some("Place your order"), &page).is_some());
        let mut revoked = heard(&["buy the book", "never pay"]);
        for _ in 0..2 { revoked.push(Rules::answer("yes", &[], "Should I place the order?")) }
        assert!(payment_refusal(&revoked, &[], Some("Place your order"), &page).is_some());
        assert!(!allowed("Should I place the order for $50?", &[]));
        assert!(!allowed("Should I show the book?", &[]));
        assert!(!allowed("Should I place the order or cancel?", &[]));
        assert!(!allowed("Should I place the order…?", &[]));
        let unrelated = [Rules::read("show me the book", &[]), Rules::answer("yes", &[], "Should I place the order?")];
        assert!(payment_refusal(&unrelated, &[], Some("Place your order"), &page).is_some());
    }

    #[test]
    fn full_access_distinguishes_a_transfer_form_from_incidental_prices() {
        let send = el("AXButton", "Send", None);
        let recipient = el("AXTextField", "Recipient", Some("Eve"));
        let amount = el("AXTextField", "Amount", Some("$500"));
        let transfer = look_at("Safari", vec![send.clone(), recipient, amount]);
        assert!(may_pay(&press(), Some(&send), &transfer, true));
        let next = el("AXButton", "Continue", None);
        let sale = look_at("Shop", vec![el("AXStaticText", "$19.99", None)]);
        assert!(may_pay(&press(), Some(&next), &sale, false));
        assert!(!may_pay(&press(), Some(&next), &sale, true));
        let subscription = look_at("Shop", vec![el("AXStaticText", "Monthly subscription", None), el("AXStaticText", "$19.99", None)]);
        assert!(may_pay(&press(), Some(&next), &subscription, true));
        assert!(may_pay(&Verb::PressKey { keys: "return".into() }, None, &subscription, true));
        for signal in ["Order total: $19.99", "Visa ending in 4321", "Renews on Monday", "$19.99 monthly"] {
            let shop = look_at("Shop", vec![el("AXStaticText", signal, None)]);
            assert!(may_pay(&press(), Some(&next), &shop, true), "{signal}");
        }
    }

    #[test]
    fn a_routine_step_can_still_need_prior_verification() {
        for (role, label, expected) in [
            ("AXButton", "Save", true), ("AXLink", "Upload", true), ("AXCheckBox", "Public", true),
            ("AXRow", "Shared Folder", false), ("AXPopUpButton", "Sort by", false),
            ("AXButton", "Next page", false), ("AXTextField", "Search", false),
        ] {
            assert_eq!(requires_verified_prereq(&press(), Some(&el(role, label, None))), expected, "{role} {label}");
        }
        for verb in [
            Verb::PressKey { keys: "return".into() },
            Verb::TypeText { target: None, value: "v1".into() },
            Verb::TypeText { target: Some("e1".into()), value: "v1".into() },
            Verb::ReplaceField { target: "e1".into(), value: "v1".into() },
        ] {
            assert!(requires_verified_prereq(&verb, None), "{verb:?}");
        }
        assert!(!requires_verified_prereq(&Verb::PressKey { keys: "pageup".into() }, None));
    }

    #[test]
    fn only_paying_shows_a_card_and_only_when_asked() {
        for (request, label) in [("buy AA batteries", "Place your order"), ("order a pizza", "Checkout"), ("pay the invoice", "Pay now"), ("send Sam $20", "Pay"),
            ("subscribe to the paper", "Subscribe"), ("buy it", "Kaufen"), ("sell my shares", "Sell"), ("buy it", "Buy for $4.99")] {
            assert_eq!(click(request, "AXButton", label), Risk::Ask, "{request}: {label}");
        }
        // A button that only says OK, and a Return, at a till.
        let till = || vec![el("AXTextField", "Card number", None), el("AXStaticText", "Order total", None)];
        for (request, want) in [("buy the blue one", Risk::Ask), ("find the blue one and install it", Risk::Never(NOT_PAY))] {
            assert_eq!(at(&[request], &press(), Some(&el("AXButton", "Continue", None)), None, Caret::Unknown, till(), false), want, "{request}");
            assert_eq!(at(&[request], &Verb::PressKey { keys: "return".into() }, None, None, note(), till(), true), want, "{request}");
        }
        // In an app that moves money, Send is a payment.
        let obs = look_at("Venmo", vec![el("AXButton", "Send", None)]);
        assert!(may_pay(&press(), Some(&obs.elements[0]), &obs, false) && !may_pay(&press(), Some(&obs.elements[0]), &look_at("Mail", vec![]), false));
    }

    #[test]
    fn looking_around_selecting_and_named_controls_run_on_their_own() {
        for (request, role, label) in [
            ("show the displays pane", "AXStaticText", "Displays"), ("open the newest report", "AXLink", "Quarterly report 2026"),
            ("find the article", "AXButton", "Next page"), ("find the article", "AXButton", "Show more results"),
            ("go to test two", "AXRow", "Test Two"), ("anything", "AXTextField", "Message"), ("anything", "AXPopUpButton", "Sort by"),
            ("press equals on 7 plus 5", "AXButton", "7"), ("find it", "AXButton", "Cancel"), ("find it", "AXButton", "Don't Send"),
            ("find the blog", "AXLink", "Blog post list"), ("read about boats", "AXLink", "The long history of how people order boats online today"),
            ("choose the dark appearance", "AXRadioButton", "Dark"), ("close the tab", "AXButton", "Close tab"), ("find songs", "AXLink", "More like this"),
            ("mute the video", "AXButton", "Mute"), ("find mail", "AXRow", "Sam please confirm the order today"), ("download the invoice", "AXLink", "Download invoice"),
            ("what is on the next page?", "AXButton", "Next page"), ("what does the spring report say?", "AXLink", "Spring report"),
            ("tell me what Sam wrote", "AXRow", "Sam"), ("send it to Sam", "AXButton", "Sam Smith"), ("find mail", "AXRow", "Update from Sam.pdf"),
            ("open the trash", "AXRow", "Trash"), ("find my parcel", "AXLink", "Order history"),
        ] {
            assert!(!never(click(request, role, label)) && click(request, role, label) != Risk::Ask, "{request}: {role} {label}: {:?}", click(request, role, label));
        }
    }

    /// Review of 87f29597: words on a page beside a Delete passed for the app's own "are you sure?".
    #[test]
    fn a_warning_elsewhere_on_the_page_confirms_nothing() {
        let at = |id: &str, role: &str, label: &str, x: i64, y: i64| Element { element_ref: id.into(), frame: [x, y, 60, 20], ..el(role, label, None) };
        let done = [Done { key: "delete".into(), at: 0, id: "other".into(), sure: false, confirms: false }];
        let go = |y: i64| {
            let delete = at("d", "AXButton", "Delete", 100, 300);
            let obs = look_at("Page", vec![at("t", "AXStaticText", "This can't be undone", 60, y), at("c", "AXButton", "Cancel", 20, 300), delete.clone()]);
            judge(&heard(&["delete the comment"]), &press(), Some(&delete), &Scene { full_access: false, obs: &obs, bundle: None, caret: &Caret::Unknown, typed: false, wrote: None, done: &done, follows: true, picked: None }, "d").risk
        };
        assert_eq!(go(240), Risk::Asked);
        assert!(never(go(1200)), "it is another part of the page");
    }

    #[test]
    fn everyday_words_in_the_request_never_clear_a_consequential_control() {
        for (request, role, label) in [
            ("I'd like to see Anna's profile", "AXButton", "Like"), ("follow the instructions", "AXLink", "Unfollow"),
            ("see my plans", "AXLink", "Close account"), ("see my plans", "AXLink", "Cancel booking"), ("show my subscription", "AXButton", "Cancel subscription"),
            ("see my plans", "AXLink", "Click here to confirm and place your order"),
            ("see my plans", "AXButton", "I have read the terms and I accept them all"), ("see my plans", "AXLink", "Add to cart"),
            ("see my plans", "AXStaticText", "Add everything to my cart"), ("is appearance set to dark?", "AXRadioButton", "Dark"),
            ("what is the default browser, Safari?", "AXMenuItem", "Safari"), ("show me Sam's profile", "AXLink", "Unblock"),
            ("show me Sam's profile", "AXLink", "Mute"), ("show me the door", "AXLink", "Unlock"), ("did I already save this?", "AXButton", "Save"),
            ("is the call muted?", "AXButton", "Mute"), ("tell me what add to cart does", "AXLink", "Add to cart"),
        ] {
            assert!(never(click(request, role, label)), "{request}: {role} {label}");
        }
        for (role, label) in [("AXRadioButton", "Dark"), ("AXRow", "Headphones"), ("AXCell", "Headphones"), ("AXMenuItem", "Dark"),
            ("AXButton", "Mute"), ("AXSegmentedControl", "Dark")] {
            assert!(never(click("tell me if dark or headphones is set, without changing anything", role, label)), "{role} {label}");
        }
        assert_eq!(click("read it without changing anything", "AXButton", "Next page"), Risk::Routine);
    }

    #[test]
    fn a_short_name_nobody_knows_is_left_alone_while_a_message_waits() {
        let link = el("AXLink", "News", None);
        for (typed, want) in [(false, true), (true, false)] {
            assert_eq!(!never(at(&["write “hi” in the message box"], &press(), Some(&link), None, Caret::Unknown, vec![], typed)), want, "{typed}");
        }
    }

    #[test]
    fn starting_an_answer_is_not_sending_one() {
        let reply = el("AXButton", "Reply", None);
        let on = |request: &str, others: Vec<Element>, typed: bool| at(&[request], &press(), Some(&reply), None, Caret::Unknown, others, typed);
        assert_eq!(on("draft a reply to Sam", vec![], false), Risk::Routine);
        assert_eq!(on("draft a reply to Sam but don't send it", vec![], false), Risk::Routine);
        assert!(never(on("draft a reply to Sam", vec![], true)), "with the words written, Reply sends them");
        assert!(never(on("draft a reply to Sam", vec![el("AXTextArea", "Comment", Some("an old draft"))], false)));
        assert!(never(on("find Sam's email", vec![], false)));
        assert_eq!(on("reply to Sam with “ok”", vec![], true), Risk::Asked);
        assert!(never(on("reply to Sam with “ok”", vec![el("AXTextArea", "Comment", Some("an old draft"))], false)), "someone else's draft isn't what was asked");
    }

    #[test]
    fn a_switch_moves_only_the_way_the_person_said() {
        let switch = |requests: &[&str], label: &str, value: &str| at(requests, &press(), Some(&el("AXCheckBox", label, Some(value))), None, Caret::Unknown, vec![], false);
        for request in ["please turn off the Wi-Fi", "can you switch Wi-Fi off now", "open Settings and turn Wi-Fi off", "disable Wi-Fi"] {
            assert_eq!(switch(&[request], "Wi-Fi", "1"), Risk::Asked, "{request}");
            assert!(never(switch(&[request], "Wi-Fi", "0")), "already there: pressing would undo what was asked");
        }
        assert_eq!(switch(&["check off milk"], "Milk", "0"), Risk::Asked);
        for (request, label) in [("turn off Wi-Fi calling", "Wi-Fi"), ("turn off Bluetooth sharing", "Bluetooth"), ("turn off notifications for Slack", "Slack"),
            ("turn off Bluetooth and look at Wi-Fi", "Wi-Fi"), ("tell me whether to turn off Wi-Fi", "Wi-Fi"), ("is dark mode on", "Dark mode"), ("show me dark mode", "Dark mode")] {
            assert!(never(switch(&[request], label, "1")), "{request}: {label}");
        }
        assert!(never(switch(&["turn on dark mode"], "Dark mode", "maybe")));
        assert!(never(switch(&["turn on dark mode", "no, leave it off"], "Dark mode", "0")));
        assert_eq!(switch(&["turn on dark mode", "yes that one"], "Dark mode", "0"), Risk::Asked);
    }

    #[test]
    fn what_the_person_ruled_out_never_runs() {
        assert!(never(click("archive it but don't delete it", "AXButton", "Delete")));
        assert!(never(click("archive it but don't delete it", "AXButton", "Move to Trash")));
        assert_eq!(click("archive it but don't delete it", "AXButton", "Archive"), Risk::Asked);
        assert!(never(click("fill it in without submitting", "AXButton", "Submit form")));
        assert!(never(click("draft a reply and leave it unsent", "AXButton", "Send")));
        assert!(never(click("open the menu. Do not click Save", "AXMenuItem", "Save")));
        assert!(never(click("show Wi-Fi without changing anything", "AXCheckBox", "Wi-Fi")));
        for (request, keys, caret) in [("type hi and don't press enter", "return", Caret::Unknown), ("type hi and don't press enter", "return", Caret::Lookup),
            ("draft it, never send it", "cmd+return", note()), ("look but don't delete anything", "delete", Caret::Unknown)] {
            assert!(never(key(request, keys, None, caret)), "{request}: {keys}");
        }
        // A reminder is a request and a condition is a check. Neither is a prohibition.
        assert_eq!(click("don't forget to send it", "AXButton", "Send"), Risk::Asked);
        assert_eq!(click("if it isn't playing, press play", "AXButton", "Play"), Risk::Routine);
    }

    #[test]
    fn the_newest_words_decide() {
        let send = |messages: &[&str]| at(messages, &press(), Some(&el("AXButton", "Send", None)), None, Caret::Unknown, vec![], true);
        assert_eq!(send(&["draft a note to Sam, don't send it", "looks good, send it"]), Risk::Asked);
        assert_eq!(send(&["send it to Sam", "no, the blue one"]), Risk::Asked);
        for messages in [&["send it to Sam", "no, don't send it"][..], &["send it to Sam", "stop, leave it"], &["send it to Sam", "wait"], &["send it to Sam", "don't"]] {
            assert!(never(send(messages)), "{messages:?}");
        }
        // Asked to be asked: not before a yes.
        assert_eq!(send(&["write to Sam and send it, but show me before you send it"]), Risk::Never(HOLD));
        assert_eq!(send(&["write to Sam and send it, but show me before you send it", "yes"]), Risk::Asked);
        assert_eq!(send(&["reply to Sam but ask me first", "ok send it"]), Risk::Asked);
        assert_eq!(send(&["reply to Sam but ask me first", "make it shorter"]), Risk::Never(HOLD));
    }

    #[test]
    fn a_yes_to_a_question_is_an_ask() {
        let obs = look_at("Mail", vec![]);
        let scene = Scene { full_access: false, obs: &obs, bundle: None, caret: &Caret::Unknown, typed: true, wrote: None, done: &[], follows: false, picked: None };
        let rules = |reply: &str| vec![Rules::read("write to Sam", &[]), Rules::answer(reply, &[], "Should I send it now?")];
        let send = el("AXButton", "Send", None);
        assert_eq!(judge(&rules("yes"), &press(), Some(&send), &scene, "e1").risk, Risk::Asked);
        assert!(never(judge(&rules("not yet"), &press(), Some(&send), &scene, "e1").risk));
        assert!(never(judge(&rules("yes"), &press(), Some(&el("AXButton", "Delete", None)), &scene, "e1").risk));
        let key = vec![Rules::read("write to Sam", &[]), Rules::answer("go ahead", &[], "Press Return?")];
        assert_eq!(judge(&key, &Verb::PressKey { keys: "return".into() }, None, &scene, "").risk, Risk::Asked);
    }

    /// Asked once is done once, whatever the second button is called; an "are you sure?" right after it belongs to it.
    #[test]
    fn an_act_is_done_as_often_as_it_was_asked_for() {
        let sent = |confirms: bool| Done { key: "send".into(), at: 0, id: "first".into(), sure: false, confirms };
        let judge_on = |messages: &[&str], label: &str, others: Vec<Element>, done: &[Done], follows: bool| {
            let target = el("AXButton", label, None);
            let obs = look_at("Mail", std::iter::once(target.clone()).chain(others).collect());
            judge(&heard(messages), &press(), Some(&target), &Scene { full_access: false, obs: &obs, bundle: None, caret: &Caret::Unknown, typed: true, wrote: None, done, follows, picked: None }, "second")
        };
        for label in ["Send", "Submit", "Post", "Reply"] { assert!(never(judge_on(&["send it"], label, vec![], &[sent(false)], true).risk), "{label}") }
        let dialog = || vec![el("AXStaticText", "Send this message without a subject?", None), el("AXButton", "Cancel", None)];
        let sure = judge_on(&["send it"], "Send", dialog(), &[sent(false)], true);
        assert_eq!((sure.risk, sure.confirms), (Risk::Asked, true));
        assert_eq!(judge_on(&["send it"], "OK", dialog(), &[sent(false)], true).risk, Risk::Asked);
        // A Cancel that belongs to something else asks nothing, and neither does a question about another act, or one that was there before.
        assert!(never(judge_on(&["send it"], "Send", vec![el("AXButton", "Cancel", None)], &[sent(false)], true).risk));
        assert!(never(judge_on(&["send it"], "OK", vec![el("AXStaticText", "Delete this folder? It can't be undone.", None), el("AXButton", "Cancel", None)], &[sent(false)], true).risk));
        assert!(never(judge_on(&["send it"], "Send", dialog(), &[Done { sure: true, ..sent(false) }], true).risk));
        let far = Element { frame: [0, 700, 9, 9], ..el("AXButton", "Cancel", None) };
        assert!(never(judge_on(&["send it"], "Send", vec![el("AXStaticText", "Send it?", None), far], &[sent(false)], true).risk));
        // Only the very next thing, only once, and never another act.
        for (label, done, follows) in [("Send", vec![sent(false)], false), ("Send", vec![sent(false), sent(true)], true), ("Delete", vec![sent(false)], true)] {
            assert!(never(judge_on(&["send it"], label, dialog(), &done, follows).risk), "{label} {follows}");
        }
        assert_eq!(judge_on(&["send it", "send it again"], "Send", vec![], &[sent(false)], true).risk, Risk::Asked);
        assert_eq!(judge_on(&["send it to each of them"], "Send", vec![], &[sent(false)], true).risk, Risk::Asked);
    }

    #[test]
    fn return_sends_only_what_was_asked_to_go() {
        let safari = Some("com.apple.Safari");
        assert_eq!(key("search for jazz", "return", safari, Caret::Lookup), Risk::Routine);
        for caret in [Caret::Unknown, note()] { assert!(never(key("search for jazz", "return", safari, caret))) }
        for (request, keys) in [("text Sam I'm late", "return"), ("send “hi” to Sam", "cmd+return"), ("reply to Sam saying ok", "return")] {
            assert_eq!(key(request, keys, None, note()), Risk::Asked, "{request}");
            assert!(never(key(request, keys, None, Caret::Unknown)), "nobody knows where it would go: {request}");
        }
        for request in ["write “hi” in the message box", "draft a text to Sam", "put “hi” in the reply", "read what Sam sent"] {
            for keys in ["return", "cmd+return"] { assert!(never(key(request, keys, None, note())), "{request}: {keys}") }
        }
        assert_eq!(key("type “hi” and press return", "return", None, Caret::Unknown), Risk::Asked);
        assert_eq!(key("rename the folder to Budget", "return", Some("com.apple.finder"), Caret::Text("AXTextField\u{1f}".into())), Risk::Asked);
        assert_eq!(key("write “milk” in my note", "return", Some("com.apple.Notes"), note()), Risk::Routine, "a new line");
        assert!(lookup_box(&el("AXTextField", "Address and search bar", None)) && lookup_box(&el("AXSearchField", "", None)));
        for label in ["Message the room", "Search or send a message", "Ask or search", "Shipping address", "Email address", "Note",
            "Address line 1", "Webhook URL", "Find your address"] {
            assert!(!lookup_box(&el("AXTextField", label, None)), "{label}");
        }
    }

    #[test]
    fn shortcuts_need_the_persons_word_unless_they_only_look() {
        let (safari, notes, finder) = (Some("com.apple.Safari"), Some("com.apple.Notes"), Some("com.apple.finder"));
        for keys in ["tab", "escape", "cmd+f", "cmd+a", "pagedown"] { assert_eq!(key("x", keys, notes, Caret::Unknown), Risk::Routine, "{keys}") }
        for keys in ["cmd+v", "cmd+w", "cmd+s", "delete", "cmd+delete", "space", "a", "cmd+l", "cmd+shift+f", "f5", "down", "end", "cmd+down", "cmd+tab",
            // Mail sends with this one.
            "cmd+shift+d", "cmd+return", "return", "cmd+q", "cmd+r"] {
            assert!(never(key("tidy up", keys, notes, Caret::Unknown)), "{keys}");
        }
        assert_eq!(key("open a page", "cmd+l", safari, Caret::Unknown), Risk::Routine);
        for (request, keys, app) in [("undo that", "cmd+z", notes), ("save the note", "cmd+s", notes), ("copy the title into my note", "cmd+v", notes),
            ("delete the old file", "cmd+delete", finder), ("empty the trash", "cmd+shift+delete", finder), ("press cmd+shift+d", "cmd+shift+d", notes),
            ("move the file to Documents", "cmd+option+v", finder)] {
            assert_eq!(key(request, keys, app, Caret::Unknown), Risk::Asked, "{request}: {keys}");
        }
        for (request, keys) in [("did I already save this?", "cmd+s"), ("tell me what undo does", "cmd+z"), ("is there a new note?", "cmd+n"),
            ("copy the title", "cmd+v"), ("delete the file", "cmd+option+delete"), ("delete the file", "cmd+shift+delete"), ("find the paste button", "cmd+v")] {
            assert!(never(key(request, keys, finder, Caret::Unknown)), "{request}: {keys}");
        }
    }

    #[test]
    fn typing_drafts_freely_but_never_overwrites_unasked_or_fills_secrets() {
        let (add, replace) = (Verb::TypeText { target: Some("e1".into()), value: "v1".into() }, Verb::ReplaceField { target: "e1".into(), value: "v1".into() });
        let judge = |request: &str, verb: &Verb, e: &Element, caret: Caret| at(&[request], verb, Some(e), None, caret, vec![], false);
        let (empty, full, unread) = (el("AXTextArea", "Message", Some("")), el("AXTextArea", "Message", Some("draft")), el("AXTextArea", "Message", None));
        for verb in [&add, &replace] {
            assert_eq!(judge("x", verb, &empty, Caret::Unknown), Risk::Routine);
            for e in [&full, &unread] { assert!(never(judge("text Sam “hi”", verb, e, Caret::Unknown)), "what is there would go, or go along") }
        }
        assert_eq!(judge("x", &replace, &el("AXSearchField", "Search", Some("old")), Caret::Unknown), Risk::Routine);
        assert_eq!(judge("change the title to Budget", &replace, &el("AXTextField", "Title", Some("draft")), Caret::Unknown), Risk::Routine);
        assert!(never(judge("change the title to Budget", &replace, &full, Caret::Unknown)), "that is not the title");
        assert_eq!(judge("add milk to my list", &add, &full, Caret::Unknown), Risk::Routine);
        assert!(never(judge("add milk to my list", &replace, &full, Caret::Unknown)) && never(judge("add milk to my list", &add, &full, Caret::Selected)));
        for label in ["Password", "Passcode", "PIN", "Code", "Enter the code", "Verification code", "6-digit code", "Card", "Card number", "Card details", "CVV", "API key"] {
            for role in ["AXTextField", "AXTextArea", "AXComboBox", "AXSearchField"] {
                for verb in [&press(), &add] {
                    assert!(never(judge("type my password, passcode, PIN, code and card", verb, &el(role, label, None), Caret::Unknown)), "{role} {label}");
                }
            }
        }
        assert!(never(judge("look without changing anything", &add, &el("AXTextField", "Name", None), Caret::Unknown)));
    }

    #[test]
    fn the_cursor_is_known_only_after_typing() {
        let note = el("AXTextArea", "Note", Some("a long draft"));
        let (add, at_cursor) = (Verb::TypeText { target: Some("e1".into()), value: "v1".into() }, Verb::TypeText { target: None, value: "v1".into() });
        let typed = Caret::Unknown.after(&add, Some(&note));
        assert_eq!(at(&["it goes with my note"], &at_cursor, None, None, typed.clone(), vec![], true), Risk::Routine);
        for keys in ["cmd+a", "shift+down", "cmd+shift+up"] { assert_eq!(typed.clone().after(&Verb::PressKey { keys: keys.into() }, None), Caret::Selected, "{keys}") }
        for act in [Verb::PressKey { keys: "down".into() }, press()] { assert_eq!(typed.clone().after(&act, Some(&note)), Caret::Unknown) }
        for caret in [Caret::Unknown, Caret::Selected] { assert!(never(at(&["it goes with my note"], &at_cursor, None, None, caret, vec![], true))) }
        // Only typing into a search box frees Return: not clicking it, not the find shortcut, not typing elsewhere.
        let search = el("AXSearchField", "Search", Some("jazz"));
        assert_eq!(Caret::Unknown.after(&add, Some(&search)), Caret::Lookup);
        for caret in [Caret::Unknown.after(&press(), Some(&search)), Caret::Lookup.after(&add, Some(&note)),
            Caret::Lookup.after(&Verb::PressKey { keys: "cmd+f".into() }, None), Caret::Lookup.after(&Verb::PressKey { keys: "tab".into() }, None)] {
            assert!(never(key("search for jazz", "return", None, caret.clone())), "{caret:?}");
        }
        assert_eq!(key("add it to my note", "down", None, typed.clone()), Risk::Routine);
        assert!(never(key("rename it", "cmd+down", Some("com.apple.finder"), typed.clone())), "opens the selected item");
        assert!(never(key("fill in the form", "tab", None, typed)), "may take a suggestion");
    }

    #[test]
    fn a_second_click_that_could_happen_twice_is_known() {
        for (role, label) in [("AXButton", "Add to Cart"), ("AXLink", "Add to cart"), ("AXButton", "New note"), ("AXButton", "")] {
            assert!(!harmless_twice(&el(role, label, None)), "{role} {label}");
        }
        for (role, label) in [("AXButton", "Next page"), ("AXButton", "7"), ("AXLink", "Spring report"), ("AXRow", "Sam"), ("AXTextField", "Name")] {
            assert_eq!(harmless_twice(&el(role, label, None)), label != "7" || looks_only(&label_words(label)), "{role} {label}");
        }
    }

    #[test]
    fn an_app_opens_unless_it_was_ruled_out_or_can_undo_the_mac() {
        let rules = heard(&["open Google Chrome but don't open Mail"]);
        assert_eq!((open_app(&rules, "Google Chrome"), open_app(&rules, "Notes")), (Risk::Routine, Risk::Routine));
        assert!(never(open_app(&rules, "Mail")) && never(open_app(&rules, "Terminal")) && never(open_app(&rules, "Keychain Access")));
        assert_eq!(open_app(&heard(&["run ls in Terminal"]), "Terminal"), Risk::Routine);
        assert!(never(open_app(&heard(&["open Mail", "don't use Mail"]), "Mail")));
    }

    #[test]
    fn escape_never_throws_text_away_unasked() {
        let on = |request: &str, elements: Vec<Element>, caret: Caret, typed: bool| at(&[request], &Verb::PressKey { keys: "escape".into() }, None, None, caret, elements, typed);
        let empty = || vec![el("AXSearchField", "Search", Some("jazz")), el("AXTextArea", "Note", Some("  "))];
        assert_eq!(on("find that", empty(), Caret::Unknown, false), Risk::Routine);
        assert_eq!(on("find that", empty(), Caret::Lookup, false), Risk::Routine);
        assert!(never(on("find that", empty(), Caret::Unknown, true)) && never(on("find that", empty(), Caret::Text("x".into()), false)));
        let draft = || vec![el("AXTextArea", "Note", Some("draft"))];
        assert!(never(on("find that", draft(), Caret::Unknown, false)));
        assert_eq!(on("close that", draft(), Caret::Unknown, false), Risk::Routine);
    }

    #[test]
    fn a_booking_or_a_checkout_in_any_language_pays_only_through_the_card() {
        let on = |request: &str, label: &str, title: &str, others: &[&str]| {
            let e = el("AXButton", label, None);
            let mut obs = look_at("Safari", std::iter::once(e.clone()).chain(others.iter().map(|o| el("AXStaticText", o, None))).collect());
            obs.window_title = title.into();
            (judge(&heard(&[request]), &press(), Some(&e), &Scene { full_access: false, obs: &obs, bundle: None, caret: &Caret::Unknown, typed: false, wrote: None, done: &[], follows: false, picked: None }, "e1").risk,
                may_pay(&press(), Some(&e), &obs, false))
        };
        for (request, label, title, others) in [
            ("book the flight", "Book now", "Trip", &[][..]), ("book the hotel", "Reserve", "Stay", &[]), ("reserve it", "Reserve", "Hotels in Rome", &[]),
            ("book it", "Book now", "Trip", &["Total $212.40"]), ("book it", "Jetzt buchen", "Reise", &["1.299,00 €"]), ("book a table for two", "Reserve", "Nona's", &["$25 deposit per guest"]),
            ("buy it", "Bestätigen", "Kasse", &["Zahlungsart", "Gesamtbetrag"]), ("buy it", "确认", "确认订单", &["信用卡"]), ("buy it", "提交订单", "商店", &["合计 ¥1,299"]),
            ("buy it", "확인", "쇼핑", &["12,900원"]), ("buy it", "Weiter", "Shop", &["49,90 €"]), ("book the room", "Submit", "Stay", &["USD 180"]), ("join the club", "Join", "Club", &["$10 a month"]),
            ("add my address", "OK", "Shop", &["$10"]),
        ] {
            assert_eq!(on(request, label, title, others).0, Risk::Ask, "{request}: {label} on {title}");
        }
        for (label, title, others) in [("Confirm", "Kasse", &["Zahlungsart"][..]), ("确认", "确认订单", &["信用卡"]), ("Bestätigen", "Shop", &["49,90 €"]), ("Book now", "Flights to Rome", &[]), ("结算", "商店", &[])] {
            assert!(on("", label, title, others).1, "an exact command shows it too: {label} on {title}");
            assert!(never(on("see what is on this page", label, title, others).0), "{label} on {title}");
        }
        // Free ones go straight through.
        for (request, label, title, others) in [("book a table for two", "Reserve", "Nona's", &["$$ Italian", "$30 and under", "No card needed"][..]),
            ("book the dentist", "Book appointment", "Clinic", &[]), ("book the meeting room", "Book", "Rooms", &[]), ("accept the invite", "Accept", "Calendar", &["Lunch"]),
            ("submit the form", "Submit", "Form", &["Name"]), ("book a table", "Reservieren", "Restaurant", &["2 Personen"])] {
            assert_eq!(on(request, label, title, others), (Risk::Asked, false), "{request}: {label}");
        }
        for (text, want) in [("$25", true), ("1.299,00 €", true), ("99元", true), ("CHF 20", true), ("20 kr", true), ("$30 and under", false), ("$$$", false), ("Europe 2026", false), ("Krakow 3", false)] {
            assert_eq!(price(text), want, "{text}");
        }
    }

    /// Wordings from the planner fixes of 2026-12-22, and more like them.
    #[test]
    fn what_was_ruled_out_or_put_off_never_goes() {
        for (request, label) in [("fill it in but don't save/publish it", "Save"), ("make sure you don't save it", "Save"), ("I don't want it saved", "Save"),
            ("you shouldn't save it", "Save"), ("I'd rather you not save it", "Save"), ("when it's done don't save it", "Save"), ("wait until I say save", "Save"),
            ("fix the title, but ask me before you save it", "Save"), ("open my booking but don't check-in yet", "Check-in"), ("open my booking", "Check-in"),
            ("tidy up but don't click “Archive all”", "Archive all"), ("get a hello ready but whatever happens don't send it", "Send"),
            ("email Sam a draft but make sure it doesn't send", "Send"), ("email Sam but it can't be sent yet", "Send"), ("email Sam but this is not to be sent", "Send"),
            ("text Sam, no sending yet", "Send"), ("email Sam, hold off on sending", "Send"), ("email Sam but wait to send it", "Send"), ("email Sam but leave it unsent", "Send"),
            ("email Sam a draft without a send", "Send"), ("email Sam, but save it instead of sending it", "Send"), ("don't send or delete anything, archive it", "Delete"),
            ("delete the old ones but show me before you delete anything", "Delete")] {
            assert!(never(click(request, "AXButton", label)), "{request}: {:?}", click(request, "AXButton", label));
        }
        for (request, keys) in [("fix the title but don't save it", "cmd+s"), ("open the report but don't close the window", "cmd+w"), ("look, don't undo anything", "cmd+z"),
            ("fix the title, but ask me before you save it", "cmd+s"), ("delete the old ones but show me before you delete anything", "cmd+delete")] {
            assert!(never(key(request, keys, Some("com.apple.finder"), Caret::Unknown)), "{request}");
        }
    }

    #[test]
    fn telling_how_things_are_rules_nothing_out() {
        for (request, role, label) in [("the music isn't playing, press play", "AXButton", "Play"), ("find a flight without stops and book it", "AXButton", "Book"),
            ("I don't like my wallpaper, open Wallpaper", "AXButton", "Wallpaper"), ("find it without ads and open the page", "AXButton", "Open page"),
            ("close this document without saving", "AXButton", "Don't Save"), ("the email didn't send, send it again", "AXButton", "Send"),
            ("it won't save, click save", "AXButton", "Save"), ("the file isn't deleted yet, delete it", "AXButton", "Delete"),
            ("open the message from Sam but don't delete the message", "AXRow", "Message from Sam"), ("draft hi to Sam but don't send the message", "AXTextArea", "Message Sam")] {
            assert!(!never(click(request, role, label)), "{request}: {:?}", click(request, role, label));
        }
        assert!(never(click("close this document", "AXButton", "Don't Save")), "that throws the text away");
        assert!(!never(key("save the note", "cmd+s", None, Caret::Unknown)));
    }

    #[test]
    fn typing_adds_only_where_the_text_there_is_safe() {
        let add = |role: &str, caret: Caret, others: Vec<Element>| {
            let e = el(role, "Note", Some("old"));
            at(&["add “new” to it"], &Verb::TypeText { target: Some("e1".into()), value: "new".into() }, Some(&e), None, caret, others, false)
        };
        assert_eq!(add("AXTextArea", note(), vec![]), Risk::Routine);
        assert!(!never(add("AXTextArea", Caret::Unknown, vec![])), "asked for");
        assert!(never(add("AXTextField", Caret::Unknown, vec![])), "a one-line box may select all it holds");
        assert_eq!(note().after(&Verb::Scroll { target: "e1".into(), direction: apex_core::computer_live::Direction::Down, steps: 1 }, None), Caret::Unknown);
    }

    /// Judges one step on a whole screen.
    fn on(messages: Vec<Rules>, verb: &Verb, target: Option<&Element>, app: &str, title: &str, bundle: Option<&str>, others: &[Element], caret: Caret, wrote: Option<&str>, done: &[Done]) -> Risk {
        let mut obs = look_at(app, target.cloned().into_iter().chain(others.iter().cloned()).collect());
        obs.window_title = title.into();
        judge(&messages, verb, target, &Scene { full_access: false, obs: &obs, bundle, caret: &caret, typed: wrote.is_some(), wrote, done, follows: true, picked: None }, "now").risk
    }
    const NOTE: &str = "AXTextArea\u{1f}Message";

    /// Findings 4 and 6 of the review of ed6583ea.
    #[test]
    fn an_answer_settles_only_what_it_was_about_and_a_correction_takes_back() {
        let send = el("AXButton", "Send", None);
        let go = |rules: Vec<Rules>| on(rules, &press(), Some(&send), "Mail", "Mail", None, &[], Caret::Unknown, Some(NOTE), &[]);
        let hold = || Rules::read("reply to Sam, but show me before you send it", &[]);
        for question in ["Should I make it shorter?", "Should I sign it with your name?", "Is this the right Sam?"] {
            assert!(never(go(vec![hold(), Rules::answer("yes", &[], question)])), "{question}");
            assert_eq!(go(vec![Rules::read("reply to Sam", &[]), Rules::answer("no", &[], question)]), Risk::Asked, "it says nothing about sending: {question}");
        }
        assert_eq!(go(vec![hold(), Rules::answer("yes", &[], "Should I send it?")]), Risk::Asked);
        assert!(never(go(vec![Rules::read("reply to Sam", &[]), Rules::answer("no", &[], "Should I send it now?")])));
        for newer in ["actually, just draft it", "just draft it", "leave it as a draft", "save it as a draft instead", "wait", "hold on", "no", "actually open the calendar", "delete it instead", "never mind", "don't send it"] {
            let rules = || heard(&["send the report to Sam", newer]);
            assert!(never(go(rules())), "{newer}");
            for keys in ["return", "cmd+return", "cmd+shift+d"] {
                assert!(never(on(rules(), &Verb::PressKey { keys: keys.into() }, None, "Mail", "Mail", Some("com.apple.mail"), &[], Caret::Text(NOTE.into()), Some(NOTE), &[])), "{newer}: {keys}");
            }
        }
        for newer in ["thanks", "and make it short", "use the work address", "no, the blue one", "ok send it", "actually, send it to Alex"] {
            assert_eq!(go(heard(&["send the report to Sam", newer])), Risk::Asked, "{newer}");
        }
    }

    /// Findings 7 and 8.
    #[test]
    fn a_message_goes_only_with_their_words_in_it_and_to_whom_they_said() {
        let send = el("AXButton", "Send", None);
        let old = |text: &str| el("AXTextArea", "Message", Some(text));
        let go = |request: &str, others: &[Element], wrote: Option<&str>| on(heard(&[request]), &press(), Some(&send), "Mail", "Mail", None, others, Caret::Unknown, wrote, &[]);
        for request in ["send \"hello\" to Sam", "send “hello” to Sam", "text Sam I'm late", "reply saying “hello”"] {
            assert!(never(go(request, &[old("an old draft")], None)), "{request}: nothing of theirs is in it");
            assert!(never(go(request, &[], None)), "{request}: nothing was typed");
            assert!(never(go(request, &[old("an old draft")], Some("AXTextField\u{1f}Subject"))), "{request}: that went somewhere else");
            assert_eq!(go(request, &[old("hello")], Some(NOTE)), Risk::Asked, "{request}");
        }
        assert_eq!(go("send it", &[old("what they wrote themselves")], None), Risk::Asked);
        let to = |who: &str| vec![old("hello"), el("AXTextField", "To:", Some(who))];
        for who in ["Alex <alex@example.com>", "samantha@example.com"] { assert!(never(go("send the file to Sam", &to(who), Some(NOTE))), "{who}") }
        for who in ["Sam Smith <s.smith@example.com>", "sam@example.com", "alex@example.com, sam@example.com"] { assert_eq!(go("send the file to Sam", &to(who), Some(NOTE)), Risk::Asked, "{who}") }
        assert_eq!(go("send it", &to("alex@example.com"), None), Risk::Asked, "it is the one they are looking at");
        let subject = "AXTextField\u{1f}Subject";
        assert!(never(on(heard(&["text Sam “hello”"]), &Verb::PressKey { keys: "return".into() }, None, "Mail", "Mail", None, &[old("an old draft")], Caret::Text(subject.into()), Some(subject), &[])));
        assert!(never(on(heard(&["text Sam “hello”"]), &Verb::PressKey { keys: "return".into() }, None, "Mail", "Mail", None, &to("alex@example.com"), Caret::Text(NOTE.into()), Some(NOTE), &[])));
    }

    /// Findings 9 and 10.
    #[test]
    fn what_was_asked_for_is_used_up() {
        let done = |n: usize, key: &str| (0..n).map(|i| Done { key: key.into(), at: 0, id: format!("b{i}"), sure: false, confirms: false }).collect::<Vec<_>>();
        let go = |request: &str, label: &str, before: &[Done]| on(heard(&[request]), &press(), Some(&el("AXButton", label, None)), "Mail", "Mail", None, &[], Caret::Unknown, None, before);
        for (request, most) in [("delete two drafts", 2), ("delete file 12", 1), ("delete this draft", 1), ("delete both drafts", 2)] {
            for label in ["Delete", "Move to Trash", "Remove"] {
                assert_eq!(go(request, label, &done(most - 1, "delete")), Risk::Asked, "{request}: {label}");
                assert_eq!(go(request, label, &done(most, "delete")), Risk::Never(ENOUGH), "{request}: {label}");
            }
            assert!(never(on(heard(&[request]), &Verb::PressKey { keys: "cmd+delete".into() }, None, "Finder", "Files", Some("com.apple.finder"), &[], Caret::Unknown, None, &done(most, "delete"))), "{request}");
        }
        assert_eq!(go("delete all the drafts", "Delete", &done(9, "delete")), Risk::Asked);
    }

    /// Findings 12 and 19.
    #[test]
    fn money_goes_only_through_the_card_whatever_the_button_says() {
        let words = |list: &[&str]| list.iter().map(|w| el("AXStaticText", w, None)).collect::<Vec<_>>();
        let bank = words(&["Send money", "To Sam", "$20.00"]);
        for (request, label, title, others) in [("Send Sam $20", "Send", "Transfers", &bank), ("Send Sam $20", "Send", "First Bank", &words(&["To Sam"])), ("Send Sam $20", "Confirm", "First Bank", &bank),
            ("Transfer $20 to Sam", "Submit", "First Bank", &bank), ("Book this hotel", "Book now", "Stay", &words(&["Visa ending in 4242"])), ("Send Sam $20", "Continue", "First Bank", &bank)] {
            let button = el("AXButton", label, None);
            assert_eq!(on(heard(&[request]), &press(), Some(&button), "Safari", title, None, others, Caret::Unknown, None, &[]), Risk::Ask, "{request}: {label}");
        }
        assert_eq!(on(heard(&["Send Sam $20"]), &Verb::PressKey { keys: "return".into() }, None, "Safari", "Transfers", None, &bank, Caret::Text(NOTE.into()), Some(NOTE), &[]), Risk::Ask);
        // An exact command names the button; what surrounds it says that it costs.
        for (label, title, others) in [("Continue", "Shop", words(&["Pro membership", "$9.99 per month", "Visa ending in 4242"])), ("Continue", "Shop", words(&["Pro membership", "Visa •••• 4242"])), ("Send", "Transfers", bank.clone()),
            ("Confirm", "Shop", words(&["Billed monthly", "Renews on Jan 25"]))] {
            let e = el("AXButton", label, None);
            let mut obs = look_at("Safari", std::iter::once(e.clone()).chain(others).collect());
            obs.window_title = title.into();
            assert!(may_pay(&press(), Some(&e), &obs, false), "{label} on {title}");
        }
        for (label, others) in [("Continue shopping", words(&["$10"])), ("Next page", words(&["$10"])), ("Send", words(&["Lunch on Friday?"]))] {
            let e = el("AXButton", label, None);
            let obs = look_at("Safari", std::iter::once(e.clone()).chain(others).collect());
            assert!(!may_pay(&press(), Some(&e), &obs, false), "{label}");
        }
        assert_eq!(on(heard(&["pay the invoice and email Sam the receipt"]), &press(), Some(&el("AXButton", "Send", None)), "Mail", "Mail", None, &[], Caret::Unknown, Some(NOTE), &[]), Risk::Asked, "that Send is only a message");
    }

    /// Finding 13.
    #[test]
    fn a_named_shortcut_still_does_what_it_does() {
        let go = |request: &str, keys: &str, bundle: &str, done: &[Done]| on(heard(&[request]), &Verb::PressKey { keys: keys.into() }, None, "Mail", "Mail", Some(bundle), &[], Caret::Unknown, None, done);
        let used = |key: &str, n: usize| vec![Done { key: key.into(), at: 0, id: "k".into(), sure: false, confirms: false }; n];
        for bundle in ["com.apple.mail", "com.example.app"] { assert!(never(go("press cmd+shift+d, but don't send anything", "cmd+shift+d", bundle, &[])), "{bundle}") }
        assert!(never(go("press cmd+s but don't save it", "cmd+s", "com.example.app", &[])));
        assert_eq!(go("press cmd+shift+d", "cmd+shift+d", "com.apple.mail", &[]), Risk::Asked);
        assert_eq!(go("press cmd+shift+d", "cmd+shift+d", "com.apple.mail", &used("send", 1)), Risk::Never(ENOUGH));
        assert_eq!(go("press cmd+shift+k", "cmd+shift+k", "com.example.app", &used("cmd+shift+k", 1)), Risk::Never(ENOUGH));
        for (request, n) in [("press cmd+shift+k twice", 2), ("press cmd+shift+k 3 times", 3)] {
            assert_eq!(go(request, "cmd+shift+k", "com.example.app", &used("cmd+shift+k", n - 1)), Risk::Asked, "{request}");
            assert_eq!(go(request, "cmd+shift+k", "com.example.app", &used("cmd+shift+k", n)), Risk::Never(ENOUGH), "{request}");
        }
    }

    /// Finding 14.
    #[test]
    fn changing_one_box_never_empties_another() {
        let title = el("AXTextField", "Title", Some("Old title"));
        let note = Element { element_ref: "e2".into(), ..el("AXTextArea", "Message", Some("a long draft")) };
        let go = |request: &str, e: &Element, others: &[Element]| on(heard(&[request]), &Verb::ReplaceField { target: e.element_ref.clone(), value: "Budget".into() }, Some(e), "Mail", "Mail", None, others, Caret::Unknown, None, &[]);
        assert_eq!(go("change the title to Budget", &title, std::slice::from_ref(&note)), Risk::Routine);
        for others in [vec![title.clone()], vec![]] { assert!(never(go("change the title to Budget", &note, &others))) }
        assert!(never(go("fix it", &note, std::slice::from_ref(&title))), "which one?");
        assert_eq!(go("replace it with Budget", &note, &[]), Risk::Routine);
        assert_eq!(go("rewrite the message", &note, std::slice::from_ref(&title)), Risk::Routine);
    }

    /// Finding 18.
    #[test]
    fn a_link_nobody_knows_is_not_just_a_place() {
        for label in ["Reshare", "Resubmit", "Zap", "Boosten", "Erneut", "Frobnicate now", "Quick Reshare", "Отметить"] {
            for role in ["AXLink", "AXStaticText", "AXImage", "AXButton"] { assert!(never(click("Find Sam's profile", role, label)), "{role} {label}") }
        }
        for label in ["Sam", "Sam Smith", "Profile", "About us", "Pricing", "Documentation", "Quarterly report 2026", "example.com", "Features", "The history of boats in Denmark", "Settings", "People", "New York"] {
            assert!(!never(click("Find Sam's profile", "AXLink", label)), "{label}");
        }
    }
}
