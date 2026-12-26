use super::*;
use crate::project_process::TestDataDir;
use apex_core::ResetCredit;
use std::collections::{HashMap, VecDeque};

const CODEX: AgentTool = AgentTool::Codex;
const END: u64 = 1_000_000;

/// A provider with a fake clock. Never reaches a real account.
#[derive(Default)]
struct Fake(Mutex<Inner>);

#[derive(Default)]
struct Inner {
    now: u64,
    /// Codex's credits as the account holds them.
    credits: Vec<(String, Option<u64>)>,
    /// What was last read for each account.
    known: HashMap<String, (u64, ResetCredits)>,
    read_fails: bool,
    reads: u32,
    account: String,
    signed_out: bool,
    /// The login changes to this account, with these credits, during the next read.
    switches_to: Option<(String, Vec<(String, Option<u64>)>)>,
    /// The same, just as the next try is sent.
    switches_at_try: Option<(String, Vec<(String, Option<u64>)>)>,
    /// The key another computer used a credit with.
    elsewhere: Option<String>,
    answers: VecDeque<Result<ResetOutcome, ResetFailure>>,
    /// How long each spend takes.
    slow: u64,
    /// When, which credit, and with what key.
    spends: Vec<(u64, String, String)>,
}

impl Fake {
    fn new(now: u64, credits: &[(&str, Option<u64>)]) -> Self {
        let fake = Self::default();
        {
            let mut inner = fake.0.lock().unwrap();
            inner.now = now;
            inner.credits = credits.iter().map(|(id, at)| (id.to_string(), *at)).collect();
        }
        fake.read();
        fake
    }
    fn read(&self) -> Option<ResetCredits> {
        let mut inner = self.0.lock().unwrap();
        inner.reads += 1;
        if inner.read_fails {
            return None;
        }
        let credits: Vec<ResetCredit> = inner.credits.iter()
            .map(|(id, expires_at)| ResetCredit { id: id.clone(), title: None, description: None, granted_at: 0, expires_at: *expires_at }).collect();
        let credits = ResetCredits { available: credits.len() as u64, credits, account: None };
        let account = inner.account.clone();
        let now = inner.now;
        inner.known.insert(account, (now, credits.clone()));
        Some(credits)
    }
    fn at(&self, now: u64) -> &Self {
        self.0.lock().unwrap().now = now;
        self
    }
    fn answer(&self, answers: impl IntoIterator<Item = Result<ResetOutcome, ResetFailure>>) {
        self.0.lock().unwrap().answers = answers.into_iter().collect();
    }
    fn spends(&self) -> Vec<(u64, String, String)> {
        self.0.lock().unwrap().spends.clone()
    }
    fn times(&self) -> Vec<u64> {
        self.spends().iter().map(|(at, ..)| END - at).collect()
    }
}

impl Provider for Fake {
    fn now(&self) -> u64 {
        self.0.lock().unwrap().now
    }
    fn known(&self, tool: AgentTool, account: &str) -> Option<(u64, ResetCredits)> {
        (tool == CODEX).then(|| self.0.lock().unwrap().known.get(account).cloned()).flatten()
    }
    async fn fresh(&self, tool: AgentTool, account: &str) -> Option<ResetCredits> {
        if tool != CODEX {
            return None;
        }
        {
            let mut inner = self.0.lock().unwrap();
            if let Some((next, credits)) = inner.switches_to.take() {
                (inner.account, inner.credits) = (next, credits);
                // Whose answer that is can't be said, so it is nobody's.
                return None;
            }
        }
        let credits = self.read();
        credits.filter(|_| self.0.lock().unwrap().account == account)
    }
    async fn account(&self, _: AgentTool) -> Option<String> {
        let inner = self.0.lock().unwrap();
        (!inner.signed_out).then(|| inner.account.clone())
    }
    async fn spend(&self, _: AgentTool, account: &str, credit: &str, key: &str) -> Result<ResetOutcome, ResetFailure> {
        let mut inner = self.0.lock().unwrap();
        if let Some((next, credits)) = inner.switches_at_try.take() {
            (inner.account, inner.credits) = (next, credits);
            return Err(ResetFailure { why: "another account".into(), limited: false, unspent: true });
        }
        assert_eq!(inner.account, account, "a try goes to the account it was made for");
        let at = inner.now;
        inner.spends.push((at, credit.to_string(), key.to_string()));
        inner.now += inner.slow;
        let listed = inner.credits.iter().any(|(id, _)| id == credit);
        let usual = if inner.elsewhere.as_deref() == Some(key) { ResetOutcome::AlreadyRedeemed } else if listed { ResetOutcome::Reset } else { ResetOutcome::NoCredit };
        inner.answers.pop_front().unwrap_or(Ok(usual))
    }
}

fn failed(why: &str) -> Result<ResetOutcome, ResetFailure> {
    Err(why.into())
}

/// Runs rounds from `from` to `to` at the pace the host would.
async fn run(auto: &AutoResets, fake: &Fake, from: u64, to: u64) {
    fake.at(from);
    while fake.now() <= to {
        auto.round(fake).await;
        let next = fake.now() + auto.wait(fake.now()).as_secs();
        fake.at(next);
    }
}

fn kinds(auto: &AutoResets) -> Vec<AutoResetKind> {
    auto.view().results.iter().map(|r| r.kind).collect()
}

fn on(dir: &TestDataDir) -> AutoResets {
    AutoResets::open(dir.path(), true)
}

#[tokio::test]
async fn a_credit_is_used_once_with_five_minutes_left() {
    let (dir, fake) = (TestDataDir::new(), Fake::new(END - 1000, &[("a", Some(END))]));
    let auto = on(&dir);
    run(&auto, &fake, END - 1000, END + 30).await;
    assert_eq!(fake.times(), [300]);
    assert_eq!(kinds(&auto), [AutoResetKind::Used]);
    assert_eq!(auto.view().results[0].text, "Codex reset used automatically, 5 min before it expired.");
    assert_eq!(auto.view().done, [AutoResetCredit { provider: CODEX, credit: "a".into() }]);
}

