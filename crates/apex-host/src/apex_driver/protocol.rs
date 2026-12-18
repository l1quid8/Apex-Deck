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
#[serde(deny_unknown_fields)]
pub(super) struct Opening {
    pub version: u8,
    pub op: String,
    #[serde(default, deserialize_with = "present")]
    pub name: Option<String>,
    #[serde(default, deserialize_with = "present")]
    pub on: Option<bool>,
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
    #[serde(default, deserialize_with = "present")]
    pub route: Option<String>,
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
        ];
        // Order matches `has`: which fields an operation may carry.
        let allowed: &[usize] = match self.op.as_str() {
            "text" => &[0],
            "goal" => &[0, 1, 2, 3],
            "consent" => &[4, 5],
            "onset" => &[2, 3],
            "dial" => &[6, 7, 8, 9],
            "island_rects" => &[10],
            "voice_token" => &[11],
            "pause" | "resume" | "mute" | "unmute" | "stop" | "continue" => &[],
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
                goal_ok(&self.text) && (self.utterance.is_some() && self.epoch.is_some()) == speech
                    && (self.utterance.is_some() == self.epoch.is_some())
            }
            "consent" => {
                self.profile.as_ref().is_none_or(|p| p.len() <= 128)
                    && self
                        .voice
                        .as_deref()
                        .is_none_or(|v| matches!(v, "off" | "local" | "cloud"))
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
            }),
            "voice_token" => matches!(self.route.as_deref(), Some("openai" | "gemini")),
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

pub(super) fn confirm_event(action_id: &str, text: &str) -> Value {
    event(
        "confirm",
        json!({"action_id":action_id,"message":shelf_message("confirm", text)}),
    )
}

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
    fn refs_follow_the_frozen_pattern() {
        for ok in ["e1", "e9999", "e10"] {
            assert!(valid_ref(ok), "{ok}");
        }
        for bad in ["", "e", "e0", "e01", "e10000", "E1", "v1", "e1 ", "e-1"] {
            assert!(!valid_ref(bad), "{bad}");
        }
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
        assert!(with("island_rects", json!({"rects":[[0,0,10,10]]})).shape_ok());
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
    fn replies_echo_seq_and_events_never_do() {
        assert_eq!(state_line("ready", Some("s"), Some(4)), json!({"version":1,"state":"ready","session":"s","seq":4}));
        assert_eq!(state_line("disabled", None, None), json!({"version":1,"state":"disabled"}));
        let confirm = confirm_event("a", "Click?");
        assert!(confirm.get("seq").is_none());
        assert_eq!(confirm["message"]["cue"], "⌘↵ · Esc");
        assert!(shelf_message("status", "Hi")["cue"].is_null());
    }
}
