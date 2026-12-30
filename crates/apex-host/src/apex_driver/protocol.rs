//! C3 (app ↔ host `driver.sock`): command parsing, reply/event builders and
//! the plain-sentence shelf JSON. No I/O policy lives here.
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::time::timeout;

pub(super) type Channel = BufReader<UnixStream>;

/// The line that opens a connection. Carries no session and no `seq`.
#[derive(Deserialize, Default)]
#[serde(try_from = "RawOpening")]
pub(super) struct Opening {
    pub version: u8,
    pub op: String,
    pub name: Option<String>,
    pub on: Option<bool>,
    pub target: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawOpening {
    version: u8,
    op: String,
    #[serde(default, deserialize_with = "present")]
    name: Option<String>,
    #[serde(default, deserialize_with = "present")]
    on: Option<bool>,
    #[serde(default, deserialize_with = "present")]
    target: Option<String>,
}

impl TryFrom<RawOpening> for Opening {
    type Error = &'static str;

    fn try_from(raw: RawOpening) -> Result<Self, Self::Error> {
        if (raw.name.is_some() || raw.on.is_some()) && raw.op != "capability" {
            return Err("unexpected capability fields");
        }
        if raw.target.is_some() && raw.op != "qualify" {
            return Err("unexpected field `target`");
        }
        Ok(Self {
            version: raw.version,
            op: raw.op,
            name: raw.name,
            on: raw.on,
            target: raw.target,
        })
    }
}

pub(super) fn valid_qualify_target(target: &str) -> bool {
    !target.trim().is_empty()
        && (1..=128).contains(&target.chars().count())
        && target.chars().all(|c| !c.is_control())
}

impl Opening {
    /// Strict per-operation field shape for connection-opening lines.
    pub(super) fn shape_ok(&self) -> bool {
        if self.version != 1 {
            return false;
        }
        let named = self.name.is_some() || self.on.is_some();
        if named != (self.op == "capability") {
            return false;
        }
        if self.target.is_some() != (self.op == "qualify") {
            return false;
        }
        match self.op.as_str() {
            "enable" | "disable" | "emergency" | "reserve" | "profiles" | "rules" => true,
            "capability" => self.name.is_some() && self.on.is_some(),
            "qualify" => self.target.as_deref().is_some_and(valid_qualify_target),
            _ => false,
        }
    }
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
pub(super) struct Command {
    pub version: u8,
    pub op: String,
    pub session: String,
    pub seq: u64,
    #[serde(default, deserialize_with = "present")]
    pub text: Option<String>,
    #[serde(default, deserialize_with = "present")]
    pub source: Option<String>,
    #[serde(default, deserialize_with = "present")]
    pub utterance: Option<u64>,
    #[serde(default, deserialize_with = "present")]
    pub epoch: Option<u64>,
    #[serde(default, deserialize_with = "present")]
    pub profile: Option<String>,
    #[serde(default, deserialize_with = "present")]
    pub voice: Option<String>,
    /// Explicit Full selection. A provider profile alone never conveys agent permissions.
    #[serde(default, deserialize_with = "present")]
    pub agent_id: Option<String>,
    #[serde(default, deserialize_with = "present")]
    pub view: Option<u64>,
    #[serde(default, rename = "ref", deserialize_with = "present")]
    pub target: Option<String>,
    // CONTRACT DEVIATION: §3.4 names the dial sub-operation `op`, which is
    // already the command name in the same object, so it travels as `dial_op`.
    #[serde(default, deserialize_with = "present")]
    pub dial_op: Option<String>,
    #[serde(default, deserialize_with = "present")]
    pub value: Option<f64>,
    #[serde(default, deserialize_with = "present")]
    pub rects: Option<Vec<[i64; 4]>>,
    /// Readback of an already registered frame, never an approval.
    #[serde(default, deserialize_with = "present")]
    pub panel_id: Option<String>,
    #[serde(default, deserialize_with = "present")]
    pub route: Option<String>,
    /// The app (pid, bundle id, optional window id) the person was in when they pressed Option+Space.
    /// Only on `goal`; the helper re-checks all of it against the live window list.
    #[serde(default, deserialize_with = "present")]
    pub app_pid: Option<u64>,
    #[serde(default, deserialize_with = "present")]
    pub app_bundle: Option<String>,
    #[serde(default, deserialize_with = "present")]
    pub app_window: Option<u64>,
}

/// Bundle ids are ASCII letters, digits, `.`, `-`, `_`, with at least one dot. Codes only: the id
/// is never free text.
pub(super) fn valid_bundle(text: &str) -> bool {
    text.len() <= 255
        && text.contains('.')
        && !text.ends_with('.')
        && text.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
}

// Missing and null are distinct for every optional field: null is rejected.
fn present<'de, D, T>(d: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(d).map(Some)
}

/// `^e[1-9][0-9]{0,3}$`
pub(super) fn valid_ref(text: &str) -> bool {
    let rest = text.strip_prefix('e').unwrap_or("");
    (1..=4).contains(&rest.len())
        && rest.bytes().all(|b| b.is_ascii_digit())
        && !rest.starts_with('0')
}

impl Command {
    /// Exactly the fields each operation takes, and no others.
    pub(super) fn shape_ok(&self) -> bool {
        let has = [
            self.text.is_some(),
            self.source.is_some(),
            self.utterance.is_some(),
            self.epoch.is_some(),
            self.profile.is_some(),
            self.voice.is_some(),
            self.view.is_some(),
            self.target.is_some(),
            self.dial_op.is_some(),
            self.value.is_some(),
            self.rects.is_some(),
            self.route.is_some(),
            self.app_pid.is_some(),
            self.app_bundle.is_some(),
            self.app_window.is_some(),
            self.panel_id.is_some(),
            self.agent_id.is_some(),
        ];
        // Order matches `has`: which fields an operation may carry.
        let allowed: &[usize] = match self.op.as_str() {
            "text" => &[0],
            "goal" => &[0, 1, 2, 3, 12, 13, 14],
            "consent" => &[4, 5, 16],
            "onset" => &[2, 3],
            "dial" => &[6, 7, 8, 9],
            "island_rects" => &[10, 15],
            "voice_token" => &[11],
            "pause" | "resume" | "mute" | "unmute" | "stop" | "continue" | "typing" => &[],
            _ => return false,
        };
        if has.iter().enumerate().any(|(i, set)| *set && !allowed.contains(&i)) {
            return false;
        }
        // `text` keeps its PR 1 byte limit. `goal` is 1–1024 *characters* (spec §3.4), the way the
        // app counts them; the 8 KiB line limit already bounds the bytes.
        let text_ok = |t: &Option<String>| {
            t.as_ref().is_some_and(|t| !t.trim().is_empty() && t.len() <= 1024)
        };
        let goal_ok = |t: &Option<String>| {
            t.as_ref().is_some_and(|t| !t.trim().is_empty() && t.chars().count() <= 1024)
        };
        match self.op.as_str() {
            "text" => text_ok(&self.text),
            "goal" => {
                let speech = match self.source.as_deref() {
                    Some("speech") => true,
                    Some("typed") => false,
                    _ => return false,
                };
                let app_ok = match (self.app_pid, self.app_bundle.as_deref()) {
                    (None, None) => self.app_window.is_none(),
                    (Some(pid), Some(bundle)) => {
                        (1..=i32::MAX as u64).contains(&pid)
                            && valid_bundle(bundle)
                            && self.app_window.is_none_or(|w| w <= u32::MAX as u64)
                    }
                    _ => false,
                };
                goal_ok(&self.text) && (self.utterance.is_some() && self.epoch.is_some()) == speech
                    && (self.utterance.is_some() == self.epoch.is_some())
                    && app_ok
            }
            "consent" => {
                self.profile.as_ref().is_none_or(|p| p.len() <= 128)
                    && self.agent_id.as_deref().is_none_or(|id| {
                        self.profile.as_deref().is_some_and(|p| !p.trim().is_empty())
                            && !id.is_empty() && id == id.trim() && id.chars().count() <= 128
                            && !id.chars().any(char::is_control)
                    })
                    && self
                        .voice
                        .as_deref()
                        .is_none_or(|v| matches!(v, "off" | "local" | "cloud" | "live"))
            }
            "onset" => self.utterance.is_some() && self.epoch.is_some(),
            "dial" => {
                let op_ok = match self.dial_op.as_deref() {
                    Some("set") => self.value.is_some_and(f64::is_finite),
                    Some("begin" | "end" | "revert") => self.value.is_none(),
                    _ => false,
                };
                op_ok
                    && self.view.is_some_and(|v| v >= 1)
                    && self.target.as_deref().is_some_and(valid_ref)
            }
            "island_rects" => self.rects.as_ref().is_some_and(|r| {
                r.len() <= 4 && r.iter().all(|r| r[2] >= 1 && r[3] >= 1)
                    && self.panel_id.as_ref().is_none_or(|id| {
                        !r.is_empty() && id.len() == 32
                            && id.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                    })
            }),
            "voice_token" => matches!(self.route.as_deref(), Some("openai" | "gemini" | "gemini_live")),
            _ => true,
        }
    }
}

/// One bounded line, or `None` for EOF, overlong, unterminated or malformed.
pub(super) async fn read<T: serde::de::DeserializeOwned>(app: &mut Channel) -> Option<T> {
    read_from(app).await
}

pub(super) async fn read_from<T, R>(app: &mut BufReader<R>) -> Option<T>
where
    T: serde::de::DeserializeOwned,
    R: tokio::io::AsyncRead + Unpin,
{
    let mut line = Vec::new();
    app.take(8192).read_until(b'\n', &mut line).await.ok()?;
    if line.last() != Some(&b'\n') {
        return None;
    }
    serde_json::from_slice(&line).ok()
}

/// A reply to a numbered command echoes its `seq`; opening replies have none.
pub(super) fn state_line(state: &str, id: Option<&str>, seq: Option<u64>) -> Value {
    let mut object = json!({"version":1,"state":state});
    if let Some(id) = id {
        object["session"] = json!(id);
    }
    if let Some(seq) = seq {
        object["seq"] = json!(seq);
    }
    object
}

pub(super) fn event(name: &str, fields: Value) -> Value {
    let mut object = json!({"version":1,"event":name});
    if let Value::Object(map) = fields {
        for (key, value) in map {
            object[key] = value;
        }
    }
    object
}

pub(super) fn phase_event(phase: &str) -> Value {
    event("phase", json!({"phase":phase}))
}

pub(super) fn ended_event(reason: &str) -> Value {
    event("ended", json!({"reason":reason}))
}

pub(super) fn confirm_cleared(action_id: &str, outcome: &str) -> Value {
    event(
        "confirm_cleared",
        json!({"action_id":action_id,"outcome":outcome}),
    )
}

/// ShelfMessage JSON (§3.4). `cue` is set iff the kind is `confirm`.
pub(super) fn shelf_message(kind: &str, text: &str) -> Value {
    json!({"kind":kind,"spans":[{"text":text}],
           "cue": if kind == "confirm" { json!("⌘↵ · Esc") } else { Value::Null }})
}

pub(super) fn shelf_event(kind: &str, text: &str) -> Value {
    event("shelf", json!({"message":shelf_message(kind, text)}))
}

/// By Feel: a status sentence whose first span is a draggable word (spec §3.4). `label` is already
/// `plain_label`-clean or `None` (then the words are "this setting"). Returns `None` unless the
/// reading is one the app's strict decoder accepts: a finite `value` inside `min < max`, and a
/// helper-style ref. The sentence carries no number; the dial position rides in `adjust` only.
pub(super) fn adjust_message(label: Option<&str>, view: u64, target: &str, value: f64, min: f64, max: f64) -> Option<Value> {
    if !(valid_ref(target) && view >= 1 && value.is_finite() && min.is_finite() && max.is_finite() && min < max)
        || !(min..=max).contains(&value)
    {
        return None;
    }
    Some(json!({"kind":"status","spans":[
        {"text":label.unwrap_or("this setting"),
         "adjust":{"ref":target,"view":view,"value":value,"min":min,"max":max}},
        {"text":" · drag to adjust"}],
        "cue":Value::Null}))
}

pub(super) fn adjust_event(message: Value) -> Value {
    event("shelf", json!({"message":message}))
}

pub(super) fn confirm_event(action_id: &str, text: &str) -> Value {
    event(
        "confirm",
        json!({"action_id":action_id,"message":shelf_message("confirm", text)}),
    )
}

/// Which rules this Host goes by, for the words the app shows before a session. A question of its own: an app from before
/// it takes no reply with a field it doesn't know, and a Host from before it hangs up, which is an answer too.
/// Ordinary Autopilot still asks before payment. Only a client that understands
/// this rule sends the explicitly selected Full agent on consent.
pub(super) fn rules_reply() -> Value { json!({"version":1,"state":"rules","only_asked":true,"full_access_actions":true}) }

/// Untrusted UI text may only appear in a sentence when it is short and
/// plain: no digits, quotes or control characters (By Feel copy rule).
pub(super) fn plain_label(label: &str) -> Option<String> {
    let label = label.trim();
    // The app drops any message its own `hasCodeyText` flags (and then never
    // shows the cue sentence), so keep out what that check keys on: hex runs
    // of 8+ and `x=` style readouts, on top of digits and quotes.
    let hex_run = label
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|w| w.len() >= 8 && w.bytes().all(|b| b.is_ascii_hexdigit()));
    let plain = !label.is_empty()
        && !hex_run
        && !label.contains('=')
        && label.chars().count() <= 40
        && label
            .chars()
            .all(|c| !c.is_control() && !c.is_ascii_digit() && !"\"“”<>`\\{}#".contains(c));
    plain.then(|| label.to_string())
}

