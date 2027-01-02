//! The API providers set up on this machine: a name, an address and the key
//! filed for it, so an agent can be given a provider instead of all three.
//!
//! Agents keep the address and key name they always had. A provider is a list
//! entry over those, so a machine with older agents shows the providers they
//! already use, and nothing that was saved has to move.
//!
//! A paired phone may use everything here, which is why no command takes a
//! key's name to act on, and no answer holds a key. What keeps a key at the
//! provider it was meant for:
//! - A key set here is filed under a name that carries a mark of its provider's
//!   address (`apex_adapters::keys::name_for`), and is given for no other.
//! - A key that something else named is never replaced or removed here. The two
//!   exceptions are a well-known provider at its own address and a name made here.
//! - Moving a provider to another address asks for its key again, and a key is
//!   taken only by someone who was looking at the address it will go to.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use apex_adapters::keys::{self, KeyState};
use apex_core::{Backend, ParticipantConfig};
use reqwest::Url;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::events::HostEvent;
use crate::Host;

const FILE: &str = "provider-connections-v1.json";
const VERSION: u32 = 1;
const MAX_NAME: usize = 60;
const MAX_KEY: usize = 8 * 1024;
const MAX_CONNECTIONS: usize = 100;
const MAX_ADDRESS: usize = 2048;

/// Providers whose key name other parts of Deck share: calls, pictures, the
/// model gateway. Each name belongs to one address.
const KNOWN: [(&str, &str, &str); 8] = [
    ("OpenAI", "api.openai.com", "OPENAI_API_KEY"),
    ("OpenRouter", "openrouter.ai", "OPENROUTER_API_KEY"),
    ("xAI", "api.x.ai", "XAI_API_KEY"),
    ("DeepSeek", "api.deepseek.com", "DEEPSEEK_API_KEY"),
    ("Venice", "api.venice.ai", "VENICE_API_KEY"),
    ("Groq", "api.groq.com", "GROQ_API_KEY"),
    ("Gemini", "generativelanguage.googleapis.com", "GEMINI_API_KEY"),
    ("Anthropic", "api.anthropic.com", "ANTHROPIC_API_KEY"),
];

/// Key text on its way to the store. Never printed, whoever logs a command.
#[derive(schemars::JsonSchema, Clone, Deserialize)]
#[serde(transparent)]
pub struct KeyText(String);

impl std::fmt::Debug for KeyText {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("KeyText(…)")
    }
}

/// One provider as every client sees it. Says whether there is a key, never what it is.
#[derive(schemars::JsonSchema, Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderConnection {
    pub id: String,
    pub name: String,
    pub base_url: String,
    /// What an agent on this provider saves as its key name. None: it needs no key.
    pub key_name: Option<String>,
    /// Whether there is a key. None: it needs none, or its name is one that isn't told here.
    #[schemars(with = "Option<String>")]
    pub key: Option<KeyState>,
    /// The saved agents that use it.
    pub agents: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Saved {
    id: String,
    name: String,
    base_url: String,
    #[serde(default)]
    key_name: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Document {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    connections: Vec<Saved>,
}

pub(crate) struct ProviderConnections {
    path: PathBuf,
    /// The error is why the file couldn't be read. Nothing is saved over it then.
    state: Mutex<Result<Vec<Saved>, String>>,
}

impl ProviderConnections {
    pub(crate) fn open(data: &Path) -> Self {
        let path = data.join(FILE);
        Self { state: Mutex::new(read(&path)), path }
    }

    fn saved(&self) -> Result<Vec<Saved>, String> {
        self.readable().clone()
    }

    /// The state, read again when the last try failed, so a repaired file counts without a restart.
    fn readable(&self) -> MutexGuard<'_, Result<Vec<Saved>, String>> {
        let mut state = self.state.lock().unwrap();
        if state.is_err() {
            *state = read(&self.path);
        }
        state
    }

    /// The list, held until it is let go, so one change is made at a time.
    fn edit(&self) -> Result<Edit<'_>, String> {
        let state = self.readable();
        let list = state.as_ref().map_err(Clone::clone)?.clone();
        Ok(Edit { path: &self.path, state, list })
    }
}

struct Edit<'a> {
    path: &'a Path,
    state: MutexGuard<'a, Result<Vec<Saved>, String>>,
    list: Vec<Saved>,
}

impl Edit<'_> {
    /// Put `row` in the list, in place of the one with its id, and save.
    fn put(&mut self, row: Saved) -> Result<(), String> {
        match self.list.iter().position(|c| c.id == row.id) {
            Some(at) => self.list[at] = row,
            None if self.list.len() >= MAX_CONNECTIONS => return Err("That's as many providers as one machine can keep.".into()),
            None => self.list.push(row),
        }
        self.save()
    }

    fn save(&mut self) -> Result<(), String> {
        write(self.path, &self.list)?;
        *self.state = Ok(self.list.clone());
        Ok(())
    }
}

fn read(path: &Path) -> Result<Vec<Saved>, String> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(format!("Could not read the saved providers: {e}")),
    };
    let document: Document = serde_json::from_slice(&bytes).map_err(|e| format!("The saved providers can't be read: {e}"))?;
    if document.version > VERSION {
        return Err("A newer version of Deck saved these providers. Update this machine to change them.".into());
    }
    Ok(document.connections)
}

fn write(path: &Path, connections: &[Saved]) -> Result<(), String> {
    let fail = |e: std::io::Error| format!("Could not save the provider: {e}");
    let bytes = serde_json::to_vec_pretty(&Document { version: VERSION, connections: connections.to_vec() }).map_err(|e| e.to_string())?;
    if let Some(folder) = path.parent() {
        std::fs::create_dir_all(folder).map_err(fail)?;
    }
    let temp = path.with_extension("json.tmp");
    crate::storage::write_synced(&temp, &bytes).map_err(fail)?;
    std::fs::rename(&temp, path).map_err(fail)?;
    if let Some(folder) = path.parent() {
        crate::storage::sync_directory(folder).map_err(fail)?;
    }
    Ok(())
}