#[tokio::test]
async fn waking_late_tries_at_once() {
    let (dir, fake) = (TestDataDir::new(), Fake::new(END - 5000, &[("a", Some(END))]));
    let auto = on(&dir);
    auto.round(&fake).await;
    assert!(fake.spends().is_empty());
    auto.round(fake.at(END - 40)).await;
    assert_eq!(fake.times(), [40]);
    assert_eq!(auto.view().results[0].text, "Codex reset used automatically, less than a minute before it expired.");
}

#[tokio::test]
async fn failures_are_tried_every_fifteen_seconds_with_one_key() {
    let (dir, fake) = (TestDataDir::new(), Fake::new(END - 400, &[("a", Some(END))]));
    fake.answer((0..40).map(|_| failed("no internet")));
    let auto = on(&dir);
    run(&auto, &fake, END - 400, END + 30).await;
    assert_eq!(fake.times(), (1..=20).rev().map(|n| n * 15).collect::<Vec<_>>());
    let spends = fake.spends();
    assert!(spends.iter().all(|s| s.2 == spends[0].2));
    assert_eq!(kinds(&auto), [AutoResetKind::Failed]);
    assert!(auto.view().results[0].text.contains("no internet"));
}

#[tokio::test]
async fn a_clear_refusal_moves_to_a_new_key_and_is_reported_once() {
    let (dir, fake) = (TestDataDir::new(), Fake::new(END - 300, &[("a", Some(END))]));
    fake.answer([Ok(ResetOutcome::NothingToReset), failed("timeout"), Ok(ResetOutcome::NothingToReset), Ok(ResetOutcome::Reset)]);
    let auto = on(&dir);
    run(&auto, &fake, END - 300, END + 30).await;
    let keys: Vec<String> = fake.spends().into_iter().map(|s| s.2).collect();
    assert_eq!(keys.len(), 4);
    assert_ne!(keys[0], keys[1]);
    assert_eq!(keys[1], keys[2], "an unclear answer keeps its key");
    assert_ne!(keys[2], keys[3]);
    assert_eq!(kinds(&auto), [AutoResetKind::Used]);

    let (dir, fake) = (TestDataDir::new(), Fake::new(END - 300, &[("a", Some(END))]));
    fake.answer((0..40).map(|_| Ok(ResetOutcome::NothingToReset)));
    let auto = on(&dir);
    run(&auto, &fake, END - 300, END + 30).await;
    assert_eq!(kinds(&auto), [AutoResetKind::Refused]);
}

#[tokio::test]
async fn a_rate_limit_waits_a_minute() {
    let (dir, fake) = (TestDataDir::new(), Fake::new(END - 300, &[("a", Some(END))]));
    fake.answer([Err(ResetFailure { why: "too fast".into(), limited: true, unspent: true }), failed("x"), Ok(ResetOutcome::Reset)]);
    let auto = on(&dir);
    run(&auto, &fake, END - 300, END + 30).await;
    assert_eq!(fake.times(), [300, 240, 225]);
}

#[tokio::test]
async fn a_slow_request_is_followed_right_after_it_ends() {
    let (dir, fake) = (TestDataDir::new(), Fake::new(END - 300, &[("a", Some(END))]));
    fake.0.lock().unwrap().slow = 25;
    fake.answer([failed("timeout"), Ok(ResetOutcome::Reset)]);
    let auto = on(&dir);
    run(&auto, &fake, END - 300, END - 200).await;
    // The clock is read in whole seconds, and never sooner than one.
    assert_eq!(fake.times(), [300, 274]);
}

#[tokio::test]
async fn a_credit_already_used_is_left_alone() {
    let (dir, fake) = (TestDataDir::new(), Fake::new(END - 1000, &[("a", Some(END))]));
    let auto = on(&dir);
    auto.round(&fake).await;
    // Used elsewhere since the last read, so only the recheck can tell.
    fake.0.lock().unwrap().credits.clear();
    run(&auto, &fake, END - 300, END + 30).await;
    assert!(fake.spends().is_empty());
    assert!(auto.view().results.is_empty());
}

#[tokio::test]
async fn a_round_right_after_the_regular_check_does_not_read_again() {
    for (checked_ago, reads) in [(1, 0), (RETRY, 1)] {
        let (dir, fake) = (TestDataDir::new(), Fake::new(END - LEAD, &[("a", Some(END))]));
        let auto = on(&dir);
        let before = fake.0.lock().unwrap().reads;
        auto.polled(CODEX, "", END - LEAD - checked_ago);
        auto.round(&fake).await;
        assert_eq!(fake.0.lock().unwrap().reads - before, reads, "checked {checked_ago} s ago");
        assert_eq!(fake.times(), [LEAD], "it is used either way");
    }
}

#[tokio::test]
async fn a_failed_recheck_does_not_stop_the_try() {
    let (dir, fake) = (TestDataDir::new(), Fake::new(END - 1000, &[("a", Some(END))]));
    let auto = on(&dir);
    auto.round(&fake).await;
    fake.0.lock().unwrap().read_fails = true;
    auto.round(fake.at(END - 300)).await;
    assert_eq!(fake.times(), [300]);
}

#[tokio::test]
async fn an_unclear_try_that_went_through_counts_as_used() {
    let (dir, fake) = (TestDataDir::new(), Fake::new(END - 300, &[("a", Some(END))]));
    fake.answer([failed("timeout"), Ok(ResetOutcome::AlreadyRedeemed)]);
    let auto = on(&dir);
    auto.round(&fake).await;
    // The provider took it, so it is no longer listed.
    fake.0.lock().unwrap().credits.clear();
    fake.read();
    run(&auto, &fake, END - 285, END + 30).await;
    assert_eq!(kinds(&auto), [AutoResetKind::Used]);
    assert_eq!(fake.spends().len(), 2);
}

