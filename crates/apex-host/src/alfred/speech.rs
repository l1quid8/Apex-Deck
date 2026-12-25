//! Shows a reply while it is written. The model answers in JSON, so this pulls
//! the readable `reply` text out of the partial document as it grows.

/// Where the scanner stands directly inside the outermost object.
#[derive(Clone, Copy, Default, PartialEq)]
enum Expect {
    #[default]
    Key,
    Colon,
    Value,
    /// A number, `true`, `false` or `null`.
    Bare,
    Comma,
}

#[derive(Clone, Copy, PartialEq)]
enum Within { Key, Reply, Other }

#[derive(Clone, Copy)]
enum Escape { Start, Unicode { digits: u8, value: u32 } }

/// Feed streamed pieces; get the reply text so far whenever it grew.
/// Returns nothing for a tool call (`appCall`) or a document without `reply` yet.
#[derive(Default)]
pub(crate) struct ReplyText {
    /// Open `{` and `[`; empty while looking for the document.
    open: Vec<char>,
    expect: Expect,
    string: Option<Within>,
    escape: Option<Escape>,
    high: Option<u32>,
    key: String,
    reply: String,
    has_reply: bool,
    /// A `"key":` was read, so this brace really opened a document.
    keyed: bool,
    done: bool,
    tool: bool,
    shown: usize,
}

impl ReplyText {
    pub(crate) fn push(&mut self, piece: &str) -> Option<String> {
        for c in piece.chars() {
            if self.done || self.tool { break; }
            self.read(c);
        }
        if self.tool || self.reply.len() <= self.shown { return None; }
        self.shown = self.reply.len();
        Some(self.reply.clone())
    }

    /// Everything decoded so far; empty for a tool call.
    pub(crate) fn text(&self) -> &str { if self.tool { "" } else { &self.reply } }

    pub(crate) fn is_tool(&self) -> bool { self.tool }

    fn read(&mut self, c: char) {
        if self.open.is_empty() {
            if c == '{' { self.open.push('{'); self.expect = Expect::Key; }
        } else if let Some(within) = self.string {
            self.read_string(within, c);
        } else if self.open.len() == 1 {
            self.read_top(c);
        } else {
            match c {
                '"' => self.string = Some(Within::Other),
                '{' | '[' => self.open.push(c),
                '}' | ']' => {
                    if self.open.pop() != Some(if c == '}' { '{' } else { '[' }) { self.abandon(c); }
                }
                _ => {}
            }
        }
    }

    fn read_top(&mut self, c: char) {
        if c.is_whitespace() {
            if self.expect == Expect::Bare { self.expect = Expect::Comma; }
            return;
        }
        match (self.expect, c) {
            (Expect::Key, '"') => { self.key.clear(); self.string = Some(Within::Key); }
            (Expect::Colon, ':') => { self.keyed = true; self.expect = Expect::Value; }
            (Expect::Value, '"') => {
                if self.key == "reply" { self.reply.clear(); self.has_reply = true; self.shown = 0; self.string = Some(Within::Reply); }
                else { self.string = Some(Within::Other); }
            }
            (Expect::Value, '{' | '[') => { self.open.push(c); self.expect = Expect::Comma; }
            (Expect::Value, '-' | '0'..='9' | 't' | 'f' | 'n') => self.expect = Expect::Bare,
            (Expect::Comma | Expect::Bare, ',') => self.expect = Expect::Key,
            (Expect::Key | Expect::Comma | Expect::Bare, '}') => {
                self.open.clear();
                self.done = self.has_reply;
            }
            (Expect::Bare, _) => {}
            _ => self.abandon(c),
        }
    }