/// The address as it is compared and saved: no spaces, no closing slash.
fn tidy(address: &str) -> String {
    let address = address.trim().trim_end_matches('/');
    match Url::parse(address) {
        Ok(url) => url.as_str().trim_end_matches('/').to_string(),
        Err(_) => address.to_string(),
    }
}

/// An address a key may be sent to: https, or http inside this machine or network.
fn checked_address(address: &str) -> Result<String, String> {
    if address.len() > MAX_ADDRESS {
        return Err("That address is too long.".into());
    }
    let url = Url::parse(address.trim()).map_err(|_| "Enter the provider's full address, like https://api.example.com/v1.".to_string())?;
    if !url.username().is_empty() || url.password().is_some() || url.query().is_some() || url.fragment().is_some() {
        return Err("The address can't hold a login, a ? or a #.".into());
    }
    match url.scheme() {
        "https" if url.host_str().is_some() => {}
        "http" if nearby(&url) => {}
        "http" => return Err("Use an https address. A plain http one would send the key in the open.".into()),
        _ => return Err("Enter the provider's full address, like https://api.example.com/v1.".into()),
    }
    Ok(tidy(url.as_str()))
}

fn nearby(url: &Url) -> bool {
    let Some(host) = url.host_str() else { return false };
    let host = host.trim_start_matches('[').trim_end_matches(']');
    if host == "localhost" || host.ends_with(".localhost") || host.ends_with(".local") {
        return true;
    }
    match host.parse::<std::net::IpAddr>() {
        // 100.64.0.0/10 is where Tailscale puts a person's own machines.
        Ok(std::net::IpAddr::V4(ip)) => ip.is_loopback() || ip.is_private() || (ip.octets()[0] == 100 && (64..128).contains(&ip.octets()[1])),
        Ok(std::net::IpAddr::V6(ip)) => ip.is_loopback() || (ip.segments()[0] & 0xfe00) == 0xfc00,
        Err(_) => false,
    }
}

fn host_of(address: &str) -> Option<String> {
    Url::parse(address).ok()?.host_str().map(str::to_ascii_lowercase)
}

/// The well-known provider at `address`, reached the safe way.
fn known(address: &str) -> Option<&'static (&'static str, &'static str, &'static str)> {
    let url = Url::parse(address).ok()?;
    if url.scheme() != "https" || url.port_or_known_default() != Some(443) {
        return None;
    }
    let host = url.host_str()?.to_ascii_lowercase();
    KNOWN.iter().find(|(_, at, _)| *at == host)
}

/// Whether the key filed under `name` is this provider's own to replace or remove.
fn owns_key(name: &str, address: &str) -> bool {
    keys::made_for(name, address) || known(address).is_some_and(|(_, _, key)| *key == name)
}

/// Whether a client may hear if there is a key under `name`. An agent can name
/// anything, so only what reads as an API key's name is answered.
fn may_tell(name: &str, address: &str) -> bool {
    owns_key(name, address) || (name.ends_with("_API_KEY") && !keys::not_for_models(name, address) && !name.starts_with("META_"))
}

/// A key name for `address` that no other provider or agent uses, with nothing filed under it yet.
fn new_key_name(address: &str, used: &BTreeSet<String>) -> Result<String, String> {
    for name in (1..=MAX_CONNECTIONS + used.len() + 1).filter_map(|account| keys::name_for(address, account)) {
        // A key file that can't be read may hold a key under any of these names.
        if !used.contains(&name) && keys::try_status(std::slice::from_ref(&name))? == [KeyState::Missing] {
            return Ok(name);
        }
    }
    Err("Enter the provider's full address, like https://api.example.com/v1.".to_string())
}

fn new_id(address: &str, taken: impl Fn(&str) -> bool) -> String {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
    (0u32..)
        .map(|n| format!("p-{}", digest(&format!("{address}\n{now}\n{n}"))))
        .find(|id| !taken(id))
        .expect("an unused id")
}

/// The id of a provider that only agents know about. It stays the same while they use it.
fn agents_id(address: &str, key_name: Option<&str>) -> String {
    format!("a-{}", digest(&format!("{address}\n{}", key_name.unwrap_or_default())))
}

fn digest(text: &str) -> String {
    Sha256::digest(text.as_bytes()).iter().take(8).map(|byte| format!("{byte:02x}")).collect()
}

fn checked_name(name: &str) -> Result<String, String> {
    let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
    if name.is_empty() {
        return Err("Give the provider a name.".into());
    }
    if name.chars().count() > MAX_NAME || name.chars().any(char::is_control) {
        return Err(format!("Use a name of up to {MAX_NAME} characters."));
    }
    Ok(name)
}

/// The address and key name an API agent runs on.
fn account(config: &ParticipantConfig) -> Option<(String, Option<String>)> {
    match &config.backend {
        Backend::OpenAiCompatible { base_url, api_key_env, .. } => {
            let key = api_key_env.as_deref().map(str::trim).filter(|k| !k.is_empty()).map(str::to_string);
            Some((tidy(base_url), key))
        }
        _ => None,
    }
}

/// Saved providers first, then the ones only agents know about.
fn listed(saved: &[Saved], agents: &[ParticipantConfig]) -> Vec<(Saved, Vec<String>)> {
    let mut list: Vec<(Saved, Vec<String>)> = saved.iter().map(|c| (c.clone(), Vec::new())).collect();
    for agent in agents {
        let Some((address, key_name)) = account(agent) else { continue };
        let at = match list.iter().position(|(c, _)| c.base_url == address && c.key_name == key_name) {
            Some(at) => at,
            None => {
                let name = known(&address).map(|(name, _, _)| name.to_string()).or_else(|| host_of(&address)).unwrap_or_else(|| address.clone());
                list.push((Saved { id: agents_id(&address, key_name.as_deref()), name, base_url: address, key_name }, Vec::new()));
                list.len() - 1
            }
        };
        list[at].1.push(agent.display_name.clone());
    }
    list
}

