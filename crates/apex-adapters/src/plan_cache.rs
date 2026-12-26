//! One shared view of each provider's plan usage for the whole app.
//!
//! Every chat that opens asks for the plan, but the plan belongs to the
//! account, and Claude's usage endpoint turns away bursts with a 429. So a
//! read is shared: a recent answer is reused, callers that arrive while a
//! read is running wait for it, and after a failure nothing is read again
//! until the wait the failure asked for has passed.
//!
//! Answers are kept per model as well as per provider: a provider can put one
//! model in a quota group of its own, so the plan a bot on that model has left
//! is not the one a bot on another model has left.

use std::collections::HashMap;
use std::future::Future;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use apex_core::{AgentTool, PlanUsage, ResetCredits};

/// How long an answer is reused before the next caller reads again.
const FRESH: Duration = Duration::from_secs(60);
/// A turn that just ended spent plan, so an answer this old is already out of
/// date. Long enough that bots finishing together share one read.
pub(crate) const AFTER_TURN: Duration = Duration::from_secs(15);

/// Why a read failed and how long to leave the source alone afterwards.
#[derive(Debug)]
pub(crate) struct Failure {
    pub why: String,
    pub wait: Duration,
}

impl Failure {
    /// Wait used when the source didn't say, or the failure was local.
    pub const SHORT: Duration = Duration::from_secs(60);
    /// Wait after a 429 without a `Retry-After`.
    pub const LIMITED: Duration = Duration::from_secs(300);

    pub fn new(why: impl Into<String>, wait: Duration) -> Self {
        Self { why: why.into(), wait }
    }
}

#[derive(Debug, Default)]
struct Slot {
    last: Option<PlanUsage>,
    /// When `last` was read or reported in full.
    read_at: Option<Instant>,
    /// No reads before this, after a failure.
    quiet_until: Option<Instant>,
}

impl Slot {
    /// The answer to give without reading, or `None` when a read is due.
    #[cfg(test)]
    fn answer(&self, now: Instant) -> Option<Option<PlanUsage>> {
        self.answer_within(now, FRESH)
    }

    fn answer_within(&self, now: Instant, fresh: Duration) -> Option<Option<PlanUsage>> {
        let fresh = self.read_at.is_some_and(|at| now < at + fresh);
        let quiet = self.quiet_until.is_some_and(|until| now < until);
        (fresh || quiet).then(|| self.last.clone())
    }

    /// How long until a failed read may be tried again.
    fn retry_in(&self, now: Instant) -> Option<Duration> {
        self.quiet_until.and_then(|until| until.checked_duration_since(now)).filter(|wait| !wait.is_zero())
    }

    /// Take in what a read gave. A failure keeps the last answer and says
    /// how long to stay quiet.
    fn record(&mut self, now: Instant, result: Result<PlanUsage, Failure>) -> Result<Option<PlanUsage>, Failure> {
        match result {
            Ok(plan) => {
                self.quiet_until = None;
                self.remember(now, &plan);
                Ok(self.last.clone())
            }
            Err(failure) => {
                self.quiet_until = Some(now + failure.wait);
                Err(failure)
            }
        }
    }

    /// Fold in a plan from a read or a turn. A partial plan only updates
    /// the windows it lists, and doesn't count as a fresh read. A plan that
    /// doesn't list reset credits keeps the last ones known.
    fn remember(&mut self, now: Instant, plan: &PlanUsage) {
        let known_credits = self.last.as_ref().and_then(|last| last.reset_credits.clone());
        match (&mut self.last, plan.partial) {
            (Some(last), true) => {
                for window in &plan.windows {
                    match last.windows.iter_mut().find(|w| w.name == window.name) {
                        Some(old) => *old = window.clone(),
                        None => last.windows.push(window.clone()),
                    }
                }
                if plan.reset_credits.is_some() {
                    last.reset_credits = plan.reset_credits.clone();
                }
            }
            (None, true) => {}
            (_, false) => {
                let mut plan = plan.clone();
                plan.reset_credits = plan.reset_credits.or(known_credits);
                self.last = Some(plan);
                self.read_at = Some(now);
            }
        }
    }
}