    fn read_string(&mut self, within: Within, c: char) {
        match self.escape {
            Some(Escape::Start) => {
                self.escape = None;
                match c {
                    'u' => self.escape = Some(Escape::Unicode { digits: 0, value: 0 }),
                    'n' => self.put(within, '\n'),
                    't' => self.put(within, '\t'),
                    'r' => self.put(within, '\r'),
                    'b' => self.put(within, '\u{8}'),
                    'f' => self.put(within, '\u{c}'),
                    '"' | '\\' | '/' => self.put(within, c),
                    _ => self.abandon(c),
                }
            }
            Some(Escape::Unicode { digits, value }) => {
                let Some(digit) = c.to_digit(16) else { return self.abandon(c) };
                let value = value * 16 + digit;
                if digits < 3 {
                    self.escape = Some(Escape::Unicode { digits: digits + 1, value });
                    return;
                }
                self.escape = None;
                self.unit(within, value);
            }
            None => match c {
                '\\' => self.escape = Some(Escape::Start),
                '"' => {
                    self.lone_high(within);
                    self.string = None;
                    if self.open.len() == 1 {
                        if within == Within::Key {
                            self.tool |= self.key == "appCall";
                            self.expect = Expect::Colon;
                        } else {
                            self.expect = Expect::Comma;
                        }
                    }
                }
                c if (c as u32) < 0x20 => self.abandon(c),
                c => self.put(within, c),
            },
        }
    }

    /// One `\uXXXX` unit; a surrogate pair may arrive in separate pieces.
    fn unit(&mut self, within: Within, value: u32) {
        match value {
            0xD800..=0xDBFF => { self.lone_high(within); self.high = Some(value); }
            0xDC00..=0xDFFF => {
                let c = self.high.take().and_then(|high| char::from_u32(0x10000 + ((high - 0xD800) << 10) + (value - 0xDC00)));
                self.put(within, c.unwrap_or('\u{fffd}'));
            }
            _ => self.put(within, char::from_u32(value).unwrap_or('\u{fffd}')),
        }
    }

    fn lone_high(&mut self, within: Within) {
        if self.high.take().is_some() { self.add(within, '\u{fffd}'); }
    }

    fn put(&mut self, within: Within, c: char) {
        self.lone_high(within);
        self.add(within, c);
    }

    fn add(&mut self, within: Within, c: char) {
        match within {
            // Only short names matter; an endless key is not kept.
            Within::Key => if self.key.len() < 64 { self.key.push(c) },
            Within::Reply => self.reply.push(c),
            Within::Other => {}
        }
    }

    /// A brace with no `"key":` yet was prose, not the document: look for the
    /// next one. A broken document is dropped for good, so that an object
    /// nested in its tool data is never read as the reply.
    fn abandon(&mut self, c: char) {
        let broken = self.keyed;
        *self = Self::default();
        self.done = broken;
        if !broken && c == '{' { self.open.push('{'); }
    }
}

/// The part of a draft that no later check would take back. Deck may refuse an
/// action the reply claims or promises, so the draft stops before the first
/// such sentence; the saved message is what Deck stands behind. While the
/// reply is still being written its last two words wait, so a claim is seen
/// before any of it shows.
pub(crate) fn safe_draft(text: &str, finished: bool) -> &str {
    let mut start = 0;
    let mut chars = text.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        let ends = c == '\n' || (matches!(c, '.' | '!' | '?') && chars.peek().is_some_and(|(_, next)| next.is_whitespace()));
        if !ends { continue; }
        let end = at + c.len_utf8();
        if claims_action(&text[start..end]) { return text[..start].trim_end(); }
        start = end;
    }
    let tail = &text[start..];
    if finished {
        return if claims_action(tail) { text[..start].trim_end() } else { text.trim_end() };
    }
    let complete = tail.rfind(char::is_whitespace).map_or("", |at| &tail[..at]);
    if claims_action(complete) { return text[..start].trim_end(); }
    let mut ends: Vec<usize> = Vec::new();
    let mut in_word = false;
    for (at, c) in tail.char_indices() {
        if !c.is_whitespace() {
            if !in_word { ends.push(0); in_word = true; }
            if let Some(end) = ends.last_mut() { *end = at + c.len_utf8(); }
        } else {
            in_word = false;
        }
    }
    let keep = ends.len().checked_sub(3).map_or(0, |last| ends[last]);
    text[..start + keep].trim_end()
}

