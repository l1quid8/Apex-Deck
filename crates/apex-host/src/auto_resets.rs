//! Using a granted usage reset just before it would expire unused.
//!
//! The provider takes an unused credit away at its deadline, so five minutes
//! before that Deck uses it. The countdown on screen only runs while it is
//! being looked at, so the timing lives here. What was tried is saved before
//! each try, so a restart can't spend a second credit or repeat a message.
//!
//! One rule keeps it from using two that expire together, since a second reset
//! right after the first gains almost nothing: a credit whose turn would come
//! within five minutes of a use on its account is skipped. Only an answer from
//! the provider makes a use, never a credit missing from the list. A try with
//! no clear answer counts as one until the provider says otherwise.

use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;

use apex_adapters::{ResetFailure, ResetOutcome};
use apex_core::{AgentTool, ResetCredits};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::events::HostEvent;
use crate::usage::{provider_short_name, UsageResetOutcome};
use crate::Host;

/// How long before its deadline a credit is used, in seconds.
const LEAD: u64 = 5 * 60;
const RETRY: u64 = 15;
/// After the provider says the tries come too fast.
const LIMITED: u64 = 60;
/// How old the list of credits may be while one is being used.
const RECHECK: u64 = 60;
/// How often the credits are read when nothing else has asked for them.
const POLL: u64 = 30 * 60;
/// How many reads are tried after a login changes.
const READS: u32 = 3;
/// One deadline can read a little differently from one time to the next.
const SAME_DEADLINE: u64 = 60;
/// The clock is looked at this often, so waking from sleep is noticed.
const TICK: u64 = 15;
const READ_TIMEOUT: Duration = Duration::from_secs(10);
/// How long a finished credit is remembered.
const KEEP: u64 = 7 * 24 * 60 * 60;
/// The providers that grant resets.
const TOOLS: [AgentTool; 2] = [AgentTool::ClaudeCode, AgentTool::Codex];

#[derive(schemars::JsonSchema, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoResetKind {
    Used,
    /// The provider had nothing to reset right up to the deadline.
    Refused,
    /// Every try failed.
    Failed,
    /// The deadline passed while Deck wasn't running, or another account was
    /// signed in.
    Missed,
}

#[derive(schemars::JsonSchema, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoResetResult {
    pub id: String,
    pub provider: AgentTool,
    pub kind: AutoResetKind,
    pub text: String,
}

#[derive(schemars::JsonSchema, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoResetCredit {
    pub provider: AgentTool,
    pub credit: String,
}