#[tokio::test]
async fn another_computers_use_is_not_reported_here() {
    let (dir, fake) = (TestDataDir::new(), Fake::new(END - 300, &[("a", Some(END))]));
    fake.answer([Ok(ResetOutcome::AlreadyRedeemed)]);
    let auto = on(&dir);
    run(&auto, &fake, END - 300, END + 30).await;
    assert_eq!(fake.spends().len(), 1);
    assert!(auto.view().results.is_empty());
}

#[tokio::test]
async fn only_one_of_a_stack_is_used_even_after_a_restart() {
    // Codex lists each credit; Claude keeps listing one grant with fewer left.
    let (dir, fake) = (TestDataDir::new(), Fake::new(END - 300, &[("a", Some(END)), ("b", Some(END)), ("later", Some(END + 9000))]));
    let auto = on(&dir);
    auto.round(&fake).await;
    let auto = on(&dir);
    run(&auto, &fake, END - 280, END + 30).await;
    assert_eq!(fake.spends().len(), 1);
    assert_eq!(kinds(&auto), [AutoResetKind::Used]);
    // One that expires much later still gets its turn.
    run(&auto, &fake, END + 8700, END + 9100).await;
    assert_eq!(fake.spends().len(), 2);
    assert_eq!(fake.spends()[1].1, "later");
}

#[tokio::test]
async fn a_restart_keeps_the_key_and_does_not_repeat_a_message() {
    let (dir, fake) = (TestDataDir::new(), Fake::new(END - 300, &[("a", Some(END))]));
    fake.answer([failed("timeout"), Ok(ResetOutcome::Reset)]);
    on(&dir).round(&fake).await;
    let auto = on(&dir);
    auto.round(fake.at(END - 270)).await;
    let spends = fake.spends();
    assert_eq!(spends.len(), 2);
    assert_eq!(spends[0].2, spends[1].2);
    let id = auto.view().results[0].id.clone();
    auto.seen(false, &[id]).unwrap();
    let auto = on(&dir);
    run(&auto, &fake, END - 200, END + 30).await;
    assert!(auto.view().results.is_empty());
    assert_eq!(fake.spends().len(), 2);
}

#[tokio::test]
async fn a_deadline_that_passed_while_deck_was_closed_is_reported_as_missed() {
    let (dir, fake) = (TestDataDir::new(), Fake::new(END - 1000, &[("a", Some(END))]));
    on(&dir).round(&fake).await;
    let auto = on(&dir);
    assert!(auto.round(fake.at(END + 500)).await);
    assert!(fake.spends().is_empty());
    assert_eq!(kinds(&auto), [AutoResetKind::Missed]);
}

#[tokio::test]
async fn off_means_nothing_is_used_or_reported() {
    let (dir, fake) = (TestDataDir::new(), Fake::new(END - 1000, &[("a", Some(END))]));
    let auto = on(&dir);
    auto.round(&fake).await;
    assert!(auto.view().notice);
    auto.set(false, fake.now()).unwrap();
    assert!(!auto.view().notice);
    run(&auto, &fake, END - 900, END + 30).await;
    assert!(fake.spends().is_empty() && auto.view().results.is_empty());
    assert!(!on(&dir).view().enabled, "the choice is kept");
}

#[tokio::test]
async fn an_unreadable_record_spends_nothing_until_chosen_again() {
    let (dir, fake) = (TestDataDir::new(), Fake::new(END - 200, &[("a", Some(END))]));
    std::fs::write(dir.path().join("auto-resets.json"), "{").unwrap();
    let auto = on(&dir);
    auto.round(&fake).await;
    assert!(!auto.view().enabled && fake.spends().is_empty());
    auto.set(true, fake.now()).unwrap();
    auto.round(&fake).await;
    assert_eq!(fake.spends().len(), 1);
}

#[tokio::test]
async fn a_try_that_cannot_be_saved_is_not_made() {
    let (dir, fake) = (TestDataDir::new(), Fake::new(END - 200, &[("a", Some(END))]));
    let auto = AutoResets::open(&dir.path().join("missing"), true);
    auto.round(&fake).await;
    assert!(fake.spends().is_empty());
}

#[tokio::test]
async fn a_credit_without_an_expiry_is_never_used() {
    let (dir, fake) = (TestDataDir::new(), Fake::new(END, &[("a", None)]));
    let auto = on(&dir);
    run(&auto, &fake, END, END + 600).await;
    assert!(fake.spends().is_empty() && !auto.view().notice);
}

#[tokio::test]
async fn another_account_does_not_lose_a_credit_of_the_same_name() {
    let (dir, fake) = (TestDataDir::new(), Fake::new(END - 1000, &[]));
    let auto = on(&dir);
    sign_in(&fake, "first", &[("a", END)]);
    auto.round(&fake).await;
    fake.0.lock().unwrap().account = "second".into();
    run(&auto, &fake, END - 300, END + 30).await;
    // Only the signed-in account's own credit was used, and only once.
    assert_eq!(fake.spends().len(), 1);
    assert_eq!(fake.spends()[0].2, key_of(&id_of(CODEX, "second", "a", END), 0));
}

#[tokio::test]
async fn an_unreadable_login_waits_instead_of_guessing_whose_credit_it_is() {
    let (dir, fake) = (TestDataDir::new(), Fake::new(END - 1000, &[("a", Some(END))]));
    let auto = on(&dir);
    auto.round(&fake).await;
    fake.0.lock().unwrap().signed_out = true;
    run(&auto, &fake, END - 300, END - 200).await;
    assert!(fake.spends().is_empty());
    fake.0.lock().unwrap().signed_out = false;
    auto.round(&fake).await;
    assert_eq!(fake.spends().len(), 1);
    assert_eq!(kinds(&auto), [AutoResetKind::Used]);
}