struct Provider {
    /// Held for the length of a read, so callers queue behind it.
    gate: tokio::sync::Mutex<()>,
    /// One slot per model the provider was asked about, keyed by `slot_key`.
    slots: Mutex<HashMap<String, Slot>>,
    /// The reset credits last read for each signed-in account, and when. A
    /// slot's answer can outlive a change of login, so its credits can't say
    /// whose they are.
    credits: Mutex<HashMap<String, (Instant, ResetCredits)>>,
    /// Who was signed in when the plan was last asked for.
    account: Mutex<Option<String>>,
}

impl Provider {
    fn new() -> Self {
        Self { gate: tokio::sync::Mutex::const_new(()), slots: Mutex::new(HashMap::new()), credits: Mutex::new(HashMap::new()), account: Mutex::new(None) }
    }

    fn slots(&self) -> std::sync::MutexGuard<'_, HashMap<String, Slot>> {
        self.slots.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The shared answer for `key`, reading with `read` only when one is due.
    /// `Err` is given once per failed read; callers that come after it during
    /// the wait get the last answer quietly.
    async fn get<F>(&self, key: &str, fresh: Duration, read: impl FnOnce() -> F) -> Result<Option<PlanUsage>, Failure>
    where
        F: Future<Output = Result<PlanUsage, Failure>>,
    {
        let _gate = self.gate.lock().await;
        if let Some(answer) = self.slots().entry(key.to_string()).or_default().answer_within(Instant::now(), fresh) {
            return Ok(answer);
        }
        let result = read().await;
        let mut slots = self.slots();
        let slot = slots.entry(key.to_string()).or_default();
        if key.starts_with("gateway:") && result.is_err() {
            // An unavailable remote account must remain unknown throughout
            // backoff, rather than reviving the last report as fresh data.
            slot.last = None;
            slot.read_at = None;
        }
        slot.record(Instant::now(), result)
    }

    /// Note a plan a turn reported.
    fn note(&self, now: Instant, plan: &PlanUsage) {
        self.slots().entry(String::new()).or_default().remember(now, plan);
    }

    fn credits(&self) -> std::sync::MutexGuard<'_, HashMap<String, (Instant, ResetCredits)>> {
        self.credits.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn credit_spent(&self, account: &str, credit: Option<&str>) {
        if let Some((_, known)) = self.credits().get_mut(account) {
            known.available = known.available.saturating_sub(1);
            known.credits.retain(|c| credit.is_some_and(|used| c.id != used));
        }
    }

    /// Note who is signed in. True when that is someone else than last time.
    fn login_changed(&self, account: &str) -> bool {
        let was = self.account.lock().unwrap_or_else(|e| e.into_inner()).replace(account.to_string());
        was.is_some_and(|was| was != account)
    }

    /// `shown` as `account` may see it: a cached plan, or one a running agent
    /// reports, can outlive a change of login, and another account's resets
    /// aren't this one's. Without any of its own, an empty list says so, since
    /// the apps keep the last list they got when none is sent. `mark` gives an
    /// account's mark, or that of one that couldn't be told.
    fn credits_shown_to(&self, account: &str, shown: ResetCredits, mark: impl Fn(Option<&str>) -> String) -> ResetCredits {
        let known = self.credits();
        let same = |credits: &ResetCredits| credits.account.is_some() && credits.account == shown.account;
        let own = known.get(account).map(|(_, credits)| credits);
        let Some(whose) = shown.account.as_deref() else { return shown };
        if whose == mark(Some(account)) || own.is_some_and(same) {
            return shown;
        }
        // A login kept outside the login file names nobody there. Then only a
        // list known to be someone else's is taken out.
        if account.is_empty() && !known.iter().any(|(other, (_, credits))| !other.is_empty() && (same(credits) || whose == mark(Some(other)))) {
            return shown;
        }
        own.cloned().unwrap_or_else(|| ResetCredits { account: Some(mark(Some(account))), ..Default::default() })
    }

    /// The last plan noted for a tool whose answer is not per model.
    fn last(&self) -> Option<PlanUsage> {
        self.slots().get("").and_then(|slot| slot.last.clone())
    }
}

