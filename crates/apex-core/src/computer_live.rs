//! ApexDriver Live shared types: proposal decoding, binding, receipt and the
//! observation projection (spec §3.1/§3.2). No I/O, no async.
//!
//! Model output is data. `decode_proposal` is strict: no repair, no fences, no
//! partial acceptance, duplicate keys are errors (serde_json::Value would keep
//! the last one silently, so we parse into our own duplicate-detecting tree).

use serde::de::{self, Deserialize, Deserializer, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize as DeriveDe, Serialize};
use sha2::{Digest, Sha256};
use std::fmt;

/// Maximum proposal document size.
pub const MAX_PROPOSAL_BYTES: usize = 4096;
const MAX_DEPTH: usize = 3;
/// Most scroll steps, of three lines each, in one planned act: enough to reach the end of most documents at once.
pub const PLANNED_SCROLL_MAX: u8 = 100;
/// Most steps one planned reply may carry.
const MAX_STEPS: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProposalError {
    MalformedJson,
    DuplicateKey,
    UnknownVerb,
    UnknownKey,
    MissingKey,
    BadValue,
    TooLarge,
    MultipleProposals,
    Incomplete,
    Cancelled,
    Stale,
}

impl ProposalError {
    pub fn code(self) -> &'static str {
        match self {
            Self::MalformedJson => "malformed_json",
            Self::DuplicateKey => "duplicate_key",
            Self::UnknownVerb => "unknown_verb",
            Self::UnknownKey => "unknown_key",
            Self::MissingKey => "missing_key",
            Self::BadValue => "bad_value",
            Self::TooLarge => "too_large",
            Self::MultipleProposals => "multiple_proposals",
            Self::Incomplete => "incomplete",
            Self::Cancelled => "cancelled",
            Self::Stale => "stale",
        }
    }
}

