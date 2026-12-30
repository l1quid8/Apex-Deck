//! Session state. `Preview` is the ordered, bound command state machine from
//! PR 1 (now with the §3.4 operations); `Core` is the part the decision task
//! shares with the session loop. Nothing here does I/O.
use super::decision::{Deps, Receipt, ReceiptStatus};
use super::protocol::Command;
use ring::rand::{SecureRandom, SystemRandom};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::oneshot;

mod field_state;
mod guarded;
pub(super) use field_state::FieldState;
mod inventory;
mod item_source;
pub(super) use item_source::ItemSource;
mod menu;
mod web_source;
pub(super) use web_source::WebSource;
pub(super) use guarded::GuardedEdit;
pub(super) use inventory::Count as InventoryCount;
pub(super) use menu::DocumentMenu;

/// Only for recognizing potential preconditions in already masked text.
/// Punctuation can separate a subject and its predicate, but can never
/// make an unsupported command eligible for a native action.
pub(super) fn condition_clauses(text: &str) -> impl Iterator<Item = Vec<&str>> {
    text.split([',', '.', ':', ';', '!', '?', '\n', '—']).map(|part| {
        part.split(|c: char| !c.is_alphanumeric()).filter(|s| !s.is_empty()).collect()
    })
}

pub(super) const MAX_EFFECTS: u32 = 20;
pub(super) const MAX_EFFECTS_AUTOPILOT: u32 = 300;
pub(super) const MAX_SESSION: Duration = Duration::from_secs(600);
pub(super) const CUE_WINDOW: Duration = Duration::from_secs(30);

#[derive(PartialEq, Eq, Clone, Copy, Debug)]
pub(super) enum Phase {
    Reserved,
    Ready,
    Paused,
    Ended,
}

/// What the session loop must do after an accepted command.
#[derive(Debug, PartialEq)]
pub(super) enum Effect {
    Consent,
    Goal { text: String, app: Option<TargetHint> },
    Onset,
    /// pause or mute: same fences as onset, plus a phase event for pause.
    Interrupt,
    Resume,
    Continue,
    /// The text field opened over a task.
    Typing,
    Dial { view: u64, target: String, op: String, value: Option<f64> },
    Rects(Vec<[i64; 4]>),
    PanelReadback { id: String, rects: Vec<[i64; 4]> },
    VoiceToken(String),
}

/// The app the person was in when they pressed Option+Space. Each goal asks the helper to bind it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct TargetHint {
    pub pid: u32,
    pub bundle: String,
    pub window: Option<u32>,
    /// With `window`: bind exactly that window or refuse, never another window of the app.
    pub exact: bool,
}

pub(super) struct Cue {
    pub action_id: String,
    pub published: bool,
    /// The whole question fits the shelf of an app that never says when a question is on screen.
    pub fits_unseen: bool,
    pub deadline: Instant,
    pub answer: Option<oneshot::Sender<bool>>,
}

/// The page handoff and its validated follow-up travel together.
pub(super) struct PagePlan {
    pub nav: super::navigation::Navigation,
    pub rest: Option<Goal>,
}

/// An app to bring forward, then (optionally) the rest of the goal. `full` is the whole request
/// as an ordinary goal, used when no installed app has that name.
#[derive(Clone)]
pub(super) struct LaunchPlan {
    pub app: String,
    /// A named conversation can use a negative lookup to disambiguate
    /// its name. A positive lookup never grants permission to launch.
    pub destination_only: bool,
    /// A known browser or file-list destination cannot be substituted by a namesake.
    pub expected_bundle: Option<&'static str>,
    pub rest: Option<Goal>,
    pub full: Option<Goal>,
}

#[derive(Clone)]
pub(super) struct Goal {
    /// Native-only edits bind the condition and the write together. Neither
    /// literal is ever available as a planner's writable handle.
    pub guarded: Option<GuardedEdit>,
    pub field_state: Option<FieldState>,
    /// Goal text with literals already replaced by value handles.
    pub text: String,
    pub handles: HashMap<String, String>,
    /// A direct typing command permits only one replacement in this field.
    pub field: Option<String>,
    /// "…in the message box and press enter": the next step, in the person's own words. It runs as a
    /// goal of its own once the field edit is verified, so the edit itself stays one checked replacement.
    pub then: Option<String>,
}

impl Goal {
    /// A selection is an existing nonempty range, never a field name.
    pub(super) fn selection_only(&self) -> bool {
        let text = self.text.trim().trim_end_matches('.').to_ascii_lowercase();
        let words: Vec<_> = text.split_whitespace().collect();
        self.field.is_none() && self.then.is_none() && self.handles.len() == 1
            && self.handles.contains_key("v1")
            && GuardedEdit::selection_action(&words)
    }

    pub(super) fn cursor_only(&self) -> bool {
        let text = self.text.strip_suffix(" without pressing Return").unwrap_or(&self.text);
        let (text, tail) = text.split_once(", then ").unwrap_or((text, ""));
        let mut words = text.strip_suffix('.').unwrap_or(text).split_whitespace();
        self.field.is_none() && self.then.is_none() && self.handles.len() == 1
            && self.handles.contains_key("v1") && words.next().is_some_and(|w| w.eq_ignore_ascii_case("type"))
            && words.next() == Some("v1") && words.next().is_none()
            && !Self::explicit_step(Self::clause(&tail.to_ascii_lowercase()))
    }

    pub(super) fn parse(text: &str) -> Option<Self> {
        if DocumentMenu::unsupported(text) { return None; }
        if WebSource::requested(text) || ItemSource::requested(text) {
            let (masked, _) = super::protocol::extract_literals(text);
            let lower = masked.trim().to_ascii_lowercase();
            if WebSource::split(&lower).is_some_and(|(_,action)| WebSource::requested(action)) {
                return None;
            }
            // Preserve compound context, e.g. a prior page in the
            // browser's history. Admission must prove the whole request.
            let goal = Self::parse_command(text)?;
            return (goal.text.trim() == masked.trim() && goal.field.is_none() && goal.then.is_none()
                && goal.guarded.is_none()).then_some(goal);
        }
        if FieldState::requested(text) { return FieldState::parse(text); }
        // A polite lead-in must not turn a named edit into a generic
        // plan. Remove it only for an intact, independently bound field.
        let request = text.trim();
        if request.get(..7).is_some_and(|s| s.eq_ignore_ascii_case("please ")) {
            let rest = request[7..].trim_start();
            let (masked, _) = super::protocol::extract_literals(rest);
            if Self::masked_field(&masked.to_ascii_lowercase()) {
                if text.chars().any(char::is_control) || text.contains(['\u{2028}', '\u{2029}']) {
                    return None;
                }
                let field = Self::parse(rest)?;
                return (field.field.is_some() && field.then.is_none() && field.guarded.is_none()
                    && field.handles.len() == 1).then_some(field);
            }
        }
        // Detect a count before edit_clause or dictation can discard a
        // trailing condition. Only the intact named operation is eligible.
        if InventoryCount::requested(text) {
            let (clean, _) = super::protocol::extract_literals(text);
            let lower = clean.trim().to_ascii_lowercase();
            let (Some(_), _) = InventoryCount::split(&lower).ok()? else { return None };
            let goal = Self::parse_command(text)?;
            return (goal.text.trim() == clean.trim() && goal.field.is_none()
                && goal.then.is_none() && goal.guarded.is_none()).then_some(goal);
        }
        // A trailing condition can look like commentary after a quoted
        // edit. Resolve the complete instruction before splitting clauses.
        if let Some(edit) = GuardedEdit::parse(text).ok()? {
            return Some(Self {
                field_state: None, guarded: Some(edit), text: "Edit the focused document".into(),
                handles: HashMap::new(), field: None, then: None,
            });
        }
        // Parse explicit no-send instructions outside both forms of a draft edit.
        // If the remaining words do not describe a single edit, decline to plan.
        let body = text.trim();
        let lower = body.to_ascii_lowercase();
        if lower.split_whitespace().next().is_some_and(|verb| matches!(verb, "type" | "replace")) {
            let lower = lower.trim_end_matches(['.', '!', '?']);
            if let Some(before) = lower.strip_suffix(" at the cursor") {
                let edit = Self::parse_command(body.get(..before.len())?.trim_end())?;
                return edit.cursor_only().then_some(edit);
            }
            if let Some(result) = Self::edit_clause(body, lower) { return result; }
            if let Some((before,no_return)) = Self::no_submission(lower) {
                let prefix = body[..before.len()].trim_end_matches([',', ' ']);
                let mut goal = Self::parse_command(prefix)?;
                if goal.field.is_some() && goal.then.is_none() {
                    goal.text.push_str(if no_return { " without pressing Return" } else { " without submitting" });
                    return Some(goal);
                }
                return goal.cursor_only().then_some(goal);
            }
            // A longer restriction must not disappear into an unquoted cursor
            // literal. Quoted data is opaque, even when it contains a command.
            if !body.contains(['"', '“', '”']) && Self::restricted_input(lower) {
                return None;
            }
        }
        Self::parse_command(text)
    }

    /// A single dictated value may itself describe a change. Ask the
    /// ordinary command parser where the payload ends. Excluding quotes
    /// also prevents this classification from entering its unwrap path.
    fn whole_spoken_value(request: &str, words: &[&str]) -> bool {
        if request.contains(['"', '“', '”']) || words.iter().any(|w| {
            Self::condition_marker(w) || matches!(*w, "then" | "but" | "and")
        }) {
            return false;
        }
        // The ordinary search parser preserves an explicit site outside
        // the payload. The value handle need not be the last word.
        let parsed = Self::searching(request, request.trim())
            .unwrap_or_else(|| Self::parse_command(request));
        parsed.is_some_and(|g| {
            g.guarded.is_none() && g.field.is_none() && g.then.is_none()
                && g.handles.len() == 1 && g.handles.contains_key("v1")
                && !g.text.contains(", then ")
        })
    }