/// The credits in `account`, as after signing in to it.
fn sign_in(fake: &Fake, account: &str, credits: &[(&str, u64)]) {
    {
        let mut inner = fake.0.lock().unwrap();
        inner.account = account.into();
        inner.credits = credits.iter().map(|(id, at)| (id.to_string(), Some(*at))).collect();
    }
    fake.read();
}

#[tokio::test]
async fn a_credit_the_person_used_after_deck_was_turned_away_is_not_called_unused() {
    let turned_away: [Result<ResetOutcome, ResetFailure>; 2] =
        [Ok(ResetOutcome::NothingToReset), Err(ResetFailure { why: "too fast".into(), limited: true, unspent: true })];
    for answer in turned_away {
        let (dir, fake) = (TestDataDir::new(), Fake::new(END - 300, &[("a", Some(END))]));
        fake.answer([answer]);
        let auto = on(&dir);
        auto.round(&fake).await;
        assert_eq!(fake.spends().len(), 1);
        // The person uses it, and the plan read after that no longer lists it.
        sign_in(&fake, "", &[]);
        run(&auto, &fake, END - 285, END + 30).await;
        assert_eq!(fake.spends().len(), 1);
        assert!(auto.view().results.is_empty(), "{:?}", auto.view().results);
    }
}

#[tokio::test]
async fn a_refused_credit_dropped_from_the_list_at_its_deadline_is_still_reported() {
    let (dir, fake) = (TestDataDir::new(), Fake::new(END - 300, &[("a", Some(END))]));
    fake.answer((0..40).map(|_| Ok(ResetOutcome::NothingToReset)));
    let auto = on(&dir);
    run(&auto, &fake, END - 300, END - 1).await;
    sign_in(&fake, "", &[]);
    auto.round(fake.at(END)).await;
    assert_eq!(kinds(&auto), [AutoResetKind::Refused]);
}

#[tokio::test]
async fn using_one_accounts_credit_does_not_skip_anothers() {
    let (dir, fake) = (TestDataDir::new(), Fake::new(END - 300, &[("a", Some(END))]));
    let auto = on(&dir);
    sign_in(&fake, "first", &[("a", END)]);
    auto.round(&fake).await;
    assert_eq!(auto.view().done.len(), 1);
    // The other account's grant has the same name, as Claude's do.
    sign_in(&fake, "second", &[("a", END + 60)]);
    auto.round(fake.at(END - 250)).await;
    assert!(auto.view().done.is_empty(), "its countdown still shows");
    run(&auto, &fake, END - 240, END + 90).await;
    let keys: Vec<String> = fake.spends().into_iter().map(|s| s.2).collect();
    assert_eq!(keys, [key_of(&id_of(CODEX, "first", "a", END), 0), key_of(&id_of(CODEX, "second", "a", END + 60), 0)]);
    assert_eq!(kinds(&auto), [AutoResetKind::Used, AutoResetKind::Used]);
}

#[tokio::test]
async fn a_credit_waits_while_another_account_is_signed_in() {
    let (dir, fake) = (TestDataDir::new(), Fake::new(END - 300, &[]));
    let auto = on(&dir);
    // Seen in its last minutes, but the first try is refused.
    sign_in(&fake, "first", &[("a", END)]);
    fake.answer([Ok(ResetOutcome::NothingToReset)]);
    auto.round(&fake).await;
    sign_in(&fake, "second", &[("b", END - 30)]);
    run(&auto, &fake, END - 280, END - 200).await;
    assert_eq!(fake.spends().last().unwrap().1, "b");
    sign_in(&fake, "first", &[("a", END)]);
    run(&auto, &fake, END - 190, END + 30).await;
    assert_eq!(fake.spends().iter().map(|s| s.1.as_str()).collect::<Vec<_>>(), ["a", "b", "a"]);
}

#[tokio::test]
async fn turning_it_on_does_not_report_what_passed_while_it_was_off() {
    let (dir, fake) = (TestDataDir::new(), Fake::new(END - 1000, &[("a", Some(END))]));
    let auto = on(&dir);
    auto.set(false, fake.now()).unwrap();
    run(&auto, &fake, END - 1000, END - 1).await;
    // Turned on after the deadline, before the next look at the clock.
    auto.set(true, fake.at(END + 5).now()).unwrap();
    auto.round(&fake).await;
    assert!(auto.view().results.is_empty() && fake.spends().is_empty(), "{:?}", auto.view().results);

    // Turned on a moment before the deadline, with no time left for a try.
    let (dir, fake) = (TestDataDir::new(), Fake::new(END - 1000, &[("a", Some(END))]));
    let auto = on(&dir);
    auto.set(false, fake.now()).unwrap();
    auto.round(&fake).await;
    auto.set(true, fake.at(END - 1).now()).unwrap();
    auto.round(fake.at(END)).await;
    assert!(auto.view().results.is_empty(), "{:?}", auto.view().results);
}

#[tokio::test]
async fn a_credit_that_was_going_to_be_skipped_is_not_reported_as_missed() {
    // Deck closes or sleeps after using the first of two.
    let (dir, fake) = (TestDataDir::new(), Fake::new(END - 300, &[("a", Some(END)), ("b", Some(END + 100)), ("later", Some(END + 9000))]));
    let auto = on(&dir);
    auto.round(&fake).await;
    assert_eq!(fake.spends().len(), 1);
    assert_eq!(auto.view().done.len(), 2, "the second is finished right away");
    let auto = on(&dir);
    auto.round(fake.at(END + 500)).await;
    assert_eq!(kinds(&auto), [AutoResetKind::Used]);
    // One too far from it to be skipped is still missed.
    auto.round(fake.at(END + 9500)).await;
    assert_eq!(kinds(&auto), [AutoResetKind::Used, AutoResetKind::Missed]);

    // The second one is only listed after the first was used.
    let (dir, fake) = (TestDataDir::new(), Fake::new(END - 300, &[("a", Some(END))]));
    let auto = on(&dir);
    auto.round(&fake).await;
    sign_in(&fake, "", &[("b", END + 100)]);
    auto.round(fake.at(END - 290)).await;
    assert_eq!(auto.view().done.len(), 2);
    auto.round(fake.at(END + 500)).await;
    assert_eq!(kinds(&auto), [AutoResetKind::Used]);
}

