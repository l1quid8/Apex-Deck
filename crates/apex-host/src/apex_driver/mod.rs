//! One volatile Preview per host. The only possible effect is a desktop
//! reservation. No model runs, and accepted text is discarded without logging.
use crate::helper_channel;
use ring::rand::{SecureRandom, SystemRandom};
use serde::Deserialize;
use serde_json::json;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::sync::{watch, Mutex};
use tokio::time::{sleep, timeout};

type Channel = BufReader<UnixStream>;
const TOTAL: Duration = Duration::from_secs(120);

pub(crate) struct LiveSessionCoordinator {
    slot: Mutex<()>,
    enabled: watch::Sender<bool>,
    settings: PathBuf,
    writer: std::sync::Mutex<()>,
}

#[derive(Clone, Copy, PartialEq)]
enum Setting {
    Enable,
    Disable,
    Emergency,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Opening {
    version: u8,
    op: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Command {
    version: u8,
    op: String,
    session: String,
    seq: u64,
    #[serde(default, deserialize_with = "present_text")]
    text: Option<String>,
}

// Missing and null are distinct. Only the text operation accepts this field.
fn present_text<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    String::deserialize(d).map(Some)
}

#[derive(PartialEq, Eq, Clone, Copy)]
enum Phase {
    Reserved,
    Ready,
    Paused,
    Ended,
}

struct Preview {
    session: String,
    next: u64,
    phase: Phase,
    muted: bool,
}
impl Preview {
    fn new() -> Option<Self> {
        let mut bytes = [0u8; 32];
        SystemRandom::new().fill(&mut bytes).ok()?;
        let session = bytes.iter().map(|b| format!("{b:02x}")).collect();
        Some(Self {
            session,
            next: 1,
            phase: Phase::Reserved,
            muted: false,
        })
    }
    fn advance(&mut self, request: Command) -> Option<&'static str> {
        if request.version != 1
            || request.session != self.session
            || request.seq != self.next
            || (request.op == "text") != request.text.is_some()
        {
            return None;
        }
        use Phase::*;
        match (self.phase, request.op.as_str()) {
            (Reserved, "consent") | (Paused, "resume") => self.phase = Ready,
            (Ready, "pause") => self.phase = Paused,
            (Paused | Ready, "mute") => self.muted = true,
            (Paused | Ready, "unmute") => self.muted = false,
            (Ready, "text") => {
                let text = request.text?;
                if text.trim().is_empty() || text.len() > 1024 {
                    return None;
                }
            }
            (Reserved | Ready | Paused, "stop") => self.phase = Ended,
            _ => return None,
        }
        self.next = self.next.checked_add(1)?;
        Some(match self.phase {
            Ready => "ready",
            Paused => "paused",
            Ended => "ended",
            Reserved => return None,
        })
    }
}

async fn read<T: serde::de::DeserializeOwned>(app: &mut Channel) -> Option<T> {
    let mut line = Vec::new();
    app.take(8192).read_until(b'\n', &mut line).await.ok()?;
    if line.last() != Some(&b'\n') {
        return None;
    }
    serde_json::from_slice(&line).ok()
}

async fn reply(app: &mut Channel, state: &str, id: Option<&str>) -> Option<()> {
    let mut object = json!({"version":1,"state":state});
    if let Some(id) = id {
        object["session"] = json!(id);
    }
    let line = format!("{object}\n");
    timeout(
        Duration::from_secs(1),
        app.get_mut().write_all(line.as_bytes()),
    )
    .await
    .ok()?
    .ok()
}

// Signature checks run on blocking workers, never on a Tokio reactor. Move
// the entire channel so cancellation cannot invalidate or reuse its fd.
async fn authenticate(channel: Channel, helper: bool) -> Option<Channel> {
    tokio::task::spawn_blocking(move || {
        apex_provenance::preview_peer(channel.get_ref(), helper).then_some(channel)
    })
    .await
    .ok()
    .flatten()
}

async fn connect_helper() -> Option<Channel> {
    let bundle = helper_channel::verified_bundle().await.ok()?;
    let channel = match helper_channel::connect().await {
        Ok(stream) => stream,
        Err(_) => {
            helper_channel::launch(&bundle, false).await.ok()?;
            loop {
                sleep(Duration::from_millis(50)).await;
                if let Ok(stream) = helper_channel::connect().await {
                    break stream;
                }
            }
        }
    };
    authenticate(channel, true).await
}

async fn reserve_helper(helper: &mut Channel, session: &str) -> Option<bool> {
    let value = helper_channel::rpc(
        helper,
        "driver/reserve",
        json!({"version":1,"session":session}),
    )
    .await
    .ok()?;
    if value["version"] != 1 {
        return None;
    }
    value["reserved"].as_bool()
}

