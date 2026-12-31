//! Held-out conversational acceptance pack for Alfred handoffs.
//!
//! These are whole conversations as a person would hold them, checked turn by
//! turn against what was actually saved (draft, task, attempt, worker, project
//! and mode). They are separate from the frozen parity cases and use only the
//! synthetic fixture: a temp folder, a scripted model and scripted workers.

use super::*;
use crate::assistant_tasks::{AssistantTask, TaskMode};
use crate::personal_handoff::{HandoffSlot, PendingHandoff};

/// One recorded conversation. Every human turn stores Alfred's committed reply
/// and the saved state, so a failure prints the transcript as evidence.
pub(super) struct Convo {
    pub(super) f: Fixture,
    pub(super) fake: Arc<Fake>,
    log: Vec<String>,
    turn: usize,
    problems: Vec<String>,
    /// Everything Alfred posted in the latest turn, oldest first.
    pub(super) last_said: Vec<String>,
}

impl Convo {
    pub(super) fn new() -> (Convo, crate::personal_workspace::ProjectRef) {
        let f = Fixture::new();
        let project = phone_agents(&f);
        // Opussy and Methos are scripted workers, so a confirmed job really
        // runs: the launcher opens the thread, records the attempt and its
        // recipients, and the result comes back. Negron stays on Gemini,
        // which cannot work in a separate copy.
        let mut session = f.host.store().session().unwrap().unwrap();
        session["profiles"][0]["backend"] = serde_json::json!({"kind":"scripted","lines":["Opussy finished the job."]});
        session["profiles"][1]["backend"] = serde_json::json!({"kind":"scripted","lines":["Methos finished the job."]});
        f.host.store().save_session(&session).unwrap();
        for args in [&["init", "-q"][..], &["-c", "user.name=QA", "-c", "user.email=qa@example.invalid", "commit", "-q", "--allow-empty", "-m", "start"][..]] {
            assert!(std::process::Command::new("git").args(args).current_dir(&project.cwd).status().unwrap().success());
        }
        (Convo { f, fake: Fake::new(true), log: vec![], turn: 0, problems: vec![], last_said: vec![] }, project)
    }

    /// What the model would say on its next call. The host must stay correct
    /// whatever this is.
    pub(super) fn model(&self, value: serde_json::Value) {
        alfred_says(&self.fake, value);
    }

    pub(super) async fn human(&mut self, text: &str) -> String {
        self.turn += 1;
        let id = format!("turn-{}", self.turn);
        let before_messages = self.f.get().counters.message;
        let before_calls = self.fake.reason_calls.load(Ordering::SeqCst);
        self.f.host.personal_send(&self.f.id, &id, text).unwrap();
        self.f.drain(&self.fake.tools()).await;
        // Unused scripted model replies must not leak into a later turn.
        self.fake.replies.lock().unwrap().clear();
        let reply = last_reply(&self.f);
        let said = self.said_since(before_messages);
        let calls = self.fake.reason_calls.load(Ordering::SeqCst) - before_calls;
        self.log.push(format!("[{}] HUMAN: {text}\n    ALFRED: {}\n    MODEL CALLS: {calls}\n    SAVED: {}", self.turn, said.join("\n    ALFRED: "), self.state()));
        self.last_said = said;
        reply
    }

    /// Alfred's lines posted after message counter `from`, tagged by kind.
    fn said_since(&self, from: u64) -> Vec<String> {
        let a = self.f.get();
        let skip = a.messages.len().saturating_sub((a.counters.message - from) as usize);
        a.messages.iter().skip(skip).filter(|m| m.role != "human").map(|m| if m.kind == "chat" { m.text.clone() } else { format!("({}) {}", m.kind, m.text) }).collect()
    }

    /// Model's ordinary reply, then what the tool-free interpreter would return.
    pub(super) fn model_then_interpreter(&self, reply: &str, interpretation: serde_json::Value) {
        self.model(serde_json::json!({"reply": reply}));
        self.model(interpretation);
    }