impl fmt::Display for ProposalError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}
impl std::error::Error for ProposalError {}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Direction {
    Up,
    Down,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WaitPredicate {
    WindowChanged,
    ElementAppears,
    ElementEnabled,
    ValueChanged,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AskReason {
    AmbiguousTarget,
    TargetMissing,
    NeedsValue,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StopReason {
    GoalImpossible,
    Unsafe,
    UserRequested,
    Other,
}

/// What the proposal names on the screen (`inspect` / `point`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Ref(String),
    Crop([u32; 4]),
    At([u32; 2]),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verb {
    /// `target` is `Ref` or `Crop`.
    Inspect { target: Target },
    /// `target` is `Ref` or `At`.
    Point { target: Target },
    Click { target: String },
    /// A click on a pixel of the screenshot the model was shown (`[x, y]` in image pixels).
    ClickAt { at: [u32; 2] },
    Scroll { target: String, direction: Direction, steps: u8 },
    /// Scroll with the pointer over a screenshot pixel.
    ScrollAt { at: [u32; 2], direction: Direction, steps: u8 },
    ReplaceField { target: String, value: String },
    /// Insert text at the caret without replacing anything. `target` (optional) is focused first;
    /// `value` is a value handle the host resolves.
    TypeText { target: Option<String>, value: String },
    /// `type_text` that first clicks a screenshot pixel (which must land in an editable field).
    TypeTextAt { at: [u32; 2], value: String },
    /// A key or shortcut such as `return` or `cmd+t`; always passes `is_key_combo`.
    PressKey { keys: String },
    /// Planned tasks only (`decode_planned`): typing words copied out of the person's own request. Never sent to
    /// the helper as it is: the host proves the words are the person's and turns it into one of the verbs above.
    TypeWords { target: Option<String>, words: String, replace: bool },
    /// Planned tasks only: bring forward an app the person named. The host opens it, never the helper's act path.
    OpenApp { name: String },
    /// Planned tasks only: bring forward one listed window (`w3`). The host resolves the id against the list it showed.
    SwitchWindow { window: String },
    /// Planned tasks only: a short question for the person, in the model's words. Untrusted; the host screens it.
    AskPerson { question: String },
    /// Planned tasks only: a thing the person named is not there.
    NotFound { what: String },
    /// Planned tasks only: a line break where the cursor is. The host turns it into `TypeText`; it is put in as text, so
    /// no Return is ever pressed for it.
    NewLine,
    /// Planned tasks only: open one listed folder or document the way a double-click does.
    OpenItem { target: String },
    Wait { predicate: WaitPredicate, target: Option<String>, seconds: u8 },
    Ask { reason: AskReason, candidates: Vec<String> },
    Finish { refs: Vec<String> },
    Stop { reason: StopReason },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Proposal {
    pub view: u64,
    pub verb: Verb,
    /// Display-only, untrusted; already screened (dropped when codey).
    pub note: Option<String>,
}

// ---------- strict, duplicate-detecting JSON tree ----------

#[derive(Debug)]
enum Num {
    Uint(u64),
    Other, // negative or float
}

#[derive(Debug)]
enum Strict {
    Null,
    Bool,
    Num(Num),
    Str(String),
    Arr(Vec<Strict>),
    Obj(Vec<(String, Strict)>),
}

impl Strict {
    fn depth(&self) -> usize {
        match self {
            Strict::Arr(a) => 1 + a.iter().map(Strict::depth).max().unwrap_or(0),
            Strict::Obj(o) => 1 + o.iter().map(|(_, v)| v.depth()).max().unwrap_or(0),
            _ => 0,
        }
    }
}

struct StrictVisitor;

impl<'de> Visitor<'de> for StrictVisitor {
    type Value = Strict;
    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a JSON value")
    }
    fn visit_unit<E>(self) -> Result<Strict, E> {
        Ok(Strict::Null)
    }
    fn visit_none<E>(self) -> Result<Strict, E> {
        Ok(Strict::Null)
    }
    fn visit_bool<E>(self, _: bool) -> Result<Strict, E> {
        Ok(Strict::Bool)
    }
    fn visit_u64<E>(self, v: u64) -> Result<Strict, E> {
        Ok(Strict::Num(Num::Uint(v)))
    }
    fn visit_i64<E>(self, v: i64) -> Result<Strict, E> {
        Ok(Strict::Num(if v >= 0 { Num::Uint(v as u64) } else { Num::Other }))
    }
    fn visit_f64<E>(self, _: f64) -> Result<Strict, E> {
        Ok(Strict::Num(Num::Other))
    }
    fn visit_str<E>(self, v: &str) -> Result<Strict, E> {
        Ok(Strict::Str(v.to_owned()))
    }
    fn visit_string<E>(self, v: String) -> Result<Strict, E> {
        Ok(Strict::Str(v))
    }
    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<Strict, A::Error> {
        let mut out = Vec::new();
        while let Some(v) = seq.next_element::<Strict>()? {
            out.push(v);
        }
        Ok(Strict::Arr(out))
    }
    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Strict, A::Error> {
        let mut out: Vec<(String, Strict)> = Vec::new();
        while let Some(k) = map.next_key::<String>()? {
            if out.iter().any(|(e, _)| *e == k) {
                return Err(de::Error::custom("duplicate_key"));
            }
            out.push((k, map.next_value::<Strict>()?));
        }
        Ok(Strict::Obj(out))
    }
}

impl<'de> Deserialize<'de> for Strict {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        d.deserialize_any(StrictVisitor)
    }
}

// ---------- decoding ----------

/// Decode exactly one proposal. Any deviation is a typed error; nothing is repaired.
pub fn decode_proposal(bytes: &[u8]) -> Result<Proposal, ProposalError> {
    decode(bytes, false)
}

/// `decode_proposal` for a planned task: the same strict grammar, plus `open_app` and typing `words` (a span of the
/// person's own request) in place of a value handle.
pub fn decode_planned(bytes: &[u8]) -> Result<Proposal, ProposalError> {
    decode(bytes, true)
}

fn decode(bytes: &[u8], planned: bool) -> Result<Proposal, ProposalError> {
    let tree = parse(bytes)?;
    if tree.depth() > MAX_DEPTH {
        return Err(ProposalError::BadValue);
    }
    let Strict::Obj(fields) = tree else { return Err(ProposalError::BadValue) };
    build(fields, planned)
}

/// A planned reply: one proposal, or `{"view":n,"steps":[..]}` with 1 to 3 steps that share the view. Only simple
/// acts on listed elements may be chained, since nothing else can be checked again between steps.
pub fn decode_planned_steps(bytes: &[u8]) -> Result<Vec<Proposal>, ProposalError> {
    use ProposalError as E;
    let tree = parse(bytes)?;
    let depth = tree.depth();
    let Strict::Obj(mut fields) = tree else { return Err(E::BadValue) };
    // A scroll has `steps` too: its count.
    if !fields.iter().any(|(k, v)| k == "steps" && !matches!(v, Strict::Num(_))) {
        if depth > MAX_DEPTH {
            return Err(E::BadValue);
        }
        return Ok(vec![build(fields, true)?]);
    }
    // The list adds one level around a step.
    if depth > MAX_DEPTH + 1 {
        return Err(E::BadValue);
    }
    check_keys(&fields, &["view", "steps"])?;
    let view = uint(need(&mut fields, "view")?, 1, u64::MAX)?;
    let note = take(&mut fields, "note").map(screen_note).transpose()?.flatten();
    let Strict::Arr(items) = need(&mut fields, "steps")? else { return Err(E::BadValue) };
    if items.is_empty() || items.len() > MAX_STEPS {
        return Err(E::BadValue);
    }
    let chained = items.len() > 1;
    items.into_iter().map(|item| {
        let Strict::Obj(mut step) = item else { return Err(E::BadValue) };
        if step.iter().any(|(k, _)| k == "view") {
            return Err(E::UnknownKey);
        }
        step.push(("view".into(), Strict::Num(Num::Uint(view))));
        let mut proposal = build(step, true)?;
        if chained && !matches!(proposal.verb, Verb::Click { .. } | Verb::Scroll { .. } | Verb::ReplaceField { .. }
            | Verb::TypeText { .. } | Verb::TypeWords { .. } | Verb::NewLine | Verb::OpenItem { .. } | Verb::PressKey { .. } | Verb::Wait { target: None, .. }) {
            return Err(E::BadValue);
        }
        proposal.note = proposal.note.or_else(|| note.clone());
        Ok(proposal)
    }).collect()
}

/// The size, encoding, duplicate-key and single-document checks every reply passes.
fn parse(bytes: &[u8]) -> Result<Strict, ProposalError> {
    use ProposalError as E;
    if bytes.len() > MAX_PROPOSAL_BYTES {
        return Err(E::TooLarge);
    }
    if bytes.iter().all(|b| b.is_ascii_whitespace()) {
        return Err(E::Incomplete);
    }
    if std::str::from_utf8(bytes).is_err() {
        return Err(E::MalformedJson);
    }
    let mut stream = serde_json::Deserializer::from_slice(bytes).into_iter::<Strict>();
    let tree = match stream.next() {
        Some(Ok(t)) => t,
        Some(Err(e)) => {
            return Err(if e.to_string().starts_with("duplicate_key") {
                E::DuplicateKey
            } else if e.is_eof() {
                E::Incomplete
            } else {
                E::MalformedJson
            })
        }
        None => return Err(E::Incomplete),
    };
    // Anything after the first value: another document is `multiple_proposals`,
    // other junk (fences, prose) is malformed.
    let rest = bytes[stream.byte_offset()..].trim_ascii_start();
    if !rest.is_empty() {
        return Err(if rest[0] == b'{' { E::MultipleProposals } else { E::MalformedJson });
    }
    Ok(tree)
}

type Fields = Vec<(String, Strict)>;

fn take(fields: &mut Fields, key: &str) -> Option<Strict> {
    let i = fields.iter().position(|(k, _)| k == key)?;
    Some(fields.remove(i).1)
}

fn check_keys(fields: &Fields, allowed: &[&str]) -> Result<(), ProposalError> {
    if fields.iter().any(|(k, _)| k != "note" && !allowed.contains(&k.as_str())) {
        return Err(ProposalError::UnknownKey);
    }
    Ok(())
}

fn need(fields: &mut Fields, key: &str) -> Result<Strict, ProposalError> {
    take(fields, key).ok_or(ProposalError::MissingKey)
}

fn uint(v: Strict, min: u64, max: u64) -> Result<u64, ProposalError> {
    match v {
        Strict::Num(Num::Uint(n)) if n >= min && n <= max => Ok(n),
        _ => Err(ProposalError::BadValue),
    }
}

fn text(v: Strict) -> Result<String, ProposalError> {
    match v {
        Strict::Str(s) if !s.is_empty() => Ok(s),
        _ => Err(ProposalError::BadValue),
    }
}

/// `^e[1-9][0-9]{0,3}$`
pub fn is_element_ref(s: &str) -> bool {
    id_like(s, b'e', 4)
}
/// `^w[1-9][0-9]{0,2}$`
pub fn is_window_ref(s: &str) -> bool {
    id_like(s, b'w', 3)
}
/// `^v[1-9][0-9]{0,2}$`
pub fn is_value_handle(s: &str) -> bool {
    id_like(s, b'v', 3)
}
fn id_like(s: &str, lead: u8, max_digits: usize) -> bool {
    let b = s.as_bytes();
    b.len() >= 2
        && b.len() <= 1 + max_digits
        && b[0] == lead
        && (b'1'..=b'9').contains(&b[1])
        && b[2..].iter().all(u8::is_ascii_digit)
}

fn element_ref(v: Strict) -> Result<String, ProposalError> {
    let s = text(v)?;
    if is_element_ref(&s) { Ok(s) } else { Err(ProposalError::BadValue) }
}

fn ref_list(v: Strict, max: usize) -> Result<Vec<String>, ProposalError> {
    let Strict::Arr(items) = v else { return Err(ProposalError::BadValue) };
    if items.len() > max {
        return Err(ProposalError::BadValue);
    }
    items.into_iter().map(element_ref).collect()
}

enum Spot {
    Ref(String),
    At([u32; 2]),
}

/// Exactly one of `ref` / `at` (a screenshot pixel).
fn spot(f: &mut Fields) -> Result<Spot, ProposalError> {
    match (take(f, "ref"), take(f, "at")) {
        (Some(_), Some(_)) => Err(ProposalError::BadValue),
        (None, None) => Err(ProposalError::MissingKey),
        (Some(r), None) => Ok(Spot::Ref(element_ref(r)?)),
        (None, Some(a)) => Ok(Spot::At(int_array::<2>(a, 2)?)),
    }
}

fn int_array<const N: usize>(v: Strict, min_from: usize) -> Result<[u32; N], ProposalError> {
    let Strict::Arr(items) = v else { return Err(ProposalError::BadValue) };
    if items.len() != N {
        return Err(ProposalError::BadValue);
    }
    let mut out = [0u32; N];
    for (i, item) in items.into_iter().enumerate() {
        let min = if i >= min_from { 1 } else { 0 };
        out[i] = uint(item, min, u32::MAX as u64)? as u32;
    }
    Ok(out)
}

fn en<T: Copy>(v: Strict, table: &[(&str, T)]) -> Result<T, ProposalError> {
    let Strict::Str(s) = v else { return Err(ProposalError::BadValue) };
    table.iter().find(|(n, _)| *n == s).map(|(_, t)| *t).ok_or(ProposalError::BadValue)
}

/// Every verb a proposal may name; anything else is `UnknownVerb`.
pub const PROPOSAL_VERBS: [&str; 11] = [
    "inspect", "point", "click", "scroll", "replace_field", "type_text", "press_key", "wait", "ask", "finish", "stop",
];

/// Modifier words a key combo may start with.
pub const KEY_MODIFIERS: [&str; 5] = ["cmd", "shift", "option", "ctrl", "fn"];
/// Key names a combo may end with (lowercase). Letters and digits are added by `is_key_combo`.
pub const KEY_NAMES: [&str; 33] = [
    "return", "tab", "escape", "space", "delete", "forwarddelete", "up", "down", "left", "right", "home", "end",
    "pageup", "pagedown", "minus", "equal", "leftbracket", "rightbracket", "backslash", "semicolon", "quote",
    "comma", "period", "slash", "grave", "f1", "f2", "f3", "f4", "f5", "f6", "f7", "f8",
];
const KEY_NAMES_MORE: [&str; 4] = ["f9", "f10", "f11", "f12"];

/// True for `modifier+modifier+key`, lowercase, no repeats, modifiers first, from the fixed allowlist.
/// Quit (cmd+q) and force-quit (cmd+option+escape) are never allowed. Swift twin: `LiveKeys.ucuName`.
pub fn is_key_combo(s: &str) -> bool {
    let parts: Vec<&str> = s.split('+').collect();
    let Some((key, mods)) = parts.split_last() else { return false };
    let is_key = KEY_NAMES.contains(key)
        || KEY_NAMES_MORE.contains(key)
        || (key.len() == 1 && key.as_bytes()[0].is_ascii_lowercase())
        || (key.len() == 1 && key.as_bytes()[0].is_ascii_digit());
    if !is_key || mods.len() > KEY_MODIFIERS.len() {
        return false;
    }
    let mut seen = Vec::new();
    for m in mods {
        if !KEY_MODIFIERS.contains(m) || seen.contains(m) {
            return false;
        }
        seen.push(*m);
    }
    let has = |m: &str| seen.contains(&m);
    !(*key == "q" && has("cmd")) && !(*key == "escape" && has("cmd") && has("option"))
}

/// Longest literal `type_text` may carry, in UTF-16 units.
pub const TYPE_TEXT_MAX_UNITS: usize = 4000;

/// Longest span of the person's request a planned step may type, and longest app name it may open, in characters.
/// A request is at most 1,024 characters.
pub const PLANNED_WORDS_MAX: usize = 1024;
const APP_NAME_MAX: usize = 64;
const QUESTION_MAX: usize = 160;
const NOT_FOUND_MAX: usize = 120;

/// Plain words: not blank, no control characters, within `max` characters.
fn plain_words(v: Strict, max: usize) -> Result<String, ProposalError> {
    let s = text(v)?;
    let plain = !s.trim().is_empty() && s.chars().count() <= max
        && !s.chars().any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'));
    if plain { Ok(s) } else { Err(ProposalError::BadValue) }
}

fn build(mut f: Fields, planned: bool) -> Result<Proposal, ProposalError> {
    use ProposalError as E;
    let verb_name = match need(&mut f, "verb")? {
        Strict::Str(s) => s,
        _ => return Err(E::BadValue),
    };
    let planned_only = matches!(verb_name.as_str(), "open_app" | "switch_window" | "not_found" | "new_line" | "open_item");
    if !PROPOSAL_VERBS.contains(&verb_name.as_str()) && !(planned && planned_only) {
        return Err(E::UnknownVerb);
    }
    // `ask` with a `question` is the planned-only form.
    let question = verb_name == "ask" && f.iter().any(|(k, _)| k == "question");
    if question && !planned {
        return Err(E::UnknownVerb);
    }
    // `words` stands in for `value`, never beside it.
    let words = match take(&mut f, "words") {
        None => None,
        Some(_) if !planned || !matches!(verb_name.as_str(), "replace_field" | "type_text") => return Err(E::UnknownKey),
        Some(_) if f.iter().any(|(k, _)| k == "value") => return Err(E::BadValue),
        Some(v) => Some(plain_words(v, PLANNED_WORDS_MAX)?),
    };
    let allowed: &[&str] = match verb_name.as_str() {
        "inspect" => &["view", "ref", "crop"],
        "point" => &["view", "ref", "at"],
        "click" => &["view", "ref", "at"],
        "scroll" => &["view", "ref", "at", "direction", "steps"],
        "replace_field" => &["view", "ref", "value"],
        "type_text" => &["view", "ref", "at", "value"],
        "press_key" => &["view", "keys"],
        "open_app" => &["view", "name"],
        "switch_window" => &["view", "window"],
        "not_found" => &["view", "what"],
        "new_line" => &["view"],
        "open_item" => &["view", "ref"],
        "wait" => &["view", "predicate", "ref", "seconds"],
        "ask" if question => &["view", "question"],
        "ask" => &["view", "reason", "candidates"],
        "finish" => &["view", "refs"],
        _ => &["view", "reason"],
    };
    check_keys(&f, allowed)?;
    let view = uint(need(&mut f, "view")?, 1, u64::MAX)?;
    let note = match take(&mut f, "note") {
        None => None,
        Some(v) => screen_note(v)?,
    };
    let verb = match verb_name.as_str() {
        "inspect" | "point" => {
            let alt = if verb_name == "inspect" { "crop" } else { "at" };
            let r = take(&mut f, "ref");
            let a = take(&mut f, alt);
            let target = match (r, a) {
                (Some(_), Some(_)) => return Err(E::BadValue),
                (None, None) => return Err(E::MissingKey),
                (Some(r), None) => Target::Ref(element_ref(r)?),
                (None, Some(a)) if alt == "crop" => Target::Crop(int_array::<4>(a, 2)?),
                (None, Some(a)) => Target::At(int_array::<2>(a, 2)?),
            };
            if verb_name == "inspect" { Verb::Inspect { target } } else { Verb::Point { target } }
        }
        "click" => match spot(&mut f)? {
            Spot::Ref(target) => Verb::Click { target },
            Spot::At(at) => Verb::ClickAt { at },
        },
        "scroll" => {
            let target = spot(&mut f)?;
            let direction = en(
                need(&mut f, "direction")?,
                &[("up", Direction::Up), ("down", Direction::Down)],
            )?;
            let steps = uint(need(&mut f, "steps")?, 1, if planned { PLANNED_SCROLL_MAX.into() } else { 5 })? as u8;
            match target {
                Spot::Ref(target) => Verb::Scroll { target, direction, steps },
                Spot::At(at) => Verb::ScrollAt { at, direction, steps },
            }
        }
        "open_app" => Verb::OpenApp { name: plain_words(need(&mut f, "name")?, APP_NAME_MAX)? },
        "switch_window" => {
            let window = text(need(&mut f, "window")?)?;
            if !is_window_ref(&window) {
                return Err(E::BadValue);
            }
            Verb::SwitchWindow { window }
        }
        "not_found" => Verb::NotFound { what: plain_words(need(&mut f, "what")?, NOT_FOUND_MAX)? },
        "new_line" => Verb::NewLine,
        "open_item" => Verb::OpenItem { target: element_ref(need(&mut f, "ref")?)? },
        "ask" if question => Verb::AskPerson { question: plain_words(need(&mut f, "question")?, QUESTION_MAX)? },
        "replace_field" if words.is_some() => Verb::TypeWords {
            target: Some(element_ref(need(&mut f, "ref")?)?),
            words: words.unwrap_or_default(),
            replace: true,
        },
        // Words go into a listed element or at the cursor, never at a bare pixel.
        "type_text" if words.is_some() => {
            if f.iter().any(|(k, _)| k == "at") { return Err(E::BadValue); }
            Verb::TypeWords {
                target: take(&mut f, "ref").map(element_ref).transpose()?,
                words: words.unwrap_or_default(),
                replace: false,
            }
        }
        "replace_field" => {
            let target = element_ref(need(&mut f, "ref")?)?;
            let value = text(need(&mut f, "value")?)?;
            if !is_value_handle(&value) {
                return Err(E::BadValue);
            }
            Verb::ReplaceField { target, value }
        }
        "type_text" => {
            let r = take(&mut f, "ref");
            let a = take(&mut f, "at");
            let value = text(need(&mut f, "value")?)?;
            if !is_value_handle(&value) {
                return Err(E::BadValue);
            }
            match (r, a) {
                (Some(_), Some(_)) => return Err(E::BadValue),
                (None, Some(a)) => Verb::TypeTextAt { at: int_array::<2>(a, 2)?, value },
                (r, None) => Verb::TypeText { target: r.map(element_ref).transpose()?, value },
            }
        }
        "press_key" => {
            // The same key: a Mac prints "delete" on it. It goes by one name before anything judges what it does.
            let keys = text(need(&mut f, "keys")?)?.split('+').map(|k| if k == "backspace" { "delete" } else { k }).collect::<Vec<_>>().join("+");
            if !is_key_combo(&keys) {
                return Err(E::BadValue);
            }
            Verb::PressKey { keys }
        }
        // A planned wait is only for time to pass; the next look shows what came of it.
        "wait" if planned && !f.iter().any(|(k, _)| k == "predicate" || k == "ref") => Verb::Wait {
            predicate: WaitPredicate::WindowChanged, target: None, seconds: uint(need(&mut f, "seconds")?, 1, 10)? as u8,
        },
        "wait" => {
            let predicate = en(
                need(&mut f, "predicate")?,
                &[
                    ("window_changed", WaitPredicate::WindowChanged),
                    ("element_appears", WaitPredicate::ElementAppears),
                    ("element_enabled", WaitPredicate::ElementEnabled),
                    ("value_changed", WaitPredicate::ValueChanged),
                ],
            )?;
            let seconds = uint(need(&mut f, "seconds")?, 1, 10)? as u8;
            let r = take(&mut f, "ref");
            let target = match (predicate, r) {
                (WaitPredicate::WindowChanged, None) => None,
                (WaitPredicate::WindowChanged, Some(_)) => return Err(E::BadValue),
                (_, None) => return Err(E::MissingKey),
                (_, Some(r)) => Some(element_ref(r)?),
            };
            Verb::Wait { predicate, target, seconds }
        }
        "ask" => Verb::Ask {
            reason: en(
                need(&mut f, "reason")?,
                &[
                    ("ambiguous_target", AskReason::AmbiguousTarget),
                    ("target_missing", AskReason::TargetMissing),
                    ("needs_value", AskReason::NeedsValue),
                    ("other", AskReason::Other),
                ],
            )?,
            candidates: ref_list(need(&mut f, "candidates")?, 5)?,
        },
        "finish" => Verb::Finish { refs: ref_list(need(&mut f, "refs")?, 10)? },
        _ => Verb::Stop {
            reason: en(
                need(&mut f, "reason")?,
                &[
                    ("goal_impossible", StopReason::GoalImpossible),
                    ("unsafe", StopReason::Unsafe),
                    ("user_requested", StopReason::UserRequested),
                    ("other", StopReason::Other),
                ],
            )?,
        },
    };
    Ok(Proposal { view, verb, note })
}

/// Notes are display-only. Wrong type / length / control characters are a
/// `bad_value`; text that reads like code (coordinates, ids, hex, percentages,
/// decimals) is silently dropped.
fn screen_note(v: Strict) -> Result<Option<String>, ProposalError> {
    let Strict::Str(s) = v else { return Err(ProposalError::BadValue) };
    let n = s.chars().count();
    if n == 0 || n > 120 || s.chars().any(char::is_control) {
        return Err(ProposalError::BadValue);
    }
    Ok(if has_codey_text(&s) { None } else { Some(s) })
}

/// Mirror of the app's `ShelfMessage.hasCodeyText` (no regex crate here).
pub fn has_codey_text(t: &str) -> bool {
    let c: Vec<char> = t.chars().collect();
    let is_word = |ch: char| ch.is_alphanumeric() || ch == '_';
    let n = c.len();
    let mut i = 0;
    while i < n {
        let ch = c[i];
        let boundary_before = i == 0 || !is_word(c[i - 1]);
        // Hex colour.
        if ch == '#' {
            let run = c[i + 1..].iter().take_while(|x| x.is_ascii_hexdigit()).count();
            if (3..=8).contains(&run) && c.get(i + 1 + run).map_or(true, |x| !is_word(*x)) {
                return true;
            }
        }
        // x=… / y=…
        if boundary_before && matches!(ch, 'x' | 'y') {
            let mut j = i + 1;
            while c.get(j) == Some(&' ') {
                j += 1;
            }
            if c.get(j) == Some(&'=') {
                return true;
            }
        }
        // `X 128`, `Y74`
        if boundary_before && matches!(ch, 'X' | 'Y') {
            let mut j = i + 1;
            if c.get(j) == Some(&' ') {
                j += 1;
            }
            if c.get(j).map_or(false, char::is_ascii_digit) {
                return true;
            }
        }
        // Runs of 8+ hex chars.
        if boundary_before && ch.is_ascii_hexdigit() && ch.is_ascii_lowercase() | ch.is_ascii_digit() {
            let run = c[i..].iter().take_while(|x| x.is_ascii_digit() || ('a'..='f').contains(x)).count();
            if run >= 8 && c.get(i + run).map_or(true, |x| !is_word(*x)) {
                return true;
            }
        }
        if ch.is_ascii_digit() {
            let mut j = i;
            while c.get(j).map_or(false, char::is_ascii_digit) {
                j += 1;
            }
            let digits = j - i;
            let after_int = j;
            // Decimal.
            if boundary_before && c.get(j) == Some(&'.') && c.get(j + 1).map_or(false, char::is_ascii_digit) {
                return true;
            }
            // Units, % and deg after optional single space.
            let mut k = j;
            if c.get(k) == Some(&' ') {
                k += 1;
            }
            let rest: String = c[k..].iter().take(3).collect();
            let unit = |u: &str| rest.starts_with(u) && c.get(k + u.len()).map_or(true, |x| !is_word(*x));
            if unit("px") || unit("pt") || unit("deg") {
                return true;
            }
            if c.get(k) == Some(&'%') {
                return true;
            }
            // 12×34 / 12 x 34
            if matches!(c.get(k), Some('×') | Some('x')) {
                let mut m = k + 1;
                if c.get(m) == Some(&' ') {
                    m += 1;
                }
                if c.get(m).map_or(false, char::is_ascii_digit) {
                    return true;
                }
            }
            // 12, 34 with 1–3 digit numbers
            if boundary_before && digits <= 3 {
                let mut m = after_int;
                while c.get(m) == Some(&' ') {
                    m += 1;
                }
                if c.get(m) == Some(&',') {
                    m += 1;
                    while c.get(m) == Some(&' ') {
                        m += 1;
                    }
                    let d = c[m.min(n)..].iter().take_while(|x| x.is_ascii_digit()).count();
                    if (1..=3).contains(&d) && c.get(m + d).map_or(true, |x| !is_word(*x)) {
                        return true;
                    }
                }
            }
            i = j;
            continue;
        }
        i += 1;
    }
    false
}

// ---------- binding and receipt ----------

#[derive(Clone, Debug, PartialEq, Eq, Serialize, DeriveDe)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Owner {
    ThreadTurn { turn_token: String },
    DriverSession { session: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, DeriveDe)]
#[serde(deny_unknown_fields)]
pub struct Binding {
    pub owner: Owner,
    pub planning_generation: u64,
    pub intent_revision: u64,
    pub view: u64,
    pub action_id: String,
}

fn lower_hex(s: &str, len: usize) -> bool {
    s.len() == len && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// The Live path accepts only a well-formed `driver_session` binding.
pub fn validate_binding_for_live(b: &Binding) -> Result<(), ProposalError> {
    match &b.owner {
        Owner::DriverSession { session } if lower_hex(session, 64) => {}
        _ => return Err(ProposalError::BadValue),
    }
    if !lower_hex(&b.action_id, 32) || b.view == 0 {
        return Err(ProposalError::BadValue);
    }
    Ok(())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, DeriveDe)]
#[serde(rename_all = "snake_case")]
pub enum ReceiptStatus {
    Verified,
    NoVisibleChange,
    NotChecked,
    Uncertain,
    Refused,
    Stale,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, DeriveDe)]