/// What the first version saved for Codex: no account, and no time of the try.
fn saved_by_the_first_version(dir: &TestDataDir, credits: &[(&str, u64, &str, bool)]) {
    let credits: serde_json::Map<String, serde_json::Value> = credits.iter().map(|(credit, at, stage, unsure)| (
        id_of(CODEX, "", credit, *at),
        serde_json::json!({ "tool": CODEX, "credit": credit, "expires_at": at, "stage": stage, "watched": true, "round": 0, "unsure": unsure, "last": "nothing" }),
    )).collect();
    let record = serde_json::json!({ "enabled": null, "noticed": true, "credits": credits, "results": [] });
    std::fs::write(dir.path().join("auto-resets.json"), record.to_string()).unwrap();
}

#[tokio::test]
async fn a_reset_an_older_version_used_still_counts_after_an_update() {
    // Used, or tried with no answer before it closed.
    for (stage, unsure) in [("used", false), ("waiting", true)] {
        let dir = TestDataDir::new();
        saved_by_the_first_version(&dir, &[("a", END, stage, unsure), ("b", END + 60, "waiting", false), ("later", END + 9000, "waiting", false)]);
        let fake = Fake::new(END - 200, &[]);
        sign_in(&fake, "first", &[("b", END + 60), ("later", END + 9000)]);
        let auto = on(&dir);
        run(&auto, &fake, END - 200, END + 90).await;
        assert!(fake.spends().iter().all(|s| s.1 == "a"), "b is skipped, as a was just used: {:?}", fake.spends());
        // One it knew of keeps its turn, once.
        run(&auto, &fake, END + 8600, END + 9100).await;
        assert_eq!(fake.spends().iter().filter(|s| s.1 == "later").count(), 1);
    }
}

#[tokio::test]
async fn a_reset_an_older_version_used_does_not_skip_another_accounts() {
    let dir = TestDataDir::new();
    saved_by_the_first_version(&dir, &[("a", END, "used", false)]);
    let fake = Fake::new(END - 200, &[]);
    sign_in(&fake, "second", &[("x", END + 60)]);
    run(&on(&dir), &fake, END - 200, END + 90).await;
    assert_eq!(fake.spends().iter().map(|s| s.1.as_str()).collect::<Vec<_>>(), ["x"]);
}

#[tokio::test]
async fn a_login_that_stops_saying_whose_it_is_does_not_use_a_second_reset() {
    let (dir, fake) = (TestDataDir::new(), Fake::new(END - 300, &[]));
    let auto = on(&dir);
    sign_in(&fake, "first", &[("a", END), ("b", END + 60)]);
    auto.round(&fake).await;
    sign_in(&fake, "", &[("b", END + 60)]);
    run(&auto, &fake, END - 280, END + 90).await;
    assert_eq!(fake.spends().len(), 1);
}

#[tokio::test]
async fn a_login_that_changes_during_the_read_uses_one_reset_of_its_own() {
    let (dir, fake) = (TestDataDir::new(), Fake::new(END - 1000, &[]));
    let auto = on(&dir);
    sign_in(&fake, "first", &[("a", END)]);
    auto.round(&fake).await;
    // The second account's grants, the first of the same name.
    fake.0.lock().unwrap().switches_to = Some(("second".into(), vec![("a".into(), Some(END)), ("b".into(), Some(END + 60))]));
    auto.round(fake.at(END - 300)).await;
    assert!(fake.spends().is_empty(), "nothing is sent for an account that has left");
    run(&auto, &fake, END - 290, END + 90).await;
    let keys: Vec<String> = fake.spends().into_iter().map(|s| s.2).collect();
    assert_eq!(keys, [key_of(&id_of(CODEX, "second", "a", END), 0)]);
}

#[tokio::test]
async fn one_accounts_deadline_is_never_taken_for_anothers() {
    let day = 24 * 60 * 60;
    let (dir, fake) = (TestDataDir::new(), Fake::new(END - 1000, &[]));
    let auto = on(&dir);
    sign_in(&fake, "first", &[("a", END)]);
    auto.round(&fake).await;
    // The other account's grant of that name ends a day later, and can't be
    // read until the first one's deadline has passed.
    {
        let mut inner = fake.0.lock().unwrap();
        inner.account = "second".into();
        inner.credits = vec![("a".into(), Some(END + day))];
        inner.read_fails = true;
    }
    run(&auto, &fake, END - 900, END + 90).await;
    assert!(fake.spends().is_empty());
    fake.0.lock().unwrap().read_fails = false;
    fake.read();
    run(&auto, &fake, END + day - 400, END + day + 30).await;
    assert_eq!(fake.spends().iter().map(|s| s.0).collect::<Vec<_>>(), [END + day - 300]);
}

#[tokio::test]
async fn a_deadline_that_moved_is_not_used_at_the_old_one() {
    let (dir, fake) = (TestDataDir::new(), Fake::new(END - 200, &[("a", Some(END))]));
    fake.answer([Ok(ResetOutcome::NothingToReset)]);
    let auto = on(&dir);
    auto.round(&fake).await;
    sign_in(&fake, "", &[("a", END + 9000)]);
    run(&auto, &fake, END - 180, END + 30).await;
    assert_eq!(fake.spends().len(), 1);
    assert!(auto.view().results.is_empty(), "{:?}", auto.view().results);
}

