//! The subscriptions this machine is signed in to, and the sign-ins under way.
//! The tool's own command signs in (`apex_adapters::provider_login`). A client
//! gets the page to open and gives back a code, and never sees a login.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use apex_adapters::provider_login::{self as adapter, Login, LoginKind, LoginState, LoginStep, LoginStore};
use apex_core::AgentTool;
use serde::{Deserialize, Serialize};

use crate::events::HostEvent;
use crate::Host;

/// How long a finished sign-in can still be asked about.
const KEPT: Duration = Duration::from_secs(5 * 60);
/// How long closing down waits for the tools to stop.
const END_WAIT: Duration = Duration::from_secs(5);

/// A code on its way to the tool. Never printed, whoever logs a command.
#[derive(schemars::JsonSchema, Clone, Deserialize)]
#[serde(transparent)]
pub struct CodeText(String);

impl std::fmt::Debug for CodeText {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("CodeText(…)")
    }
}

/// One tool's sign-in on this machine.
#[derive(schemars::JsonSchema, Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderLogin {
    pub tool: AgentTool,
    pub store: LoginStore,
    pub state: LoginState,
    pub kind: LoginKind,
}

#[derive(schemars::JsonSchema, Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LoginStage {
    /// The tool is getting its sign-in page.
    Starting,
    /// Waiting for the person.
    Waiting,
    /// The tool is finishing.
    Checking,
    Done,
    Failed,
}

/// A sign-in under way. The page and code are only good for this one.
#[derive(schemars::JsonSchema, Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderLoginProgress {
    pub id: String,
    pub tool: AgentTool,
    pub store: LoginStore,
    pub kind: LoginKind,
    pub stage: LoginStage,
    /// The page to open.
    pub url: Option<String>,
    /// The code to enter there, for a tool that gives one.
    pub code: Option<String>,
    /// Why it failed.
    pub problem: Option<String>,
}

pub(crate) struct Running {
    tool: AgentTool,
    store: LoginStore,
    login: Login,
    ended: Mutex<Option<Instant>>,
}

#[derive(Default)]
pub(crate) struct ProviderLogins {
    running: Mutex<BTreeMap<String, Arc<Running>>>,
}

impl ProviderLogins {
    fn find(&self, id: &str) -> Result<Arc<Running>, String> {
        self.running.lock().unwrap().get(id).cloned().ok_or_else(|| "That sign-in is over. Start it again.".to_string())
    }

    /// Adds `new`, in place of one for the same login, and forgets old ones.
    fn put(&self, id: String, new: Arc<Running>) {
        let mut running = self.running.lock().unwrap();
        running.retain(|_, old| {
            let same = (old.tool, old.store) == (new.tool, new.store);
            if same {
                old.login.cancel();
            }
            !same && !old.ended.lock().unwrap().is_some_and(|at| at.elapsed() > KEPT)
        });
        running.insert(id, new);
    }

    /// Stop every sign-in, so no tool is left waiting for one once the app is gone.
    pub(crate) fn cancel_all(&self) -> Vec<Arc<Running>> {
        let all: Vec<_> = std::mem::take(&mut *self.running.lock().unwrap()).into_values().collect();
        for one in &all {
            one.login.cancel();
        }
        all
    }

    pub(crate) async fn end_all(&self) {
        let all = self.cancel_all();
        let _ = tokio::time::timeout(END_WAIT, futures::future::join_all(all.iter().map(|one| one.login.finished()))).await;
    }
}

fn progress(id: &str, running: &Running) -> ProviderLoginProgress {
    let (stage, url, code, problem) = match running.login.step() {
        LoginStep::Starting => (LoginStage::Starting, None, None, None),
        LoginStep::Waiting { url, code } => (LoginStage::Waiting, Some(url), code, None),
        LoginStep::Checking { url, code } => (LoginStage::Checking, Some(url), code, None),
        LoginStep::Done => (LoginStage::Done, None, None, None),
        LoginStep::Failed(why) => (LoginStage::Failed, None, None, Some(why)),
    };
    ProviderLoginProgress { id: id.into(), tool: running.tool, store: running.store, kind: adapter::kind(running.tool), stage, url, code, problem }
}

/// The logins agents use here. On Linux those below Full access use Deck's own.
fn stores() -> &'static [LoginStore] {
    if cfg!(target_os = "linux") { &[LoginStore::Person, LoginStore::Deck] } else { &[LoginStore::Person] }
}

impl Host {
    /// Every installed tool, with whether it is signed in to a subscription.
    pub async fn provider_login_list(&self) -> Vec<ProviderLogin> {
        let path = tokio::task::spawn_blocking(crate::agents::login_path).await.ok().flatten();
        let data = self.data_dir();
        let path = path.as_deref();
        futures::future::join_all(
            adapter::TOOLS
                .into_iter()
                .filter(|tool| adapter::installed(*tool, path))
                .flat_map(|tool| stores().iter().map(move |store| (tool, *store)))
                .map(|(tool, store)| async move { ProviderLogin { tool, store, state: adapter::state(tool, store, data, path).await, kind: adapter::kind(tool) } }),
        )
        .await
    }

    /// Start signing `tool` in, and answer once there is a page to open.
    pub async fn provider_login_start(self: &Arc<Self>, tool: AgentTool, store: LoginStore) -> Result<ProviderLoginProgress, String> {
        if !stores().contains(&store) {
            return Err("That sign-in isn't used on this machine.".into());
        }
        let path = tokio::task::spawn_blocking(crate::agents::login_path).await.ok().flatten();
        if !adapter::installed(tool, path.as_deref()) {
            return Err("That tool isn't installed on this machine.".into());
        }
        let login = adapter::begin(tool, store, self.data_dir(), path.as_deref())?;
        let id = crate::print_mode::random_id("login");
        let running = Arc::new(Running { tool, store, login, ended: Mutex::new(None) });
        self.logins.put(id.clone(), running.clone());
        // Tell every client when it ends, whether or not the one that began it is still there.
        let (host, watched) = (Arc::downgrade(self), running.clone());
        tokio::spawn(async move {
            watched.login.finished().await;
            *watched.ended.lock().unwrap() = Some(Instant::now());
            // Also after a cancel, which can come just after the tool saved its login.
            if let Some(host) = host.upgrade() {
                host.emit(HostEvent::ProvidersChanged {});
            }
        });
        running.login.ready().await;
        Ok(progress(&id, &running))
    }

    pub fn provider_login_status(&self, id: &str) -> Result<ProviderLoginProgress, String> {
        Ok(progress(id, &*self.logins.find(id)?))
    }

    /// Give the tool the code its page showed.
    pub fn provider_login_submit(&self, id: &str, code: CodeText) -> Result<ProviderLoginProgress, String> {
        let running = self.logins.find(id)?;
        running.login.submit(adapter::checked_code(&code.0)?)?;
        Ok(progress(id, &running))
    }

    pub fn provider_login_cancel(&self, id: &str) {
        if let Some(running) = self.logins.running.lock().unwrap().remove(id) {
            running.login.cancel();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_is_never_printed() {
        let code: CodeText = serde_json::from_str("\"secret-code\"").unwrap();
        assert!(!format!("{code:?}").contains("secret"));
    }

    #[test]
    fn a_sign_in_nobody_started_is_refused() {
        let logins = ProviderLogins::default();
        assert!(logins.find("nope").is_err_and(|why| why.contains("Start it again")));
    }
}