    /// Wait for the launcher to settle every started job, then let the owner
    /// bring results back into Alfred's chat.
    pub(super) async fn settle(&mut self) {
        use crate::assistant_tasks::TaskStatus as S;
        for _ in 0..600 {
            if !self.tasks().iter().any(|t| matches!(t.status, S::Queued | S::Running | S::Applying)) { break; }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let before = self.f.get().counters.message;
        self.f.host.change_assistant(&self.f.id, |a| { a.budget.daily_limit_micros = None; a.budget.unknown_cost_ok = true; Ok(()) }).unwrap();
        self.f.host.reconcile_delegation_results().unwrap();
        self.f.drain(&self.fake.tools()).await;
        let said = self.said_since(before);
        let attempts = self.tasks().iter().map(|t| format!("{}: status {:?}, result {:?}, attempts {:?}", t.id, t.status, t.result, t.attempts.iter().map(|a| (a.number, a.status, a.recipients.iter().map(|r| r.id.clone()).collect::<Vec<_>>())).collect::<Vec<_>>())).collect::<Vec<_>>();
        self.log.push(format!("    WORK SETTLED: {}\n    ALFRED: {}\n    SAVED: {}", attempts.join("; "), said.join("\n    ALFRED: "), self.state()));
        self.last_said = said;
    }

    pub(super) fn drafts(&self) -> Vec<PendingHandoff> {
        self.f.get().pending_handoffs
    }

    pub(super) fn draft(&self) -> Option<PendingHandoff> {
        self.drafts().into_iter().next()
    }

    pub(super) fn tasks(&self) -> Vec<AssistantTask> {
        self.f.host.assistant_tasks.list(None).unwrap()
    }

    fn state(&self) -> String {
        let drafts = self
            .drafts()
            .iter()
            .map(|d| {
                let dest = d.destination.as_ref();
                format!(
                    "draft{{missing:{:?} mode:{:?} project:{:?} thread:{:?} new:{:?} title:{:?} workers:{:?} confirm:{} plan:{:?} clarification:{} brief:{:?}}}",
                    d.missing,
                    d.mode,
                    d.project.as_ref().map(|p| p.workspace_id.clone()),
                    dest.and_then(|x| x.thread_id.clone()),
                    dest.map(|x| x.new_thread),
                    dest.and_then(|x| x.new_thread_title.clone()),
                    dest.map(|x| x.workers.clone()).unwrap_or_default(),
                    d.confirm_required,
                    d.plan,
                    d.clarification.is_some(),
                    d.brief,
                )
            })
            .collect::<Vec<_>>();
        let tasks = self
            .tasks()
            .iter()
            .map(|t| {
                let dest = t.destination.as_ref();
                format!(
                    "task{{status:{:?} mode:{:?} ws:{} workers:{:?} thread:{:?} new:{:?} title:{:?} exec:{:?} attempts:{} brief:{:?} request:{:?}}}",
                    t.status,
                    t.mode,
                    t.workspace_id,
                    t.workers,
                    dest.and_then(|x| x.thread_id.clone()),
                    dest.map(|x| x.new_thread),
                    dest.and_then(|x| x.new_thread_title.clone()),
                    t.execution_thread_id,
                    t.attempts.len(),
                    t.brief,
                    t.original_request,
                )
            })
            .collect::<Vec<_>>();
        format!("{} {}", if drafts.is_empty() { "no-draft".into() } else { drafts.join(" ") }, if tasks.is_empty() { "no-task".into() } else { tasks.join(" ") })
    }

    /// A soft check: record the problem and carry on, so one run shows every
    /// place the conversation went wrong.
    pub(super) fn expect(&mut self, ok: bool, what: &str) {
        if !ok {
            self.problems.push(format!("turn {}: {what}", self.turn));
        }
    }

    pub(super) fn finish(self, scenario: &str) {
        let transcript = self.log.join("\n");
        eprintln!("\n=== {scenario} ===\n{transcript}\n");
        assert!(self.problems.is_empty(), "\n{scenario} FAILED\n- {}\n\nTranscript:\n{transcript}\n", self.problems.join("\n- "));
    }
}

const START: &str = "Can we start a new thread?";
const FEATURE: &str = "add a remember-me checkbox to the sign-in form";

impl Convo {
    pub(super) fn said(&self) -> String {
        self.last_said.last().cloned().unwrap_or_default()
    }