#[tokio::test]
async fn coming_back_to_an_account_in_time_still_uses_its_reset() {
    let (dir, fake) = (TestDataDir::new(), Fake::new(END - 5000, &[]));
    let auto = on(&dir);
    sign_in(&fake, "first", &[("a", END)]);
    auto.round(&fake).await;
    sign_in(&fake, "second", &[("b", END + 9000)]);
    run(&auto, &fake, END - 4900, END - 1000).await;
    // Nothing has read the first account's plan again.
    {
        let mut inner = fake.0.lock().unwrap();
        inner.account = "first".into();
        inner.credits = vec![("a".into(), Some(END))];
        inner.known.remove("first");
    }
    run(&auto, &fake, END - 900, END + 30).await;
    assert_eq!(fake.times(), [300]);
    assert_eq!(kinds(&auto), [AutoResetKind::Used]);
}

#[tokio::test]
async fn a_new_login_is_read_without_waiting_for_the_next_poll() {
    let (dir, fake) = (TestDataDir::new(), Fake::new(END - 900, &[]));
    let auto = on(&dir);
    auto.round(&fake).await;
    {
        let mut inner = fake.0.lock().unwrap();
        inner.account = "second".into();
        inner.credits = vec![("a".into(), Some(END))];
    }
    run(&auto, &fake, END - 890, END + 30).await;
    assert_eq!(fake.times(), [300]);

    // One that can't be read is left to the poll after a few tries.
    let reads = {
        let mut inner = fake.0.lock().unwrap();
        inner.account = "third".into();
        inner.read_fails = true;
        inner.reads
    };
    run(&auto, &fake, END + 100, END + 1000).await;
    assert_eq!(fake.0.lock().unwrap().reads - reads, READS);
}

#[tokio::test]
async fn a_reset_that_ran_out_on_another_account_is_said_so() {
    for refused in [false, true] {
        let (dir, fake) = (TestDataDir::new(), Fake::new(END - 5000, &[]));
        let auto = on(&dir);
        sign_in(&fake, "first", &[("a", END)]);
        auto.round(&fake).await;
        if refused {
            fake.answer([Ok(ResetOutcome::NothingToReset)]);
            auto.round(fake.at(END - 300)).await;
        }
        sign_in(&fake, "second", &[]);
        // Without a try, it leaves well before the last five minutes.
        auto.round(fake.at(if refused { END - 290 } else { END - 4000 })).await;
        auto.round(fake.at(END - 285)).await;
        assert_eq!(auto.wait(fake.now()).as_secs(), TICK, "nothing here is due for this account");
        run(&auto, &fake, END - 280, END + 30).await;
        let results = auto.view().results;
        assert_eq!(results.iter().map(|r| (r.kind, r.text.as_str())).collect::<Vec<_>>(),
            [(AutoResetKind::Missed, "A Codex reset on another account reached its deadline before Deck could use it.")]);
    }
}

#[tokio::test]
async fn a_reset_used_by_hand_in_the_last_seconds_is_not_called_unused() {
    let refused = || {
        let (dir, fake) = (TestDataDir::new(), Fake::new(END - 300, &[("a", Some(END))]));
        fake.answer((0..40).map(|_| Ok(ResetOutcome::NothingToReset)));
        (dir, fake)
    };
    // Which one the provider picked may not be known.
    for credit in [Some("a"), None] {
        let (dir, fake) = refused();
        let auto = on(&dir);
        run(&auto, &fake, END - 300, END - 10).await;
        auto.used_by_hand(CODEX, "", credit, END - 2);
        auto.round(fake.at(END + 1)).await;
        assert!(auto.view().results.is_empty(), "{:?}", auto.view().results);
    }
    // The answer came just after the deadline, when it had been reported.
    let (dir, fake) = refused();
    let auto = on(&dir);
    run(&auto, &fake, END - 300, END).await;
    assert_eq!(kinds(&auto), [AutoResetKind::Refused]);
    assert!(!auto.used_by_hand(CODEX, "", Some("other"), END + 1));
    assert!(auto.used_by_hand(CODEX, "", Some("a"), END + 1));
    assert!(auto.view().results.is_empty());
}

#[tokio::test]
async fn after_a_restart_another_accounts_used_reset_hides_nothing() {
    let (dir, fake) = (TestDataDir::new(), Fake::new(END - 300, &[]));
    let auto = on(&dir);
    sign_in(&fake, "first", &[("a", END)]);
    auto.round(&fake).await;
    assert_eq!(auto.view().done.len(), 1);
    // The other account's grant has the same name.
    sign_in(&fake, "second", &[("a", END + 9000)]);
    let auto = on(&dir);
    assert!(auto.view().done.is_empty(), "nobody is known to be signed in yet");
    assert!(!auto.look_up_accounts(&fake).await);
    assert!(auto.view().done.is_empty());
    // Back on the first, it shows as done before any round.
    sign_in(&fake, "first", &[]);
    let auto = on(&dir);
    assert!(auto.look_up_accounts(&fake).await);
    assert_eq!(auto.view().done.len(), 1);
}

#[tokio::test]
async fn another_computers_use_finishes_the_rest_of_the_stack() {
    let stack = [("a", Some(END)), ("b", Some(END + 60)), ("later", Some(END + 9000))];
    // It is learned from the answer to this computer's try, or, when the credit
    // has already left the list, by asking about it with the shared key.
    for listed in [true, false] {
        let (dir, fake) = (TestDataDir::new(), Fake::new(END - 1000, &stack));
        let auto = on(&dir);
        auto.round(&fake).await;
        fake.0.lock().unwrap().elsewhere = Some(key_of(&id_of(CODEX, "", "a", END), 0));
        if !listed {
            fake.0.lock().unwrap().credits.remove(0);
        }
        run(&auto, &fake, END - 300, END + 90).await;
        assert_eq!(fake.spends().iter().map(|s| s.1.as_str()).collect::<Vec<_>>(), ["a"]);
        assert!(auto.view().results.is_empty(), "{:?}", auto.view().results);
        // One that expires much later still gets its turn.
        run(&auto, &fake, END + 8600, END + 9100).await;
        assert_eq!(fake.spends().last().unwrap().1, "later");
    }
}