/// Which answer a caller gets. A model with a quota group of its own gets a
/// slot of its own; everything else shares the provider's unnamed slot.
fn slot_key(model: Option<&str>) -> String {
    let key = model.map(str::trim).filter(|model| !model.is_empty()).unwrap_or("");
    if key.starts_with("gateway:") { key.to_owned() } else { key.to_lowercase() }
}

static CLAUDE: std::sync::LazyLock<Provider> = std::sync::LazyLock::new(Provider::new);
static CODEX: std::sync::LazyLock<Provider> = std::sync::LazyLock::new(Provider::new);
static GROK: std::sync::LazyLock<Provider> = std::sync::LazyLock::new(Provider::new);
static GEMINI: std::sync::LazyLock<Provider> = std::sync::LazyLock::new(Provider::new);
static MUSE: std::sync::LazyLock<Provider> = std::sync::LazyLock::new(Provider::new);

fn provider(tool: AgentTool) -> Option<&'static Provider> {
    match tool {
        AgentTool::ClaudeCode => Some(&CLAUDE),
        AgentTool::Codex => Some(&CODEX),
        AgentTool::Grok => Some(&GROK),
        AgentTool::Gemini => Some(&GEMINI),
        AgentTool::Muse => Some(&MUSE),
    }
}

/// `tool`'s plan usage for `model`, shared across every chat in the app.
pub(crate) async fn get<F>(tool: AgentTool, model: Option<&str>, read: impl FnOnce() -> F) -> Result<Option<PlanUsage>, Failure>
where
    F: Future<Output = Result<PlanUsage, Failure>>,
{
    get_within(tool, model, FRESH, read).await
}

/// `get`, reusing an answer only while it is younger than `fresh`.
pub(crate) async fn get_within<F>(tool: AgentTool, model: Option<&str>, fresh: Duration, read: impl FnOnce() -> F) -> Result<Option<PlanUsage>, Failure>
where
    F: Future<Output = Result<PlanUsage, Failure>>,
{
    match provider(tool) {
        Some(provider) => provider.get(&slot_key(model), fresh, read).await,
        None => Ok(None),
    }
}

/// How long until `tool`'s last failed read may be tried again, or `None`
/// when its answer is not held back by a failure.
pub(crate) fn retry_in(tool: AgentTool, model: Option<&str>) -> Option<Duration> {
    provider(tool)?.slots().get(&slot_key(model))?.retry_in(Instant::now())
}

/// The last plan `tool` reported, without reading. Muse only says where
/// the plan stands while a turn runs, so this is all there is to give.
pub(crate) fn last(tool: AgentTool) -> Option<PlanUsage> {
    provider(tool).and_then(Provider::last)
}

/// Note the reset credits just read while `account` was signed in to `tool`.
pub(crate) fn note_credits(tool: AgentTool, account: &str, credits: ResetCredits) {
    if let Some(provider) = provider(tool) {
        provider.credits().insert(account.to_string(), (Instant::now(), credits));
    }
}

/// The reset credits last read for `account`, and when.
pub(crate) fn credits_of(tool: AgentTool, account: &str) -> Option<(Instant, ResetCredits)> {
    provider(tool)?.credits().get(account).cloned()
}

/// Whether `account` signed in to `tool` since the last time this was asked.
pub(crate) fn login_changed(tool: AgentTool, account: &str) -> bool {
    provider(tool).is_some_and(|provider| provider.login_changed(account))
}

/// Take another account's resets out of a plan shown while `account` is signed in.
pub(crate) fn only_own_credits(tool: AgentTool, account: &str, mut plan: PlanUsage) -> PlanUsage {
    if let (Some(provider), Some(credits)) = (provider(tool), plan.reset_credits.take()) {
        plan.reset_credits = Some(provider.credits_shown_to(account, credits, |who| crate::account_mark(tool, who)));
    }
    plan
}

/// `account` used `credit`, or one the provider picked, and what is left
/// couldn't be read.
pub(crate) fn credit_spent(tool: AgentTool, account: &str, credit: Option<&str>) {
    if let Some(provider) = provider(tool) {
        provider.credit_spent(account, credit);
    }
}

/// Note a plan a turn reported, so a chat opened just after doesn't get an
/// older answer than the one already on screen.
pub(crate) fn remember(plan: &PlanUsage) {
    if let Some(provider) = provider(plan.provider) {
        provider.note(Instant::now(), plan);
    }
}