    /// A complete, independently recognized single-field destination
    /// isn't the source of an unrelated tab or folder operation. Preserve
    /// the whole payload and fail closed on any ambiguous trailing words.
    fn condition_subject(masked: &str) -> &str {
        let body = masked.trim().strip_prefix("please ").unwrap_or(masked.trim());
        let Some(rest) = body.strip_prefix("type ") else { return masked };
        let Some(edit) = Self::spoken_field(rest) else { return masked };
        let Some(value) = edit.handles.get("v1") else { return masked };
        let Some(tail) = rest.strip_prefix(value) else { return masked };
        if edit.then.is_some() || !Self::masked_field(&format!("type v1{tail}"))
            || tail.split_whitespace().any(|word| matches!(word,
                "has" | "have" | "is" | "are" | "was" | "were" | "before" | "after" | "unless"))
        {
            return masked;
        }
        &body[..body.len()-tail.len()]
    }

    /// A callback to open a different app must not run before we know
    /// that its trailing clause is an action rather than a restriction.
    /// Inspect the actual split made by either handoff parser. Quoted
    /// values, including a complete sentence after "type", are opaque.
    pub(super) fn qualified_handoff(tail: &str) -> bool {
        let (masked, _) = super::protocol::extract_literals(tail);
        let lower = masked.to_ascii_lowercase();
        // A click name or dictated operand can swallow a subordinate
        // clause. Check the raw words before creating any value handle.
        let body = lower.trim().trim_end_matches(['.', '!', '?']);
        body.is_empty() || body.contains([',', ';', ':', '“', '”', '"'])
            || body.chars().any(char::is_control)
            || Self::delayed_step(body) || FieldState::ambiguous_payload(body)
            || super::decision::restricted_handoff(body)
            || body.split(|c: char| !c.is_alphanumeric()).any(|word| {
                Self::condition_marker(word) || matches!(word,
                    "with" | "under" | "provided" | "assuming" | "once" | "only" | "but")
            })
    }

    fn condition_marker(word: &str) -> bool {
        matches!(word, "if" | "unless" | "when" | "given" | "while")
    }

    /// Classify a complete edit of one named field. This can exclude a
    /// label from condition detection, never authorize a write. In
    /// particular a second destination or clause is not part of a label.
    fn masked_field(masked: &str) -> bool {
        let body = masked.trim().trim_end_matches(['.', '!', '?']);
        let prefix = Self::no_submission(body).map_or(body, |(s, _)| s);
        let words = prefix.split_whitespace().collect::<Vec<_>>();
        let name = match words.as_slice() {
            ["type", value, place @ ("in" | "on" | "inside" | "into"), label @ ..]
                if value.chars().all(char::is_alphanumeric) => {
                    match label {
                        ["the" | "my" | "that" | "this", name @ ..] => name,
                        name if *place == "into" => name,
                        _ => return false,
                    }
                }
            ["replace", "the", label @ .., "with", "v1"] => label,
            _ => return false,
        };
        let Some((_, label)) = name.split_last() else { return false };
        Self::named_box(&name.join(" ")) && label.iter().all(|w| {
            w.chars().all(char::is_alphabetic) && !Self::destination(w) && !Self::condition_marker(w)
                && !matches!(*w, "with" | "then" | "and" | "under" | "within") && !Self::box_role(w)
        })
    }

    /// Share only the boundary of the existing prohibition. Classification
    /// of a named field must never remove this restriction from the request.
    fn no_submission(lower: &str) -> Option<(&str,bool)> {
        for suffix in ["without submitting", "without sending", "without pressing enter", "without pressing return",
                       "don't press enter", "don't press return", "don’t press enter", "don’t press return",
                       "never press enter", "never press return", "never submit", "never send",
                       "dont press enter", "dont press return", "don’t submit", "don’t send",
                       "do not press enter", "do not press return", "don't submit", "do not submit", "don't send", "do not send"] {
            let Some(before) = lower.strip_suffix(suffix) else { continue };
            if before.is_empty() { return Some(("", suffix.ends_with("enter") || suffix.ends_with("return"))); }
            if !before.ends_with([' ', ',']) { continue; }
            let before = before.trim_end_matches([',', ' ']);
            let before = before.strip_suffix(" please").unwrap_or(before);
            let before = before.strip_suffix(" and").or_else(|| before.strip_suffix(" but")).unwrap_or(before);
            return Some((before.trim_end_matches([',',' ']),suffix.ends_with("enter") || suffix.ends_with("return")));
        }
        None
    }

    /// A quoted edit already has an unambiguous end. Accept a complete
    /// draft-only clause or keep an explicit action for ordered admission.
    /// Never discard an unknown condition as trailing commentary.
    /// For dictation, keep ordinary conjunctions ("bread and butter") in v1.
    fn edit_clause(body: &str, lower: &str) -> Option<Option<Self>> {
        let (masked, literals) = super::protocol::extract_literals(lower);
        let voice = literals.is_empty();
        let quoted_end = masked.split_once("v1").and_then(|(lead, rest)| {
            let edit = lead.trim() == "type" || (lead.starts_with("replace the ") && lead.ends_with(" with "));
            (!voice && edit && !Self::destination(rest) && !rest.trim().is_empty()).then_some(lead.len() + 2)
        });
        // A field follows the quoted value in “type … into Note”. Find its
        // boundary separately. Skip commas that are part of spoken text.
        let at = quoted_end.or_else(|| {
            [" and ", " then ", " but ", ", ", ". ", " — ", " - ", " without "].iter()
                .flat_map(|join| masked.match_indices(join).map(|(i, _)| i))
                .filter(|&i| {
                    if !voice { return masked[..i].split_whitespace().any(|s| s == "v1"); }
                    let clause = Self::clause(&masked[i..]);
                    Self::deferred(clause) || Self::explicit_step(clause)
                })
                .min()
        })?;
        let tail = Self::clause(&masked[at..]);
        if Self::explicit_step(tail) {
            if Self::restricted_input(tail) || Self::delayed_step(tail) { return Some(None); }
            return None;
        }
        if literals.len() > 1 { return Some(None); }
        // A location after this boundary belongs to the instruction. Dropping
        // it could turn a named edit into typing in whichever app has focus.
        if Self::destination(tail) { return Some(None); }
        let prohibited = Self::restricted_input(tail);
        if !voice {
            let clause = tail.trim_end_matches(['.', '!', '?']);
            let restriction = clause.strip_suffix(" it").unwrap_or(clause);
            let no_send = Self::no_submission(restriction).is_some_and(|(prefix,_)| prefix.is_empty());
            if !(no_send || clause == "as a draft" || Self::deferred(clause)) {
                // Preserve an intact prohibition only for the existing
                // no-action explanation. Never keep a runnable prefix.
                if prohibited {
                    return Some(Self::parse_command(body).filter(|g| {
                        g.field.is_none() && g.then.is_none() && g.guarded.is_none()
                            && matches!(super::decision::read_request(&g.text,&g.handles),
                                super::decision::Request::Draft)
                    }));
                }
                return Some(None);
            }
        }
        // Only one literal, entirely before the joiner. Byte offsets measured
        // from the end therefore survive replacement of that literal with v1.
        let cut = lower.len().checked_sub(masked.len() - at)?;
        let raw = body.get(..cut)?.trim_end_matches([',', ' ']);
        if !voice && super::protocol::extract_literals(raw).1.len() != 1 { return Some(None); }
        let Some(mut edit) = Self::parse_command(raw) else { return Some(None) };
        if edit.then.is_some() || !(edit.field.is_some() || edit.cursor_only()) { return Some(None); }
        if prohibited && (tail.contains("enter") || tail.contains("return")) {
            edit.text.push_str(" without pressing Return");
        } else if edit.field.is_some() {
            edit.text.push_str(" without submitting");
        }
        Some(Some(edit))
    }

    fn clause(text: &str) -> &str {
        let text = text.trim_start_matches(|c: char| c.is_whitespace() || matches!(c, ',' | '.' | '-' | '—' | '–'));
        let text = text.strip_prefix("and ").or_else(|| text.strip_prefix("but ")).unwrap_or(text);
        let text = text.strip_prefix("then ").unwrap_or(text);
        text.strip_prefix("please ").unwrap_or(text).trim_start()
    }

    fn destination(tail: &str) -> bool {
        let mut words = tail.split_whitespace().peekable();
        while let Some(word) = words.next() {
            match word {
                "in" | "into" | "inside" => return true,
                "on" if !matches!(words.peek(), Some(&"pressing" | &"hitting" | &"sending" | &"submitting")) => return true,
                // A timing restriction ("never at any point") isn't a field.
                "at" if words.peek() != Some(&"any") => return true,
                "to" if !matches!(words.peek(), Some(&"press" | &"hit" | &"send" | &"submit")) => return true,
                _ => {}
            }
        }
        false
    }

    fn explicit_step(clause: &str) -> bool {
        matches!(clause.split_whitespace().next(), Some("press" | "hit" | "send" | "submit" | "click" | "tap" | "search"))
    }

    fn deferred(clause: &str) -> bool {
        // Only whole, terminal phrases delimit unquoted text. "Wait for me"
        // or "keep me posted" can be the person's actual words.
        let words: Vec<_> = clause.trim_end_matches(['.', '!', '?']).split_whitespace().take(7).collect();
        matches!(words.as_slice(), ["wait"] | ["hold", "off"] | ["leave", "it", "unsent"]
            | ["keep" | "save", "it", "as", "a", "draft"] | ["save", "it", "for", "later"]
            | ["save", "as", "draft"] | ["save", "as", "a", "draft"]
            | ["hold", "off", "on" | "from", "pressing" | "hitting", "enter" | "return"]
            | ["hold", "off", "on" | "from", "sending" | "submitting"]
            | ["wait", "before", "pressing" | "hitting", "enter" | "return"]
            | ["wait", "to", "press" | "hit", "enter" | "return"]
            | ["wait", "before", "sending" | "submitting"]
            | ["i'll" | "i’ll", "send", "it", "myself"] | ["i", "will", "send", "it", "myself"]
            | ["until", "i", "say", "go"] | ["before", "pressing" | "hitting", "enter" | "return"]
            | ["before", "sending" | "submitting"])
    }

