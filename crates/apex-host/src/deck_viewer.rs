use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    sync::Mutex,
    time::{Duration, Instant},
};

const HEARTBEAT: Duration = Duration::from_secs(8);
const OFFER: Duration = Duration::from_secs(45);
const VIEW: Duration = Duration::from_secs(300);
const CONTROLS: Duration = Duration::from_secs(60);
const ENDED: &str = "Sharing ended. Start a new session in Deck on the computer.";

#[derive(schemars::JsonSchema, Debug, Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum ViewAction {
    Chat,
    Tasks,
    ScrollUp,
    ScrollDown,
}

#[derive(schemars::JsonSchema, Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum DesktopRequest {
    Tick,
    Decide { controls: bool, allow: bool },
    Frame { frame: u64, jpeg: String },
    Stop,
}

#[derive(schemars::JsonSchema, Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum PhoneRequest {
    Ask,
    Poll { id: String },
    Controls { id: String },
    Act { id: String, frame: u64, action: ViewAction },
    Stop { id: String },
}

#[derive(Default)]
pub(crate) struct DeckViewer(Mutex<Option<Sharing>>);

struct Sharing {
    id: String,
    local: String,
    seen: Instant,
    expires: Instant,
    remote: Option<Remote>,
}

struct Remote {
    session: String,
    endpoint: String,
    seen: Instant,
    approved: bool,
    requesting: bool,
    input: Option<Instant>,
    frame: u64,
    image: Option<String>,
    action: Option<ViewAction>,
    delivered: bool,
}

impl Sharing {
    fn alive(&self, now: Instant) -> bool {
        self.expires > now
            && self.seen + HEARTBEAT > now
            && self.remote.as_ref().is_none_or(|peer| peer.seen + HEARTBEAT > now)
    }
}