#[serde(deny_unknown_fields)]
pub struct Receipt {
    pub action_id: String,
    pub view: u64,
    pub status: ReceiptStatus,
    /// 0 or 1.
    pub effects: u8,
    pub detail: String,
    pub next_view: Option<u64>,
}

// ---------- observation projection (§3.2) ----------

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, DeriveDe)]
#[serde(rename_all = "snake_case")]
pub enum Withheld {
    ModalInserted,
    CaptureUnavailable,
    TargetGone,
    Occluded,
    Incoherent,
}

#[derive(Clone, Debug, PartialEq, Serialize, DeriveDe)]
#[serde(deny_unknown_fields)]
pub struct Element {
    #[serde(rename = "ref")]
    pub element_ref: String,
    pub role: String,
    pub label: String,
    pub enabled: bool,
    /// `[x, y, w, h]` in image pixels.
    pub frame: [i64; 4],
    pub value: Option<String>,
    pub actions: Vec<String>,
    /// In the list down the left edge of the window that picks what the window shows. For the Host's own judgement:
    /// never sent to a model.
    #[serde(default, skip_serializing)]
    pub sidebar: bool,
    /// It has the keyboard.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub focused: bool,
    /// A row, or a file's icon, that is selected in its list.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub selected: bool,
    /// Where the cursor is in the box that has the keyboard, when the helper could read it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caret: Option<Cursor>,
    /// That box holds lines of text and takes a line break as text, without a Return being pressed.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub lines: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, DeriveDe)]
#[serde(rename_all = "snake_case")]
pub enum Cursor {
    /// Nothing is selected: typing adds text there. An empty box counts as its end.
    Start,
    Middle,
    End,
    /// Something is selected: typing replaces that.
    Selection,
    /// All of it is selected.
    All,
}

impl Cursor {
    /// Typing here replaces nothing.
    pub fn plain(self) -> bool { matches!(self, Self::Start | Self::Middle | Self::End) }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, DeriveDe)]