/// Gateway-owned account cache slots never alias local provider login slots.
pub(crate) fn remember_for(plan: &PlanUsage, key: &str) {
    if let Some(provider) = provider(plan.provider) {
        provider.slots().entry(slot_key(Some(key))).or_default().remember(Instant::now(), plan);
    }
}
pub(crate) fn last_for(tool: AgentTool, key: &str) -> Option<PlanUsage> {
    provider(tool)?.slots().get(&slot_key(Some(key))).and_then(|slot| slot.last.clone())
}

#[cfg(test)]
mod tests {
    use super::*;
    use apex_core::PlanWindow;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;

    fn plan(percent: u32, partial: bool) -> PlanUsage {
        PlanUsage {
            provider: AgentTool::ClaudeCode,
            windows: vec![PlanWindow { name: "five_hour".into(), used_percent: percent, window_minutes: Some(300), resets_at: None }],
            partial,
            reset_credits: None,
        }
    }

    #[tokio::test]
    async fn gateway_failure_backoff_never_restores_stale_quota() {
        let provider = Provider::new();
        let key = "gateway:account";
        provider.slots().entry(key.into()).or_default().record(Instant::now(), Ok(plan(20,false))).unwrap();
        assert!(provider.get(key, Duration::ZERO, || async { Err(Failure::new("401", Failure::SHORT)) }).await.is_err());
        let during_backoff = provider.get(key, Duration::ZERO, || async { panic!("must respect failure backoff") }).await.unwrap();
        assert_eq!(during_backoff, None);
    }

    #[test]
    fn a_plan_read_before_a_login_change_does_not_lend_its_resets_to_the_new_account() {
        let provider = Provider::new();
        let mark = |who: Option<&str>| format!("mark of {}", who.unwrap_or("nobody"));
        let credits = |account: &str, available| ResetCredits { available, credits: vec![], account: Some(mark(Some(account))) };
        let shown = |account: &str, list: ResetCredits| provider.credits_shown_to(account, list, mark);
        assert!(!provider.login_changed("first"), "nothing was known before");
        assert_eq!(shown("first", credits("first", 2)), credits("first", 2));

        assert!(provider.login_changed("second") && !provider.login_changed("second"), "it is new only once");
        // The first account's list was never read here, only reported by an agent still signed in as it.
        assert_eq!(shown("second", credits("first", 2)), credits("second", 0), "an empty list clears what the apps show");
        let nobodys = ResetCredits { account: Some(mark(None)), ..credits("", 2) };
        assert_eq!(shown("second", nobodys.clone()), credits("second", 0), "read while the login changed");
        provider.credits().insert("second".into(), (Instant::now(), credits("second", 1)));
        assert_eq!(shown("second", credits("first", 2)), credits("second", 1));
        assert_eq!(shown("second", credits("second", 3)), credits("second", 3));

        // Signed in through the system keychain: only the agent's own server says who, by email.
        let by_email = credits("a@example.com", 4);
        assert_eq!(shown("", by_email.clone()), by_email);
        assert_eq!(shown("", nobodys.clone()), nobodys);
        assert_eq!(shown("", credits("second", 1)).available, 0, "that one is known to be another's");
        provider.credits().insert("".into(), (Instant::now(), by_email.clone()));
        assert_eq!(shown("", credits("second", 1)), by_email);
        assert_eq!(shown("second", by_email), credits("second", 1));
    }

    #[test]
    fn a_finished_turn_reads_sooner_but_a_burst_shares_one_read() {
        let mut slot = Slot::default();
        let now = Instant::now();
        slot.remember(now, &plan(5, false));
        assert_eq!(slot.answer_within(now + AFTER_TURN / 2, AFTER_TURN), Some(Some(plan(5, false))));
        assert_eq!(slot.answer_within(now + AFTER_TURN, AFTER_TURN), None);
        assert!(slot.answer(now + AFTER_TURN).is_some(), "an ordinary caller still reuses it");
    }