const DONE_WORDS: &[&str] = &[
    "done", "doing", "sent", "sending", "started", "starting", "created", "creating", "added", "adding", "saved", "saving",
    "queued", "queueing", "scheduled", "scheduling", "opened", "opening", "stopped", "stopping", "deleted", "deleting",
    "archived", "archiving", "renamed", "renaming", "moved", "moving", "asked", "asking", "told", "telling", "handed",
    "handing", "delegated", "delegating", "approved", "merged", "merging", "kicked", "kicking", "posted", "posting",
    "setting", "updated", "updating", "removed", "removing", "running", "working", "checking",
];

const PAST: &[&str] = &["sent", "made", "put", "set", "told", "ran", "began", "wrote", "got", "took", "gave", "left"];

/// The sentence says or promises that something is being done.
fn claims_action(sentence: &str) -> bool {
    let lower = sentence.to_lowercase().replace('’', "'");
    lower.split([',', ';', ':', '(', ')', '—', '–']).any(|clause| {
        let words: Vec<&str> = clause.split(|c: char| !c.is_alphanumeric() && c != '\'').filter(|w| !w.is_empty()).collect();
        let next = |at: usize| words.get(at + 1).copied().unwrap_or("");
        let first = words.iter().position(|w| !matches!(*w, "sure" | "ok" | "okay" | "yes" | "yep" | "yeah" | "alright" | "great" | "got" | "and" | "then" | "now" | "so" | "absolutely" | "right"));
        let leads = first.is_some_and(|at| {
            let word = words[at];
            DONE_WORDS.contains(&word) || matches!((word, next(at)), ("on", "it") | ("all", "set") | ("will", "do"))
        });
        let past = |w: &str| DONE_WORDS.contains(&w) || PAST.contains(&w) || w == "queued";
        let passive = words.last().is_some_and(|w| past(w) && !w.ends_with("ing"));
        let asserted = words.windows(3).any(|w| matches!(w[0], "i" | "we")
            && matches!(w[1], "already" | "also" | "previously") && (past(w[2]) || w[2].ends_with("ed")));
        leads || passive || asserted || words.iter().enumerate().any(|(at, word)| match *word {
            "i'll" | "i've" | "we'll" | "we've" => true,
            "let" => matches!(next(at), "me" | "us"),
            "i" | "we" => matches!(next(at), "will" | "have" | "just") || (next(at).len() > 3 && next(at).ends_with("ed")) || PAST.contains(&next(at))
                || (matches!(next(at), "am" | "are") && words.get(at + 2).is_some_and(|w| w.ends_with("ing"))),
            "i'm" | "we're" => next(at).ends_with("ing") || next(at) == "on",
            "it's" | "that's" => DONE_WORDS.contains(&next(at)),
            "it" | "that" => next(at) == "is" && words.get(at + 2).is_some_and(|w| DONE_WORDS.contains(w)),
            "has" | "have" => next(at) == "been" && words.get(at + 2).is_some_and(|w| DONE_WORDS.contains(w)),
            _ => false,
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The last text returned when `document` arrives in `size`-char pieces.
    fn fed(document: &str, size: usize) -> String {
        let mut reply = ReplyText::default();
        let chars: Vec<char> = document.chars().collect();
        let mut shown = String::new();
        for piece in chars.chunks(size) {
            if let Some(text) = reply.push(&piece.iter().collect::<String>()) {
                assert!(text.starts_with(&shown), "a draft only grows: {shown:?} then {text:?}");
                shown = text;
            }
        }
        shown
    }

    #[test]
    fn the_reply_is_read_from_pieces_split_anywhere() {
        let document = r#"{"reply":"Line \"one\"\nTab\there \u00e9 \ud83d\ude00 done \\ \/"}"#;
        let expected: String = serde_json::from_str::<serde_json::Value>(document).unwrap()["reply"].as_str().unwrap().into();
        for size in 1..=document.len() {
            assert_eq!(fed(document, size), expected, "piece size {size}");
        }
    }

    #[test]
    fn raw_unicode_and_unpaired_surrogates_survive_any_split() {
        let document = r#"{"reply":"é 日本 😀 \ud83d\ude00 \ud83dx \ude00 \ud83d"}"#;
        for size in 1..=document.len() {
            assert_eq!(fed(document, size), "é 日本 😀 😀 \u{fffd}x \u{fffd} \u{fffd}", "piece size {size}");
        }
    }

    #[test]
    fn a_broken_document_never_shows_its_nested_data() {
        for document in [
            "{\"note\":\"raw\nnewline\",\"appCall\":{\"args\":{\"reply\":\"secret\"}}}",
            r#"{"note":1 oops,"appCall":{"args":{"reply":"secret"}}}"#,
            r#"{"x":{"y":1],"args":{"reply":"secret"}}}"#,
        ] {
            for size in [1, 5, 400] {
                assert_eq!(fed(document, size), "", "{document} at {size}");
            }
        }
    }

    #[test]
    fn only_the_top_level_reply_of_the_document_counts() {
        for document in [
            r#"{"note":"reply","task":{"reply":"nested","argv":["{"]},"reply":"Yes"}"#,
            "Here is the {answer} you asked for:\n```json\n{\"n\": 12, \"ok\": true, \"reply\": \"Yes\", \"x\": null}\n```",
            r#"{"remember":[{"text":"\"reply\": \"no\""}],"reply":"Yes"} {"reply":"later"}"#,
            r#"{ "other": 1 } then { "reply" : "Yes" }"#,
        ] {
            for size in [1, 3, 7, 400] {
                assert_eq!(fed(document, size), "Yes", "{document} at {size}");
            }
        }
    }

    #[test]
    fn tool_calls_and_plain_prose_show_nothing() {
        for document in [
            r#"{"appCall":{"tool":"app.thread.read","args":{"reply":"no"}}}"#,
            r#"Checking. {"appCall":{"tool":"app.agent.list","args":{}},"reply":"no"}"#,
            "A plain answer with \"reply\": \"quotes\" and no document.",
            r#"{"task":{"reply":"no"}}"#,
            r#"{"reply":null}"#,
        ] {
            assert_eq!(fed(document, 2), "", "{document}");
        }
        let mut reply = ReplyText::default();
        assert_eq!(reply.push(r#"{"reply":"Looking""#).as_deref(), Some("Looking"));
        assert_eq!(reply.push(r#","appCall":{}}"#), None);
        assert!(reply.is_tool());
        assert_eq!(reply.text(), "");
    }

    #[test]
    fn a_draft_stops_before_a_claim_deck_could_take_back() {
        assert_eq!(safe_draft("Two threads are waiting on you", false), "Two threads are waiting");
        assert_eq!(safe_draft("Jigga is working on it. Null finished an hour ago.", true), "Jigga is working on it. Null finished an hour ago.");
        for claim in [
            "Message sent.", "Thread created.", "The job is queued.", "I already sent it.", "Sent.", "Done, the agent has it.", "I've started the job.", "I’ll check that now.", "Sure, starting it now.",
            "Let me read the thread.", "I sent the message.", "It's running.", "The job has been queued.", "On it.", "I am creating the thread.",
        ] {
            let text = format!("Here is the status. {claim}");
            assert_eq!(safe_draft(&text, true), "Here is the status.", "{claim}");
            // Nothing that reads as a claim shows at any point while it is typed.
            for (at, _) in text.char_indices() {
                let shown = safe_draft(&text[..at], false);
                assert!(text.starts_with(shown) && !claims_action(shown), "{claim}: {shown:?}");
            }
        }
    }
}