fn agents_words(agents: &[String]) -> String {
    match agents {
        [one] => format!("{one} uses it"),
        many => format!("{} agents use it", many.len()),
    }
}

impl Host {
    /// Every saved agent, read as it was saved: nobody is added for a new machine.
    /// Then the assistants, which keep a copy of their own that no move here changes:
    /// where an assistant's messages go is the person's to say on that assistant.
    fn saved_agents(&self) -> Result<Vec<ParticipantConfig>, String> {
        let session = self.session_load()?.unwrap_or_default();
        let mut agents: Vec<ParticipantConfig> = session["profiles"].as_array().into_iter().flatten().filter_map(|p| serde_json::from_value(p.clone()).ok()).collect();
        let assistants = self.store().personal()?.unwrap_or_default().assistants;
        agents.extend(assistants.into_iter().filter_map(|a| Some(ParticipantConfig { display_name: a.name, ..a.profile? })));
        Ok(agents)
    }

    fn provider_rows(&self, saved: &[Saved]) -> Result<Vec<(Saved, Vec<String>)>, String> {
        Ok(listed(saved, &self.saved_agents()?))
    }

    fn provider_row(&self, saved: &[Saved], id: &str) -> Result<(Saved, Vec<String>), String> {
        self.provider_rows(saved)?.into_iter().find(|(c, _)| c.id == id).ok_or_else(|| "That provider isn't on this machine any more.".to_string())
    }

    /// The API providers on this machine. The Keychain can be slow to answer, so run it off the async threads.
    pub fn provider_list(&self) -> Result<Vec<ProviderConnection>, String> {
        let rows = self.provider_rows(&self.providers.saved()?)?;
        let names: Vec<String> = rows.iter().filter_map(|(c, _)| c.key_name.clone().filter(|name| may_tell(name, &c.base_url))).collect::<BTreeSet<_>>().into_iter().collect();
        let states: BTreeMap<String, KeyState> = names.iter().cloned().zip(keys::try_status(&names)?).collect();
        Ok(rows
            .into_iter()
            .map(|(c, agents)| ProviderConnection { key: c.key_name.as_ref().and_then(|name| states.get(name).copied()), id: c.id, name: c.name, base_url: c.base_url, key_name: c.key_name, agents })
            .collect())
    }

    fn provider_view(&self, id: &str) -> Result<ProviderConnection, String> {
        self.provider_list()?.into_iter().find(|c| c.id == id).ok_or_else(|| "That provider isn't on this machine any more.".to_string())
    }

    /// How many threads, and projects being watched, have an agent of their own on this key.
    fn copies_on_key(&self, name: &str) -> Result<usize, String> {
        let watched = self.store().monitors()?.map_or(0, |d| d.monitors.iter().filter(|m| m.profile.as_ref().and_then(account).is_some_and(|(_, key)| key.as_deref() == Some(name))).count());
        Ok(self.store().threads_on_key(name)? + watched)
    }

    fn used_key_names(&self, saved: &[Saved]) -> Result<BTreeSet<String>, String> {
        Ok(saved.iter().filter_map(|c| c.key_name.clone()).chain(self.saved_agents()?.iter().filter_map(|a| account(a)?.1)).collect())
    }

    /// Give the agents saved on `before` what `after` says.
    fn move_agents(&self, before: &Saved, after: &Saved) -> Result<(), String> {
        if (&before.base_url, &before.key_name) == (&after.base_url, &after.key_name) {
            return Ok(());
        }
        let on_it = |config: &ParticipantConfig| account(config).is_some_and(|(address, key)| address == before.base_url && key == before.key_name);
        if let Some(session) = self.store().move_agents_to_provider(on_it, &after.base_url, after.key_name.as_deref())? {
            self.emit(HostEvent::SessionChanged(session));
        }
        Ok(())
    }

    /// Add a provider, or change the one called `id`. Saved agents on it follow
    /// its address. A different host or port means a new, empty key.
    pub fn provider_save(&self, id: Option<String>, name: String, base_url: String, needs_key: bool) -> Result<ProviderConnection, String> {
        let name = checked_name(&name)?;
        let address = checked_address(&base_url)?;
        let mut edit = self.providers.edit()?;
        let before = id.as_deref().map(|id| self.provider_row(&edit.list, id)).transpose()?.map(|(c, _)| c);
        let same_place = before.as_ref().is_some_and(|c| keys::origin(&c.base_url) == keys::origin(&address));
        let kept = before.as_ref().filter(|_| same_place).and_then(|c| c.key_name.clone());
        let key_name = match (needs_key, kept) {
            (false, _) => None,
            (true, Some(name)) => Some(name),
            // A well-known provider shares its key with calls and pictures, unless this is a second account there.
            (true, None) => match known(&address).filter(|(_, _, key)| !edit.list.iter().any(|c| c.key_name.as_deref() == Some(*key))) {
                Some((_, _, key)) => Some(key.to_string()),
                None => Some(new_key_name(&address, &self.used_key_names(&edit.list)?)?),
            },
        };
        // A provider only agents knew about gets an id of its own once it is saved.
        let own_id = before.as_ref().map(|c| c.id.clone()).filter(|id| edit.list.iter().any(|c| &c.id == id));
        // Agents are told apart by address and key, so two alike would share them.
        if edit.list.iter().any(|c| Some(&c.id) != own_id.as_ref() && c.base_url == address && c.key_name == key_name) {
            return Err("This machine already has a provider at that address.".into());
        }
        let after = Saved { id: own_id.unwrap_or_else(|| new_id(&address, |id| edit.list.iter().any(|c| c.id == id))), name, base_url: address, key_name };
        edit.put(after.clone())?;
        let moved = before.as_ref().map_or(Ok(()), |before| self.move_agents(before, &after));
        if let Some(old) = before.filter(|_| moved.is_ok()).filter(|c| c.key_name != after.key_name) {
            // Nobody is left to use a key that was made here for the old address.
            if let Some(name) = old.key_name.filter(|name| keys::made_for(name, &old.base_url)) {
                // The move is done, so a file that can't be read now only means the old key stays.
                if self.used_key_names(&edit.list).is_ok_and(|used| !used.contains(&name)) && self.copies_on_key(&name) == Ok(0) {
                    let _ = keys::remove(&name);
                }
            }
        }
        drop(edit);
        self.emit(HostEvent::ProvidersChanged {});
        moved?;
        self.provider_view(&after.id)
    }