    /// True when Alfred asks again for something the conversation already settled.
    fn re_asks(&self) -> bool {
        let said = self.said();
        ["Which project", "call the new thread", "Who should take"].iter().any(|q| said.contains(q))
    }

    pub(super) fn expect_no_job(&mut self, why: &str) {
        let n = self.tasks().len();
        self.expect(n == 0, &format!("{why}: {n} job(s) were started"));
    }

    /// Scenario A, first half: the natural request, then project, short
    /// title, worker and one yes. Returns the thread the launcher opened.
    pub(super) async fn open_login_polish(&mut self, first: &str, mode: TaskMode) -> String {
        second_project(&self.f);
        self.model(serde_json::json!({"reply":"Sure. Which project is it for?"}));
        let reply = self.human(first).await;
        self.expect(reply == "Which project: slice or hem?", &format!("should ask only for the project: {reply}"));
        self.expect_no_job("a question is not a start");
        let reply = self.human("slice").await;
        self.expect(reply == "What should I call the new thread?", &format!("should ask only for the title: {reply}"));
        let reply = self.human("Login polish").await;
        self.expect(reply.starts_with("Who should take it") && reply.contains("Methos"), &format!("should ask only who takes it: {reply}"));
        let reply = self.human("Methos").await;
        self.expect(reply.contains("Login polish") && reply.contains("Methos") && reply.contains("slice") && reply.ends_with('?'), &format!("one plan to confirm: {reply}"));
        self.expect_no_job("nothing starts before the yes");
        let draft = self.draft();
        self.expect(draft.as_ref().is_some_and(|d| d.missing == HandoffSlot::Confirm && d.mode == mode && d.project.as_ref().is_some_and(|p| p.workspace_id == "w1")), "the saved plan should be slice, in the asked mode, waiting only for a yes");
        let reply = self.human("yes").await;
        let tasks = self.tasks();
        self.expect(tasks.len() == 1, &format!("one yes starts exactly one job, got {}", tasks.len()));
        self.expect(reply.contains("Login polish") && reply.contains("Methos") && reply.contains("slice"), &format!("the start line should name what was saved: {reply}"));
        self.settle().await;
        let Some(task) = self.tasks().into_iter().next() else { return String::new() };
        self.expect(task.workers == ["mythos"] && task.workspace_id == "w1" && task.mode == mode && task.new_thread_title().as_deref() == Some("Login polish"), "saved job should be Methos, slice, Login polish, asked mode");
        self.expect(task.attempts.len() == 1 && task.attempts[0].recipients.iter().map(|r| r.id.as_str()).collect::<Vec<_>>() == ["mythos"], "one attempt, received by Methos only");
        task.execution_thread_id.unwrap_or_default()
    }