    #[test]
    fn a_fresh_answer_is_reused_then_goes_stale() {
        let now = Instant::now();
        let mut slot = Slot::default();
        assert_eq!(slot.answer(now), None);
        slot.record(now, Ok(plan(5, false))).unwrap();
        assert_eq!(slot.answer(now + FRESH / 2), Some(Some(plan(5, false))));
        assert_eq!(slot.answer(now + FRESH), None);
    }

    #[test]
    fn a_failure_keeps_the_last_answer_through_its_wait() {
        let now = Instant::now();
        let mut slot = Slot::default();
        slot.record(now, Ok(plan(5, false))).unwrap();
        let later = now + FRESH;
        assert!(slot.record(later, Err(Failure::new("429", Failure::LIMITED))).is_err());
        assert_eq!(slot.answer(later + Failure::LIMITED - Duration::from_secs(1)), Some(Some(plan(5, false))));
        assert_eq!(slot.answer(later + Failure::LIMITED), None);
    }

    #[test]
    fn a_failed_read_says_when_it_may_be_tried_again() {
        let now = Instant::now();
        let mut slot = Slot::default();
        slot.record(now, Ok(plan(5, false))).unwrap();
        assert_eq!(slot.retry_in(now), None);
        assert!(slot.record(now, Err(Failure::new("429", Duration::from_secs(60)))).is_err());
        assert_eq!(slot.retry_in(now + Duration::from_secs(20)), Some(Duration::from_secs(40)));
        assert_eq!(slot.retry_in(now + Duration::from_secs(60)), None);
        slot.record(now + Duration::from_secs(60), Ok(plan(9, false))).unwrap();
        assert_eq!(slot.retry_in(now + Duration::from_secs(60)), None);
    }

    #[test]
    fn a_partial_report_updates_only_its_windows_and_isnt_a_read() {
        let now = Instant::now();
        let mut slot = Slot::default();
        slot.remember(now, &plan(5, true));
        assert_eq!(slot.last, None);
        let mut full = plan(5, false);
        full.windows.push(PlanWindow { name: "seven_day".into(), used_percent: 20, window_minutes: Some(10_080), resets_at: None });
        slot.remember(now, &full);
        slot.remember(now + FRESH, &plan(9, true));
        let last = slot.last.as_ref().unwrap();
        assert_eq!((last.windows[0].used_percent, last.windows[1].used_percent), (9, 20));
        assert_eq!(slot.answer(now + FRESH), None);
    }

    #[test]
    fn reset_credits_stay_until_a_report_lists_new_ones() {
        let now = Instant::now();
        let mut slot = Slot::default();
        let credits = apex_core::ResetCredits { available: 2, credits: vec![], account: None };
        slot.remember(now, &PlanUsage { reset_credits: Some(credits.clone()), ..plan(5, false) });
        slot.remember(now, &plan(9, false));
        slot.remember(now, &plan(12, true));
        assert_eq!(slot.last.as_ref().unwrap().reset_credits, Some(credits));
        let fewer = apex_core::ResetCredits { available: 1, credits: vec![], account: None };
        slot.remember(now, &PlanUsage { reset_credits: Some(fewer.clone()), ..plan(0, false) });
        assert_eq!(slot.last.as_ref().unwrap().reset_credits, Some(fewer));
    }

    #[test]
    fn a_spent_credit_leaves_only_its_own_accounts_list() {
        let provider = Provider::new();
        let credit = |id: &str| apex_core::ResetCredit { id: id.into(), title: None, description: None, granted_at: 0, expires_at: Some(9) };
        let two = ResetCredits { available: 2, credits: vec![credit("a"), credit("b")], account: None };
        for account in ["first", "second"] {
            provider.credits().insert(account.into(), (Instant::now(), two.clone()));
        }
        provider.credit_spent("first", Some("a"));
        assert_eq!(provider.credits()["first"].1, ResetCredits { available: 1, credits: vec![credit("b")], account: None });
        assert_eq!(provider.credits()["second"].1, two);
        // The provider picked one, so which are left is unknown.
        provider.credit_spent("second", None);
        assert_eq!(provider.credits()["second"].1, ResetCredits { available: 1, credits: vec![], account: None });
    }

