//! Session state. `Preview` is the ordered, bound command state machine from
//! PR 1 (now with the §3.4 operations); `Core` is the part the decision task
//! shares with the session loop. Nothing here does I/O.
use super::decision::Deps;
use super::protocol::Command;
use ring::rand::{SecureRandom, SystemRandom};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::oneshot;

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
    Dial { view: u64, target: String, op: String, value: Option<f64> },
    Rects(Vec<[i64; 4]>),
    VoiceToken(String),
}

/// The app the person was in when they pressed Option+Space. Each goal asks the helper to bind it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct TargetHint {
    pub pid: u32,
    pub bundle: String,
    pub window: Option<u32>,
}

pub(super) struct Cue {
    pub action_id: String,
    pub deadline: Instant,
    pub answer: Option<oneshot::Sender<bool>>,
}

/// An app to bring forward, then (optionally) the rest of the goal. `full` is the whole request
/// as an ordinary goal, used when no installed app has that name.
#[derive(Clone)]
pub(super) struct LaunchPlan {
    pub app: String,
    /// Words followed the open clause (`rest` is None when they didn't make a goal).
    pub has_rest: bool,
    pub rest: Option<Goal>,
    pub full: Option<Goal>,
}

#[derive(Clone)]
pub(super) struct Goal {
    /// Goal text with literals already replaced by value handles.
    pub text: String,
    pub handles: HashMap<String, String>,
    /// A direct typing command permits only one replacement in this field.
    pub field: Option<String>,
}

impl Goal {
    pub(super) fn parse(text: &str) -> Option<Self> {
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
        if let Some((verb, rest)) = command.split_once(char::is_whitespace) {
            if verb.eq_ignore_ascii_case("type") {
                if text.chars().any(char::is_control) || text.contains(['\u{2028}', '\u{2029}']) {
                    return None;
                }
                let rest = rest.trim_start();
                if let Some(goal) = Self::typing(rest) {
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
                    let handles = values.into_iter().enumerate().map(|(i, v)| (format!("v{}", i + 1), v)).collect();
                    return Some(Self { text: clean, handles, field: None });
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
                let text = if after.is_empty() { "Type v1".to_string() } else { format!("Type v1, then {after}") };
                return Some(Self { text, handles: HashMap::from([("v1".into(), value.into())]), field: None });
            }
        }
        if wrapped.is_some() && !command.contains(['"', '“', '”']) {
            return None;
        }
        let (clean, values) = super::protocol::extract_literals(text);
        let handles = values.into_iter().enumerate().map(|(i, v)| (format!("v{}", i + 1), v)).collect();
        Some(Self { text: clean, handles, field: None })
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
            text: format!("Type v1 into {article}{field}{suffix}"),
            handles: HashMap::from([("v1".into(), value.into())]),
            field: Some(field),
        })
    }
}

/// State shared between the session loop and the decision task. Locked only
/// briefly, never across an await.
pub(super) struct Core {
    pub session: String,
    pub planning_generation: u64,
    pub intent_revision: u64,
    pub next_view: u64,
    pub effects: u32,
    pub started: Instant,
    pub cue: Option<Cue>,
    /// A cue was (or may have been) switched on in the helper and not yet off.
    pub cue_off: Option<String>,
    pub acting: bool,
    pub goal: Option<Goal>,
    /// Taken before any await. A browser request cannot be replayed with Continue.
    pub navigation: Option<Result<super::navigation::Navigation, ()>>,
    /// "open <app> [and …]". Taken before any await, like `navigation`.
    pub launch: Option<LaunchPlan>,
    /// Bundle ID of the app the helper last bound (only from the newest bind).
    pub target_bundle: Option<String>,
    pub rects: Vec<[i64; 4]>,
    pub profile: Option<String>,
    pub voice: String,
    /// Why the last target bind failed (a code), so the goal can say what went wrong.
    pub target_failure: Option<String>,
    /// How long a cue waits for ⌘↵ (a field so tests can shorten it).
    pub cue_window: Duration,
}

impl Core {
    pub(super) fn new(session: String) -> Self {
        Self {
            session,
            planning_generation: 1,
            intent_revision: 0,
            next_view: 1,
            effects: 0,
            started: Instant::now(),
            cue: None,
            cue_off: None,
            acting: false,
            goal: None,
            navigation: None,
            launch: None,
            target_bundle: None,
            rects: Vec::new(),
            profile: None,
            voice: "off".into(),
            target_failure: None,
            cue_window: CUE_WINDOW,
        }
    }

    /// Onset, takeover, stop, mute, new goal: bump the generation and drop the
    /// pending proposal's cue. Returns the cue that was cleared, if any.
    pub(super) fn interrupt(&mut self) -> Option<String> {
        self.planning_generation += 1;
        self.acting = false;
        let cue = self.cue.take()?;
        self.cue_off = Some(cue.action_id.clone());
        Some(cue.action_id)
    }

    #[cfg(test)]
    pub(super) fn budget_left(&self) -> bool { self.budget_left_for(false) }

    pub(super) fn budget_left_for(&self, autopilot: bool) -> bool {
        let max = if autopilot { MAX_EFFECTS_AUTOPILOT } else { MAX_EFFECTS };
        self.effects < max && self.started.elapsed() < MAX_SESSION
    }
}

pub(super) type Shared = Arc<Mutex<Core>>;

pub(super) struct Preview {
    pub(super) session: String,
    pub(super) next: u64,
    pub(super) phase: Phase,
    pub(super) muted: bool,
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
        let mut effect = None;
        match (self.phase, request.op.as_str()) {
            (Reserved, "consent") => {
                self.phase = Ready;
                let mut core = self.core.lock().unwrap();
                core.profile = request.profile;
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
            (Paused | Ready, "mute") => {
                self.muted = true;
                effect = Some(Effect::Interrupt);
            }
            (Paused | Ready, "unmute") => self.muted = false,
            (Ready, "text" | "goal") => {
                let app = match (request.app_pid, request.app_bundle) {
                    (Some(pid), Some(bundle)) => Some(TargetHint {
                        pid: u32::try_from(pid).ok()?,
                        bundle,
                        window: request.app_window.map(|w| u32::try_from(w).ok()).unwrap_or(None),
                    }),
                    _ => None,
                };
                effect = Some(Effect::Goal { text: request.text?, app });
            }
            (Paused | Ready, "onset") => effect = Some(Effect::Onset),
            (Ready, "continue") => effect = Some(Effect::Continue),
            (Ready, "dial") => {
                effect = Some(Effect::Dial {
                    view: request.view?,
                    target: request.target?,
                    op: request.dial_op?,
                    value: request.value,
                });
            }
            (Reserved | Ready | Paused, "island_rects") => effect = Some(Effect::Rects(request.rects?)),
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
            "Type two words into Note", "Type this into", "Type this into Note and submit",
            "Type this into “Note”", "Type this\ninto Note", "Type this\tinto Note",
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
        assert!(Goal::parse("Type two words into Note").is_none());
        assert!(Goal::parse(&format!("type {}", "a".repeat(4001))).is_none());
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
    fn interrupt_bumps_generation_and_returns_the_cleared_cue() {
        let mut core = Core::new(String::new());
        let g = core.planning_generation;
        assert_eq!(core.interrupt(), None);
        assert_eq!(core.planning_generation, g + 1);
        core.cue = Some(Cue { action_id: "a".into(), deadline: Instant::now(), answer: None });
        assert_eq!(core.interrupt(), Some("a".into()));
        assert!(core.cue.is_none());
        assert_eq!(core.cue_off, Some("a".into()));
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