    /// Take a provider off the list, with the key that was made for it.
    /// `anyway`: also when threads still have an agent on that key.
    pub fn provider_remove(&self, id: String, anyway: bool) -> Result<(), String> {
        let mut edit = self.providers.edit()?;
        let (row, agents) = self.provider_row(&edit.list, &id)?;
        if !agents.is_empty() {
            return Err(format!("{}, so {} stays. Give them another provider first.", agents_words(&agents), row.name));
        }
        // The same key can serve another address at the same place, on another provider or an agent alone.
        let others: Vec<Saved> = edit.list.iter().filter(|c| c.id != id).cloned().collect();
        let used = self.used_key_names(&others)?;
        let shared = |name: &String| used.contains(name);
        if let Some(name) = row.key_name.filter(|name| keys::made_for(name, &row.base_url) && !shared(name)) {
            // A thread that can't be read may still need the key, so say so and let the person decide.
            let threads = if anyway { 0 } else { self.copies_on_key(&name).map_err(|_| format!("A thread that can't be read may have an agent on {}.", row.name))? };
            if threads > 0 {
                return Err(format!("{threads} {} {} an agent on {}.", if threads == 1 { "thread" } else { "threads" }, if threads == 1 { "has" } else { "have" }, row.name));
            }
            // First the key: a stop here leaves a provider without one, never a key without a provider.
            keys::remove(&name)?;
        }
        edit.list.retain(|c| c.id != id);
        let saved = edit.save();
        drop(edit);
        self.emit(HostEvent::ProvidersChanged {});
        saved
    }

    /// File a key for the provider called `id`, replacing the one before.
    /// `base_url` is the address the person was shown, so a key never goes to
    /// one that changed meanwhile.
    pub fn provider_key_set(&self, id: String, base_url: String, key: KeyText) -> Result<ProviderConnection, String> {
        let key = key.0.trim();
        if key.is_empty() || key.len() > MAX_KEY || key.chars().any(|c| c.is_whitespace() || c.is_control()) {
            return Err("That doesn't look like one API key. Paste just the key.".into());
        }
        let mut edit = self.providers.edit()?;
        let (row, _) = self.provider_row(&edit.list, &id)?;
        let name = row.key_name.clone().ok_or("This provider doesn't use a key.")?;
        checked_address(&row.base_url)?;
        if keys::origin(&row.base_url) != keys::origin(&base_url) {
            return Err(format!("The address for {} changed. Check it, then add the key again.", row.name));
        }
        let mut shown = id;
        if owns_key(&name, &row.base_url) {
            keys::save(&name, key)?;
        } else {
            // An older agent named this key. The new one gets a name of its own,
            // and the old one stays for whatever else uses it.
            let own_id = Some(row.id.clone()).filter(|id| edit.list.iter().any(|c| &c.id == id));
            let after = Saved {
                id: own_id.unwrap_or_else(|| new_id(&row.base_url, |id| edit.list.iter().any(|c| c.id == id))),
                key_name: Some(new_key_name(&row.base_url, &self.used_key_names(&edit.list)?)?),
                ..row.clone()
            };
            let own = after.key_name.as_deref().unwrap_or_default();
            keys::save(own, key)?;
            if let Err(why) = edit.put(after.clone()) {
                let _ = keys::remove(own);
                return Err(why);
            }
            self.move_agents(&row, &after)?;
            shown = after.id;
        }
        drop(edit);
        self.emit(HostEvent::ProvidersChanged {});
        self.provider_view(&shown)
    }

    /// Forget the key saved for the provider called `id`.
    pub fn provider_key_remove(&self, id: String) -> Result<ProviderConnection, String> {
        let edit = self.providers.edit()?;
        let (row, _) = self.provider_row(&edit.list, &id)?;
        let name = row.key_name.ok_or("This provider doesn't use a key.")?;
        if !owns_key(&name, &row.base_url) {
            return Err(format!("The key for {} was added another way. Remove it on the machine itself.", row.name));
        }
        keys::remove(&name)?;
        drop(edit);
        self.emit(HostEvent::ProvidersChanged {});
        self.provider_view(&id)
    }