#[serde(deny_unknown_fields)]
pub struct ObservationImage {
    pub format: String,
    pub base64: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, DeriveDe)]
#[serde(deny_unknown_fields)]
pub struct Observation {
    pub view: u64,
    pub scene: u64,
    pub app: String,
    pub window_title: String,
    pub image_size: [u32; 2],
    pub elements: Vec<Element>,
    pub image: Option<ObservationImage>,
    pub withheld: Option<Withheld>,
}

// ---------- model profile id (§3.7) ----------

/// Lowercase hex SHA-256 of the four fields joined by `\n`, first 32 chars.
pub fn profile_id(provider_id: &str, origin: &str, route: &str, model: &str) -> String {
    let digest = Sha256::digest([provider_id, origin, route, model].join("\n").as_bytes());
    let mut out = String::with_capacity(64);
    for b in digest {
        out.push_str(&format!("{b:02x}"));
    }
    out.truncate(32);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = include_str!("../../../docs/apexdriver/fixtures/proposals.json");

    /// The Swift helper's decoder test reads its own copy of the file; the two must never drift.
    #[test]
    fn planned_words_and_open_app_exist_only_in_a_planned_task() {
        let type_words = br#"{"verb":"type_text","view":4,"words":"jazz piano"}"#;
        let open = br#"{"verb":"open_app","view":4,"name":"System Settings"}"#;
        assert_eq!(decode_proposal(type_words), Err(ProposalError::UnknownKey));
        assert_eq!(decode_proposal(open), Err(ProposalError::UnknownVerb));
        assert_eq!(decode_planned(type_words).unwrap().verb,
            Verb::TypeWords { target: None, words: "jazz piano".into(), replace: false });
        assert_eq!(decode_planned(open).unwrap().verb, Verb::OpenApp { name: "System Settings".into() });
        let far = br#"{"verb":"scroll","view":4,"ref":"e2","direction":"down","steps":100}"#;
        assert_eq!(decode_planned(far).unwrap().verb, Verb::Scroll { target: "e2".into(), direction: Direction::Down, steps: 100 });
        let wait = Verb::Wait { predicate: WaitPredicate::WindowChanged, target: None, seconds: 4 };
        let stay = br#"{"view":4,"steps":[{"verb":"wait","seconds":4},{"verb":"click","ref":"e2"}]}"#;
        let steps: Vec<Verb> = decode_planned_steps(stay).unwrap().into_iter().map(|p| p.verb).collect();
        assert_eq!(steps, [wait.clone(), Verb::Click { target: "e2".into() }]);
        assert_eq!(decode_planned(br#"{"verb":"wait","view":4,"seconds":4}"#).unwrap().verb, wait);
        assert_eq!(decode_proposal(br#"{"verb":"wait","view":4,"seconds":4}"#), Err(ProposalError::MissingKey));
        assert_eq!(decode_planned(br#"{"verb":"wait","view":4,"seconds":11}"#), Err(ProposalError::BadValue));
        // Live on 2026-12-22: a scroll's own count was taken for a list of steps, so no planned task ever scrolled.
        assert_eq!(decode_planned_steps(far).unwrap()[0].verb, Verb::Scroll { target: "e2".into(), direction: Direction::Down, steps: 100 });
        assert_eq!(decode_proposal(far), Err(ProposalError::BadValue), "an exact command scrolls a little at a time");
        assert_eq!(decode_planned(br#"{"verb":"scroll","view":4,"ref":"e2","direction":"down","steps":101}"#), Err(ProposalError::BadValue));
        assert_eq!(decode_planned(br#"{"verb":"replace_field","view":4,"ref":"e2","words":"jazz"}"#).unwrap().verb,
            Verb::TypeWords { target: Some("e2".into()), words: "jazz".into(), replace: true });
        // Everything else keeps the strict grammar.
        for (bad, why) in [
            (r#"{"verb":"type_text","view":4,"words":"a","value":"v1"}"#, ProposalError::BadValue),
            (r#"{"verb":"type_text","view":4,"words":"a\nb"}"#, ProposalError::BadValue),
            (r#"{"verb":"type_text","view":4,"words":"  "}"#, ProposalError::BadValue),
            (r#"{"verb":"type_text","view":4,"at":[3,4],"words":"a"}"#, ProposalError::BadValue),
            (r#"{"verb":"replace_field","view":4,"words":"a"}"#, ProposalError::MissingKey),
            (r#"{"verb":"click","view":4,"ref":"e1","words":"a"}"#, ProposalError::UnknownKey),
            (r#"{"verb":"open_app","view":4}"#, ProposalError::MissingKey),
            (r#"{"verb":"open_app","view":4,"name":"Notes","ref":"e1"}"#, ProposalError::UnknownKey),
            (r#"{"verb":"run_shell","view":4}"#, ProposalError::UnknownVerb),
        ] {
            assert_eq!(decode_planned(bad.as_bytes()), Err(why), "{bad}");
        }
        assert_eq!(decode_planned(br#"{"verb":"click","view":21,"ref":"e12"}"#),
            decode_proposal(br#"{"verb":"click","view":21,"ref":"e12"}"#));
    }

    #[test]
    fn window_and_question_verbs_exist_only_in_a_planned_task() {
        for (doc, verb) in [
            (r#"{"verb":"switch_window","view":4,"window":"w3"}"#, Verb::SwitchWindow { window: "w3".into() }),
            (r#"{"verb":"ask","view":4,"question":"Which report: A or B?"}"#,
                Verb::AskPerson { question: "Which report: A or B?".into() }),
            (r#"{"verb":"not_found","view":4,"what":"Budget 2027.pdf"}"#, Verb::NotFound { what: "Budget 2027.pdf".into() }),
            (r#"{"verb":"new_line","view":4}"#, Verb::NewLine),
            (r#"{"verb":"open_item","view":4,"ref":"e12"}"#, Verb::OpenItem { target: "e12".into() }),
        ] {
            assert_eq!(decode_planned(doc.as_bytes()).unwrap().verb, verb, "{doc}");
            assert_eq!(decode_planned_steps(doc.as_bytes()).unwrap()[0].verb, verb, "{doc}");
            assert_eq!(decode_proposal(doc.as_bytes()), Err(ProposalError::UnknownVerb), "{doc}");
        }
        assert!(matches!(decode_planned(br#"{"verb":"ask","view":4,"reason":"other","candidates":[]}"#).unwrap().verb,
            Verb::Ask { .. }));
        let long_question = format!(r#"{{"verb":"ask","view":4,"question":"{}"}}"#, "a".repeat(161));
        let long_what = format!(r#"{{"verb":"not_found","view":4,"what":"{}"}}"#, "a".repeat(121));
        for bad in [long_question.as_str(), long_what.as_str(), r#"{"verb":"ask","view":4,"question":"a\nb"}"#,
            r#"{"verb":"not_found","view":4,"what":"a\u0007"}"#, r#"{"verb":"switch_window","view":4,"window":"w0"}"#] {
            assert_eq!(decode_planned(bad.as_bytes()), Err(ProposalError::BadValue), "{bad}");
        }
        assert!(is_window_ref("w999") && !is_window_ref("w1000") && !is_window_ref("e1"));
    }

    #[test]
    fn planned_step_lists_are_short_and_simple() {
        let click = r#"{"verb":"click","ref":"e1"}"#;
        let list = |steps: &[&str]| decode_planned_steps(format!(r#"{{"view":1,"steps":[{}]}}"#, steps.join(",")).as_bytes());
        for n in 1..=3 {
            let got = list(&vec![click; n]).unwrap();
            assert_eq!(got.len(), n);
            assert!(got.iter().all(|p| p.view == 1 && p.verb == Verb::Click { target: "e1".into() }));
        }
        assert_eq!(list(&[]), Err(ProposalError::BadValue));
        assert_eq!(list(&[click; 4]), Err(ProposalError::BadValue));
        // One step may be anything planned; a chain may not.
        for alone in [r#"{"verb":"click","at":[3,4]}"#, r#"{"verb":"finish","refs":[]}"#,
            r#"{"verb":"ask","question":"Which?"}"#, r#"{"verb":"open_app","name":"Notes"}"#] {
            assert!(list(&[alone]).is_ok(), "{alone}");
            assert_eq!(list(&[click, alone]), Err(ProposalError::BadValue), "{alone}");
        }
        assert_eq!(list(&[r#"{"verb":"click","view":1,"ref":"e1"}"#]), Err(ProposalError::UnknownKey));
        assert_eq!(list(&[r#"{"verb":"click","ref":"e1","ref":"e2"}"#]), Err(ProposalError::DuplicateKey));
        assert_eq!(decode_proposal(br#"{"view":1,"steps":[{"verb":"click","ref":"e1"}]}"#), Err(ProposalError::MissingKey));
    }

    #[test]
    fn swift_fixture_copy_is_byte_identical() {
        const SWIFT: &str =
            include_str!("../../../computer-helper/spike/Tests/SpikeCoreTests/Fixtures/proposals.json");
        assert_eq!(FIXTURE.as_bytes(), SWIFT.as_bytes());
    }

    #[test]
    fn fixture_cases() {
        let cases: Vec<serde_json::Value> = serde_json::from_str(FIXTURE).unwrap();
        assert!(cases.len() >= 40, "fixture needs ≥ 40 cases, has {}", cases.len());
        for c in &cases {
            let name = c["name"].as_str().unwrap();
            let input = c["input"].as_str().unwrap();
            let expect = c["expect"].as_str().unwrap();
            let got = match decode_proposal(input.as_bytes()) {
                Ok(_) => "ok",
                Err(e) => e.code(),
            };
            assert_eq!(got, expect, "case {name}");
        }
    }

    #[test]
    fn fixture_covers_every_error_code() {
        let cases: Vec<serde_json::Value> = serde_json::from_str(FIXTURE).unwrap();
        for code in [
            "ok", "malformed_json", "duplicate_key", "unknown_verb", "unknown_key", "missing_key",
            "bad_value", "too_large", "multiple_proposals", "incomplete",
        ] {
            assert!(cases.iter().any(|c| c["expect"] == code), "no fixture for {code}");
        }
    }

    #[test]
    fn click_decodes_to_typed_proposal() {
        let p = decode_proposal(br#"{"verb":"click","view":21,"ref":"e12","note":"Opening the row"}"#).unwrap();
        assert_eq!(p.view, 21);
        assert_eq!(p.verb, Verb::Click { target: "e12".into() });
        assert_eq!(p.note.as_deref(), Some("Opening the row"));
    }

    #[test]
    fn type_text_and_press_key_decode() {
        let p = decode_proposal(br#"{"verb":"type_text","view":4,"value":"v2"}"#).unwrap();
        assert_eq!(p.verb, Verb::TypeText { target: None, value: "v2".into() });
        let p = decode_proposal(br#"{"verb":"type_text","view":4,"ref":"e3","value":"v1"}"#).unwrap();
        assert_eq!(p.verb, Verb::TypeText { target: Some("e3".into()), value: "v1".into() });
        let p = decode_proposal(br#"{"verb":"press_key","view":4,"keys":"cmd+t"}"#).unwrap();
        assert_eq!(p.verb, Verb::PressKey { keys: "cmd+t".into() });
        for (sent, meant) in [("backspace", "delete"), ("cmd+backspace", "cmd+delete"), ("cmd+shift+backspace", "cmd+shift+delete")] {
            let sent = format!(r#"{{"verb":"press_key","view":1,"keys":"{sent}"}}"#);
            assert_eq!(decode_proposal(sent.as_bytes()).unwrap().verb, Verb::PressKey { keys: meant.into() });
        }
    }

    #[test]
    fn key_allowlist_rejects_junk() {
        for ok in ["return", "tab", "escape", "cmd+t", "cmd+shift+n", "down", "space", "delete", "cmd+a", "fn+f5", "ctrl+option+left", "a", "7", "f12"] {
            assert!(is_key_combo(ok), "{ok}");
        }
        for bad in ["", "+", "cmd+", "cmd+rm -rf", "cmd+t; ls", "Cmd+T", "cmd+cmd+t", "t+cmd", "cmd+q", "shift+cmd+q", "cmd+option+escape",
            "super+t", "cmd+tt", "cmd + t", "cmd+return+tab", "return\n", "f13", "cmd+shift+option+ctrl+fn+x+y"] {
            assert!(!is_key_combo(bad), "{bad:?}");
        }
    }

    #[test]
    fn codey_note_is_dropped_not_an_error() {
        for note in ["Clicking at 12, 40", "Moving 30%", "Zoom 1.5", "Color #ff00aa", "x = 4", "id 0123456789abcdef", "12 px wide"] {
            let doc = format!(r#"{{"verb":"click","view":1,"ref":"e1","note":"{note}"}}"#);
            let p = decode_proposal(doc.as_bytes()).unwrap();
            assert_eq!(p.note, None, "{note}");
        }
        assert!(!has_codey_text("Opening the second row"));
        assert!(!has_codey_text("Step 2 of 3"));
    }

    #[test]
    fn duplicate_key_nested_is_detected() {
        let e = decode_proposal(br#"{"verb":"finish","view":1,"refs":[],"note":"a","note":"b"}"#);
        assert_eq!(e, Err(ProposalError::DuplicateKey));
    }

    #[test]
    fn thread_turn_binding_rejected_by_live() {
        let doc = r#"{"owner":{"kind":"thread_turn","turn_token":"abc"},"planning_generation":1,"intent_revision":1,"view":1,"action_id":"00000000000000000000000000000000"}"#;
        let b: Binding = serde_json::from_str(doc).unwrap();
        assert_eq!(validate_binding_for_live(&b), Err(ProposalError::BadValue));
    }

    #[test]
    fn driver_session_binding_validates() {
        let doc = format!(
            r#"{{"owner":{{"kind":"driver_session","session":"{}"}},"planning_generation":7,"intent_revision":3,"view":21,"action_id":"{}"}}"#,
            "a".repeat(64),
            "0".repeat(32)
        );
        let b: Binding = serde_json::from_str(&doc).unwrap();
        assert_eq!(validate_binding_for_live(&b), Ok(()));
        let mut bad = b.clone();
        bad.action_id = "ABC".into();
        assert!(validate_binding_for_live(&bad).is_err());
        let mut bad = b.clone();
        bad.view = 0;
        assert!(validate_binding_for_live(&bad).is_err());
        let mut bad = b;
        bad.owner = Owner::DriverSession { session: "A".repeat(64) };
        assert!(validate_binding_for_live(&bad).is_err());
    }

    #[test]
    fn binding_rejects_unknown_keys() {
        let doc = format!(
            r#"{{"owner":{{"kind":"driver_session","session":"{}"}},"planning_generation":7,"intent_revision":3,"view":21,"action_id":"{}","extra":1}}"#,
            "a".repeat(64),
            "0".repeat(32)
        );
        assert!(serde_json::from_str::<Binding>(&doc).is_err());
    }

    #[test]
    fn receipt_round_trips_with_exact_keys() {
        let doc = r#"{"action_id":"x","view":21,"status":"no_visible_change","effects":1,"detail":"selection_changed","next_view":null}"#;
        let r: Receipt = serde_json::from_str(doc).unwrap();
        assert_eq!(r.status, ReceiptStatus::NoVisibleChange);
        let v: serde_json::Value = serde_json::to_value(&r).unwrap();
        assert_eq!(v, serde_json::from_str::<serde_json::Value>(doc).unwrap());
        assert!(serde_json::from_str::<Receipt>(&doc.replace("verified", "other").replace("no_visible_change", "other")).is_err());
    }

    #[test]
    fn observation_round_trips() {
        let doc = r#"{"view":21,"scene":4,"app":"Calculator","window_title":"Calculator","image_size":[1024,640],"elements":[{"ref":"e1","role":"AXButton","label":"7","enabled":true,"frame":[12,300,60,48],"value":null,"actions":["press"]}],"image":{"format":"jpeg","base64":"AA=="},"withheld":null}"#;
        let o: Observation = serde_json::from_str(doc).unwrap();
        assert_eq!(o.elements[0].element_ref, "e1");
        assert_eq!(
            serde_json::to_value(&o).unwrap(),
            serde_json::from_str::<serde_json::Value>(doc).unwrap()
        );
        let w = doc.replace(r#""withheld":null"#, r#""withheld":"modal_inserted""#);
        assert_eq!(serde_json::from_str::<Observation>(&w).unwrap().withheld, Some(Withheld::ModalInserted));
    }

    #[test]
    fn profile_id_is_stable_32_hex_and_field_sensitive() {
        let a = profile_id("OPENAI_API_KEY", "https://api.openai.com", "responses", "gpt-x");
        assert_eq!(a.len(), 32);
        assert!(lower_hex(&a, 32));
        assert_eq!(a, profile_id("OPENAI_API_KEY", "https://api.openai.com", "responses", "gpt-x"));
        assert_ne!(a, profile_id("OPENAI_API_KEY", "https://api.openai.com", "chat_completions", "gpt-x"));
        // Known vector: sha256("a\nb\nc\nd")[..32]
        let want = {
            let d = Sha256::digest(b"a\nb\nc\nd");
            d.iter().map(|b| format!("{b:02x}")).collect::<String>()[..32].to_string()
        };
        assert_eq!(profile_id("a", "b", "c", "d"), want);
    }

    #[test]
    fn ref_and_handle_patterns() {
        for ok in ["e1", "e9999", "e10"] { assert!(is_element_ref(ok), "{ok}"); }
        for bad in ["e0", "e01", "e10000", "E1", "e", "x1", "e1a", ""] { assert!(!is_element_ref(bad), "{bad}"); }
        for ok in ["v1", "v999"] { assert!(is_value_handle(ok)); }
        for bad in ["v0", "v1000", "e1"] { assert!(!is_value_handle(bad)); }
    }
}