    fn delayed_step(text: &str) -> bool {
        [" and ", " but ", " then ", ", ", ". ", " — ", " - "].iter().any(|join| {
            text.match_indices(join).any(|(i, _)| Self::deferred(Self::clause(&text[i..])))
        }) || text.contains(" until i say") || text.contains(" but wait for ")
    }

    fn parse_command(text: &str) -> Option<Self> {
        // Pasting the whole example in quotes must never authorize typing
        // the instruction itself. Only unwrap a complete typing command.
        let body = text.trim();
        let outer = body.strip_suffix('.').unwrap_or(body).trim_end();
        let wrapped = outer.strip_prefix('"').and_then(|s| s.strip_suffix('"'))
            .or_else(|| outer.strip_prefix('“').and_then(|s| s.strip_suffix('”')));
        // A trailing clause or missing closing quote is ambiguous. Don't
        // fall through and turn a quoted instruction into a writable value.
        if wrapped.is_none() && body.starts_with(['"', '“'])
            && body.trim_start_matches(['"', '“']).split_whitespace().next()
                .is_some_and(|word| word.eq_ignore_ascii_case("type"))
        {
            return None;
        }
        let command = wrapped.unwrap_or(body).trim();
        // A word of the person's own spelled like a quote's handle ("click V1 then … “Delete”") would read as that
        // quote: refused before anything (review of c83f2a78).
        let (clean, values) = super::protocol::extract_literals(command);
        let handle_like = clean.split(|c: char| !c.is_alphanumeric())
            .filter(|w| w.len() > 1 && w.starts_with(['v', 'V']) && w[1..].chars().all(|c| c.is_ascii_digit()))
            .count();
        if handle_like != values.len() {
            return None;
        }
        // Unwrapping a quoted example must not promote it to a native edit
        // or pass its precondition to the planner.
        if wrapped.is_some() && (InventoryCount::requested(command) || WebSource::requested(command)
            || ItemSource::requested(command)
            || DocumentMenu::unsupported(command) || FieldState::requested(command)
            || GuardedEdit::parse(command).ok()?.is_some()) { return None; }
        if let Some((verb, rest)) = command.split_once(char::is_whitespace) {
            if verb.eq_ignore_ascii_case("type") {
                if text.chars().any(char::is_control) || text.contains(['\u{2028}', '\u{2029}']) {
                    return None;
                }
                let rest = rest.trim_start();
                if let Some(goal) = Self::typing(rest) {
                    return Some(goal);
                }
                if let Some(goal) = Self::spoken_field(rest) {
                    return Some(goal);
                }
                // Not a "into <Field>" command. Without the word `into` it is plain typing at the
                // cursor, which the model does with `type_text`; with it, a malformed field command.
                if rest.split_whitespace().any(|w| w.eq_ignore_ascii_case("into")) {
                    return None;
                }
                if rest.contains(['"', '“', '”']) {
                    // Quoted pieces become handles; the other words stay as the goal's own words.
                    let (clean, values) = super::protocol::extract_literals(command);
                    // An unbound destination must not turn into a cursor edit.
                    let lower = clean.to_ascii_lowercase();
                    if let Some(after) = lower.strip_prefix("type v1") {
                        if Self::destination(after) && !Self::explicit_step(Self::clause(after)) {
                            return None;
                        }
                    }
                    let handles = values.into_iter().enumerate().map(|(i, v)| (format!("v{}", i + 1), v)).collect();
                    return Some(Self { field_state: None, guarded: None, text: clean, handles, field: None, then: None });
                }
                // "type hello and press enter": the text ends where a follow-up step begins,
                // and that step stays in the goal's own words for the model.
                let lower = rest.to_ascii_lowercase();
                let cut = [" and then ", ", then ", " then ", " and press ", " and hit ", ", press ", ", and "]
                    .iter()
                    .filter_map(|m| lower.find(m).map(|i| (i, m.len())))
                    .min_by_key(|(i, _)| *i);
                let (value, after) = match cut {
                    // Keep the follow-up's own verb ("press enter"), drop only the joining words.
                    Some((i, _)) => {
                        let mut after = rest[i..].trim_start_matches([',', ' ']);
                        for joiner in ["and ", "then "] {
                            // `get` and not `[..n]`: the text after the joiner may start mid-character.
                            if after.get(..joiner.len()).is_some_and(|w| w.eq_ignore_ascii_case(joiner)) {
                                after = after[joiner.len()..].trim_start();
                            }
                        }
                        (&rest[..i], after.trim())
                    }
                    None => (rest, ""),
                };
                let value = value.trim_end();
                if value.is_empty() || value.encode_utf16().count() > 4000 {
                    return None;
                }
                // Unquoted text that names sending or a Return is instructions, not text: "type hello but do not
                // submit and press Enter" never types "hello but do not submit" (review of c83f2a78).
                if super::decision::dictation_sends(value) || FieldState::ambiguous_payload(value) {
                    return None;
                }
                let text = if after.is_empty() { "Type v1".to_string() } else { format!("Type v1, then {after}") };
                return Some(Self { field_state: None, guarded: None, text, handles: HashMap::from([("v1".into(), value.into())]), field: None, then: None });
            }
        }
        if wrapped.is_none() && !command.contains(['"', '“', '”']) {
            if let Some(found) = Self::searching(text, command) {
                return found;
            }
        }
        if wrapped.is_some() && !command.contains(['"', '“', '”']) {
            return None;
        }
        let (clean, values) = super::protocol::extract_literals(text);
        let lower = clean.trim().trim_end_matches('.').to_ascii_lowercase();
        if (lower.starts_with("search ") || lower.starts_with("change the search ") || lower.starts_with("look up "))
            && Self::restricted_search(&lower) {
            return None;
        }
        // Whole-field replacements have the same one-edit boundary as typing into a
        // named box. Never treat a selection or a quoted find/replace as a box name.
        if let [value] = values.as_slice() {
            if let Some(name) = lower.strip_prefix("replace the ").and_then(|s| s.strip_suffix(" with v1")) {
                if Self::named_box(name) || matches!(name, "message" | "subject") {
                    if text.chars().any(char::is_control) || text.contains(['\u{2028}', '\u{2029}']) {
                        return None;
                    }
                    return Self::spoken_goal(&format!("“{value}”"), "into", &format!("the {name}"), "");
                }
            }
        }
        let handles = values.into_iter().enumerate().map(|(i, v)| (format!("v{}", i + 1), v)).collect();
        let goal = Self { field_state: None, guarded: None, text: clean, handles, field: None, then: None };
        let words: Vec<_> = lower.split_whitespace().collect();
        if matches!(words.as_slice(), ["replace","the","selection",..] | ["replace","the","selected","text",..])
            && (!goal.selection_only() || text.chars().any(char::is_control) || text.contains(['\u{2028}', '\u{2029}'])
                || goal.handles["v1"].is_empty())
        {
            return None;
        }
        Some(goal)
    }

    fn named_box(name: &str) -> bool {
        name.split_whitespace().count() > 1
            && name.split_whitespace().last().is_some_and(Self::box_role)
    }

    fn box_role(word: &str) -> bool {
        matches!(word, "box" | "field" | "input" | "textbox")
    }

    fn restricted_input(command: &str) -> bool {
        let mut negative = false;
        for word in command.split(|c: char| !c.is_alphabetic() && !matches!(c, '\'' | '’')) {
            if matches!(word, "don't" | "don’t" | "dont" | "not" | "never" | "without" | "avoid" | "no") {
                negative = true;
            }
            if negative && matches!(word, "return" | "enter" | "send" | "sending" | "submit" | "submitting") {
                return true;
            }
        }
        false
    }

    fn restricted_search(command: &str) -> bool {
        let words: Vec<_> = command.split(|c: char| !c.is_alphabetic() && !matches!(c, '\'' | '’'))
            .filter(|s| !s.is_empty()).collect();
        if Self::delayed_step(command) { return true; }
        // A voice query can itself be a title like "Don't Stop Believin".
        // Keep a negative clause out of the query even with intervening words
        // ("don't actually press the button", "without ever running it").
        words.iter().enumerate().any(|(i, word)| {
            if !matches!(*word, "don't" | "don’t" | "dont" | "never" | "without" | "not" | "no" | "avoid" | "skip") {
                return false;
            }
            let tail = &words[i + 1..];
            // At the start of spoken query data, "never let me go" and
            // "don't open the door" are plausible titles. A later clause
            // or explicit submission instruction is still a restriction.
            let title = i == 0 && matches!(*word, "don't" | "don’t" | "dont" | "never" | "no")
                && tail.len() >= 2 && !tail.iter().any(|s| matches!(*s, "and" | "but" | "then"));
            tail.is_empty() || tail.iter().any(|w| matches!(*w,
                "press" | "pressing" | "hit" | "hitting" | "enter" | "return" | "submit" | "submitting" | "submission"
                | "send" | "sending" | "click" | "clicking" | "tap" | "tapping" | "run" | "running"
                | "search" | "searching" | "execute" | "executing" | "select" | "selecting"
                | "post" | "posting" | "confirm" | "confirming")
                || (!title && matches!(*w, "go" | "open" | "opening" | "play" | "playing")))
                || matches!(words[..i].last(), Some(&"and" | &"but" | &"then" | &"please"))
        })
    }