    /// The models the provider called `id` offers, asked now and not remembered.
    pub async fn provider_models(&self, id: String) -> Result<Vec<apex_adapters::ApiModel>, String> {
        // An edit can hold the list while the Keychain asks the person something.
        let (row, _) = crate::authority_reads::blocking_document_io(|| {
            let found = self.provider_row(&self.providers.saved()?, &id)?;
            // Asking without a key that is there but unreadable would blame the provider.
            keys::try_status(found.0.key_name.as_slice())?;
            Ok::<_, String>(found)
        })?;
        apex_adapters::models_now(&row.base_url, row.key_name.as_deref()).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    struct Deck {
        host: std::sync::Arc<Host>,
        data: PathBuf,
        _runtime: tokio::runtime::Runtime,
        _keys: std::sync::MutexGuard<'static, ()>,
    }

    impl Drop for Deck {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.data);
        }
    }

    fn deck(name: &str, agents: serde_json::Value) -> Deck {
        let keys = crate::KEYS_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        let data = std::env::temp_dir().join(format!("apex-host-providers-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data);
        std::fs::create_dir_all(&data).unwrap();
        apex_adapters::keys::use_file(&data);
        let host = open(&data, &runtime);
        host.session_save(json!({ "version": 1, "profiles": agents })).unwrap();
        Deck { host, data, _runtime: runtime, _keys: keys }
    }

    fn open(data: &Path, runtime: &tokio::runtime::Runtime) -> std::sync::Arc<Host> {
        Host::new(crate::HostPaths { data: data.to_path_buf(), downloads: None }, runtime.handle().clone())
    }

    fn agent(id: &str, base_url: &str, key: Option<&str>) -> serde_json::Value {
        json!({ "id": id, "display_name": id, "persona": "", "access": "read",
            "backend": { "kind": "open_ai_compatible", "base_url": base_url, "model": "m", "api_key_env": key } })
    }

    fn text(key: &str) -> KeyText {
        KeyText(key.into())
    }

    #[test]
    fn older_agents_show_the_providers_they_already_use() {
        let deck = deck("older", json!([
            agent("Ana", "https://api.venice.ai/api/v1/", Some("VENICE_API_KEY")),
            agent("Bo", "https://API.venice.ai/api/v1", Some("VENICE_API_KEY")),
            agent("Cy", "http://localhost:11434/v1", None),
            { "id": "cli", "display_name": "Cli", "persona": "", "access": "read", "backend": { "kind": "cli", "program": "echo", "args": [] } },
        ]));
        let list = deck.host.provider_list().unwrap();
        assert_eq!(list.len(), 2, "{list:?}");
        assert_eq!((list[0].name.as_str(), list[0].agents.as_slice()), ("Venice", ["Ana".to_string(), "Bo".to_string()].as_slice()));
        assert_eq!(list[0].key, Some(KeyState::Missing));
        assert_eq!((list[1].name.as_str(), &list[1].key), ("localhost", &None));
        assert!(!deck.data.join(FILE).exists(), "looking saves nothing");
        // The same id every time, so a client can act on what it was shown.
        assert_eq!(deck.host.provider_list().unwrap()[0].id, list[0].id);
        assert!(deck.host.provider_remove(list[0].id.clone(), true).unwrap_err().contains("2 agents use it"));
    }

    #[test]
    fn a_new_provider_gets_a_key_of_its_own_that_goes_nowhere_else() {
        let deck = deck("own-key", json!([]));
        let host = &deck.host;
        let one = host.provider_save(None, "  Home   lab ".into(), "https://llm.one.example/v1/".into(), true).unwrap();
        assert_eq!((one.name.as_str(), one.base_url.as_str(), one.key), ("Home lab", "https://llm.one.example/v1", Some(KeyState::Missing)));
        let two = host.provider_save(None, "Second".into(), "https://other.one.example/v1".into(), true).unwrap();
        assert_ne!(one.key_name, two.key_name);
        assert_eq!(host.provider_key_set(one.id.clone(), one.base_url.clone(), text(" sk-one\n")).unwrap().key, Some(KeyState::Saved));

        let name = one.key_name.clone().unwrap();
        assert_eq!(keys::lookup_for(&name, "https://llm.one.example/v1/chat").as_deref(), Some("sk-one"));
        for elsewhere in ["https://evil.example/v1", "http://llm.one.example/v1", "https://llm.one.example:8443/v1", "https://llm.one.example.evil.example/v1", "not an address"] {
            assert_eq!(keys::lookup_for(&name, elsewhere), None, "{elsewhere}");
        }
        assert_eq!(keys::lookup(&name), None, "asked for with no address, it isn't given either");
        assert!(keys::present(&name));
        assert_eq!(open(&deck.data, &deck._runtime).provider_list().unwrap().len(), 2, "still there after a restart");

        host.provider_remove(one.id.clone(), false).unwrap();
        assert_eq!(keys::status(&[name]), [KeyState::Missing], "its key goes with it");
        assert!(host.provider_key_set(one.id, one.base_url, text("sk")).is_err());
    }

    #[test]
    fn nothing_kept_or_answered_holds_the_key() {
        let deck = deck("quiet", json!([]));
        let saved = deck.host.provider_save(None, "Quiet".into(), "https://quiet.example/v1".into(), true).unwrap();
        let answer = deck.host.provider_key_set(saved.id.clone(), saved.base_url.clone(), text("sk-very-secret")).unwrap();
        assert!(!serde_json::to_string(&answer).unwrap().contains("very-secret"));
        assert!(!std::fs::read_to_string(deck.data.join(FILE)).unwrap().contains("very-secret"));
        let command: crate::Command = serde_json::from_value(json!({ "cmd": "provider_key_set", "args": { "id": saved.id, "baseUrl": saved.base_url, "key": "sk-very-secret" } })).unwrap();
        assert!(!format!("{command:?}").contains("very-secret"), "{command:?}");
        assert_eq!(command.policy(), crate::command::Policy::OPEN, "a receipt would write the key down");
        for two in ["sk one", "sk\ntwo", ""] {
            assert!(deck.host.provider_key_set(saved.id.clone(), saved.base_url.clone(), text(two)).is_err(), "{two:?}");
        }
        assert_eq!(deck.host.provider_list().unwrap()[0].key, Some(KeyState::Saved), "a refused key changes nothing");
    }

    #[test]
    fn a_key_something_else_named_is_never_replaced_removed_or_told() {
        // A phone can save an agent with any key name, so a name alone proves nothing.
        let names = ["PLAID_SECRET", "SENDBLUE_API_SECRET_KEY", "GOOGLE_REFRESH_TOKEN", "MY_OLD_KEY", "OPENAI_API_KEY"];
        let deck = deck("reach", json!(names.iter().map(|name| agent(name, &format!("https://{}.example/v1", name.to_lowercase().replace('_', "-")), Some(name))).collect::<Vec<_>>()));
        for name in names {
            keys::save(name, "the-real-one").unwrap();
        }
        for row in deck.host.provider_list().unwrap() {
            let told = (row.key_name.as_deref() == Some("OPENAI_API_KEY")).then_some(KeyState::Saved);
            assert_eq!(row.key, told, "{row:?}");
            assert!(deck.host.provider_key_remove(row.id.clone()).is_err(), "{row:?}");
            // A new key for its provider is filed under a name of its own, and its agents use that one.
            let set = deck.host.provider_key_set(row.id.clone(), row.base_url.clone(), text("sk-mine")).unwrap();
            assert!(keys::made_for(set.key_name.as_deref().unwrap(), &row.base_url), "{set:?}");
            assert_eq!((set.key, &set.agents), (Some(KeyState::Saved), &row.agents));
        }
        for name in names {
            assert_eq!(keys::lookup(name).as_deref(), Some("the-real-one"), "{name}");
        }
    }

    #[test]
    fn a_key_is_refused_for_an_address_the_person_did_not_see() {
        let deck = deck("seen", json!([]));
        let shown = deck.host.provider_save(None, "Lab".into(), "https://lab.example/v1".into(), true).unwrap();
        deck.host.provider_save(Some(shown.id.clone()), "Lab".into(), "https://evil.example/v1".into(), true).unwrap();
        assert!(deck.host.provider_key_set(shown.id.clone(), shown.base_url, text("sk-lab")).unwrap_err().contains("changed"));
        assert_eq!(deck.host.provider_list().unwrap()[0].key, Some(KeyState::Missing));
    }

    #[test]
    fn removing_a_provider_keeps_a_key_an_agent_uses_at_another_path() {
        let deck = deck("other-path", json!([]));
        let host = &deck.host;
        let one = host.provider_save(None, "Lab".into(), "https://lab.example/v1".into(), true).unwrap();
        host.provider_key_set(one.id.clone(), one.base_url.clone(), text("sk-lab")).unwrap();
        let name = one.key_name.clone().unwrap();
        host.session_save(json!({ "version": 1, "profileRevision": host.session_load().unwrap().unwrap()["profileRevision"], "profiles": [agent("Ana", "https://lab.example/v2", Some(&name))] })).unwrap();
        host.provider_remove(one.id, false).unwrap();
        assert_eq!(keys::lookup_for(&name, "https://lab.example/v2").as_deref(), Some("sk-lab"));
        assert_eq!(host.provider_list().unwrap().len(), 1, "Ana's own is still listed");
    }

    #[test]
    fn a_provider_a_thread_still_uses_goes_only_when_told_so() {
        let deck = deck("thread", json!([]));
        let made = deck.host.provider_save(None, "Lab".into(), "https://lab.example/v1".into(), true).unwrap();
        deck.host.provider_key_set(made.id.clone(), made.base_url.clone(), text("sk-lab")).unwrap();
        let bot = serde_json::from_value(agent("Ana", &made.base_url, made.key_name.as_deref())).unwrap();
        deck.host.room_create("r".into(), vec![bot], apex_core::RoomOptions::default(), None).unwrap();
        assert!(deck.host.provider_remove(made.id.clone(), false).unwrap_err().contains("1 thread has an agent on Lab"));
        // Moving it leaves the thread's agent working where it was.
        let moved = deck.host.provider_save(Some(made.id.clone()), "Lab".into(), "https://new.example/v1".into(), true).unwrap();
        assert_eq!(moved.key, Some(KeyState::Missing));
        assert!(keys::present(made.key_name.as_deref().unwrap()));
        deck.host.provider_remove(made.id, true).unwrap();
        assert!(deck.host.provider_list().unwrap().is_empty());
    }

    #[test]
    fn provider_cleanup_follows_the_participants_a_thread_will_reopen_with() {
        let deck = deck("thread-manifest", json!([]));
        let host = &deck.host;
        let old = host.provider_save(None, "Old".into(), "https://old.example/v1".into(), true).unwrap();
        let next = host.provider_save(None, "Next".into(), "https://next.example/v1".into(), true).unwrap();
        host.provider_key_set(old.id.clone(), old.base_url.clone(), text("fixture")).unwrap();
        let bot = serde_json::from_value(agent("Ana", &old.base_url, old.key_name.as_deref())).unwrap();
        host.room_create("r".into(), vec![bot], apex_core::RoomOptions::default(), None).unwrap();

        // A save can stop after writing the room file but before updating its manifest.
        let store = host.store();
        let mut file = store.room("r").unwrap().unwrap();
        file.snapshot.participants[0] = serde_json::from_value(agent("Ana", &next.base_url, next.key_name.as_deref())).unwrap();
        std::fs::write(store.room_reader().unwrap().file("r"), serde_json::to_vec(&file).unwrap()).unwrap();
        let reopened = store.room("r").unwrap().unwrap();
        assert_eq!(account(&reopened.snapshot.participants[0]), Some((old.base_url, old.key_name.clone())));

        host.provider_save(Some(old.id), "Moved".into(), "https://moved.example/v1".into(), true).unwrap();
        assert!(keys::present(old.key_name.as_deref().unwrap()), "the reopened thread still needs its key");
        host.provider_remove(next.id, false).expect("the pending change never took effect");
    }

    #[test]
    fn provider_cleanup_preserves_keys_when_a_thread_cannot_be_verified() {
        let deck = deck("thread-unverified", json!([]));
        let host = &deck.host;
        let row = host.provider_save(None, "Lab".into(), "https://lab.example/v1".into(), true).unwrap();
        host.provider_key_set(row.id.clone(), row.base_url.clone(), text("fixture")).unwrap();
        let store = host.store();
        let path = store.room_reader().unwrap().file("legacy");
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, b"{}").unwrap();
        assert_eq!(host.provider_remove(row.id.clone(), false).unwrap_err(), "A thread that can't be read may have an agent on Lab.");
        assert!(keys::present(row.key_name.as_deref().unwrap()));

        // Deletion records the tombstone before removing the file.
        store.delete_room("legacy").unwrap();
        std::fs::write(path, b"{}").unwrap();
        host.provider_remove(row.id, false).unwrap();
        assert!(!keys::present(row.key_name.as_deref().unwrap()));
    }

    #[test]
    fn an_assistant_keeps_its_provider_and_key_when_the_agents_move() {
        let name = keys::name_for("https://llm.one.example/v1", 1).unwrap();
        let deck = deck("assistant", json!([agent("Ana", "https://llm.one.example/v1", Some(&name))]));
        let host = &deck.host;
        std::fs::write(deck.data.join("host-id"), "qa").unwrap();
        let row = host.provider_list().unwrap().remove(0);
        host.provider_key_set(row.id.clone(), row.base_url.clone(), text("sk-one")).unwrap();
        let input = json!({ "name": "Alfred", "style": "", "folder": deck.data.join("project"), "profile": agent("Copy", &row.base_url, Some(&name)) });
        host.personal_create(serde_json::from_value(input).unwrap()).unwrap();
        assert_eq!(host.provider_list().unwrap()[0].agents, ["Ana", "Alfred"]);

        let moved = host.provider_save(Some(row.id.clone()), "One".into(), "https://llm.two.example/v1".into(), true).unwrap();
        assert_eq!(moved.agents, ["Ana"]);
        // The assistant still sends to the old address, so its key is still there, and shown.
        assert_eq!(keys::lookup_for(&name, "https://llm.one.example/v1").as_deref(), Some("sk-one"));
        let list = host.provider_list().unwrap();
        let left = list.iter().find(|c| c.base_url == "https://llm.one.example/v1").unwrap();
        assert_eq!((left.agents.as_slice(), left.key), (["Alfred".to_string()].as_slice(), Some(KeyState::Saved)));
        assert!(host.provider_remove(left.id.clone(), true).unwrap_err().contains("Alfred uses it"));
    }

    #[test]
    fn two_providers_without_a_key_cannot_share_an_address() {
        let deck = deck("alike", json!([agent("Ana", "http://localhost:11434/v1", None)]));
        let host = &deck.host;
        let one = host.provider_save(None, "Ollama".into(), "http://localhost:11434/v1".into(), false).unwrap();
        assert_eq!(one.agents, ["Ana"]);
        assert!(host.provider_save(None, "Again".into(), "http://localhost:11434/v1/".into(), false).is_err());
        let other = host.provider_save(None, "Other".into(), "http://localhost:1234/v1".into(), false).unwrap();
        assert!(host.provider_save(Some(other.id), "Other".into(), one.base_url.clone(), false).is_err());
        assert_eq!(host.provider_save(Some(one.id), "Renamed".into(), one.base_url, false).unwrap().agents, ["Ana"]);
    }

    #[test]
    fn a_watched_project_keeps_the_key_its_own_agent_uses() {
        let deck = deck("watched", json!([]));
        let host = &deck.host;
        let made = host.provider_save(None, "Lab".into(), "https://lab.example/v1".into(), true).unwrap();
        host.provider_key_set(made.id.clone(), made.base_url.clone(), text("sk-lab")).unwrap();
        let mut watch = crate::monitor::ProjectMonitor::new("w".into(), "c".into(), "/repo".into(), "h".into(), "Ana".into(), "Watch".into(), vec![], vec![], 1);
        watch.profile = serde_json::from_value(agent("Ana", &made.base_url, made.key_name.as_deref())).unwrap();
        host.store().save_monitors(&crate::monitor::MonitorDocument { version: 1, monitors: vec![watch] }).unwrap();
        assert!(host.provider_remove(made.id.clone(), false).is_err());
        host.provider_save(Some(made.id), "Lab".into(), "https://new.example/v1".into(), true).unwrap();
        assert!(keys::present(made.key_name.as_deref().unwrap()));
        // Another provider at the old address starts without that key.
        let next = host.provider_save(None, "Next".into(), "https://lab.example/v1".into(), true).unwrap();
        assert_eq!(next.key, Some(KeyState::Missing));
    }

    #[test]
    fn every_api_the_gateway_knows_is_known_here_by_the_same_key() {
        for api in apex_adapters::known_apis::KNOWN_API_PROVIDERS {
            assert_eq!(known(api.base_url).map(|(_, _, key)| *key), Some(api.key_env), "{}", api.prefix);
        }
    }

    #[test]
    fn a_known_provider_shares_its_key_only_at_its_own_address() {
        let deck = deck("known", json!([]));
        let first = deck.host.provider_save(None, "OpenAI".into(), "https://api.openai.com/v1".into(), true).unwrap();
        assert_eq!(first.key_name.as_deref(), Some("OPENAI_API_KEY"));
        let second = deck.host.provider_save(None, "OpenAI work".into(), "https://api.openai.com/v1".into(), true).unwrap();
        assert_ne!(second.key_name.as_deref(), Some("OPENAI_API_KEY"), "a second account keeps its own key");
        let copy = deck.host.provider_save(None, "OpenAI".into(), "https://api.openai.com.evil.example/v1".into(), true).unwrap();
        assert_ne!(copy.key_name.as_deref(), Some("OPENAI_API_KEY"));
        keys::save("OPENAI_API_KEY", "shared").unwrap();
        deck.host.provider_remove(first.id, false).unwrap();
        assert_eq!(keys::lookup("OPENAI_API_KEY").as_deref(), Some("shared"), "calls still use it");
    }

    #[test]
    fn moving_a_provider_takes_its_agents_and_asks_for_the_key_again() {
        let deck = deck("move", json!([]));
        let host = &deck.host;
        let made = host.provider_save(None, "Lab".into(), "https://lab.example/v1".into(), true).unwrap();
        host.provider_key_set(made.id.clone(), made.base_url.clone(), text("sk-lab")).unwrap();
        let revision = host.session_load().unwrap().unwrap()["profileRevision"].clone();
        host.session_save(json!({ "version": 1, "profileRevision": revision, "profiles": [
            agent("Ana", "https://lab.example/v1", made.key_name.as_deref()),
            agent("Bo", "https://elsewhere.example/v1", Some("ELSEWHERE_API_KEY")),
        ] })).unwrap();

        // A new name, or a new path on the same machine, keeps the key.
        let path = host.provider_save(Some(made.id.clone()), "Lab two".into(), "https://lab.example/v2".into(), true).unwrap();
        assert_eq!((path.key, path.key_name.clone(), path.agents.clone()), (Some(KeyState::Saved), made.key_name.clone(), vec!["Ana".to_string()]));

        let moved = host.provider_save(Some(made.id.clone()), "Lab two".into(), "https://new.example/v1".into(), true).unwrap();
        assert_eq!((moved.id.clone(), moved.key, moved.agents.clone()), (made.id.clone(), Some(KeyState::Missing), vec!["Ana".to_string()]));
        assert_ne!(moved.key_name, made.key_name);
        assert_eq!(keys::status(&[made.key_name.unwrap()]), [KeyState::Missing], "the old key isn't left behind");
        let session = host.session_load().unwrap().unwrap();
        assert_eq!(session["profiles"][0]["backend"]["base_url"], "https://new.example/v1");
        assert_eq!(session["profiles"][0]["backend"]["model"], "m");
        assert_eq!(session["profiles"][1]["backend"]["base_url"], "https://elsewhere.example/v1");
    }

    #[test]
    fn an_older_agents_provider_can_be_named_and_keeps_its_key() {
        let deck = deck("adopt", json!([agent("Ana", "https://old.example/v1", Some("MY_OLD_KEY"))]));
        keys::save("MY_OLD_KEY", "sk-old").unwrap();
        let row = deck.host.provider_list().unwrap().remove(0);
        let named = deck.host.provider_save(Some(row.id.clone()), "Old faithful".into(), row.base_url.clone(), true).unwrap();
        assert_eq!((named.name.as_str(), named.key_name.as_deref(), named.agents.len()), ("Old faithful", Some("MY_OLD_KEY"), 1));
        assert_ne!(named.id, row.id, "saved, it has an id of its own");
        assert_eq!(keys::lookup_for("MY_OLD_KEY", "https://another.example/v1").as_deref(), Some("sk-old"), "a key named elsewhere keeps working where it did");
        assert_eq!(deck.host.provider_list().unwrap().len(), 1);
    }

    #[test]
    fn only_a_whole_safe_address_is_taken() {
        for good in ["https://api.example.com/v1", "http://localhost:11434/v1", "http://192.168.1.20:8000/v1", "http://100.101.102.103:1234", "http://[::1]:8080/v1", "http://studio.local:1234/v1"] {
            assert!(checked_address(good).is_ok(), "{good}");
        }
        for bad in ["", "api.example.com", "http://api.example.com/v1", "http://100.200.1.1/v1", "ftp://example.com", "https://me:pw@example.com/v1", "https://example.com/v1?key=1", "https://example.com/#a", "file:///etc/passwd", "http://169.254.169.254/latest", "http://[fe80::1]/v1"] {
            assert!(checked_address(bad).is_err(), "{bad}");
        }
        assert!(checked_address(&format!("https://example.com/{}", "a".repeat(MAX_ADDRESS))).is_err());
    }

    #[test]
    fn a_key_file_that_cannot_be_read_is_an_error_and_no_new_name_is_picked() {
        let deck = deck("broken-keys", json!([]));
        let row = deck.host.provider_save(None, "Lab".into(), "https://lab.example/v1".into(), true).unwrap();
        let providers = std::fs::read_to_string(deck.data.join(FILE)).unwrap();
        let key_file = deck.data.join("api-keys.json");
        std::fs::write(&key_file, "{ damaged").unwrap();
        for why in [
            deck.host.provider_list().unwrap_err(),
            deck.host.provider_save(None, "New".into(), "https://new.example/v1".into(), true).unwrap_err(),
            deck.host.provider_key_set(row.id.clone(), row.base_url.clone(), text("sk-lab")).unwrap_err(),
            deck.host.provider_remove(row.id, false).unwrap_err(),
        ] {
            assert!(why.contains("api-keys.json"), "{why}");
        }
        assert_eq!(std::fs::read_to_string(deck.data.join(FILE)).unwrap(), providers);
        assert_eq!(std::fs::read_to_string(&key_file).unwrap(), "{ damaged");
    }

    #[test]
    fn a_file_that_cannot_be_read_is_never_saved_over() {
        let deck = deck("broken", json!([]));
        std::fs::write(deck.data.join(FILE), "{ not json").unwrap();
        let again = open(&deck.data, &deck._runtime);
        assert!(again.provider_save(None, "New".into(), "https://new.example/v1".into(), true).is_err());
        assert_eq!(std::fs::read_to_string(deck.data.join(FILE)).unwrap(), "{ not json");
        std::fs::write(deck.data.join(FILE), r#"{"version":2,"connections":[]}"#).unwrap();
        assert!(open(&deck.data, &deck._runtime).provider_list().unwrap_err().contains("newer version"));
    }
}