/// What a client shows about automatic resets on this computer.
#[derive(schemars::JsonSchema, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoResetsState {
    pub enabled: bool,
    /// How long before its deadline a credit is used, in seconds.
    pub lead_seconds: u64,
    /// The person hasn't yet been told that Deck does this, and a credit is waiting.
    pub notice: bool,
    /// Credits still listed that Deck won't use, or won't use again.
    pub done: Vec<AutoResetCredit>,
    /// What happened, until someone has seen it.
    pub results: Vec<AutoResetResult>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Last {
    #[default]
    Nothing,
    Refused,
    Failed(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Stage {
    Waiting,
    /// The provider said that it was used, here or by Deck on another computer.
    Used,
    /// Finished any other way.
    Done,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Tracked {
    tool: AgentTool,
    credit: String,
    expires_at: u64,
    stage: Stage,
    /// Deck was running, with this on, during the last five minutes.
    #[serde(default)]
    watched: bool,
    /// How many times the provider clearly answered that it spent nothing.
    #[serde(default)]
    round: u32,
    /// A try got no clear answer, so the credit may already be spent.
    #[serde(default)]
    unsure: bool,
    /// When the last try was sent. An older version didn't save this.
    #[serde(default)]
    asked_at: Option<u64>,
    /// Whose it is, as `whose_of` gives it. Empty when the login didn't say, or
    /// when an older version saved it.
    #[serde(default)]
    whose: String,
    #[serde(default)]
    last: Last,
}

/// A credit the person used from Deck.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct ByHand {
    tool: AgentTool,
    whose: String,
    at: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Record {
    /// `None` until the person chooses.
    #[serde(default)]
    enabled: Option<bool>,
    #[serde(default)]
    noticed: bool,
    #[serde(default)]
    credits: BTreeMap<String, Tracked>,
    #[serde(default)]
    by_hand: Vec<ByHand>,
    #[serde(default)]
    results: Vec<AutoResetResult>,
}

#[derive(Default)]
struct State {
    record: Record,
    /// The saved record couldn't be read. It may have said "off", so nothing
    /// is spent until the person chooses again.
    unreadable: bool,
    /// When each account may be tried again, and was last read.
    next: BTreeMap<String, u64>,
    read_at: BTreeMap<String, u64>,
    /// When the regular check last read each account, so a round right after it
    /// doesn't read the same list again.
    polled: BTreeMap<String, u64>,
    /// Who each provider was last signed in as, by `whose_of`.
    accounts: BTreeMap<String, String>,
    /// Providers whose login can't be read now, as when signed out.
    signed_out: BTreeSet<String>,
    /// Accounts that just signed in, and how many reads of their credits to
    /// still try before leaving it to the next poll.
    unread: BTreeMap<String, u32>,
    /// When the provider last listed each credit.
    seen: BTreeMap<String, u64>,
    /// Credits that left the list and were asked about once.
    checked: BTreeSet<String>,
    /// When this was turned on. A list read before then isn't acted on.
    on_at: Option<u64>,
}

pub(crate) struct AutoResets {
    path: PathBuf,
    default_on: bool,
    state: Mutex<State>,
    wake: Arc<tokio::sync::Notify>,
}

/// The providers and the clock, so tests never touch a real credit.
pub(crate) trait Provider: Sync {
    fn now(&self) -> u64;
    /// The credits last read for `account`, without reading, and when that was.
    fn known(&self, tool: AgentTool, account: &str) -> Option<(u64, ResetCredits)>;
    /// The credits read now. `None` when they couldn't be, or aren't `account`'s.
    fn fresh(&self, tool: AgentTool, account: &str) -> impl Future<Output = Option<ResetCredits>> + Send;
    /// Who is signed in. `None` when that can't be read.
    fn account(&self, tool: AgentTool) -> impl Future<Output = Option<String>> + Send;
    /// Fails without asking when `account` isn't the one signed in.
    fn spend(&self, tool: AgentTool, account: &str, credit: &str, key: &str) -> impl Future<Output = Result<ResetOutcome, ResetFailure>> + Send;
}

fn slot(tool: AgentTool) -> String {
    format!("{tool:?}")
}

/// The same on every computer signed in to the account, so two of them ask
/// about one use of the credit.
fn id_of(tool: AgentTool, account: &str, credit: &str, expires_at: u64) -> String {
    let hash = Sha256::digest(format!("apex-auto-reset\n{tool:?}\n{account}\n{credit}\n{expires_at}"));
    hash.iter().take(16).map(|b| format!("{b:02x}")).collect()
}

/// Tells accounts apart in the saved record without saving who they are.
fn whose_of(tool: AgentTool, account: &str) -> String {
    if account.is_empty() {
        return String::new();
    }
    let hash = Sha256::digest(format!("apex-reset-account\n{tool:?}\n{account}"));
    hash.iter().take(16).map(|b| format!("{b:02x}")).collect()
}

/// Where one account's timing is kept.
fn account_slot(tool: AgentTool, whose: &str) -> String {
    format!("{} {whose}", slot(tool))
}

/// Whether this credit can be the signed-in account's. An older version saved
/// Codex credits without an account, so those can be anyone's; only the
/// provider listing one says that it is this account's.
fn mine(accounts: &BTreeMap<String, String>, t: &Tracked) -> bool {
    accounts.get(&slot(t.tool)).is_none_or(|whose| t.whose == *whose || (t.whose.is_empty() && t.tool == AgentTool::Codex))
}

/// Whether `t` is the credit listed as `credit` with the deadline `at`.
fn same(t: &Tracked, credit: &str, at: u64) -> bool {
    t.credit == credit && t.expires_at.abs_diff(at) <= SAME_DEADLINE
}

fn lists(credits: &ResetCredits, t: &Tracked) -> bool {
    credits.credits.iter().any(|c| c.expires_at.is_some_and(|at| same(t, &c.id, at)))
}

/// Still there, but with another deadline. Asking for it now would use it at
/// the wrong time.
fn moved(credits: &ResetCredits, t: &Tracked) -> bool {
    !lists(credits, t) && credits.credits.iter().any(|c| c.id == t.credit)
}

fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// The UUID-shaped key for a try. It stays the same until the provider
/// clearly says nothing was spent; a new one then can't repeat that answer.
fn key_of(id: &str, round: u32) -> String {
    let mut bytes = [0u8; 16];
    bytes.copy_from_slice(&Sha256::digest(format!("{id}\n{round}"))[..16]);
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
    format!("{}-{}-{}-{}-{}", &hex[0..8], &hex[8..12], &hex[12..16], &hex[16..20], &hex[20..32])
}

fn used_text(tool: AgentTool, left: u64) -> String {
    let when = if left < 60 { "less than a minute".to_string() } else { format!("{} min", left.div_ceil(60)) };
    format!("{} reset used automatically, {when} before it expired.", provider_short_name(tool))
}

fn away_text(tool: AgentTool) -> String {
    format!("A {} reset on another account reached its deadline before Deck could use it.", provider_short_name(tool))
}

impl State {
    fn result(&mut self, id: &str, provider: AgentTool, kind: AutoResetKind, text: String) {
        self.record.results.retain(|r| r.id != id);
        self.record.results.push(AutoResetResult { id: id.to_string(), provider, kind, text });
    }

    /// Note who is signed in. A new login is read soon, not at the next poll.
    fn sign_in(&mut self, tool: AgentTool, account: &str) -> String {
        let whose = whose_of(tool, account);
        let was = self.accounts.insert(slot(tool), whose.clone());
        if self.signed_out.remove(&slot(tool)) || was.is_some_and(|was| was != whose) {
            let slot = account_slot(tool, &whose);
            self.read_at.remove(&slot);
            self.unread.insert(slot, READS);
        }
        // An older version kept the account only inside the id.
        for (id, t) in &mut self.record.credits {
            if t.tool == tool && t.whose.is_empty() && *id == id_of(tool, account, &t.credit, t.expires_at) {
                t.whose = whose.clone();
            }
        }
        whose
    }

    /// Take in a provider's list for the signed-in account, read at `read_at`.
    /// True when something changed.
    fn observe(&mut self, tool: AgentTool, account: &str, credits: &ResetCredits, read_at: u64, now: u64) -> bool {
        let before = self.record.credits.clone();
        let accounts = &self.accounts;
        // During the last five minutes one that left the list stays, in case
        // it comes back or a try is unclear.
        self.record.credits.retain(|_, t| {
            t.tool != tool || t.stage != Stage::Waiting || t.expires_at <= now + LEAD || !mine(accounts, t) || lists(credits, t)
        });
        for (id, t) in &mut self.record.credits {
            if t.tool != tool || !mine(accounts, t) {
                continue;
            }
            if lists(credits, t) {
                self.seen.insert(id.clone(), read_at);
            } else if t.stage == Stage::Waiting && !t.unsure && t.expires_at > now {
                // Probably used by the person, so Deck can't say that it went
                // unused or was missed.
                t.watched = true;
                t.last = Last::Nothing;
            }
        }
        let whose = whose_of(tool, account);
        for (credit, at) in credits.credits.iter().filter_map(|c| Some((c.id.as_str(), c.expires_at?))) {
            if at <= now {
                continue;
            }
            // Another account can hold a credit with the same name. When the
            // login no longer says whose it is, one finished before still is.
            let known = self.record.credits.values().any(|t| t.tool == tool && same(t, credit, at) && (mine(accounts, t) || (whose.is_empty() && t.stage != Stage::Waiting)));
            if !known {
                let id = id_of(tool, account, credit, at);
                self.seen.insert(id.clone(), read_at);
                self.record.credits.insert(id, Tracked {
                    tool, credit: credit.to_string(), expires_at: at, stage: Stage::Waiting,
                    watched: false, round: 0, unsure: false, asked_at: None, whose: whose.clone(), last: Last::Nothing,
                });
            }
        }
        self.seen.retain(|id, _| self.record.credits.contains_key(id));
        self.finish();
        before != self.record.credits
    }

    /// Whether credit `id` comes too soon after a use on its account, or on
    /// `whose`, who is known to hold it. With `sure`, a try with no clear answer
    /// doesn't count yet.
    fn too_soon(&self, id: &str, t: &Tracked, whose: Option<&str>, sure: bool) -> bool {
        let same_account = |other: &str| other == t.whose || Some(other) == whose;
        let after = |at: u64| t.expires_at <= at + 2 * LEAD;
        self.record.by_hand.iter().any(|u| u.tool == t.tool && same_account(&u.whose) && after(u.at))
            || self.record.credits.iter().any(|(other, u)| {
                let used = u.stage == Stage::Used || (u.unsure && !sure);
                // An older version used one as its last five minutes began.
                used && other != id && u.tool == t.tool && same_account(&u.whose) && after(u.asked_at.unwrap_or(u.expires_at.saturating_sub(LEAD)))
            })
    }

    /// Finish the credits that are too soon after a use, now and not when their
    /// turn comes: Deck may be closed by then.
    fn finish(&mut self) {
        let skipped: Vec<String> = self.record.credits.iter().filter(|(id, t)| t.stage == Stage::Waiting && self.too_soon(id, t, None, true)).map(|(id, _)| id.clone()).collect();
        for id in skipped {
            if let Some(t) = self.record.credits.get_mut(&id) {
                t.stage = Stage::Done;
            }
        }
    }

    /// The person used `credit`, or one the provider picked, from Deck itself,
    /// so what Deck made of its own tries no longer holds.
    fn used_by_hand(&mut self, tool: AgentTool, account: &str, credit: Option<&str>, now: u64) {
        let whose = whose_of(tool, account);
        for (id, t) in &mut self.record.credits {
            // It may only be answered just after the deadline.
            let recent = t.expires_at <= now + LEAD && t.expires_at + LEAD > now;
            let held = t.tool == tool && (t.whose == whose || (t.whose.is_empty() && tool == AgentTool::Codex));
            if !recent || !held || t.stage == Stage::Used || credit.is_some_and(|credit| credit != t.credit) {
                continue;
            }
            if credit.is_some() {
                t.unsure = false;
            }
            if !t.unsure {
                t.watched = true;
                t.last = Last::Nothing;
                self.record.results.retain(|r| r.id != *id);
            }
        }
        self.record.by_hand.push(ByHand { tool, whose, at: now });
        self.finish();
    }

    /// Mark the signed-in account's credits in their last five minutes as
    /// watched. `None` when there are none, and true when one only just got there.
    fn watch(&mut self, tool: AgentTool, now: u64) -> Option<bool> {
        let mut found = None;
        for t in self.record.credits.values_mut() {
            if t.tool == tool && mine(&self.accounts, t) && t.stage == Stage::Waiting && t.expires_at > now && t.expires_at <= now + LEAD {
                found = Some(found.unwrap_or(false) | !t.watched);
                t.watched = true;
            }
        }
        found
    }

    /// Close out credits whose deadline passed, saying what happened.
    fn expire(&mut self, enabled: bool, now: u64) -> bool {
        let before = self.record.credits.len();
        self.record.credits.retain(|_, t| t.stage == Stage::Waiting || t.expires_at + KEEP > now);
        self.record.by_hand.retain(|u| u.at + KEEP > now);
        let mut over: Vec<(u64, String)> = self.record.credits.iter().filter(|(_, t)| t.stage == Stage::Waiting && t.expires_at <= now).map(|(id, t)| (t.expires_at, id.clone())).collect();
        over.sort();
        let changed = !over.is_empty() || before != self.record.credits.len();
        for (_, id) in over {
            let Some(t) = self.record.credits.get(&id) else { continue };
            let skipped = self.too_soon(&id, t, None, false);
            let Some(t) = self.record.credits.get_mut(&id) else { continue };
            t.stage = Stage::Done;
            let (tool, name, watched, last) = (t.tool, provider_short_name(t.tool), t.watched || skipped, t.last.clone());
            let (away, unsure) = (!mine(&self.accounts, t), t.unsure);
            match last {
                // Turned off since, and nothing can have been spent.
                Last::Refused | Last::Failed(_) if !enabled && !unsure => {}
                // Another login took over, so what became of it can't be seen.
                Last::Refused | Last::Failed(_) if away && !unsure => self.result(&id, tool, AutoResetKind::Missed, away_text(tool)),
                Last::Nothing if away && !watched && enabled => self.result(&id, tool, AutoResetKind::Missed, away_text(tool)),
                Last::Refused => self.result(&id, tool, AutoResetKind::Refused, format!("{name} had nothing to reset when Deck last tried, and this credit has reached its deadline.")),
                Last::Failed(why) => self.result(&id, tool, AutoResetKind::Failed, format!("Deck couldn't confirm a {name} reset before it expired: {why}")),
                // It may have been used somewhere else, so only say what this computer knows.
                Last::Nothing if !watched && enabled => self.result(&id, tool, AutoResetKind::Missed, format!("A {name} reset reached its deadline while Deck wasn't running or this computer was asleep.")),
                Last::Nothing => {}
            }
        }
        changed
    }
}

impl AutoResets {
    pub(crate) fn open(data: &Path, default_on: bool) -> Self {
        let path = data.join("auto-resets.json");
        let (record, unreadable) = match crate::plain_file::read::<Record>(&path) {
            Ok(record) => (record.unwrap_or_default(), false),
            Err(why) => {
                eprintln!("[apex-deck] automatic resets are off until they are chosen again: {why}");
                (Record::default(), true)
            }
        };
        Self { path, default_on, state: Mutex::new(State { record, unreadable, ..State::default() }), wake: Arc::default() }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn on(&self, state: &State) -> bool {
        !state.unreadable && state.record.enabled.unwrap_or(self.default_on)
    }

    fn save(&self, state: &State) -> Result<(), String> {
        if state.unreadable {
            return Err("Automatic resets couldn't be read. Turn them on or off to start again.".to_string());
        }
        crate::plain_file::save(&self.path, &state.record)
    }

    fn save_or_log(&self, state: &State) {
        if let Err(why) = self.save(state) {
            eprintln!("[apex-deck] could not save automatic resets: {why}");
        }
    }

    pub(crate) fn view(&self) -> AutoResetsState {
        let state = self.lock();
        let enabled = self.on(&state);
        let here = |t: &Tracked| !state.signed_out.contains(&slot(t.tool)) && mine(&state.accounts, t);
        AutoResetsState {
            enabled,
            lead_seconds: LEAD,
            notice: enabled && !state.record.noticed && state.record.credits.values().any(|t| t.stage == Stage::Waiting && here(t)),
            // Another account can hold a waiting credit with the same name,
            // so none are given until it is known who is signed in.
            done: state.record.credits.values()
                .filter(|t| t.stage != Stage::Waiting && state.accounts.contains_key(&slot(t.tool)) && here(t))
                .map(|t| AutoResetCredit { provider: t.tool, credit: t.credit.clone() }).collect(),
            results: state.record.results.clone(),
        }
    }

    pub(crate) fn set(&self, enabled: bool, now: u64) -> Result<(), String> {
        let mut state = self.lock();
        let (was, unreadable) = (state.record.clone(), state.unreadable);
        if enabled && !self.on(&state) {
            // What passed while this was off was never Deck's to use, and for
            // what is in its last minutes Deck is here from now on.
            state.expire(false, now);
            for tool in TOOLS {
                state.watch(tool, now);
            }
            // The list may have changed meanwhile, so it is read before a try.
            state.read_at.clear();
            state.polled.clear();
            state.on_at = Some(now);
        }
        state.record.enabled = Some(enabled);
        // Whoever uses the switch knows what it does.
        state.record.noticed = true;
        state.unreadable = false;
        if let Err(why) = self.save(&state) {
            state.record = was;
            state.unreadable = unreadable;
            return Err(why);
        }
        self.wake.notify_one();
        Ok(())
    }

    pub(crate) fn seen(&self, notice: bool, results: &[String]) -> Result<(), String> {
        let mut state = self.lock();
        let was = state.record.clone();
        state.record.noticed |= notice;
        state.record.results.retain(|r| !results.contains(&r.id));
        self.save(&state).inspect_err(|_| state.record = was)
    }

    /// How long to wait before the next round.
    fn wait(&self, now: u64) -> Duration {
        let state = self.lock();
        if !self.on(&state) {
            return Duration::from_secs(TICK);
        }
        let next = state.record.credits.values()
            .filter(|t| t.stage == Stage::Waiting && !state.signed_out.contains(&slot(t.tool)) && mine(&state.accounts, t))
            .map(|t| {
                let whose = state.accounts.get(&slot(t.tool)).map_or("", String::as_str);
                let due = (t.expires_at - LEAD.min(t.expires_at)).max(state.next.get(&account_slot(t.tool, whose)).copied().unwrap_or(0));
                due.min(t.expires_at).saturating_sub(now)
            })
            .min().unwrap_or(TICK);
        Duration::from_secs(next.clamp(1, TICK))
    }

    /// Learn who is signed in. True when a client has something new to show.
    async fn look_up_accounts(&self, provider: &impl Provider) -> bool {
        let before = self.view();
        for tool in TOOLS {
            let account = provider.account(tool).await;
            let mut state = self.lock();
            match account {
                Some(account) => { state.sign_in(tool, &account); }
                None => { state.signed_out.insert(slot(tool)); }
            }
        }
        before != self.view()
    }

    /// The person used one of `account`'s credits from Deck itself. True when
    /// a client has something new to show.
    fn used_by_hand(&self, tool: AgentTool, account: &str, credit: Option<&str>, now: u64) -> bool {
        let before = self.view();
        let mut state = self.lock();
        if state.unreadable {
            return false;
        }
        state.used_by_hand(tool, account, credit, now);
        self.save_or_log(&state);
        drop(state);
        before != self.view()
    }

    /// Look at every credit once, using any that is due. True when a client
    /// has something new to show.
    pub(crate) async fn round(&self, provider: &impl Provider) -> bool {
        let before = self.view();
        futures::future::join_all(TOOLS.map(|tool| self.round_for(tool, provider))).await;
        {
            let mut state = self.lock();
            let enabled = self.on(&state);
            if !state.unreadable && state.expire(enabled, provider.now()) {
                self.save_or_log(&state);
            }
        }
        before != self.view()
    }

    fn take_in(&self, tool: AgentTool, account: &str, credits: &ResetCredits, read_at: u64, now: u64) {
        let mut state = self.lock();
        if !state.unreadable && state.observe(tool, account, credits, read_at, now) {
            self.save_or_log(&state);
        }
    }

    /// Note that Deck was here for `tool`'s last minutes, though it couldn't act.
    fn watch(&self, tool: AgentTool, now: u64) {
        let mut state = self.lock();
        if self.on(&state) && state.watch(tool, now) == Some(true) {
            self.save_or_log(&state);
        }
    }

    /// The regular check read `account`'s credits at `now`.
    fn polled(&self, tool: AgentTool, account: &str, now: u64) {
        self.lock().polled.insert(account_slot(tool, &whose_of(tool, account)), now);
    }

    async fn round_for(&self, tool: AgentTool, provider: &impl Provider) {
        let Some(account) = provider.account(tool).await else {
            self.lock().signed_out.insert(slot(tool));
            self.watch(tool, provider.now());
            return;
        };
        let whose = self.lock().sign_in(tool, &account);
        let slot = account_slot(tool, &whose);
        if let Some((read_at, credits)) = provider.known(tool, &account) {
            self.take_in(tool, &account, &credits, read_at, provider.now());
        }
        let started = provider.now();
        let (due, mut recheck) = {
            let mut state = self.lock();
            if !self.on(&state) {
                return;
            }
            let blocked = state.next.get(&slot).is_some_and(|at| started < *at);
            let first = if blocked { None } else { state.watch(tool, started) };
            if first.is_some() {
                state.next.insert(slot.clone(), started + RETRY);
            }
            let old = state.read_at.get(&slot).is_none_or(|at| started >= at + RECHECK);
            let unread = state.unread.contains_key(&slot);
            (first.is_some(), first == Some(true) || (old && (first.is_some() || unread)))
        };
        if recheck {
            let mut state = self.lock();
            // After a sleep, the regular check and a deadline can come together.
            if let Some(at) = state.polled.get(&slot).copied().filter(|at| started.abs_diff(*at) < RETRY) {
                state.read_at.insert(slot.clone(), at);
                state.unread.remove(&slot);
                recheck = false;
            }
        }
        if recheck {
            self.lock().read_at.insert(slot.clone(), started);
            // A failed read doesn't mean the credit is gone, so the try goes ahead.
            let read = provider.fresh(tool, &account).await;
            if let Some(credits) = &read {
                self.take_in(tool, &account, credits, provider.now(), provider.now());
            }
            let mut state = self.lock();
            let left = state.unread.remove(&slot).unwrap_or(0);
            if read.is_none() && left > 1 {
                state.unread.insert(slot.clone(), left - 1);
            }
        }
        // The login may have changed during the read.
        if !due || provider.account(tool).await.as_ref() != Some(&account) {
            return;
        }
        let known = provider.known(tool, &account);
        if self.hold(tool, known.as_ref().map(|(read_at, _)| *read_at), provider.now()) {
            return;
        }
        let listed = known.map(|(_, credits)| credits);
        let Some((id, credit, key, was_unsure)) = self.claim(tool, &whose, listed.as_ref(), provider.now()) else { return };
        let answer = provider.spend(tool, &account, &credit, &key).await;
        self.settle(tool, &slot, &id, was_unsure, answer, provider.now());
    }

    /// Whether to wait because nothing was read since this was turned on. What
    /// is due then says so, unless a read comes in time.
    fn hold(&self, tool: AgentTool, read_at: Option<u64>, now: u64) -> bool {
        let mut state = self.lock();
        let State { record, accounts, on_at, .. } = &mut *state;
        if on_at.is_none_or(|on| read_at.is_some_and(|at| at >= on)) {
            return false;
        }
        for t in record.credits.values_mut() {
            if t.tool == tool && mine(accounts, t) && t.stage == Stage::Waiting && t.expires_at > now && t.expires_at <= now + LEAD && t.last == Last::Nothing {
                t.last = Last::Failed("the list of resets couldn't be read.".to_string());
            }
        }
        self.save_or_log(&state);
        true
    }

    /// The next credit to try, saved as being tried.
    fn claim(&self, tool: AgentTool, whose: &str, listed: Option<&ResetCredits>, now: u64) -> Option<(String, String, String, bool)> {
        let mut state = self.lock();
        // The switch may have been turned off during the read.
        if !self.on(&state) {
            return None;
        }
        // One of another account's stays for when that account is back.
        let due: Vec<(&String, &Tracked)> = state.record.credits.iter()
            .filter(|(_, t)| t.tool == tool && mine(&state.accounts, t) && t.stage == Stage::Waiting && t.expires_at > now && t.expires_at <= now + LEAD)
            .filter(|(id, t)| !state.too_soon(id, t, Some(whose), false) && !listed.is_some_and(|list| moved(list, t)))
            .collect();
        let gone = |t: &Tracked| listed.is_some_and(|list| !lists(list, t));
        let first = |pick: &dyn Fn(&String, &Tracked) -> bool| due.iter().filter(|(id, t)| pick(id, t)).min_by_key(|(id, t)| (t.expires_at, *id)).map(|(id, _)| (*id).clone());
        // An unclear one is asked about again, listed or not.
        let id = first(&|_, t| t.unsure).or_else(|| {
            let next = first(&|_, t| !gone(t))?;
            // One that expires with it left the list not long ago. If Deck used
            // it on another computer, the same key gets the provider to say so.
            let missing = |id: &String, t: &Tracked| gone(t) && !state.checked.contains(id) && state.seen.get(id).is_none_or(|at| at + POLL + LEAD >= now);
            first(&missing).or(Some(next))
        })?;
        let t = state.record.credits.get_mut(&id)?;
        let was = t.clone();
        t.unsure = true;
        t.asked_at = Some(now);
        t.last = Last::Failed("the provider never answered.".to_string());
        let claimed = (id.clone(), t.credit.clone(), key_of(&id, t.round), was.unsure);
        if let Err(why) = self.save(&state) {
            eprintln!("[apex-deck] could not save automatic resets: {why}");
            state.record.credits.insert(id, Tracked { last: Last::Failed(why), ..was });
            return None;
        }
        Some(claimed)
    }

    fn settle(&self, tool: AgentTool, slot: &str, id: &str, was_unsure: bool, answer: Result<ResetOutcome, ResetFailure>, now: u64) {
        let mut state = self.lock();
        let Some(t) = state.record.credits.get_mut(id) else { return };
        let left = t.expires_at.saturating_sub(now);
        let name = provider_short_name(tool);
        match answer {
            Ok(ResetOutcome::Reset) => {
                t.stage = Stage::Used;
                state.result(id, tool, AutoResetKind::Used, used_text(tool, left));
            }
            // An earlier try had gone through without its answer arriving.
            Ok(ResetOutcome::AlreadyRedeemed) if was_unsure => {
                t.stage = Stage::Used;
                state.result(id, tool, AutoResetKind::Used, used_text(tool, left));
            }
            // Used by Deck on another computer, which says so itself.
            Ok(ResetOutcome::AlreadyRedeemed) => t.stage = Stage::Used,
            // Gone or not for this account, which says nothing about a use,
            // unless an earlier try got no answer.
            Ok(ResetOutcome::NoCredit) => {
                t.stage = Stage::Done;
                t.unsure = was_unsure;
                state.next.remove(slot);
                if was_unsure {
                    state.result(id, tool, AutoResetKind::Failed, format!("Deck tried to use a {name} reset, but couldn't confirm whether it worked."));
                }
            }
            Ok(ResetOutcome::NothingToReset) => {
                t.round += 1;
                t.unsure = false;
                t.last = Last::Refused;
                state.checked.insert(id.to_string());
            }
            Err(failure) => {
                t.unsure = was_unsure || !failure.unspent;
                t.last = Last::Failed(failure.why);
                if failure.limited {
                    state.next.insert(slot.to_string(), now + LIMITED);
                }
            }
        }
        state.finish();
        self.save_or_log(&state);
    }
}

struct Live<'a> {
    host: &'a Host,
}

impl Provider for Live<'_> {
    fn now(&self) -> u64 {
        unix_now()
    }

    fn known(&self, tool: AgentTool, account: &str) -> Option<(u64, ResetCredits)> {
        let (age, credits) = apex_adapters::known_reset_credits(tool, account)?;
        Some((self.now().saturating_sub(age.as_secs()), credits))
    }

    async fn fresh(&self, tool: AgentTool, account: &str) -> Option<ResetCredits> {
        tokio::time::timeout(READ_TIMEOUT, apex_adapters::fresh_reset_credits(tool, account, &self.host.usage_build_context())).await.ok().flatten()
    }

    async fn account(&self, tool: AgentTool) -> Option<String> {
        apex_adapters::reset_account(tool).await
    }

    async fn spend(&self, tool: AgentTool, account: &str, credit: &str, key: &str) -> Result<ResetOutcome, ResetFailure> {
        let (reply, _) = self.host.spend_reset(tool, Some(credit.to_string()), Some(key.to_string()), Some(account), None).await?;
        Ok(match reply.outcome {
            UsageResetOutcome::Reset => ResetOutcome::Reset,
            UsageResetOutcome::NothingToReset => ResetOutcome::NothingToReset,
            UsageResetOutcome::NoCredit => ResetOutcome::NoCredit,
            UsageResetOutcome::AlreadyRedeemed => ResetOutcome::AlreadyRedeemed,
        })
    }
}

impl Host {
    /// Start once per daemon. This spends real credits, so nothing that opens
    /// a host for a test may call it.
    pub fn start_auto_resets(self: &Arc<Self>) {
        let weak = Arc::downgrade(self);
        let wake = Arc::clone(&self.auto_resets.wake);
        self.runtime().spawn(async move {
            if let Some(host) = weak.upgrade() {
                if host.auto_resets.look_up_accounts(&Live { host: &host }).await {
                    host.emit(HostEvent::AutoResetsChanged {});
                }
            }
            let mut wait = Duration::from_secs(TICK);
            let mut polled_at = None;
            loop {
                let _ = tokio::time::timeout(wait, wake.notified()).await;
                let Some(host) = weak.upgrade() else { break };
                wait = Duration::from_secs(TICK);
                let Ok(_maintenance) = host.maintenance.enter() else { continue };
                let live = Live { host: &host };
                let now = live.now();
                if host.auto_resets.view().enabled && polled_at.is_none_or(|at: u64| now.abs_diff(at) >= POLL) {
                    polled_at = Some(now);
                    host.read_resets_of_saved_agents().await;
                }
                if host.auto_resets.round(&live).await {
                    host.emit(HostEvent::AutoResetsChanged {});
                }
                wait = host.auto_resets.wait(live.now());
            }
        });
    }

    /// The person pressed **Use**, and this is what the provider said.
    pub(crate) fn note_reset_by_hand(&self, tool: AgentTool, account: Option<&str>, credit: Option<&str>, outcome: UsageResetOutcome) {
        if !matches!(outcome, UsageResetOutcome::Reset | UsageResetOutcome::AlreadyRedeemed) {
            return;
        }
        let Some(account) = account else { return };
        if self.auto_resets.used_by_hand(tool, account, credit, unix_now()) {
            self.emit(HostEvent::AutoResetsChanged {});
        }
    }

    /// Read the credits of the providers this machine's agents use.
    async fn read_resets_of_saved_agents(&self) {
        let Ok(profiles) = self.chat_saved_profiles() else { return };
        let context = &self.usage_build_context();
        let used = TOOLS.into_iter().filter(|tool| profiles.iter().any(|p| matches!(&p.backend, apex_core::Backend::Agent { tool: t, .. } if t == tool)));
        // An answer a chat left in the shared cache doesn't say whose it is, so
        // it isn't enough.
        futures::future::join_all(used.map(|tool| async move {
            if let Some(account) = apex_adapters::reset_account(tool).await {
                if let Ok(Some(_)) = tokio::time::timeout(READ_TIMEOUT, apex_adapters::fresh_reset_credits(tool, &account, context)).await {
                    self.auto_resets.polled(tool, &account, unix_now());
                }
            }
        })).await;
    }

    pub fn auto_resets_get(&self) -> AutoResetsState {
        self.auto_resets.view()
    }

    pub fn auto_resets_set(&self, enabled: bool) -> Result<AutoResetsState, String> {
        self.auto_resets.set(enabled, unix_now())?;
        self.emit(HostEvent::AutoResetsChanged {});
        Ok(self.auto_resets.view())
    }

    pub fn auto_resets_seen(&self, notice: bool, results: &[String]) -> Result<AutoResetsState, String> {
        self.auto_resets.seen(notice, results)?;
        self.emit(HostEvent::AutoResetsChanged {});
        Ok(self.auto_resets.view())
    }
}

#[cfg(test)]
#[path = "auto_resets_tests.rs"]
mod tests;