    /// Spoken search: "search for X", "search X", "look up X", "search <place> for X". Voice can't
    /// produce quotes, so X becomes value handle v1 the way an unquoted `type` command's text does.
    /// `None`: not a search command. `Some(None)`: a search command that is refused.
    fn searching(text: &str, command: &str) -> Option<Option<Self>> {
        const LEADS: [&str; 4] = ["please ", "can you ", "could you ", "hey "];
        // A follow-up step after the value, as for `type`, plus " and <verb> ".
        const CUTS: [&str; 5] = [" and then ", ", then ", " then ", ", press ", ", and "];
        const FOLLOW_VERBS: [&str; 10] = ["play", "open", "click", "select", "pick", "choose", "watch", "press", "hit", "tap"];
        // Places a search can be pointed at. Anything else after " on "/" in " stays in the value.
        const PLACES: [&str; 20] = [
            "youtube", "google", "bing", "duckduckgo", "amazon", "ebay", "wikipedia", "reddit", "spotify", "netflix",
            "github", "google maps", "apple music", "app store", "finder", "this page", "this site", "the web",
            "the internet", "system settings",
        ];
        // ASCII lowercasing keeps byte lengths, so offsets found in a lowered copy are valid in the original.
        let lower = command.to_ascii_lowercase();
        let mut at = 0;
        while let Some(lead) = LEADS.iter().find(|l| lower[at..].starts_with(**l)) {
            at += lead.len();
        }
        let (verb, start) = if lower[at..].starts_with("search ") {
            ("Search", at + 7)
        } else if lower[at..].starts_with("look up ") {
            ("Look up", at + 8)
        } else {
            return None;
        };
        if text.chars().any(char::is_control) || text.contains(['\u{2028}', '\u{2029}']) {
            return Some(None);
        }
        let rest = command[start..].trim_start();
        let lrest = rest.to_ascii_lowercase();
        let mut place = None;
        let mut source = rest;
        if verb == "Search" {
            let is_place = |p: &str| {
                let words = p.split_whitespace().count();
                (1..=2).contains(&words)
                    && p.chars().all(|c| c.is_alphanumeric() || matches!(c, ' ' | '.' | '-' | '\''))
            };
            if lrest == "for" {
                return Some(None);
            } else if lrest.starts_with("for ") {
                source = &rest[4..];
            } else if let Some(i) = lrest.find(" for ") {
                if is_place(&rest[..i]) {
                    place = Some(&rest[..i]);
                    source = &rest[i + 5..];
                }
            } else if lrest.strip_suffix(" for").is_some_and(is_place) {
                return Some(None);
            }
        }
        let source = source.trim_start();
        let lsource = source.to_ascii_lowercase();
        // A spoken restriction cannot be hidden in v1 and submitted as a query.
        if Self::restricted_search(&lsource) { return Some(None); }
        let cut = CUTS.iter().map(|m| m.to_string())
            .chain(FOLLOW_VERBS.iter().map(|v| format!(" and {v} ")))
            .filter_map(|m| lsource.find(&m).map(|i| (i, m.len())))
            .min_by_key(|(i, _)| *i);
        let (value, after) = match cut {
            Some((i, _)) => {
                let mut after = source[i..].trim_start_matches([',', ' ']);
                for joiner in ["and ", "then "] {
                    // `get` and not `[..n]`: the text after the joiner may start mid-character.
                    if after.get(..joiner.len()).is_some_and(|w| w.eq_ignore_ascii_case(joiner)) {
                        after = after[joiner.len()..].trim_start();
                    }
                }
                (source[..i].trim_end(), after.trim())
            }
            // A sentence-ending period from dictation is not part of the search.
            None => {
                let v = source.trim_end();
                (v.strip_suffix('.').unwrap_or(v).trim_end(), "")
            }
        };
        // A trailing " on youtube" says where to search, not what: it stays in the goal's words.
        let lvalue = value.to_ascii_lowercase();
        let (value, qualifier) = [" on ", " in "].iter()
            .filter_map(|sep| lvalue.rfind(sep).map(|i| (i, sep.len())))
            .max_by_key(|(i, _)| *i)
            .filter(|&(i, len)| {
                let tail = lvalue[i + len..].trim();
                let known = PLACES.contains(&tail) || tail.strip_prefix("the ").is_some_and(|t| PLACES.contains(&t))
                    || (!tail.contains(' ') && tail.trim_matches('.').contains('.')
                        && tail.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-')));
                known && !lvalue[..i].trim().is_empty()
            })
            .map_or((value, ""), |(i, _)| (value[..i].trim_end(), value[i..].trim_end()));
        if value.is_empty() || value.encode_utf16().count() > 4000 {
            return Some(None);
        }
        let prefix = match (verb, place) {
            ("Search", Some(p)) => format!("Search {p} for"),
            ("Search", None) => "Search for".to_string(),
            _ => "Look up".to_string(),
        };
        let mut goal_text = format!("{prefix} v1{}", if qualifier.is_empty() { String::new() } else { format!(" {}", qualifier.trim_start()) });
        if !after.is_empty() {
            goal_text = format!("{goal_text}, then {after}");
        }
        Some(Some(Self { field_state: None, guarded: None, text: goal_text, handles: HashMap::from([("v1".into(), value.into())]), field: None, then: None }))
    }

    fn typing(rest: &str) -> Option<Self> {
        // A bare value must be one word. Quoted text keeps its exact spacing.
        let (value, tail) = if let Some(s) = rest.strip_prefix('"') {
            s.split_once('"')?
        } else if let Some(s) = rest.strip_prefix('“') {
            s.split_once('”')?
        } else {
            let (word, tail) = rest.split_at(rest.find(char::is_whitespace)?);
            if !word.chars().all(char::is_alphanumeric) { return None; }
            (word, tail)
        };
        if value.is_empty() || value.encode_utf16().count() > 512 || !tail.starts_with(char::is_whitespace) {
            return None;
        }
        let mut words = tail.strip_suffix('.').unwrap_or(tail).split_whitespace();
        if !words.next()?.eq_ignore_ascii_case("into") { return None; }
        let mut names: Vec<_> = words.collect();
        let suffix = match names.as_slice() {
            [.., a, b] if a.eq_ignore_ascii_case("without") && b.eq_ignore_ascii_case("submitting") => {
                names.truncate(names.len() - 2);
                " without submitting"
            }
            _ => "",
        };
        let article = if names.first()?.eq_ignore_ascii_case("the") {
            names.remove(0);
            "the "
        } else {
            ""
        };
        if names.iter().any(|word| !word.chars().all(char::is_alphabetic)
            || word.eq_ignore_ascii_case("and") || word.eq_ignore_ascii_case("then")) {
            return None;
        }
        let field = super::protocol::plain_label(&names.join(" "))?;
        Some(Self {
            field_state: None, guarded: None,
            text: format!("Type v1 into {article}{field}{suffix}"),
            handles: HashMap::from([("v1".into(), value.into())]),
            field: Some(field),
            then: None,
        })
    }

    /// Voice has no quotes: "type hello world in the message box". Every word before the last box
    /// phrase is the text. "into <name>" names any box; "in", "on" or "inside" needs "the <words>
    /// box|field|bar|area|input", so an ordinary sentence ("meet me in the lobby") stays plain typing.
    /// A next step after the box ("and press enter") becomes `then`. Quotes may only wrap the whole text.
    fn spoken_field(rest: &str) -> Option<Self> {
        const PLACES: [&str; 4] = [" into ", " in ", " on ", " inside "];
        // The box's name ends where a next step starts: one of these, then one of `NEXT`.
        const JOINERS: [&str; 7] = [", and then ", " and then ", ", then ", " then ", ", and ", " and ", ", "];
        const NEXT: [&str; 8] = ["press", "hit", "send", "submit", "click", "tap", "search", "please"];
        let body = rest.trim_end();
        let body = body.strip_suffix('.').unwrap_or(body).trim_end();
        // ASCII lowercasing keeps byte lengths, so offsets found in `lower` are valid in `body`.
        let lower = body.to_ascii_lowercase();
        let mut places: Vec<(usize, &str)> = PLACES.iter()
            .flat_map(|p| lower.match_indices(p).map(|(i, _)| (i, *p)))
            .collect();
        // The last box phrase wins, so "in" and "into" inside the text stay text.
        places.sort_by(|a, b| b.0.cmp(&a.0));
        places.into_iter().find_map(|(at, place)| {
            let start = at + place.len();
            let next = JOINERS.iter()
                .flat_map(|j| lower[start..].match_indices(j).map(|(i, _)| (start + i, j.len())))
                .filter(|&(i, len)| lower[i + len..].split_whitespace().next().is_some_and(|w| NEXT.contains(&w)))
                .min_by_key(|&(i, len)| (i, std::cmp::Reverse(len)));
            let (name, then) = match next {
                Some((i, len)) => (&body[start..i], body[i + len..].trim()),
                None => (&body[start..], ""),
            };
            Self::spoken_goal(body[..at].trim(), place.trim(), name, then)
        })
    }

    fn spoken_goal(value: &str, place: &str, name: &str, then: &str) -> Option<Self> {
        const DETERMINERS: [&str; 4] = ["the", "this", "that", "my"];
        const BOXES: [&str; 6] = ["box", "field", "bar", "area", "input", "textbox"];
        let quotes = ['"', '“', '”'];
        if !value.starts_with(quotes) && FieldState::ambiguous_payload(value) { return None; }
        let value = value.strip_prefix('"').and_then(|v| v.strip_suffix('"'))
            .or_else(|| value.strip_prefix('“').and_then(|v| v.strip_suffix('”')))
            .unwrap_or(value);
        // A field edit is one replacement of at most 512 UTF-16 units, like a quoted one.
        if value.trim().is_empty() || value.encode_utf16().count() > 512
            || value.contains(quotes) || name.contains(quotes) || then.contains(quotes) {
            return None;
        }
        let mut words: Vec<&str> = name.split_whitespace().collect();
        let suffix = match words.as_slice() {
            [.., a, b] if then.is_empty() && a.eq_ignore_ascii_case("without") && b.eq_ignore_ascii_case("submitting") => {
                words.truncate(words.len() - 2);
                " without submitting"
            }
            _ => "",
        };
        let the = words.first().is_some_and(|w| DETERMINERS.iter().any(|d| w.eq_ignore_ascii_case(d)));
        if the {
            words.remove(0);
        }
        if words.is_empty() || words.iter().any(|w| !w.chars().all(char::is_alphabetic)
            || w.eq_ignore_ascii_case("and") || w.eq_ignore_ascii_case("then")) {
            return None;
        }
        // "in the message box": which box (at least one word), then a box word.
        if place != "into" && !(the && words.len() >= 2 && words.last().is_some_and(|w| BOXES.iter().any(|b| w.eq_ignore_ascii_case(b)))) {
            return None;
        }
        let field = super::protocol::plain_label(&words.join(" "))?;
        let article = if the { "the " } else { "" };
        Some(Self {
            field_state: None, guarded: None,
            text: format!("Type v1 into {article}{field}{suffix}"),
            handles: HashMap::from([("v1".into(), value.into())]),
            field: Some(field),
            then: (!then.is_empty()).then(|| then.to_string()),
        })
    }
}

/// State shared between the session loop and the decision task. Locked only
/// briefly, never across an await.
pub(super) struct Core {
    pub session: String,
    pub planning_generation: u64,
    /// When this generation began.
    pub begun: std::time::Instant,
    pub intent_revision: u64,
    pub next_view: u64,
    pub effects: u32,
    /// Queued actions without a definitive receipt count toward the session
    /// limit across corrections. They are not reported as confirmed effects.
    unresolved_effects: u32,
    pub started: Instant,
    pub cue: Option<Cue>,
    /// A cue was (or may have been) switched on in the helper and not yet off.
    pub cue_off: Option<String>,
    pub acting: bool,
    pub goal: Option<Goal>,
    /// Taken before any await. A browser request cannot be replayed with Continue.
    pub navigation: Option<Result<PagePlan, ()>>,
    /// "open <app> [and …]". Taken before any await, like `navigation`.
    pub launch: Option<LaunchPlan>,
    /// Bundle ID of the app the helper last bound (only from the newest bind).
    pub target_bundle: Option<String>,
    /// Window number and process of that same bind.
    pub target_window: Option<u32>,
    pub target_pid: Option<u32>,
    /// Automatic resumes after a takeover since the last confirmed act or the person's last go-ahead.
    pub resumes: u32,
    pub rects: Vec<[i64; 4]>,
    pub panel: super::panel::Panel,
    /// The helper takes no ⌘↵ until it hears that the question is on screen.
    pub cue_waits: bool,
    /// This app says when a question is on screen.
    pub shows_cues: bool,
    pub profile: Option<String>,
    pub agent_id: Option<String>,
    /// A lost receipt or Continue cannot repeat a payment. Reset only on a new goal.
    pub exact_payment_sent: bool,
    pub voice: String,
    /// Why the last target bind failed (a code), so the goal can say what went wrong.
    pub target_failure: Option<String>,
    /// How long a cue waits for ⌘↵ (a field so tests can shorten it).
    pub cue_window: Duration,
    /// The Return after this goal's named edit (`decision::submit`). Kept across Continue; only a new goal resets it.
    pub submit: Submit,
    /// Steps of a request read whole (`decision::Request::Steps`) seen to go in. Only a new goal resets it.
    pub steps_done: usize,
    /// The next of those steps was sent and not seen to go in: nothing more goes in this goal, Continue included.
    pub step_tried: bool,
    /// The act being confirmed is that next step, marked tried the moment it is sent.
    pub pending_step: bool,
    /// An act of this goal went in, or may have, and its effect wasn't proven: the goal never ends as "All done".
    /// Kept across Continue; only a new goal resets it (primitive review of 94d1cfe1: Continue after an uncertain
    /// scroll started with this cleared, then Finish said "All done").
    pub unproven: bool,
    /// A scroll of this goal went in, or may have, unproven: no other scroll goes in this goal, Continue included
    /// (primitive review of 94d1cfe1: Continue after an uncertain scroll sent a second one).
    pub blind_scroll: bool,
    /// The act being confirmed is a scroll (set right before `confirm_and_act`, like `pending_step`).
    pub pending_scroll: bool,
    /// An act was sent and its receipt not yet settled: `Some(scroll)`. Set the moment it goes, so an act whose receipt
    /// never came (a takeover, Stop or timeout meanwhile) counts as unproven in the next generation (`fold_sent`).
    pub sent: Option<bool>,
    /// The planned side of this goal (`decision::planned`). Kept across Continue; only a new goal replaces it.
    pub plan: super::decision::Plan,
}

impl Core {
    /// Marks the pending step tried and the act sent and unproven: called right before its act goes to the helper.
    pub(super) fn spend_pending(&mut self) {
        self.unresolved_effects += 1;
        if std::mem::take(&mut self.pending_step) {
            self.step_tried = true;
        }
        self.fold_sent();
        self.sent = Some(std::mem::take(&mut self.pending_scroll));
        self.plan.spend();
    }