#[tokio::test]
async fn one_that_left_the_list_does_not_skip_the_rest() {
    let used = |fake: &Fake| fake.spends().iter().map(|s| (s.1.clone(), END - s.0)).collect::<Vec<_>>();
    // Not used by Deck anywhere: asked about once, and the next goes ahead.
    let (dir, fake) = (TestDataDir::new(), Fake::new(END - 1000, &[("a", Some(END)), ("b", Some(END + 60))]));
    let auto = on(&dir);
    auto.round(&fake).await;
    fake.0.lock().unwrap().credits.remove(0);
    run(&auto, &fake, END - 300, END + 90).await;
    assert_eq!(used(&fake), [("a".to_string(), 240), ("b".to_string(), 239)]);
    assert_eq!(kinds(&auto), [AutoResetKind::Used]);

    // Still there but with nothing to reset: the next isn't kept waiting.
    let (dir, fake) = (TestDataDir::new(), Fake::new(END - 1000, &[("a", Some(END)), ("b", Some(END + 60))]));
    fake.answer([Ok(ResetOutcome::NothingToReset)]);
    let auto = on(&dir);
    auto.round(&fake).await;
    fake.0.lock().unwrap().credits.remove(0);
    run(&auto, &fake, END - 300, END + 90).await;
    assert_eq!(used(&fake), [("a".to_string(), 240), ("b".to_string(), 225)]);

    // Gone long before, while this computer slept: not worth asking.
    let day = 24 * 60 * 60;
    let (dir, fake) = (TestDataDir::new(), Fake::new(END - day, &[("a", Some(END)), ("b", Some(END + 60))]));
    let auto = on(&dir);
    auto.round(&fake).await;
    fake.0.lock().unwrap().credits.remove(0);
    run(&auto, &fake, END - 300, END + 90).await;
    assert_eq!(used(&fake), [("b".to_string(), 240)]);

    // A list that was briefly empty.
    let (dir, fake) = (TestDataDir::new(), Fake::new(END - 1000, &[("a", Some(END)), ("b", Some(END + 60))]));
    let auto = on(&dir);
    auto.round(&fake).await;
    sign_in(&fake, "", &[]);
    auto.round(fake.at(END - 200)).await;
    assert!(fake.spends().is_empty());
    sign_in(&fake, "", &[("a", END), ("b", END + 60)]);
    run(&auto, &fake, END - 180, END + 90).await;
    assert_eq!(used(&fake), [("a".to_string(), 180)]);
}

#[tokio::test]
async fn an_answer_that_nothing_is_there_is_not_a_use() {
    let (dir, fake) = (TestDataDir::new(), Fake::new(END - 300, &[("a", Some(END)), ("b", Some(END + 60))]));
    fake.answer([Ok(ResetOutcome::NoCredit)]);
    let auto = on(&dir);
    run(&auto, &fake, END - 300, END + 90).await;
    assert_eq!(fake.spends().iter().map(|s| s.1.as_str()).collect::<Vec<_>>(), ["a", "b"]);
}

#[tokio::test]
async fn an_unclear_try_counts_as_a_use_even_after_a_crash() {
    for back in [END - 100, END + 5, END + 500] {
        let (dir, fake) = (TestDataDir::new(), Fake::new(END - 120, &[("a", Some(END)), ("b", Some(END + 200)), ("c", Some(END - 60))]));
        // What is saved before a try is all that a crash leaves.
        fake.answer([failed("crashed")]);
        on(&dir).round(&fake).await;
        assert_eq!(fake.spends()[0].1, "c");
        // It had gone through.
        sign_in(&fake, "", &[("a", END), ("b", END + 200)]);
        fake.0.lock().unwrap().elsewhere = Some(fake.spends()[0].2.clone());
        let auto = on(&dir);
        run(&auto, &fake, back, END + 510).await;
        assert!(fake.spends().iter().all(|s| s.1 == "c"), "{:?}", fake.spends());
        assert_eq!(kinds(&auto), [if back < END { AutoResetKind::Used } else { AutoResetKind::Failed }]);
    }
}

#[tokio::test]
async fn an_unclear_try_is_not_repeated_once_the_deadline_moved() {
    let day = 24 * 60 * 60;
    let (dir, fake) = (TestDataDir::new(), Fake::new(END - 300, &[("a", Some(END))]));
    fake.answer([failed("timeout")]);
    let auto = on(&dir);
    auto.round(&fake).await;
    sign_in(&fake, "", &[("a", END + day)]);
    run(&auto, &fake, END - 290, END + 90).await;
    assert_eq!(fake.spends().len(), 1);
    run(&auto, &fake, END + day - 400, END + day + 30).await;
    assert_eq!(fake.spends().iter().map(|s| s.0).collect::<Vec<_>>(), [END - 300, END + day - 300]);
}

#[tokio::test]
async fn a_reset_used_by_hand_counts_as_a_use() {
    // Claude keeps listing one grant with fewer left; Codex lists the others.
    for left in ["a", "b"] {
        let (dir, fake) = (TestDataDir::new(), Fake::new(END - 1000, &[("a", Some(END)), (left, Some(END))]));
        let auto = on(&dir);
        auto.round(&fake).await;
        auto.used_by_hand(CODEX, "", Some("a"), END - 310);
        sign_in(&fake, "", &[(left, END)]);
        // Closing Deck doesn't forget it.
        let auto = on(&dir);
        run(&auto, &fake, END - 305, END + 30).await;
        assert!(fake.spends().is_empty(), "{:?}", fake.spends());
        assert!(auto.view().results.is_empty(), "{:?}", auto.view().results);
    }
    // One used well before, or on another account, changes nothing.
    for (account, at) in [("", END - 1000), ("other", END - 310)] {
        let (dir, fake) = (TestDataDir::new(), Fake::new(END - 1000, &[("a", Some(END))]));
        let auto = on(&dir);
        auto.round(&fake).await;
        auto.used_by_hand(CODEX, account, Some("a"), at);
        run(&auto, &fake, END - 305, END + 30).await;
        assert_eq!(fake.spends().len(), 1);
    }
}