impl DeckViewer {
    pub(crate) fn open(&self, local: &str, id: String, now: Instant) -> Result<Value, String> {
        if !(24..=64).contains(&id.len()) || !id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-') {
            return Err("Invalid sharing offer.".into());
        }
        let mut slot = self.0.lock().unwrap();
        if slot.as_ref().is_some_and(|session| session.alive(now)) {
            return Err("Stop sharing the other Deck window first.".into());
        }
        *slot = Some(Sharing { id, local: local.into(), seen: now, expires: now + OFFER, remote: None });
        Ok(json!({"opened":true}))
    }

    fn with_session(&self, now: Instant, f: impl FnOnce(&mut Sharing) -> Result<Value, String>) -> Result<Value, String> {
        let mut slot = self.0.lock().unwrap();
        let Some(session) = slot.as_mut().filter(|s| s.alive(now)) else {
            *slot = None;
            return Err(ENDED.into());
        };
        if let Some(peer) = session.remote.as_mut() {
            if peer.input.is_some_and(|expiry| expiry <= now) {
                peer.input = None;
                peer.action = None;
            }
        }
        let result = f(session);
        if session.expires <= now {
            *slot = None;
        }
        result
    }

    pub(crate) fn desktop(&self, local: &str, request: DesktopRequest, now: Instant) -> Result<Value, String> {
        self.with_session(now, |session| {
            if session.local != local { return Err(ENDED.into()); }
            session.seen = now;
            if matches!(request, DesktopRequest::Stop) {
                session.expires = now;
                return Ok(Value::Null);
            }
            let Some(peer) = session.remote.as_mut() else {
                return if matches!(request, DesktopRequest::Tick) { Ok(json!({"state":"offered"})) } else { Err(ENDED.into()) };
            };
            match request {
                DesktopRequest::Decide { controls: false, allow } if !peer.approved => {
                    if !allow { session.expires = now; return Ok(Value::Null); }
                    peer.approved = true;
                    session.expires = now + VIEW;
                }
                DesktopRequest::Decide { controls: true, allow } if peer.approved && peer.requesting => {
                    peer.requesting = false;
                    peer.input = allow.then_some(now + CONTROLS);
                }
                DesktopRequest::Frame { frame, jpeg } if peer.approved && !peer.requesting && !peer.delivered && peer.image.is_none()
                        && peer.action.is_none() && frame == peer.frame + 1 => {
                    if jpeg.len() > 262_144 || !STANDARD.decode(&jpeg).is_ok_and(|image| {
                        image.starts_with(&[255, 216, 255]) && image.ends_with(&[255, 217])
                    }) { return Err("Invalid Deck frame.".into()); }
                    peer.image = Some(jpeg);
                    peer.frame = frame;
                    peer.delivered = false;
                }
                DesktopRequest::Tick => {
                    let state = if !peer.approved { "confirm" } else if peer.requesting { "controls" } else { "viewing" };
                    let action = peer.action.take();
                    return Ok(json!({
                        "state":state, "endpoint":peer.endpoint, "controls":peer.input.is_some(),
                        "action":action, "frame":peer.frame,
                        "capture":peer.approved && !peer.requesting && peer.image.is_none() && !peer.delivered && action.is_none(),
                    }));
                }
                _ => return Err(ENDED.into()),
            }
            Ok(json!({"accepted":true}))
        })
    }

    pub(crate) fn phone(&self, client: &str, endpoint: &str, request: PhoneRequest, now: Instant) -> Result<Value, String> {
        self.with_session(now, |session| {
            let id = match &request {
                PhoneRequest::Ask => {
                    if session.remote.is_some() {
                        return Err("Someone already requested this Deck window.".into());
                    }
                    session.remote = Some(Remote {
                        session: client.into(),
                        endpoint: endpoint.into(),
                        seen: now,
                        approved: false,
                        requesting: false,
                        input: None,
                        frame: 0,
                        image: None,
                        action: None,
                        delivered: false,
                    });
                    return Ok(json!({"id":session.id,"state":"waiting"}));
                }
                PhoneRequest::Poll { id }
                | PhoneRequest::Controls { id }
                | PhoneRequest::Act { id, .. }
                | PhoneRequest::Stop { id } => id,
            };
            let Some(peer) = session
                .remote
                .as_mut()
                .filter(|peer| id == &session.id && peer.endpoint == endpoint && peer.session == client)
            else {
                return Err(ENDED.into());
            };
            peer.seen = now;
            match request {
                PhoneRequest::Stop { .. } => {
                    session.expires = now;
                    return Ok(Value::Null);
                }
                PhoneRequest::Controls { .. } if peer.approved && peer.delivered && peer.input.is_none() && !peer.requesting => {
                    peer.requesting = true;
                    peer.image = None;
                    peer.delivered = false;
                }
                PhoneRequest::Act { action, frame, .. } if peer.approved => {
                    if peer.input.is_none() {
                        return Ok(json!({"accepted":false, "reason":"controls_required"}));
                    }
                    if !peer.delivered || frame != peer.frame {
                        return Ok(json!({"accepted":false, "reason":"frame_changed"}));
                    }
                    if matches!(action, ViewAction::Tasks) {
                        return Ok(json!({"accepted":false, "reason":"unsupported"}));
                    }
                    peer.delivered = false;
                    peer.action = Some(action);
                }
                PhoneRequest::Poll { .. } => {
                    let image = peer.image.take();
                    peer.delivered = image.is_some();
                    let state = if !peer.approved {
                        "waiting"
                    } else if peer.requesting {
                        "controls"
                    } else {
                        "viewing"
                    };
                    return Ok(json!({
                        "state":state, "controls":peer.input.is_some(), "frame":peer.frame, "jpeg":image,
                        "seconds":session.expires.saturating_duration_since(now).as_secs()
                    }));
                }
                _ => return Err("This frame or permission changed. Wait for the current view.".into()),
            }
            Ok(json!({"accepted":true}))
        })
    }

    fn closed(&self, id: &str) {
        let mut slot = self.0.lock().unwrap();
        if slot.as_ref().is_some_and(|s| s.local == id || s.remote.as_ref().is_some_and(|p| p.session == id)) {
            *slot = None;
        }
    }
}

impl crate::Host {
    pub fn close_deck_viewer_session(&self, id: &str) {
        self.deck_viewer.closed(id);
    }
}

#[cfg(test)]
mod tests;