    /// Something was seen to go in, or the person said to go on: automatic resume starts counting again.
    pub(super) fn resumes_reset(&mut self) { self.resumes = 0; }

    /// The person asked for this, or said to go on. An Escape from before that no longer counts.
    pub(super) fn asked_again(&mut self) {
        self.resumes_reset();
        self.begun = std::time::Instant::now();
    }

    /// Every act this session sent, settled or not.
    pub(super) fn acts_sent(&self) -> u32 { self.effects.saturating_add(self.unresolved_effects) }

    /// A planned task goes on by itself once the person lets go of the Mac, unless its question waits for their words:
    /// going on would take that off the shelf unanswered. It can appear in the very moment they touch the mouse.
    pub(super) fn goes_on_alone(&self) -> bool { self.plan.unfinished() && !self.plan.waiting() }

    /// Passes a request no exact command can finish to the planned path. Never once this goal has sent anything the
    /// Host didn't verify itself, so nothing is done twice.
    /// Nor one that says which document, words or place it means: the planner can't prove any of them, and could change
    /// another.
    pub(super) fn hand_over(&mut self, why: &str) -> bool {
        if self.goal.as_ref().is_some_and(|g| g.guarded.is_some()) { return false }
        let clean = self.submit == Submit::None && self.steps_done == 0 && !self.step_tried && !self.unproven && self.sent.is_none();
        let sent = self.acts_sent();
        if !clean || !self.plan.takes_over(why, sent) { return false }
        self.goal = Some(self.plan.goal());
        true
    }

    /// A Host-verified handoff of this goal finished: a later handover starts after it.
    pub(super) fn plan_did(&mut self, what: String) {
        let sent = self.acts_sent();
        self.plan.did(what, sent);
    }

    /// An act sent with no receipt settled for it went in as far as anyone knows, unproven.
    pub(super) fn fold_sent(&mut self) {
        if let Some(scroll) = self.sent.take() {
            self.unproven = true;
            self.blind_scroll |= scroll;
        }
    }

    /// Settles the act just sent from its receipt: anything short of a verified effect leaves it unproven, and a
    /// scroll short of one blocks every later scroll in the goal.
    pub(super) fn settle_sent(&mut self, scroll: bool, confirmed: bool, delivered: bool) {
        self.sent = None;
        if confirmed {
            self.resumes_reset();
        }
        if !confirmed && delivered {
            self.unproven = true;
        }
        if scroll && !confirmed {
            self.blind_scroll = true;
        }
    }
}

/// Whether this goal may still send the Return into the box it just typed into.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub(super) enum Submit {
    /// No named edit yet in this goal.
    #[default]
    None,
    /// A verified named edit of this box (label, role, the text typed): its one Return may go, through the
    /// helper's own record of that edit.
    Armed(String, String, String),
    /// That Return has been tried (whatever came of it). No Return of any kind goes again in this goal.
    Spent,
}

impl Core {
    pub(super) fn new(session: String) -> Self {
        Self {
            session,
            planning_generation: 1,
            intent_revision: 0,
            next_view: 1,
            effects: 0,
            unresolved_effects: 0,
            started: Instant::now(),
            cue: None,
            cue_off: None,
            acting: false,
            goal: None,
            navigation: None,
            launch: None,
            target_bundle: None,
            target_window: None,
            target_pid: None,
            resumes: 0,
            rects: Vec::new(),
            panel: Default::default(),
            cue_waits: false,
            shows_cues: false,
            profile: None,
            agent_id: None,
            exact_payment_sent: false,
            voice: "off".into(),
            target_failure: None,
            cue_window: CUE_WINDOW,
            submit: Submit::None,
            steps_done: 0,
            step_tried: false,
            begun: std::time::Instant::now(),
            pending_step: false,
            unproven: false,
            blind_scroll: false,
            pending_scroll: false,
            sent: None,
            plan: Default::default(),
        }
    }

    /// Onset, takeover, stop, mute, new goal: bump the generation and drop the
    /// pending proposal's cue. Returns the cue that was cleared, if any.
    pub(super) fn interrupt(&mut self) -> Option<String> {
        self.planning_generation += 1;
        self.panel.cancel();
        self.acting = false;
        let cue = self.cue.take()?;
        self.cue_off = Some(cue.action_id.clone());
        Some(cue.action_id)
    }

    #[cfg(test)]
    pub(super) fn budget_left(&self) -> bool { self.budget_left_for(false) }

    pub(super) fn budget_left_for(&self, autopilot: bool) -> bool {
        self.room_for_effects(autopilot, 1)
    }

    pub(super) fn room_for_effects(&self, autopilot: bool, count: u32) -> bool {
        let max = if autopilot { MAX_EFFECTS_AUTOPILOT } else { MAX_EFFECTS };
        self.effects.saturating_add(self.unresolved_effects).saturating_add(count) <= max && self.started.elapsed() < MAX_SESSION
    }
}

pub(super) type Shared = Arc<Mutex<Core>>;

/// Owned by the one pending RPC, independent of the cancelable goal task.
/// A late answer can settle the session budget only, never an approval,
/// a new goal's state, a submission or permission to replay an old action.
pub(super) struct ActCharge {
    owner: std::sync::Weak<Mutex<Core>>,
    action_id: String,
    view: u64,
}

impl ActCharge {
    pub(super) fn new(owner: &Shared, action_id: &str, view: u64) -> Self {
        Self { owner: Arc::downgrade(owner), action_id: action_id.into(), view }
    }

    pub(super) fn receipt(value: &serde_json::Value, action_id: &str, view: u64) -> Option<Receipt> {
        use serde::Deserialize;
        Receipt::deserialize(value).ok()
            .filter(|r| r.action_id == action_id && r.view == view && r.effects <= 1)
    }