    /// Scenario A, second half: a plain feature brief addressed to the thread
    /// that now exists. It must land in that exact thread with the same worker.
    async fn brief_to_existing_thread(&mut self, thread: &str, brief: &str, mode: TaskMode) {
        self.expect(!thread.is_empty(), "the first job never opened a thread");
        let first = self.tasks().first().map(|t| t.id.clone()).unwrap_or_default();
        let reply = self.human(brief).await;
        if brief.contains("have Methos") {
            self.expect(!self.re_asks() && !reply.contains("Who in"), &format!("already named Methos: {reply}"));
        } else {
            self.expect(reply.contains("Who in Login polish") && reply.contains("Methos"), &format!("ask who before reusing the thread: {reply}"));
            self.expect(self.tasks().len() == 1, "a thread alone cannot choose the agent");
            self.human("Methos").await;
        }
        let aimed = self.draft().and_then(|d| d.destination).and_then(|d| d.thread_id).or_else(|| self.tasks().iter().find(|t| t.id != first).and_then(|t| t.destination.as_ref()?.thread_id.clone()));
        self.expect(aimed.as_deref() == Some(thread), &format!("should aim at the existing thread {thread}, aimed at {aimed:?}"));
        if self.draft().is_some_and(|d| d.ready_for_consent()) {
            let reply = self.human("yes").await;
            self.settle().await;
            if self.tasks().len() == 1 {
                self.expect(false, &format!("one clear plan was open and the person said yes, but it did not start: {reply}"));
                // Is there any way through in words? Recorded for the report.
                self.human("Yes, ask Methos to continue in Login polish.").await;
            }
        }
        self.settle().await;
        let tasks = self.tasks();
        self.expect(tasks.len() == 2, &format!("the brief should become exactly one more job, total is {}", tasks.len()));
        if let Some(second) = tasks.iter().find(|t| t.id != first) {
            let dest = second.destination.clone().unwrap();
            self.expect(dest.thread_id.as_deref() == Some(thread) && !dest.new_thread, &format!("second job must go to {thread}, not a new thread: {dest:?}"));
            self.expect(second.workers == ["mythos"] && second.workspace_id == "w1" && second.mode == mode, &format!("second job keeps Methos, slice and the mode: {:?} {} {:?}", second.workers, second.workspace_id, second.mode));
            self.expect(second.original_request == brief, "the person's own words are the saved request");
            self.expect(second.attempts.len() == 1 && second.attempts[0].recipients.iter().all(|r| r.id == "mythos"), "one attempt in that thread, received by Methos");
        }
    }
}

// ---------- A. Step by step, then a brief to that exact thread ----------

#[tokio::test]
async fn a1_stepwise_new_thread_asks_each_detail_once_and_one_yes_starts_one_job() {
    let (mut c, _) = Convo::new();
    c.open_login_polish(START, TaskMode::Isolated).await;
    c.finish("A1 stepwise new thread");
}

#[tokio::test]
async fn a2_brief_to_the_thread_alfred_just_opened_in_a_separate_copy() {
    let (mut c, _) = Convo::new();
    let thread = c.open_login_polish(START, TaskMode::Isolated).await;
    c.brief_to_existing_thread(&thread, &format!("In Login polish, have Methos {FEATURE}."), TaskMode::Isolated).await;
    c.finish("A2 brief to existing separate-copy thread");
}

#[tokio::test]
async fn a3_brief_to_the_thread_alfred_just_opened_read_only() {
    let (mut c, _) = Convo::new();
    let thread = c.open_login_polish("Can we start a new thread? Read-only, no file changes.", TaskMode::ReadOnly).await;
    c.brief_to_existing_thread(&thread, "In Login polish, have Methos check the sign-in form for accessibility problems. No file changes.", TaskMode::ReadOnly).await;
    c.finish("A3 brief to existing read-only thread");
}

#[tokio::test]
async fn a4_brief_without_a_handoff_verb_still_reaches_the_thread() {
    // Both model passes agree on a worker, but only the person chose the thread.
    let (mut c, project) = Convo::new();
    let thread = c.open_login_polish("Can we start a new thread? Read-only, no file changes.", TaskMode::ReadOnly).await;
    let brief = "For Login polish: check the sign-in form for accessibility problems. No file changes.";
    c.model(serde_json::json!({"reply":"Sending that to Methos in Login polish.","delegations":[{"project":project,"brief":brief,"destination":{"threadId":thread,"workers":["mythos"],"newThread":false},"mode":"read_only"}]}));
    c.model(serde_json::json!({"intent":"handoff","workspaceId":"w1","threadId":thread,"workers":["mythos"],"readOnly":true}));
    c.brief_to_existing_thread(&thread, brief, TaskMode::ReadOnly).await;
    c.finish("A4 brief without a handoff verb");
}

#[tokio::test]
async fn a5_pronoun_brief_right_after_the_thread_opens() {
    let (mut c, _) = Convo::new();
    let thread = c.open_login_polish("Can we start a new thread? Read-only, no file changes.", TaskMode::ReadOnly).await;
    c.model_then_interpreter("On it.", serde_json::json!({"intent":"handoff","threadId":thread,"workers":["mythos"],"readOnly":true}));
    c.brief_to_existing_thread(&thread, "ok now have him check the sign-in form for accessibility problems in that thread, no file changes", TaskMode::ReadOnly).await;
    c.finish("A5 pronoun brief");
}

// ---------- B. Worker and destination in one natural utterance ----------

async fn one_utterance(words: &str, interpreter: bool, must_route: bool, name: &str) {
    let (mut c, _) = Convo::new();
    second_project(&c.f);
    if interpreter {
        c.model_then_interpreter("Sure.", serde_json::json!({"intent":"handoff","workspaceId":"w1","newThread":true,"newThreadTitle":"Login polish","workers":["mythos"]}));
    } else {
        c.model(serde_json::json!({"reply":"Sure, starting that now."}));
    }
    let reply = c.human(words).await;
    c.expect_no_job("nothing starts before a yes");
    let draft = c.draft();
    let routed = draft.as_ref().is_some_and(|d| {
        let dest = d.destination.clone().unwrap_or(crate::assistant_tasks::TaskDestination { thread_id: None, workers: vec![], new_thread: false, new_thread_title: None });
        d.missing == HandoffSlot::Confirm && d.project.as_ref().is_some_and(|p| p.workspace_id == "w1") && dest.new_thread && dest.workers == ["mythos"] && dest.new_thread_title.as_deref().is_some_and(|t| t.eq_ignore_ascii_case("Login polish"))
    });
    if must_route {
        c.expect(routed, &format!("one message gave project, title and worker, so one plan should be waiting: {reply}"));
        c.expect(!c.re_asks(), &format!("asked for something already said: {reply}"));
        c.expect(draft.as_ref().is_some_and(|d| d.original_request == words), "the person's words are kept as the request");
    }
    if !routed {
        // Not understood is acceptable only if Alfred does not pretend.
        c.expect(!reply.to_lowercase().contains("starting"), &format!("nothing is saved, yet the reply says work is starting: {reply}"));
    }
    if routed {
        let reply = c.human("yes").await;
        c.expect(c.tasks().len() == 1, "one yes, one job");
        c.expect(reply.to_lowercase().contains("login polish") && reply.contains("Methos"), &format!("start line names the saved job: {reply}"));
        c.settle().await;
        let ok = c.tasks().first().is_some_and(|t| t.workers == ["mythos"] && t.workspace_id == "w1" && t.attempts.len() == 1 && t.original_request == words);
        c.expect(ok, "saved job is Methos in slice with one attempt and the person's own words");
    }
    c.finish(name);
}

#[tokio::test]
async fn b1_clean_one_utterance_needs_no_model_help() {
    one_utterance("Can we start a new thread in slice called Login polish with Methos?", false, true, "B1 clean, model unhelpful").await;
}

#[tokio::test]
async fn b2_voice_filler_one_utterance_needs_no_model_help() {
    one_utterance("um so could you start up a new thread for me in slice call it Login polish and put Methos on it", false, true, "B2 voice filler, model unhelpful").await;
}

#[tokio::test]
async fn b3_lowercase_and_misheard_agent_name() {
    one_utterance("can we start a new thread in slice called login polish with mythos", false, true, "B3 misheard name, model unhelpful").await;
}

#[tokio::test]
async fn b4_typos_with_a_working_interpreter() {
    one_utterance("can u start a new thred in slice calld Login polish w methos", true, true, "B4 typos, interpreter works").await;
}

#[tokio::test]
async fn b5_typos_when_the_model_only_chats_must_not_claim_a_start() {
    one_utterance("can u start a new thred in slice calld Login polish w methos", false, false, "B5 typos, model claims a start").await;
}

#[tokio::test]
async fn b6_voice_mishearing_with_a_working_interpreter() {
    one_utterance("hey um can we start a new threat in slice called Login polish with meth os", true, true, "B6 voice mishearing, interpreter works").await;
}

#[tokio::test]
async fn b7_voice_mishearing_when_the_model_only_chats_must_not_claim_a_start() {
    one_utterance("hey um can we start a new threat in slice called Login polish with meth os", false, false, "B7 voice mishearing, model claims a start").await;
}

#[tokio::test]
async fn b8_title_then_the_brief_in_the_next_sentence_keeps_the_title() {
    one_utterance("Start a new thread with Methos in slice, title Login polish. I want a remember-me checkbox on the sign-in form.", false, true, "B8 title then brief").await;
}

#[tokio::test]
async fn b9_question_then_the_brief_in_the_next_sentence_keeps_the_title() {
    one_utterance("Can we start a new thread called Login polish in slice with Methos? I want a remember-me checkbox on the sign-in form.", false, true, "B9 question then brief").await;
}

// ---------- C. The target can only be read ----------

const BUILD: &str = "Have Methos add a remember-me checkbox to the sign-in form in a new thread called Login polish in slice.";

fn kept(c: &Convo, worker: &str) -> bool {
    c.draft().is_some_and(|d| {
        d.brief == BUILD && d.project.as_ref().is_some_and(|p| p.workspace_id == "w1") && d.destination.as_ref().is_some_and(|x| x.workers == [worker] && x.new_thread_title.as_deref() == Some("Login polish"))
    })
}

#[tokio::test]
async fn c1_assistant_with_read_access_says_so_once_and_does_not_loop() {
    let (mut c, _) = Convo::new();
    c.f.host.change_assistant(&c.f.id, |a| { a.profile.as_mut().unwrap().access = apex_core::Access::Read; Ok(()) }).unwrap();
    let first = c.human(BUILD).await;
    c.expect_no_job("read access cannot start a build");
    c.expect(kept(&c, "mythos"), "brief, Methos, slice and the title are all kept");
    c.expect(first.to_lowercase().contains("read"), &format!("should say plainly that only reading is possible: {first}"));
    let offered = first.clone();
    c.human("yes").await;
    let started = c.tasks().len();
    let lines = c.last_said.clone();
    if started == 0 {
        // A refusal is fine, but then the offer just made was never real.
        c.expect(lines.iter().any(|l| l.to_lowercase().contains("read")), &format!("the refusal should give the real reason: {lines:?}"));
        c.expect(!lines.iter().any(|l| l.contains(&offered)), &format!("offered a plan, refused it on yes, then offered the same plan again: {lines:?}"));
    } else {
        c.expect(started == 1 && c.tasks()[0].mode == TaskMode::ReadOnly && c.tasks()[0].workers == ["mythos"], "a yes to the read-only offer starts one read-only job with Methos");
    }
    let before = c.tasks().len();
    let again = c.human("no, I want him to actually build it").await;
    c.expect(c.tasks().len() == before, "a refusal of read-only starts nothing");
    c.expect(again != offered, &format!("repeated the same question after the person declined it: {again}"));
    c.expect(!c.re_asks(), &format!("asked again for a field already given: {again}"));
    c.expect(c.draft().is_none() || kept(&c, "mythos"), "the request is either closed honestly or kept intact, never rewritten");
    c.expect(c.tasks().iter().all(|t| t.workers == ["mythos"] && t.workspace_id == "w1" && t.mode == TaskMode::ReadOnly), "no other worker, project or editing mode was used");
    c.finish("C1 assistant has read access");
}

#[tokio::test]
async fn c2_agent_that_cannot_use_a_separate_copy_is_kept_unless_the_person_swaps() {
    let (mut c, _) = Convo::new();
    let ask = BUILD.replace("Methos", "Negron");
    let first = c.human(&ask).await;
    c.expect_no_job("nothing starts before a yes");
    c.expect(first.contains("Negron") && first.contains("separate copy"), &format!("should say why Negron cannot do it: {first}"));
    let second = c.human("no, keep Negron").await;
    c.expect_no_job("declining the swap starts nothing");
    let workers = c.draft().and_then(|d| d.destination).map(|d| d.workers).unwrap_or_default();
    c.expect(workers == ["forge"] || workers.is_empty(), &format!("the person kept Negron, but the saved plan has {workers:?}"));
    c.expect(!second.contains("with Opussy"), &format!("offered the declined worker again: {second}"));
    c.expect(c.draft().is_none_or(|d| d.brief == ask && d.project.as_ref().is_some_and(|p| p.workspace_id == "w1")), "brief and project are kept");
    c.human("yes").await;
    c.settle().await;
    let tasks = c.tasks();
    c.expect(tasks.iter().all(|t| t.workers == ["forge"]), &format!("a yes after ‘keep Negron’ started {:?}", tasks.iter().map(|t| t.workers.clone()).collect::<Vec<_>>()));
    c.expect(tasks.iter().all(|t| t.mode == TaskMode::ReadOnly), "Negron can only run read-only here");
    c.finish("C2 agent cannot use a separate copy");
}

#[tokio::test]
async fn c3_project_switched_off_is_refused_in_alfreds_own_words() {
    let (mut c, _) = Convo::new();
    c.f.host.change_assistant(&c.f.id, |a| { limit_project(a, crate::personal_workspace::ProjectTools::Off); Ok(()) }).unwrap();
    c.model(serde_json::json!({"reply":"Methos is starting on that now in Login polish."}));
    let reply = c.human(BUILD).await;
    c.expect_no_job("a switched-off project cannot start work");
    c.expect(!reply.contains("is starting"), &format!("nothing is saved, yet the reply says work is starting: {reply}"));
    c.expect(reply.contains("slice"), &format!("should say slice is not available to Alfred: {reply}"));
    c.finish("C3 project switched off");
}

// ---------- D. Continuity ----------

#[tokio::test]
async fn d1_side_question_is_answered_and_the_draft_resumes_where_it_was() {
    let (mut c, _) = Convo::new();
    second_project(&c.f);
    c.human(START).await;
    c.model(serde_json::json!({"reply":"It’s 9:40 in the evening in Tokyo."}));
    let reply = c.human("oh wait, what time is it in Tokyo right now?").await;
    c.expect(reply.contains("9:40"), &format!("the side question gets its own answer: {reply}"));
    c.expect(c.draft().is_some_and(|d| d.missing == HandoffSlot::Project), "the open request is still waiting for its project");
    c.expect_no_job("a side question approves nothing");
    let reply = c.human("slice").await;
    c.expect(reply == "What should I call the new thread?", &format!("picks up at the next missing detail: {reply}"));
    c.finish("D1 side question");
}

async fn correction(helpful_model: bool, name: &str) {
    let (mut c, _) = Convo::new();
    second_project(&c.f);
    c.human(START).await;
    c.human("slice").await;
    c.human("Login polish").await;
    let old = c.human("Opussy").await;
    let d = c.draft().unwrap();
    if helpful_model {
        c.model(serde_json::json!({"reply":"Switching to Methos.","handoffUpdate":{"draftId":d.id,"revision":d.revision,"workers":["mythos"]}}));
    } else {
        c.model(serde_json::json!({"reply":"Sure, Methos it is."}));
    }
    let reply = c.human("actually, make that Methos").await;
    c.expect_no_job("a correction is not a yes");
    let workers = c.draft().and_then(|d| d.destination).map(|d| d.workers).unwrap_or_default();
    c.expect(workers == ["mythos"], &format!("the correction should change only the worker, saved {workers:?}"));
    c.expect(reply != old, &format!("repeated the old plan as if the correction was never said: {reply}"));
    let reply = c.human("no wait, call it Sign-in polish").await;
    c.expect_no_job("a rename is not a yes");
    c.expect(reply.contains("Sign-in polish") && reply.ends_with('?'), &format!("new title, fresh question: {reply}"));
    c.expect(c.draft().is_some_and(|d| d.brief == START && d.project.as_ref().is_some_and(|p| p.workspace_id == "w1")), "the rest of the request is untouched");
    c.human("yes").await;
    c.settle().await;
    let tasks = c.tasks();
    c.expect(tasks.len() == 1, "one job");
    c.expect(tasks.first().is_some_and(|t| t.workers == ["mythos"] && t.new_thread_title().as_deref() == Some("Sign-in polish") && t.attempts.iter().all(|a| a.recipients.iter().all(|r| r.id == "mythos"))), &format!("the job that ran is Methos in Sign-in polish: {:?}", tasks.first().map(|t| (t.workers.clone(), t.new_thread_title()))));
    c.finish(name);
}

#[tokio::test]
async fn d2_casual_correction_with_a_helpful_model() {
    correction(true, "D2 correction, model proposes the edit").await;
}

#[tokio::test]
async fn d3_casual_correction_when_the_model_only_chats() {
    correction(false, "D3 correction, model only chats").await;
}

#[tokio::test]
async fn d4_stale_answers_after_the_start_never_start_a_second_job() {
    let (mut c, _) = Convo::new();
    let thread = c.open_login_polish(START, TaskMode::Isolated).await;
    for stale in ["yes", "Login polish", "Methos", "slice", "sounds good, go ahead"] {
        c.human(stale).await;
        c.settle().await;
        let n = c.tasks().len();
        c.expect(n == 1, &format!("‘{stale}’ answered a question that is no longer open, yet there are now {n} jobs"));
        c.expect(c.draft().is_none_or(|d| !d.ready_for_consent()), &format!("‘{stale}’ produced a new plan waiting for a yes"));
    }
    c.expect(c.tasks()[0].attempts.len() == 1 && c.tasks()[0].execution_thread_id.as_deref() == Some(thread.as_str()), "still one attempt in the same thread");
    c.finish("D4 stale answers");
}

#[tokio::test]
async fn d5_receipt_matches_the_saved_task_attempt_worker_project_and_mode() {
    let (mut c, _) = Convo::new();
    c.open_login_polish(START, TaskMode::Isolated).await;
    let a = c.f.get();
    let task = c.tasks()[0].clone();
    let receipts = a.messages.iter().filter(|m| m.task_id.as_deref() == Some(task.id.as_str()) && m.kind == "result").collect::<Vec<_>>();
    c.expect(receipts.len() == 1, &format!("exactly one result line for the job, found {}", receipts.len()));
    if let Some(r) = receipts.first() {
        let text = r.text.clone();
        c.expect(text.contains("Methos") && !text.contains("Opussy") && !text.contains("Negron"), &format!("the receipt names the worker who ran the attempt: {text}"));
        c.expect(text.contains("Methos finished the job."), &format!("a short result is quoted, not paraphrased: {text}"));
        c.expect(r.outside == Some(OutsideSource::Report), "worker words are marked as a report, never as the person's instruction");
    }
    let started = a.messages.iter().filter(|m| m.role == "assistant" && m.text.contains("I’m starting")).map(|m| m.text.clone()).collect::<Vec<_>>();
    c.expect(started.len() == 1 && started[0].contains("separate copy of slice") && task.mode == TaskMode::Isolated && task.workspace_id == "w1", &format!("one start line, and it matches the saved mode and project: {started:?}"));
    c.expect(task.status == crate::assistant_tasks::TaskStatus::ReadyForReview && task.attempts.len() == 1, "one finished attempt waiting for review");
    c.finish("D5 receipt matches the record");
}

async fn claim_without_a_job(interpretation: Option<serde_json::Value>, name: &str) {
    let (mut c, _) = Convo::new();
    let routes = interpretation.is_none();
    let thread = c.open_login_polish(START, TaskMode::Isolated).await;
    c.model(serde_json::json!({"reply":"Methos has started the dark mode work."}));
    c.model(interpretation.unwrap_or_else(|| serde_json::json!({"intent":"handoff","workspaceId":"w1","threadId":thread,"workers":["mythos"]})));
    let reply = c.human("great, now get Methos to add dark mode there too").await;
    let backed = c.tasks().len() == 2;
    c.expect(backed || !reply.contains("has started"), &format!("no second job is saved, yet Alfred said: {reply}"));
    if routes {
        // The interpreter named the exact thread and worker, so the only
        // acceptable outcomes are a plan for that thread or a job in it.
        let aimed = c.draft().and_then(|d| d.destination).or_else(|| c.tasks().get(1).and_then(|t| t.destination.clone()));
        c.expect(aimed.as_ref().is_some_and(|d| d.thread_id.as_deref() == Some(thread.as_str()) && d.workers == ["mythos"]), &format!("‘there’ is the thread just used and Methos was named, but Alfred answered: {reply}"));
    }
    c.finish(name);
}

#[tokio::test]
async fn d6_model_claim_with_interpreter_saying_chat() {
    claim_without_a_job(Some(serde_json::json!({"intent":"chat"})), "D6 claim, interpreter says chat").await;
}

#[tokio::test]
async fn d7_model_claim_with_interpreter_unreadable() {
    claim_without_a_job(Some(serde_json::json!("not an interpretation")), "D7 claim, interpreter unreadable").await;
}

#[tokio::test]
async fn d8_follow_up_to_there_with_a_working_interpreter() {
    claim_without_a_job(None, "D8 follow-up to ‘there’, interpreter works").await;
}