#[tokio::test]
async fn a_login_that_changes_at_the_try_does_not_hold_up_the_new_account() {
    let (dir, fake) = (TestDataDir::new(), Fake::new(END - 1000, &[]));
    let auto = on(&dir);
    sign_in(&fake, "first", &[("a", END)]);
    auto.round(&fake).await;
    fake.0.lock().unwrap().switches_at_try = Some(("second".into(), vec![("b".into(), Some(END))]));
    run(&auto, &fake, END - 20, END + 30).await;
    let keys: Vec<String> = fake.spends().into_iter().map(|s| s.2).collect();
    assert_eq!(keys, [key_of(&id_of(CODEX, "second", "b", END), 0)]);

    // Nor does a minute's wait that the provider asked of the first account.
    let (dir, fake) = (TestDataDir::new(), Fake::new(END - 50, &[]));
    let auto = on(&dir);
    sign_in(&fake, "first", &[("a", END)]);
    fake.answer([Err(ResetFailure { why: "too fast".into(), limited: true, unspent: true })]);
    auto.round(&fake).await;
    sign_in(&fake, "second", &[("b", END)]);
    run(&auto, &fake, END - 40, END + 30).await;
    assert_eq!(fake.spends().iter().map(|s| (s.1.as_str(), END - s.0)).collect::<Vec<_>>(), [("a", 50), ("b", 40)]);
}

#[tokio::test]
async fn signing_in_later_is_noticed_and_signing_out_hides_what_was_done() {
    let (dir, fake) = (TestDataDir::new(), Fake::new(END - 900, &[]));
    fake.0.lock().unwrap().signed_out = true;
    let auto = on(&dir);
    auto.look_up_accounts(&fake).await;
    auto.round(&fake).await;
    {
        let mut inner = fake.0.lock().unwrap();
        (inner.signed_out, inner.account) = (false, "first".into());
        inner.credits = vec![("a".into(), Some(END))];
    }
    // Nothing else reads the plan.
    run(&auto, &fake, END - 890, END - 200).await;
    assert_eq!(fake.times(), [300]);
    assert_eq!(auto.view().done.len(), 1);
    fake.0.lock().unwrap().signed_out = true;
    assert!(auto.round(&fake).await);
    assert!(auto.view().done.is_empty());
}

#[tokio::test]
async fn turning_it_off_after_a_refusal_ends_its_notices() {
    let turned_away = |limited| Err(ResetFailure { why: "not sent".into(), limited, unspent: true });
    for (answer, left) in [(Ok(ResetOutcome::NothingToReset), vec![]), (turned_away(true), vec![]), (turned_away(false), vec![]), (failed("timeout"), vec![AutoResetKind::Failed])] {
        let (dir, fake) = (TestDataDir::new(), Fake::new(END - 300, &[("a", Some(END))]));
        fake.answer([answer]);
        let auto = on(&dir);
        auto.round(&fake).await;
        auto.set(false, fake.now()).unwrap();
        run(&auto, &fake, END - 290, END + 30).await;
        // Only one that may have been spent is still worth saying.
        assert_eq!(kinds(&auto), left);
    }
}

#[tokio::test]
async fn turning_it_on_waits_for_a_new_list() {
    let (dir, fake) = (TestDataDir::new(), Fake::new(END - 1000, &[("a", Some(END))]));
    let auto = on(&dir);
    auto.round(&fake).await;
    auto.set(false, fake.now()).unwrap();
    fake.0.lock().unwrap().read_fails = true;
    auto.set(true, fake.at(END - 280).now()).unwrap();
    run(&auto, &fake, END - 280, END - 100).await;
    assert!(fake.spends().is_empty());
    fake.0.lock().unwrap().read_fails = false;
    run(&auto, &fake, END - 90, END + 30).await;
    assert_eq!(kinds(&auto), [AutoResetKind::Used]);

    // One that never comes is said.
    let (dir, fake) = (TestDataDir::new(), Fake::new(END - 1000, &[("a", Some(END))]));
    let auto = on(&dir);
    auto.set(false, fake.now()).unwrap();
    auto.round(&fake).await;
    fake.0.lock().unwrap().read_fails = true;
    auto.set(true, fake.at(END - 280).now()).unwrap();
    run(&auto, &fake, END - 280, END + 30).await;
    assert!(fake.spends().is_empty());
    assert_eq!(auto.view().results[0].text, "Deck couldn't confirm a Codex reset before it expired: the list of resets couldn't be read.");
}

#[tokio::test]
async fn turning_it_on_reads_the_list_again_before_a_try() {
    let (dir, fake) = (TestDataDir::new(), Fake::new(END - 300, &[("a", Some(END))]));
    fake.answer([Ok(ResetOutcome::NothingToReset)]);
    let auto = on(&dir);
    auto.round(&fake).await;
    auto.set(false, fake.now()).unwrap();
    // Used elsewhere, which only a new read can tell.
    fake.0.lock().unwrap().credits.clear();
    auto.set(true, fake.at(END - 280).now()).unwrap();
    auto.round(&fake).await;
    assert_eq!(fake.spends().len(), 1);
}

#[test]
fn keys_are_uuids_both_providers_accept() {
    let key = key_of(&id_of(CODEX, "", "a", END), 0);
    assert_eq!(key.len(), 36);
    assert_eq!(key.as_bytes()[14], b'4');
    assert_eq!(key, key_of(&id_of(CODEX, "", "a", END), 0), "the same on every computer");
}