    pub(super) fn settle(self, value: &serde_json::Value) {
        let Some(receipt) = Self::receipt(value, &self.action_id, self.view) else { return };
        if receipt.effects == 0 && !matches!(receipt.status, ReceiptStatus::Refused | ReceiptStatus::Stale) {
            return;
        }
        let Some(owner) = self.owner.upgrade() else { return };
        let mut core = owner.lock().unwrap();
        core.unresolved_effects -= 1;
        core.effects += u32::from(receipt.effects);
    }
}

pub(super) struct Preview {
    pub(super) session: String,
    pub(super) next: u64,
    pub(super) phase: Phase,
    pub(super) muted: bool,
    // One socket and one outstanding local utterance. A delayed final cannot
    // restart an interrupted plan, even if the Island already queued it.
    live_requested: bool,
    live_last: Option<(u64, u64)>,
    live_pending: bool,
    pub(super) core: Shared,
    pub(super) effect: Option<Effect>,
    pub(super) deps: Deps,
    /// The session's lifetime limit (a field so tests can shorten it).
    pub(super) total: Duration,
}

impl Preview {
    pub(super) fn new() -> Option<Self> {
        let mut bytes = [0u8; 32];
        SystemRandom::new().fill(&mut bytes).ok()?;
        let session: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        Some(Self {
            next: 1,
            phase: Phase::Reserved,
            muted: false,
            live_requested: false,
            live_last: None,
            live_pending: false,
            core: Arc::new(Mutex::new(Core::new(session.clone()))),
            session,
            effect: None,
            deps: Deps::inert(),
            total: MAX_SESSION,
        })
    }

    /// Validate and apply one command. `None` ⇒ the session ends (any
    /// malformed, replayed, out-of-order or unknown command). Side effects the
    /// loop must perform are left in `self.effect`.
    pub(super) fn advance(&mut self, request: Command) -> Option<&'static str> {
        if request.version != 1
            || request.session != self.session
            || request.seq != self.next
            || !request.shape_ok()
        {
            return None;
        }
        use Phase::*;
        if self.core.lock().unwrap().voice == "live" {
            match request.op.as_str() {
                "voice_token" if !self.live_requested && request.route.as_deref() == Some("gemini_live") => {
                    self.live_requested = true;
                }
                "onset" if self.live_requested => {
                    let id = (request.epoch?, request.utterance?);
                    if self.live_last.is_some_and(|old| old >= id) { return None; }
                    self.live_last = Some(id);
                    self.live_pending = true;
                }
                "goal" if self.live_pending && request.source.as_deref() == Some("speech")
                    && self.live_last == Some((request.epoch?, request.utterance?)) => {
                    self.live_pending = false;
                }
                "island_rects" | "stop" => {}
                _ => return None,
            }
        }
        let mut effect = None;
        match (self.phase, request.op.as_str()) {
            (Reserved, "consent") => {
                self.phase = Ready;
                let mut core = self.core.lock().unwrap();
                core.profile = request.profile;
                core.agent_id = request.agent_id;
                core.voice = request.voice.unwrap_or_else(|| "off".into());
                effect = Some(Effect::Consent);
            }
            (Paused, "resume") => {
                self.phase = Ready;
                effect = Some(Effect::Resume);
            }
            (Ready, "pause") => {
                self.phase = Paused;
                effect = Some(Effect::Interrupt);
            }
            // Only the microphone goes off: speech stops a running task by itself (`onset`).
            (Paused | Ready, "mute") => self.muted = true,
            (Paused | Ready, "unmute") => self.muted = false,
            (Ready, "text" | "goal") => {
                let app = match (request.app_pid, request.app_bundle) {
                    (Some(pid), Some(bundle)) => Some(TargetHint {
                        pid: u32::try_from(pid).ok()?,
                        bundle,
                        window: request.app_window.map(|w| u32::try_from(w).ok()).unwrap_or(None),
                        exact: false,
                    }),
                    _ => None,
                };
                effect = Some(Effect::Goal { text: request.text?, app });
            }
            (Paused | Ready, "onset") => effect = Some(Effect::Onset),
            (Ready, "continue") => effect = Some(Effect::Continue),
            // The person opened the text field over a task: it stays held until they send something.
            (Ready, "typing") => effect = Some(Effect::Typing),
            (Ready, "dial") => {
                effect = Some(Effect::Dial {
                    view: request.view?,
                    target: request.target?,
                    op: request.dial_op?,
                    value: request.value,
                });
            }
            (Reserved | Ready | Paused, "island_rects") => effect = Some(match request.panel_id {
                Some(id) => Effect::PanelReadback { id, rects: request.rects? },
                None => Effect::Rects(request.rects?),
            }),
            (Ready | Paused, "voice_token") => effect = Some(Effect::VoiceToken(request.route?)),
            (Reserved | Ready | Paused, "stop") => self.phase = Ended,
            _ => return None,
        }
        self.effect = effect;
        self.next = self.next.checked_add(1)?;
        Some(match self.phase {
            Ready => "ready",
            Paused => "paused",
            Ended => "ended",
            Reserved => "reserved",
        })
    }
}