    #[tokio::test]
    async fn callers_at_the_same_time_share_one_read() {
        let provider = Arc::new(Provider::new());
        let reads = Arc::new(AtomicUsize::new(0));
        let callers: Vec<_> = (0..5)
            .map(|_| {
                let (provider, reads) = (provider.clone(), reads.clone());
                tokio::spawn(async move {
                    provider
                        .get("", FRESH, || async {
                            reads.fetch_add(1, Ordering::SeqCst);
                            tokio::time::sleep(Duration::from_millis(20)).await;
                            Ok(plan(5, false))
                        })
                        .await
                })
            })
            .collect();
        for caller in callers {
            assert_eq!(caller.await.unwrap().unwrap(), Some(plan(5, false)));
        }
        assert_eq!(reads.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn a_failed_read_is_reported_once_and_not_retried_during_its_wait() {
        let provider = Provider::new();
        let reads = AtomicUsize::new(0);
        let read = || async {
            reads.fetch_add(1, Ordering::SeqCst);
            Err(Failure::new("429", Failure::LIMITED))
        };
        assert!(provider.get("", FRESH, read).await.is_err());
        assert_eq!(provider.get("", FRESH, read).await.unwrap(), None);
        assert_eq!(reads.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn a_model_in_its_own_quota_group_keeps_its_own_answer() {
        let provider = Provider::new();
        let read = |percent: u32| {
            move || async move { Ok(plan(percent, false)) }
        };
        assert_eq!(provider.get("gemini-4-argon", FRESH, read(100)).await.unwrap(), Some(plan(100, false)));
        // A second model must not be handed the first one's answer.
        assert_eq!(provider.get("gemini-3.8-flash", FRESH, read(2)).await.unwrap(), Some(plan(2, false)));
        assert_eq!(provider.get("gemini-4-argon", FRESH, read(0)).await.unwrap(), Some(plan(100, false)));
        // The unnamed slot is still empty: a turn report would fill it.
        assert_eq!(provider.last(), None);
        assert_eq!(slot_key(Some(" Gemini-4-Argon ")), "gemini-4-argon");
        assert_eq!(slot_key(Some("  ")), "");
    }

    #[tokio::test]
    async fn account_wide_providers_share_the_unnamed_slot_with_remember_and_last() {
        assert!(crate::plan_usage_is_per_model(AgentTool::Gemini));
        for tool in [AgentTool::ClaudeCode, AgentTool::Codex, AgentTool::Grok, AgentTool::Muse] {
            assert!(!crate::plan_usage_is_per_model(tool));
            assert_eq!(crate::plan_cache_model(tool, Some("any-model")), None);
        }
        assert_eq!(
            slot_key(crate::plan_cache_model(AgentTool::Gemini, Some(" Gemini-4-Argon "))),
            "gemini-4-argon"
        );

        let provider = Provider::new();
        let reads = AtomicUsize::new(0);
        let first_key = slot_key(crate::plan_cache_model(AgentTool::ClaudeCode, Some("claude-opus-4-7")));
        let second_key = slot_key(crate::plan_cache_model(AgentTool::ClaudeCode, Some("claude-sonnet-4-6")));
        assert_eq!(first_key, "");
        assert_eq!(second_key, "");

        let first = provider
            .get(&first_key, FRESH, || async {
                reads.fetch_add(1, Ordering::SeqCst);
                Ok(plan(62, false))
            })
            .await
            .unwrap();
        let second = provider
            .get(&second_key, FRESH, || async {
                reads.fetch_add(1, Ordering::SeqCst);
                Ok(plan(99, false))
            })
            .await
            .unwrap();
        assert_eq!(reads.load(Ordering::SeqCst), 1);
        assert_eq!(first, Some(plan(62, false)));
        assert_eq!(second, Some(plan(62, false)));
        // `use_plan_reset` reads from `provider.last()` (the unnamed slot).
        assert_eq!(provider.last(), Some(plan(62, false)));

        // After `use_plan_reset` writes to the unnamed slot via `note`, named-model
        // callers immediately see the post-reset plan instead of stale data.
        provider.note(Instant::now(), &plan(0, false));
        let after_reset = provider
            .get(&second_key, FRESH, || async { panic!("must reuse post-reset plan") })
            .await
            .unwrap();
        assert_eq!(after_reset, Some(plan(0, false)));
    }
}