impl LiveSessionCoordinator {
    pub(crate) fn new(data: &Path) -> Arc<Self> {
        let settings = data.join("driver-preview-enabled.json");
        let enabled = crate::authority_file::read(&settings)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<serde_json::Value>(&bytes).ok())
            .is_some_and(|doc| doc == json!({"enabled":true}));
        Arc::new(Self {
            settings,
            enabled: watch::channel(enabled).0,
            slot: Mutex::new(()),
            writer: std::sync::Mutex::new(()),
        })
    }

    // Called on a blocking worker. A dropped settings client cannot cancel
    // revocation or either save. Enabling requires a successful protected write.
    fn change(&self, setting: Setting, cut_off_ucu: impl FnOnce() -> bool) -> &'static str {
        let _writer = self.writer.lock().unwrap();
        let enable = setting == Setting::Enable;
        if !enable {
            self.enabled.send_replace(false);
            // Wait for the cancelled attempt to drop both peer channels.
            // New reservations are already barred, even during a slow save.
            drop(self.slot.blocking_lock());
        }
        // UCU revokes all turns before its own first write. Always attempt
        // both writes, even when the first protected ledger failed.
        let ucu_saved = setting != Setting::Emergency || cut_off_ucu();
        let saved = crate::authority_file::write(
            &self.settings,
            json!({"enabled":enable}).to_string().as_bytes(),
        )
        .is_ok();
        if !saved || !ucu_saved {
            return "save_failed";
        }
        if enable {
            self.enabled.send_if_modified(|value| {
                if *value {
                    return false;
                }
                *value = true;
                true
            });
            "enabled"
        } else {
            "disabled"
        }
    }

    pub(crate) async fn serve(
        self: &Arc<Self>,
        stream: UnixStream,
        cut_off_ucu: impl FnOnce() -> bool + Send + 'static,
    ) {
        let _ = self.start(stream, cut_off_ucu).await;
    }

    async fn start(
        self: &Arc<Self>,
        stream: UnixStream,
        cut_off_ucu: impl FnOnce() -> bool + Send + 'static,
    ) -> Option<()> {
        let mut app = authenticate(BufReader::new(stream), false).await?;
        let request: Opening = timeout(Duration::from_secs(2), read(&mut app))
            .await
            .ok()??;
        if request.version != 1 || !app.buffer().is_empty() {
            return None;
        }
        let setting = match request.op.as_str() {
            "enable" => Some(Setting::Enable),
            "disable" => Some(Setting::Disable),
            "emergency" => Some(Setting::Emergency),
            "reserve" => None,
            _ => return None,
        };
        if let Some(setting) = setting {
            let this = self.clone();
            let state = tokio::task::spawn_blocking(move || this.change(setting, cut_off_ucu))
                .await
                .ok()?;
            return reply(&mut app, state, None).await;
        }
        self.reserve(app, |channel| self.session(channel)).await
    }

    async fn reserve<F>(&self, mut app: Channel, begin: impl FnOnce(Channel) -> F) -> Option<()>
    where
        F: std::future::Future<Output = Option<()>>,
    {
        let mut policy = self.enabled.subscribe();
        if !*policy.borrow() {
            return reply(&mut app, "disabled", None).await;
        }
        let Ok(_slot) = self.slot.try_lock() else {
            return reply(&mut app, "busy", None).await;
        };
        // A rapid off/on still invalidates the old subscription. Cover
        // startup, consent, pending reads and blocked replies with one fence.
        tokio::select! {
            biased;
            _ = policy.changed() => None,
            result = begin(app) => result,
        }
    }

    async fn session(&self, mut app: Channel) -> Option<()> {
        let preview = Preview::new()?;
        let startup = async {
            let mut helper = connect_helper().await?;
            let held = reserve_helper(&mut helper, &preview.session).await?;
            Some((helper, held))
        };
        // Owner loss or pipelined input cancels even a cold start.
        let result = tokio::select! {
            biased;
            _ = app.fill_buf() => return None,
            result = timeout(Duration::from_secs(8), startup) => result.ok().flatten(),
        };
        match result {
            Some((helper, true)) => run(app, helper, preview).await,
            Some((_, false)) => reply(&mut app, "busy", None).await,
            None => reply(&mut app, "unavailable", None).await,
        }
    }
}

async fn run(mut app: Channel, mut helper: Channel, mut state: Preview) -> Option<()> {
    // Any helper input (including driver/ended), EOF or error ends the
    // reservation. Dropping either side never reconnects or retries a command.
    let session = async {
        reply(&mut app, "reserved", Some(&state.session)).await?;
        loop {
            let request = read(&mut app).await?;
            let result = state.advance(request)?;
            if state.phase == Phase::Ended {
                return Some(());
            }
            reply(&mut app, result, Some(&state.session)).await?;
        }
    };
    tokio::select! {
        biased;
        _ = helper.fill_buf() => return None,
        result = timeout(TOTAL, session) => result.ok()??,
    }
    drop(helper);
    reply(&mut app, "ended", None).await
}

mod capabilities;
mod voice_token;

#[cfg(test)]
mod tests;