pub(super) fn random_hex(bytes: usize) -> Option<String> {
    let mut raw = vec![0u8; bytes];
    SystemRandom::new().fill(&mut raw).ok()?;
    Some(raw.iter().map(|b| format!("{b:02x}")).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_typing_commands_are_whole_commands_or_require_quotes() {
        let goal = Goal::parse("TYPE  Café  INTO  Note WITHOUT SUBMITTING.").unwrap();
        assert_eq!(goal.text, "Type v1 into Note without submitting");
        assert_eq!(goal.handles["v1"], "Café");
        assert_eq!(goal.field.as_deref(), Some("Note"));
        for bad in [
            "Type this into", "Type this into “Note”", "Type this\ninto Note", "Type this\tinto Note",
            "type hello into Note2", "Type “two” words into Note",
        ] {
            assert!(Goal::parse(bad).is_none(), "{bad}");
        }
        let quoted = Goal::parse("Type “two words” into the note").unwrap();
        assert_eq!(quoted.handles["v1"], "two words");
        assert_eq!(quoted.text, "Type v1 into the note");
        assert_eq!(quoted.field.as_deref(), Some("note"));
        for sample in [
            r#""type test into Note without submitting""#, "“type test into Note without submitting”",
            r#""type test into Note without submitting"."#, "“type test into Note without submitting”.",
        ] {
            let pasted = Goal::parse(sample).unwrap();
            assert_eq!(pasted.handles["v1"], "test");
            assert_eq!(pasted.field.as_deref(), Some("Note"));
        }
        let multi = Goal::parse(r#"Type "two  words" into First Name without submitting"#).unwrap();
        assert_eq!(multi.field.as_deref(), Some("First Name"));
        assert_eq!(multi.handles["v1"], "two  words");
        assert!(Goal::parse("“test”").is_none());
        assert!(Goal::parse("“type test into Note” please").is_none());
        assert!(Goal::parse("\"type test into Note").is_none());
        assert!(Goal::parse("Type “unfinished into Note").is_none());
        assert_eq!(Goal::parse("select Blue cable").unwrap().text, "select Blue cable");
    }

    #[test]
    fn plain_typing_with_no_field_goes_to_the_model_as_a_handle() {
        let goal = Goal::parse("type hello world").unwrap();
        assert_eq!(goal.text, "Type v1");
        assert_eq!(goal.handles["v1"], "hello world");
        assert_eq!(goal.field, None);
        let chained = Goal::parse("type hello world and press enter").unwrap();
        assert_eq!(chained.text, "Type v1, then press enter");
        assert_eq!(chained.handles["v1"], "hello world");
        let then = Goal::parse("type Dear Sam, then press return").unwrap();
        assert_eq!(then.handles["v1"], "Dear Sam");
        assert_eq!(then.text, "Type v1, then press return");
        let quoted = Goal::parse(r#"Type "hello" and then press return"#).unwrap();
        assert_eq!(quoted.text, "Type v1 and then press return");
        assert_eq!(quoted.handles["v1"], "hello");
        assert_eq!(quoted.field, None);
        // The field shortcut is unchanged, and a malformed one is still refused.
        assert_eq!(Goal::parse("Type hello into Note").unwrap().field.as_deref(), Some("Note"));
        assert!(Goal::parse("Type this into “Note”").is_none());
        assert!(Goal::parse(&format!("type {}", "a".repeat(4001))).is_none());
    }

    fn typed(said: &str) -> (String, String, Option<String>) {
        let goal = Goal::parse(said).unwrap_or_else(|| panic!("no goal: {said}"));
        assert_eq!(goal.handles.len(), 1, "{said}");
        (goal.text, goal.handles["v1"].clone(), goal.field)
    }

    #[test]
    fn negative_words_in_spoken_titles_stay_in_the_query() {
        for (command, expected) in [
            ("search for never gonna give you up", "never gonna give you up"),
            ("search youtube for without me eminem", "without me eminem"),
            ("search for don't stop believin", "don't stop believin"),
            ("search for Don't Go Breaking My Heart", "Don't Go Breaking My Heart"),
            ("search for Never Let Me Go", "Never Let Me Go"),
            ("search for Don’t Open the Door", "Don’t Open the Door"),
            ("search for No Time to Play", "No Time to Play"),
            ("search for Wait for Me", "Wait for Me"),
            ("search for Before I Forget", "Before I Forget"),
            ("search for leave it unsent", "leave it unsent"),
            ("search for songs without lyrics", "songs without lyrics"),
        ] {
            let goal = Goal::parse(command).unwrap();
            assert_eq!(goal.handles["v1"], expected);
            assert!(!goal.text.contains(expected));
        }
        for command in ["search for jazz and don't actually press Enter", "search for jazz without ever running it",
                        "search for jazz, no submission", "look up “jazz” but never click go",
                        "change the search to “jazz” but don't", "search for jazz but don't do it yet",
                        "search for jazz but hold off on pressing enter", "search for jazz, wait before submitting",
                        "search for jazz but wait for me", "search for never press Return",
                        "search for don't click go", "search for jazz but don't open it",
                        "search for don't go and don't press enter", "search for jazz, leave it unsent",
                        "search for jazz and wait until I say go"] {
            assert!(Goal::parse(command).is_none(), "{command}");
        }
    }

    #[test]
    fn no_submission_clause_never_becomes_the_query_or_an_extra_action() {
        for command in ["Search for jazz and do not press Return", "Search for jazz without submitting",
                        "search for jazz and don’t click Search", "Search for jazz but don't run it",
                        "Search for “jazz” but do not run it"] {
            assert!(Goal::parse(command).is_none(), "{command}");
        }
        let quoted = Goal::parse("Search for “without submitting”").unwrap();
        assert_eq!(quoted.handles["v1"], "without submitting");
        let draft = Goal::parse("Replace the message with “Ready”, and don't press Return").unwrap();
        assert_eq!(draft.field.as_deref(), Some("message"));
        assert_eq!(draft.handles["v1"], "Ready");
        assert!(draft.then.is_none());
        for suffix in [" without submitting", ", don’t press Return", " but don't send", " and do not submit"] {
            let g = Goal::parse(&format!("Replace the message with “Ready”{suffix}")).unwrap();
            assert_eq!(g.field.as_deref(), Some("message"));
            assert!(g.then.is_none());
        }
        assert!(Goal::parse("Type “Ready” and don't press Return").unwrap().cursor_only());
        for suffix in ["and never press Enter", "but don’t send", "and dont press return"] {
            let goal = Goal::parse(&format!("Type hello {suffix}")).unwrap();
            assert!(goal.cursor_only());
            assert_eq!(goal.handles["v1"], "hello");
        }
        assert!(Goal::parse("Type hello and do not under any circumstances press Enter").is_none());
        assert_eq!(Goal::parse("Type “never press Enter”").unwrap().handles["v1"], "never press Enter");
    }

    #[test]
    fn conversational_phrases_are_not_the_end_of_dictation() {
        for words in ["thanks, keep me posted", "see you there and wait for me", "ok, hold on", "come and leave early"] {
            let plain = Goal::parse(&format!("type {words}")).unwrap();
            assert!(plain.cursor_only());
            assert_eq!(plain.handles["v1"], words);
            let named = Goal::parse(&format!("type {words} in the message box")).unwrap();
            assert_eq!(named.field.as_deref(), Some("message box"));
            assert_eq!(named.handles["v1"], words);
            assert!(named.then.is_none());
        }
        assert!(Goal::parse("Type “hi”, keep it short in the message box").is_none());
        assert!(Goal::parse("Type “hi” — leave it unsent in the message box").is_none());
        assert!(Goal::parse("Type “hi” in the other room").is_none());
        for text in ["Type hi at the cursor", "Type “hi” at the cursor."] {
            let goal = Goal::parse(text).unwrap();
            assert!(goal.cursor_only());
            assert_eq!(goal.handles["v1"], "hi");
        }
    }

    #[test]
    fn draft_clauses_end_at_a_single_edit_and_keep_positive_commands_explicit() {
        assert!(Goal::parse("type hi and send it but don't press enter").is_none());
        assert!(Goal::parse("Type “two” words into Note and leave it unsent").is_none());
        let quoted = Goal::parse("Type “don't send” and press Enter").unwrap();
        assert!(!quoted.cursor_only());
        assert_eq!(quoted.handles["v1"], "don't send");
        let correct = Goal::parse("type hello into Note then press Return").unwrap();
        assert_eq!(correct.then.as_deref(), Some("press Return"));
        assert_eq!(Goal::parse("Type bread and butter").unwrap().handles["v1"], "bread and butter");
    }

    #[test]
    fn replacing_a_field_is_distinct_from_replacing_document_text() {
        for input in ["Replace the message with “Meet at 4”", "Replace the subject with \"Revised\".",
                      "replace the billing address field with “21 West St”"] {
            let parsed = Goal::parse(input).unwrap();
            assert!(parsed.field.is_some() && parsed.then.is_none());
            assert!(!parsed.text.contains(parsed.handles.get("v1").unwrap().as_str()));
        }
        for input in ["Replace the selection with “hello”", "Replace “Monday” with “Thursday”",
                      "Replace the message with “Meet” and send it", "Replace the word with “green”"] {
            assert!(Goal::parse(input).unwrap().field.is_none());
        }
        assert!(Goal::parse("Replace the message with “a\nb”").is_none());
    }

    #[test]
    fn spoken_typing_names_the_box_with_in_on_or_into() {
        // Voice has no quotes. "type hello in the message box" typed that whole sentence at the cursor,
        // and more than one word before "into" was refused.
        for (said, value, text, field) in [
            ("type hello in the message box", "hello", "Type v1 into the message box", "message box"),
            ("Type Hello World in the message box.", "Hello World", "Type v1 into the message box", "message box"),
            ("type hello world into the message box", "hello world", "Type v1 into the message box", "message box"),
            ("type lofi beats on the search bar", "lofi beats", "Type v1 into the search bar", "search bar"),
            ("type lofi beats inside this search field", "lofi beats", "Type v1 into the search field", "search field"),
            ("Type two words into Note", "two words", "Type v1 into Note", "Note"),
            ("type see you at noon, Sam! into First Name without submitting", "see you at noon, Sam!",
             "Type v1 into First Name without submitting", "First Name"),
            ("type hello in the message box without submitting", "hello",
             "Type v1 into the message box without submitting", "message box"),
            // The last box phrase wins, so "in" and "into" inside the text stay text.
            ("type I'm into jazz in the message box", "I'm into jazz", "Type v1 into the message box", "message box"),
            ("type meet me in the lobby into the comment box", "meet me in the lobby", "Type v1 into the comment box", "comment box"),
            ("type 日本語 in the message box", "日本語", "Type v1 into the message box", "message box"),
        ] {
            assert_eq!(typed(said), (text.into(), value.into(), Some(field.into())), "{said}");
        }
    }

    #[test]
    fn in_or_on_without_a_named_box_is_still_plain_typing() {
        // Only "in/on the <words> box|field|bar|area|input" names a box: ordinary sentences keep their words.
        for said in [
            "type I'm in the car", "type meet me in the lobby", "type put it in the box", "type it's on the table",
            "type hello in message box", "type see you in the morning", "type in the box",
        ] {
            assert_eq!(typed(said), ("Type v1".into(), said[5..].into(), None), "{said}");
        }
        assert_eq!(typed("type I'm in the mood and press enter"),
                   ("Type v1, then press enter".into(), "I'm in the mood".into(), None));
    }

    #[test]
    fn a_next_step_after_the_box_runs_once_the_box_is_filled() {
        // Typing the whole sentence and then pressing Return would have sent it.
        for (said, value, text, field, then) in [
            ("type hello in the message box and press enter", "hello", "Type v1 into the message box", "message box", "press enter"),
            ("type hello world in the message box and send it.", "hello world", "Type v1 into the message box", "message box", "send it"),
            ("type jazz into the search bar then press return", "jazz", "Type v1 into the search bar", "search bar", "press return"),
            ("Type this into Note and submit", "this", "Type v1 into Note", "Note", "submit"),
            ("Type “two words” into Note and submit", "two words", "Type v1 into Note", "Note", "submit"),
            ("type hi, there into the message box, and then press enter", "hi, there", "Type v1 into the message box",
             "message box", "press enter"),
        ] {
            assert_eq!(typed(said), (text.into(), value.into(), Some(field.into())), "{said}");
            assert_eq!(Goal::parse(said).unwrap().then.as_deref(), Some(then), "{said}");
        }
        assert_eq!(Goal::parse("type hello in the message box").unwrap().then, None);
        // A following clause that isn't a next step doesn't end the box's name.
        assert!(Goal::parse("type hello into the box and the bar").is_none());
        // A field edit is one line of at most 512 UTF-16 units.
        assert!(Goal::parse(&format!("type {} into the message box", "a ".repeat(300))).is_none());
    }

    #[test]
    fn typing_follow_up_with_non_ascii_text_does_not_panic() {
        // The joiner check used to slice 5 bytes into "日本語" and panic.
        let goal = Goal::parse("type hi, and 日本語").unwrap();
        assert_eq!(goal.handles["v1"], "hi");
        assert_eq!(goal.text, "Type v1, then 日本語");
        for tail in ["é", "日本", "and 日", "then ü", "👍🏽 ok", "and then 語"] {
            for joiner in [" and then ", ", then ", " then ", ", and "] {
                let _ = Goal::parse(&format!("type hello{joiner}{tail}"));
            }
        }
    }

    fn searched(text: &str) -> (String, String) {
        let goal = Goal::parse(text).unwrap_or_else(|| panic!("no goal: {text}"));
        assert_eq!(goal.handles.len(), 1, "{text}");
        assert_eq!(goal.field, None);
        (goal.text, goal.handles["v1"].clone())
    }

    #[test]
    fn spoken_search_makes_a_value_handle() {
        let s = |t: &str, text: &str, v: &str| assert_eq!(searched(t), (text.to_string(), v.to_string()), "{t}");
        s("search for jazz", "Search for v1", "jazz");
        s("Search for Miles Davis.", "Search for v1", "Miles Davis");
        s("search jazz", "Search for v1", "jazz");
        s("look up Kind of Blue", "Look up v1", "Kind of Blue");
        s("please search for lofi beats", "Search for v1", "lofi beats");
        s("search youtube for jazz", "Search youtube for v1", "jazz");
        s("Search the web for Jazz Piano", "Search the web for v1", "Jazz Piano");
        s("search for AC/DC", "Search for v1", "AC/DC");
        s("search for rock and roll", "Search for v1", "rock and roll");
        s("search for Panic! at the Disco", "Search for v1", "Panic! at the Disco");
    }

    #[test]
    fn spoken_search_place_qualifier_and_follow_ups_stay_in_the_goal() {
        let s = |t: &str, text: &str, v: &str| assert_eq!(searched(t), (text.to_string(), v.to_string()), "{t}");
        s("search for jazz on youtube", "Search for v1 on youtube", "jazz");
        s("search for jazz on YouTube.", "Search for v1 on YouTube", "jazz");
        s("search for jazz and play the first video", "Search for v1, then play the first video", "jazz");
        s("search for jazz, then press enter", "Search for v1, then press enter", "jazz");
        s("search for jazz and then click the second result", "Search for v1, then click the second result", "jazz");
        s("search for jazz on youtube and play the first video", "Search for v1 on youtube, then play the first video", "jazz");
        s("Search for jazz AND Watch the first one.", "Search for v1, then Watch the first one.", "jazz");
        // Unsure: a place we don't know, or too long, stays in the value.
        s("search for restaurants in paris", "Search for v1", "restaurants in paris");
        s("search for hotels on the north shore of oahu", "Search for v1", "hotels on the north shore of oahu");
        s("search for cats and dogs", "Search for v1", "cats and dogs");
    }

    #[test]
    fn spoken_search_keeps_non_ascii_values() {
        for (t, text, v) in [
            ("search for café crème", "Search for v1", "café crème"),
            ("search for 東京", "Search for v1", "東京"),
            ("search for 🎷 jazz and play the first video", "Search for v1, then play the first video", "🎷 jazz"),
            ("search for 東京 on youtube", "Search for v1 on youtube", "東京"),
            ("search for jazz and 日本語", "Search for v1", "jazz and 日本語"),
            ("search for jazz, and 日本語", "Search for v1, then 日本語", "jazz"),
        ] {
            assert_eq!(searched(t), (text.to_string(), v.to_string()), "{t}");
        }
        for tail in ["é", "日本", "and 日", "then ü", "👍🏽 ok", "and then 語", "and p", "and 🎷"] {
            for joiner in [" and then ", ", then ", " then ", ", and ", " and ", " on ", " in ", ", "] {
                let _ = Goal::parse(&format!("search for hello{joiner}{tail}"));
                let _ = Goal::parse(&format!("search youtube for hello{joiner}{tail}"));
            }
        }
    }

    #[test]
    fn spoken_search_refusals_and_non_searches() {
        for bad in ["search for", "search for ", "search youtube for", "search for \u{7}x", "search for a\nb",
            "search for a\u{2028}b", "search for a\u{2029}b", "search for .", "search for jazz\tand more"] {
            assert!(Goal::parse(bad).is_none(), "{bad:?}");
        }
        // Not a search command at all: ordinary goals with no value.
        for t in ["search", "look up"] {
            assert!(Goal::parse(t).is_some_and(|g| g.handles.is_empty()), "{t}");
        }
        assert!(Goal::parse(&format!("search for {}", "a".repeat(4001))).is_none());
        assert!(Goal::parse(&format!("search for {}", "a".repeat(4000))).is_some_and(|g| g.handles.len() == 1));
        assert!(Goal::parse(&format!("search for {}", "🎷".repeat(2001))).is_none());
        // Ambiguous verbs are ordinary goals.
        for t in ["find the save button", "look for the save button", "find jazz", "click the search field", "research jazz"] {
            let g = Goal::parse(t).unwrap();
            assert!(g.handles.is_empty() && g.text == t, "{t}");
        }
        // A request wrapped whole in quotes never types the instruction.
        assert!(Goal::parse("\"search for jazz\"").is_none());
        assert!(Goal::parse("“search for jazz”").is_none());
        assert!(Goal::parse("\"search for jazz\".").is_none());
    }

    #[test]
    fn spoken_search_quoted_value_still_works() {
        let g = Goal::parse(r#"search for "rock and roll" and play it"#).unwrap();
        assert_eq!(g.text, "search for v1 and play it");
        assert_eq!(g.handles["v1"], "rock and roll");
        let g = Goal::parse("Search youtube for “Miles Davis”").unwrap();
        assert_eq!(g.handles["v1"], "Miles Davis");
        assert_eq!(g.handles.len(), 1);
    }

    #[test]
    fn open_app_then_search_reaches_the_goal_parser() {
        let launch = super::super::launch::parse("open brave and search for jazz").unwrap();
        assert_eq!(launch.app, "brave");
        let goal = Goal::parse(launch.rest.as_deref().unwrap()).unwrap();
        assert_eq!((goal.text.as_str(), goal.handles["v1"].as_str()), ("Search for v1", "jazz"));
        let launch = super::super::launch::parse("open brave and search for lofi beats and play the first video").unwrap();
        let goal = Goal::parse(launch.rest.as_deref().unwrap()).unwrap();
        assert_eq!(goal.text, "Search for v1, then play the first video");
        assert_eq!(goal.handles["v1"], "lofi beats");
        assert!(super::super::navigation::parse("open brave and search for jazz").is_none());
    }

    fn cmd(state: &Preview, op: &str) -> Command {
        Command {
            version: 1,
            op: op.into(),
            session: state.session.clone(),
            seq: state.next,
            ..Default::default()
        }
    }

    fn goal(state: &Preview, text: &str, speech: bool) -> Command {
        let mut c = cmd(state, "goal");
        c.text = Some(text.into());
        c.source = Some(if speech { "speech" } else { "typed" }.into());
        if speech {
            c.epoch = Some(1);
            c.utterance = Some(1);
        }
        c
    }

    #[test]
    fn new_operations_are_gated_by_phase_and_set_one_effect() {
        let mut s = Preview::new().unwrap();
        let mut rects = cmd(&s, "island_rects");
        rects.rects = Some(vec![[0, 0, 5, 5]]);
        assert_eq!(s.advance(rects), Some("reserved"));
        assert_eq!(s.effect.take(), Some(Effect::Rects(vec![[0, 0, 5, 5]])));
        // Nothing but consent/rects/stop works before consent.
        let g = goal(&s, "hi", false);
        assert_eq!(s.advance(g), None);
        let mut consent = cmd(&s, "consent");
        consent.profile = Some("abc".into());
        consent.voice = Some("local".into());
        assert_eq!(s.advance(consent), Some("ready"));
        assert_eq!(s.effect.take(), Some(Effect::Consent));
        assert_eq!(s.core.lock().unwrap().voice, "local");
        let g = goal(&s, "make it warmer", true);
        assert_eq!(s.advance(g), Some("ready"));
        assert_eq!(s.effect.take(), Some(Effect::Goal { text: "make it warmer".into(), app: None }));
        let mut onset = cmd(&s, "onset");
        onset.epoch = Some(2);
        onset.utterance = Some(1);
        assert_eq!(s.advance(onset), Some("ready"));
        assert_eq!(s.effect.take(), Some(Effect::Onset));
        assert_eq!(s.advance(cmd(&s, "pause")), Some("paused"));
        assert_eq!(s.effect.take(), Some(Effect::Interrupt));
        // Goals and dials are refused while paused; onset is still accepted.
        let g = goal(&s, "x", false);
        assert_eq!(s.advance(g), None);
        let mut dial = cmd(&s, "dial");
        dial.view = Some(1);
        dial.target = Some("e1".into());
        dial.dial_op = Some("begin".into());
        assert_eq!(s.advance(dial), None);
        let mut onset = cmd(&s, "onset");
        onset.epoch = Some(2);
        onset.utterance = Some(2);
        assert_eq!(s.advance(onset), Some("paused"));
        assert_eq!(s.advance(cmd(&s, "stop")), Some("ended"));
    }

    #[test]
    fn live_correction_requires_the_latest_onset_once_and_cannot_resume() {
        for invalid in ["old", "repeat", "continue", "dial", "token"] {
            let mut s = Preview::new().unwrap();
            let mut consent = cmd(&s, "consent");
            consent.voice = Some("live".into());
            assert_eq!(s.advance(consent), Some("ready"));
            let mut token = cmd(&s,"voice_token");
            token.route = Some("gemini_live".into());
            assert_eq!(s.advance(token), Some("ready"));
            for id in [1,2] {
                let mut onset = cmd(&s,"onset");
                onset.epoch = Some(0);
                onset.utterance = Some(id);
                assert_eq!(s.advance(onset), Some("ready"));
            }
            let speech = |s: &Preview, id| {
                let mut goal = cmd(s, "goal");
                goal.text = Some("change destination".into());
                goal.source = Some("speech".into());
                goal.epoch = Some(0);
                goal.utterance = Some(id);
                goal
            };
            let stale = match invalid {
                "old" => speech(&s,1),
                "repeat" => {
                    assert_eq!(s.advance(speech(&s,2)),Some("ready"));
                    speech(&s,2)
                }
                "token" => {
                    let mut again = cmd(&s,"voice_token");
                    again.route = Some("gemini_live".into());
                    again
                }
                other => cmd(&s,other),
            };
            assert_eq!(s.advance(stale),None);
        }
    }

    #[test]
    fn interrupt_bumps_generation_and_returns_the_cleared_cue() {
        let mut core = Core::new(String::new());
        let g = core.planning_generation;
        assert_eq!(core.interrupt(), None);
        assert_eq!(core.planning_generation, g + 1);
        core.cue = Some(Cue { action_id: "a".into(), published: true, fits_unseen: true, deadline: Instant::now(), answer: None });
        assert_eq!(core.interrupt(), Some("a".into()));
        assert!(core.cue.is_none());
        assert_eq!(core.cue_off, Some("a".into()));
    }

    #[test]
    fn only_a_confirmed_act_restarts_the_resume_count() {
        let mut core = Core::new(String::new());
        core.resumes = 3;
        core.settle_sent(false, false, true);
        assert_eq!(core.resumes, 3);
        core.settle_sent(false, true, true);
        assert_eq!(core.resumes, 0);
    }

    #[test]
    fn budget_is_twenty_effects_or_ten_minutes() {
        let mut core = Core::new(String::new());
        assert!(core.budget_left());
        core.effects = MAX_EFFECTS;
        assert!(!core.budget_left());
        core.effects = MAX_EFFECTS;
        assert!(core.budget_left_for(true));
        core.effects = MAX_EFFECTS_AUTOPILOT;
        assert!(!core.budget_left_for(true));
        core.effects = 0;
        core.started = Instant::now() - MAX_SESSION - Duration::from_secs(1);
        assert!(!core.budget_left());
    }
}