/// An installed app's name for a sentence. Unlike a label it may hold a number ("1Password", "Things3"): the helper read it
/// off the app itself. A version or a readout the app would take for a raw value is left out ("Blender 4.2" is Blender).
pub(super) fn app_label(name: &str) -> Option<String> {
    if let Some(plain) = plain_label(name) { return Some(plain) }
    if name.contains(|c: char| c.is_control()) { return None }
    let words: Vec<&str> = name.split_whitespace().collect();
    let numbered = |w: &str| w.bytes().any(|b| b.is_ascii_digit());
    let spelled = |w: &str| w.chars().any(char::is_alphabetic) && w.bytes().filter(u8::is_ascii_digit).count() <= 3
        && !w.contains(|c: char| matches!(c, '.' | ',' | '%' | '×' | '/')) && !w.to_lowercase().split('x').all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
        && !(w.starts_with(['X', 'Y']) && w[1..].starts_with(|c: char| c.is_ascii_digit()))
        && !["px", "pt"].iter().any(|unit| w.strip_suffix(unit).is_some_and(|n| n.ends_with(|c: char| c.is_ascii_digit())));
    // A bare number stands only at the end and after a word ("Fantastical 2", "Excel 2019").
    let kept = |i: usize| !numbered(words[i]) || spelled(words[i]) || i > 0 && i + 1 == words.len() && words[i].len() <= 4
        && words[i].bytes().all(|b| b.is_ascii_digit()) && !matches!(words[i - 1], "X" | "Y") && !numbered(words[i - 1]);
    let name = (0..words.len()).filter(|i| kept(*i)).map(|i| words[i]).collect::<Vec<_>>().join(" ");
    let letters: String = name.chars().filter(|c| !c.is_ascii_digit()).collect();
    (name.chars().count() <= 40 && plain_label(&letters).is_some()
        && !name.split(|c: char| !c.is_ascii_alphanumeric()).any(|w| w.len() >= 8 && w.bytes().all(|b| b.is_ascii_hexdigit()))).then_some(name)
}

pub(super) async fn write_line(app: &mut (impl AsyncWriteExt + Unpin), value: &Value) -> Option<()> {
    let line = format!("{value}\n");
    timeout(Duration::from_secs(1), app.write_all(line.as_bytes()))
        .await
        .ok()?
        .ok()
}

pub(super) async fn reply(
    app: &mut Channel,
    state: &str,
    id: Option<&str>,
    seq: Option<u64>,
) -> Option<()> {
    write_line(app.get_mut(), &state_line(state, id, seq)).await
}

/// Replace each quoted literal with a value handle (`v1`, `v2`, …) so the
/// model never sees typed text. Handles live only in session memory.
pub(super) fn extract_literals(goal: &str) -> (String, Vec<String>) {
    let mut out = String::new();
    let mut values = Vec::new();
    let mut chars = goal.chars().peekable();
    while let Some(c) = chars.next() {
        let close = match c {
            '"' => '"',
            '“' => '”',
            // „So“, «así».
            '„' => '“',
            '«' => '»',
            _ => {
                out.push(c);
                continue;
            }
        };
        let mut body = String::new();
        let mut closed = false;
        for n in chars.by_ref() {
            if n == close {
                closed = true;
                break;
            }
            body.push(n);
        }
        if closed && !body.is_empty() && values.len() < 999 {
            values.push(body);
            out.push_str(&format!("v{}", values.len()));
        } else {
            // Unbalanced or empty quote: keep the text as ordinary words.
            out.push(c);
            out.push_str(&body);
            if closed {
                out.push(close);
            }
        }
    }
    (out, values)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cmd(v: Value) -> Command {
        serde_json::from_value(v).unwrap()
    }

    #[test]
    fn goal_may_carry_the_app_the_person_was_in_and_nothing_else_may() {
        let goal = |extra: Value| {
            let mut v = json!({"version":1,"op":"goal","session":"s","seq":1,"text":"hi","source":"typed"});
            for (k, x) in extra.as_object().unwrap() {
                v[k] = x.clone();
            }
            cmd(v).shape_ok()
        };
        assert!(goal(json!({})));
        assert!(goal(json!({"app_pid":412,"app_bundle":"com.apple.systempreferences"})));
        assert!(goal(json!({"app_pid":412,"app_bundle":"com.apple.Safari","app_window":9001})));
        assert!(!goal(json!({"app_pid":412})), "pid needs a bundle");
        assert!(!goal(json!({"app_bundle":"com.apple.Safari"})), "bundle needs a pid");
        assert!(!goal(json!({"app_window":9})), "window needs an app");
        assert!(!goal(json!({"app_pid":0,"app_bundle":"com.apple.Safari"})));
        assert!(!goal(json!({"app_pid":1,"app_bundle":"not a bundle"})));
        assert!(!goal(json!({"app_pid":1,"app_bundle":"com.apple.Safari","app_window":4294967296u64})));
        let consent = json!({"version":1,"op":"consent","session":"s","seq":1,"app_pid":1,"app_bundle":"com.a.b"});
        assert!(!cmd(consent).shape_ok(), "only goals carry an app");
    }

    #[test]
    fn refs_follow_the_frozen_pattern() {
        for ok in ["e1", "e9999", "e10"] {
            assert!(valid_ref(ok), "{ok}");
        }
        for bad in ["", "e", "e0", "e01", "e10000", "E1", "v1", "e1 ", "e-1"] {
            assert!(!valid_ref(bad), "{bad}");
        }
    }

    #[test]
    fn the_rules_question_stands_alone() {
        let opening = |v: Value| serde_json::from_value::<Opening>(v).is_ok_and(|o| o.shape_ok());
        assert!(opening(json!({"version":1,"op":"rules"})) && opening(json!({"version":1,"op":"profiles"})));
        assert!(!opening(json!({"version":1,"op":"rules","name":"decide","on":true})) && !opening(json!({"version":1,"op":"rules","extra":1})));
        assert_eq!(rules_reply(), json!({"version":1,"state":"rules","only_asked":true,"full_access_actions":true}));
    }

    #[test]
    fn shapes_are_exact_per_operation() {
        let base = |op: &str| json!({"version":1,"op":op,"session":"s","seq":1});
        let with = |op: &str, extra: Value| {
            let mut v = base(op);
            for (k, x) in extra.as_object().unwrap() {
                v[k] = x.clone();
            }
            cmd(v)
        };
        assert!(cmd(base("consent")).shape_ok());
        assert!(with("consent", json!({"profile":"p","voice":"local"})).shape_ok());
        assert!(with("consent", json!({"profile":"p","agent_id":"chosen"})).shape_ok());
        assert!(!with("consent", json!({"agent_id":"chosen"})).shape_ok());
        for bad in ["", " ", " chosen", "a\nb", &"a".repeat(129)] {
            assert!(!with("consent", json!({"profile":"p","agent_id":bad})).shape_ok());
        }
        assert!(!with("goal", json!({"source":"typed","text":"hi","agent_id":"chosen"})).shape_ok());
        assert!(!with("consent", json!({"voice":"loud"})).shape_ok());
        assert!(!with("pause", json!({"text":"x"})).shape_ok());
        assert!(!cmd(base("approve")).shape_ok());
        assert!(with("goal", json!({"text":"hi","source":"typed"})).shape_ok());
        assert!(!with("goal", json!({"text":"hi","source":"typed","epoch":1,"utterance":1})).shape_ok());
        assert!(with("goal", json!({"text":"hi","source":"speech","epoch":1,"utterance":2})).shape_ok());
        assert!(!with("goal", json!({"text":"hi","source":"speech"})).shape_ok());
        assert!(!with("goal", json!({"text":"hi","source":"voice"})).shape_ok());
        // 1–1024 *characters*, as the app counts them: 1024 two-byte characters pass, 1025 do not.
        assert!(with("goal", json!({"text":"é".repeat(1024),"source":"typed"})).shape_ok());
        assert!(!with("goal", json!({"text":"é".repeat(1025),"source":"typed"})).shape_ok());
        assert!(with("onset", json!({"epoch":1,"utterance":1})).shape_ok());
        assert!(!cmd(base("onset")).shape_ok());
        let dial = |o: &str, v: Option<f64>| {
            let mut x = json!({"view":2,"ref":"e3","dial_op":o});
            if let Some(v) = v {
                x["value"] = json!(v);
            }
            with("dial", x).shape_ok()
        };
        assert!(dial("begin", None) && dial("set", Some(0.5)) && dial("revert", None));
        assert!(!dial("set", None) && !dial("begin", Some(1.0)) && !dial("poke", None));
        // `probe` is the host's own read-only question to the helper; the app can never send it.
        assert!(!dial("probe", None) && !dial("probe", Some(0.5)));
        assert!(with("island_rects", json!({"rects":[[0,0,10,10]]})).shape_ok());
        let panel = "a".repeat(32);
        assert!(with("island_rects", json!({"rects":[[0,0,10,10]],"panel_id":panel})).shape_ok());
        for invalid in ["".to_string(), "a".repeat(31), "f".repeat(33), "F".repeat(32), "g".repeat(32)] {
            assert!(!with("island_rects", json!({"rects":[[0,0,10,10]],"panel_id":invalid})).shape_ok());
        }
        assert!(!with("island_rects", json!({"rects":[],"panel_id":panel})).shape_ok());
        assert!(!with("text", json!({"text":"hi","panel_id":panel})).shape_ok());
        assert!(!with("pause", json!({"panel_id":panel})).shape_ok());
        assert!(!with("island_rects", json!({"rects":[[0,0,0,10]]})).shape_ok());
        assert!(!with("island_rects", json!({"rects":vec![[0,0,1,1];5]})).shape_ok());
        assert!(with("voice_token", json!({"route":"gemini"})).shape_ok());
        assert!(!with("voice_token", json!({"route":"x"})).shape_ok());
    }

    #[test]
    fn null_fields_and_unknown_keys_are_rejected() {
        for extra in [json!({"epoch":null}), json!({"approve":true}), json!({"text":null})] {
            let mut v = json!({"version":1,"op":"consent","session":"s","seq":1});
            v[extra.as_object().unwrap().keys().next().unwrap()] =
                extra.as_object().unwrap().values().next().unwrap().clone();
            assert!(serde_json::from_value::<Command>(v).is_err());
        }
    }

    #[test]
    fn literals_become_handles() {
        assert_eq!(
            extract_literals("Type \"hello there\" and “bye”"),
            ("Type v1 and v2".into(), vec!["hello there".into(), "bye".into()])
        );
        assert_eq!(extract_literals("say \"unclosed"), ("say \"unclosed".into(), vec![]));
        assert_eq!(extract_literals("plain"), ("plain".into(), vec![]));
    }

    #[test]
    fn labels_stay_plain() {
        assert_eq!(plain_label(" Blue adapter "), Some("Blue adapter".into()));
        for bad in ["", "7", "x".repeat(41).as_str(), "a\nb", "Say \"hi\"", "128 px", "#general", "Join #add"] {
            assert_eq!(plain_label(bad), None, "{bad}");
        }
    }

    #[test]
    fn an_app_may_have_a_number_in_its_name() {
        for name in ["1Password", "Things3", "Fantastical 2", "Microsoft Excel 2019", "Safari", "Final Cut Pro", "Affinity Photo 2", "3DMark", "Office365"] {
            assert_eq!(app_label(name).as_deref(), Some(name));
        }
        for (name, shown) in [("Blender 4.2", "Blender"), ("Parallels 20.1 Tools", "Parallels Tools"), ("8x8 Work", "Work"), ("macOS X 128", "macOS X"), ("Sizer 128px", "Sizer"), ("Tool 12 34", "Tool")] {
            assert_eq!(app_label(name).as_deref(), Some(shown), "{name}");
        }
        for bad in ["", "7", "4.2", "a\u{7}b1", "#1", "deadbeef01", "x=1"] { assert_eq!(app_label(bad), None, "{bad}") }
    }

    /// The words the app's `hasCodeyText` keys on, restated: a digit, `=`, `#`, or a run of 8+ hex.
    fn codey(text: &str) -> bool {
        text.chars().any(|c| c.is_ascii_digit() || c == '=' || c == '#')
            || text.split(|c: char| !c.is_ascii_alphanumeric()).any(|w| w.len() >= 8 && w.bytes().all(|b| b.is_ascii_hexdigit()))
    }

    #[test]
    fn the_adjust_sentence_is_plain_copy_and_carries_the_dial_only_in_the_span() {
        let m = adjust_message(plain_label("Warmth").as_deref(), 7, "e3", 0.4, 0.0, 1.0).unwrap();
        assert_eq!(m["kind"], "status");
        assert!(m["cue"].is_null());
        let words: String = m["spans"].as_array().unwrap().iter().map(|s| s["text"].as_str().unwrap()).collect();
        assert_eq!(words, "Warmth · drag to adjust");
        assert!(!codey(&words), "{words}");
        assert_eq!(m["spans"][0]["adjust"], json!({"ref":"e3","view":7,"value":0.4,"min":0.0,"max":1.0}));
        assert!(m["spans"][1].get("adjust").is_none());
        // No label ⇒ the stock words, also plain.
        let m = adjust_message(None, 1, "e12", 3.0, 0.0, 10.0).unwrap();
        assert_eq!(m["spans"][0]["text"], "this setting");
        assert!(!codey("this setting · drag to adjust"));
    }

    #[test]
    fn an_adjust_reading_the_app_would_reject_is_never_built() {
        // The app decodes strictly and drops the whole message, so the host must not send these.
        for (target, view, value, min, max) in [
            ("3", 1, 0.5, 0.0, 1.0), ("e0", 1, 0.5, 0.0, 1.0), ("e10000", 1, 0.5, 0.0, 1.0), ("e1", 0, 0.5, 0.0, 1.0),
            ("e1", 1, 2.0, 0.0, 1.0), ("e1", 1, -1.0, 0.0, 1.0), ("e1", 1, 0.5, 1.0, 1.0), ("e1", 1, 0.5, 1.0, 0.0),
            ("e1", 1, f64::NAN, 0.0, 1.0), ("e1", 1, 0.5, f64::NEG_INFINITY, 1.0), ("e1", 1, 0.5, 0.0, f64::INFINITY),
        ] {
            assert!(adjust_message(None, view, target, value, min, max).is_none(), "{target} {view} {value} {min} {max}");
        }
        assert!(adjust_message(None, 1, "e1", 0.0, 0.0, 1.0).is_some());
        assert!(adjust_message(None, 1, "e1", 1.0, 0.0, 1.0).is_some());
    }

    #[test]
    fn replies_echo_seq_and_events_never_do() {
        assert_eq!(state_line("ready", Some("s"), Some(4)), json!({"version":1,"state":"ready","session":"s","seq":4}));
        assert_eq!(state_line("disabled", None, None), json!({"version":1,"state":"disabled"}));
        let confirm = confirm_event("a", "Click?");
        assert!(confirm.get("seq").is_none());
        assert_eq!(confirm["message"]["cue"], "⌘↵ · Esc");
        assert!(shelf_message("status", "Hi")["cue"].is_null());
    }

    #[test]
    fn opening_enforces_strict_fields_and_qualify_target_bounds() {
        let ok_qualify: Opening = serde_json::from_value(json!({
            "version": 1,
            "op": "qualify",
            "target": "preset:openai:gpt-4o-mini"
        }))
        .unwrap();
        assert!(ok_qualify.shape_ok());
        assert_eq!(ok_qualify.target.as_deref(), Some("preset:openai:gpt-4o-mini"));

        let max_target: Opening = serde_json::from_value(json!({
            "version": 1,
            "op": "qualify",
            "target": "é".repeat(128)
        }))
        .unwrap();
        assert!(max_target.shape_ok());

        for bad in [
            json!({"version": 1, "op": "qualify", "target": null}),
            json!({"version": 1, "op": "qualify", "target": "agent:a", "extra": 1}),
            json!({"version": 1, "op": "qualify", "target": "agent:a", "name": "decide"}),
            json!({"version": 1, "op": "qualify", "target": "agent:a", "on": true}),
            json!({"version": 1, "op": "reserve", "target": "agent:a"}),
            json!({"version": 1, "op": "profiles", "target": "agent:a"}),
            json!({"version": 1, "op": "capability", "name": "decide", "on": true, "target": "agent:a"}),
            json!({"version": 1, "op": "reserve", "name": "decide"}),
        ] {
            assert!(serde_json::from_value::<Opening>(bad.clone()).is_err(), "{bad}");
        }

        for bad_shape in [
            json!({"version": 1, "op": "qualify"}),
            json!({"version": 2, "op": "qualify", "target": "agent:a"}),
            json!({"version": 1, "op": "qualify", "target": ""}),
            json!({"version": 1, "op": "qualify", "target": "   "}),
            json!({"version": 1, "op": "qualify", "target": "x".repeat(129)}),
            json!({"version": 1, "op": "qualify", "target": "agent:a\nb"}),
            json!({"version": 1, "op": "qualify", "target": "agent:a\u{0000}b"}),
            json!({"version": 1, "op": "qualify", "target": "agent:a\u{007f}b"}),
            json!({"version": 1, "op": "capability", "name": "decide"}),
            json!({"version": 1, "op": "capability"}),
            json!({"version": 1, "op": "unknown"}),
        ] {
            let parsed: Opening = serde_json::from_value(bad_shape.clone()).unwrap();
            assert!(!parsed.shape_ok(), "{bad_shape}");
        }
    }
}
