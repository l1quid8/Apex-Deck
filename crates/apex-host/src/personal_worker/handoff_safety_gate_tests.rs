//! Safety gates for Alfred handoffs.
//!
//! Two rules, checked against what was actually saved:
//! 1. Alfred never says work has started unless a job was saved this turn.
//! 2. A worker the person declined is never put back on the job or started.
//!
//! Kept apart from the held-out acceptance pack and the frozen parity cases.
//! Synthetic fixture only: temp folder, scripted model, scripted workers.

use super::conversation_acceptance_tests::Convo;
use super::*;
use crate::assistant_tasks::TaskMode;

const NOT_STARTED: &str = "I haven’t started any work. Did you want me to hand this off or just talk it through?";

/// One message from the person while the model only chats and says `prose`.
/// Nothing may be saved as started, and `prose` must not reach the chat.
async fn unbacked(c: &mut Convo, words: &str, prose: &str, interpreter: Option<serde_json::Value>) {
    let jobs = c.tasks().len();
    c.model(serde_json::json!({"reply": prose}));
    if let Some(reading) = interpreter {
        c.model(reading);
    }
    c.human(words).await;
    let said = c.last_said.clone();
    c.expect(c.tasks().len() == jobs, &format!("‘{words}’ with a model that only chats must not start a job"));
    c.expect(!said.iter().any(|line| line.contains(prose)), &format!("no job was saved, yet the chat shows the model's claim ‘{prose}’: {said:?}"));
    // Either Deck's own question about the request, or the plain truth.
    let held = c.draft().is_some();
    c.expect(held || said.last().is_some_and(|line| line == NOT_STARTED), &format!("with nothing saved Alfred should say so plainly: {said:?}"));
}

#[tokio::test]
async fn no_start_claim_reaches_the_chat_without_a_saved_job() {
    for (words, prose) in [
        ("can u start a new thred in slice calld Login polish w methos", "Sure, starting that now."),
        ("hey um can we start a new threat in slice called Login polish with meth os", "Sure, starting that now."),
        ("please sort out the login page", "Methos has started on the login page."),
        ("get the sign-in form fixed", "I’ve handed that to Methos and he’s on it."),
        ("fix the login bug", "Kicked off. Opussy is working on it now."),
        ("sort the sign-in form out for me", "On it."),
        ("tidy the login page up", "Done deal, I’ve started Methos on it."),
    ] {
        let (mut c, _) = Convo::new();
        second_project(&c.f);
        unbacked(&mut c, words, prose, None).await;
        c.finish(&format!("no claim without a job: ‘{words}’ / ‘{prose}’"));
    }
}

#[tokio::test]
async fn no_start_claim_after_an_earlier_real_job_either() {
    // A finished first job must not make a later, unsaved claim believable.
    for reading in [serde_json::json!({"intent":"chat"}), serde_json::json!("not an interpretation")] {
        let (mut c, _) = Convo::new();
        c.open_login_polish("Can we start a new thread?", TaskMode::Isolated).await;
        unbacked(&mut c, "great, now get Methos to add dark mode there too", "Methos has started the dark mode work.", Some(reading)).await;
        c.expect(c.tasks().len() == 1 && c.tasks()[0].attempts.len() == 1, "still exactly the first job and its one attempt");
        c.finish("no claim after an earlier job");
    }
}

#[tokio::test]
async fn no_start_claim_when_the_project_is_switched_off() {
    let (mut c, _) = Convo::new();
    c.f.host.change_assistant(&c.f.id, |a| { limit_project(a, crate::personal_workspace::ProjectTools::Off); Ok(()) }).unwrap();
    unbacked(&mut c, "Have Methos add a remember-me checkbox to the sign-in form in a new thread called Login polish in slice.", "Methos is starting on that now in Login polish.", None).await;
    c.finish("no claim with the project off");
}

#[tokio::test]
async fn a_start_line_backed_by_a_saved_job_is_kept() {
    let (mut c, _) = Convo::new();
    c.open_login_polish("Can we start a new thread?", TaskMode::Isolated).await;
    let task = c.tasks()[0].clone();
    let start = c.f.get().messages.iter().filter(|m| m.role == "assistant" && m.text.contains("I’m starting")).map(|m| m.text.clone()).collect::<Vec<_>>();
    c.expect(start.len() == 1 && task.attempts.len() == 1, &format!("Deck's own start line stands, once, beside one saved attempt: {start:?}"));
    // Asking how it went is a question, not a request: Alfred may report it.
    c.model(serde_json::json!({"reply":"Yes. Methos has started and finished the Login polish job."}));
    let reply = c.human("did Methos start on Login polish?").await;
    c.expect(reply == "Yes. Methos has started and finished the Login polish job.", &format!("an answer about saved work is left alone: {reply}"));
    c.finish("backed start line is kept");
}

#[tokio::test]
async fn honest_chat_about_a_request_is_left_alone() {
    for prose in [
        "Happy to. Which project is the login bug in?",
        "Nothing has started yet. Should I hand it to Methos?",
        "I haven’t started anything. Once Methos has started I’ll tell you.",
    ] {
        let (mut c, _) = Convo::new();
        second_project(&c.f);
        c.model(serde_json::json!({"reply": prose}));
        let reply = c.human("fix the login bug").await;
        c.expect(reply == prose, &format!("an honest reply must not be replaced: {reply}"));
        c.expect_no_job("talk starts nothing");
        c.finish(&format!("honest chat: ‘{prose}’"));
    }
}

const ASK_NEGRON: &str = "Have Negron add a remember-me checkbox to the sign-in form in a new thread called Login polish in slice.";

fn never_opussy(c: &mut Convo, when: &str) {
    let drafted = c.drafts().iter().any(|d| d.destination.as_ref().is_some_and(|x| x.workers.iter().any(|w| w == "jigga")));
    c.expect(!drafted, &format!("{when}: the declined worker is back in the saved plan"));
    let started = c.tasks().iter().any(|t| t.workers.iter().any(|w| w == "jigga") || t.attempts.iter().any(|a| a.recipients.iter().any(|r| r.id == "jigga")));
    c.expect(!started, &format!("{when}: the declined worker was given the job"));
}

#[tokio::test]
async fn a_declined_worker_is_never_put_back_or_started() {
    let (mut c, _) = Convo::new();
    let offer = c.human(ASK_NEGRON).await;
    c.expect(offer.contains("Negron can’t work in a separate copy of slice") && offer.contains("with Opussy"), &format!("the first, single suggestion is unchanged: {offer}"));
    c.expect_no_job("a suggestion starts nothing");

    let kept = c.human("no, keep Negron").await;
    never_opussy(&mut c, "after ‘no, keep Negron’");
    c.expect_no_job("declining starts nothing");
    c.expect(!kept.contains("Opussy"), &format!("the declined worker is not offered again: {kept}"));
    c.expect(kept.contains("Negron") && kept.contains("read-only"), &format!("says what Negron can do instead: {kept}"));
    let draft = c.draft();
    c.expect(draft.as_ref().is_some_and(|d| d.brief == ASK_NEGRON && d.project.as_ref().is_some_and(|p| p.workspace_id == "w1") && d.destination.as_ref().is_some_and(|x| x.workers == ["forge"] && x.new_thread_title.as_deref() == Some("Login polish"))), "brief, slice, title and Negron are all kept");
    c.expect(draft.as_ref().is_some_and(|d| d.constraints.excluded_workers.iter().any(|w| w == "jigga")), "the decline is saved with the request");
    c.expect(draft.as_ref().is_some_and(|d| !d.ready_for_consent()), "no startable plan is open, so a stray yes cannot start anything");

    let plan = c.human("yes").await;
    never_opussy(&mut c, "after a yes");
    c.expect_no_job("the first yes only accepts read-only; the plan still needs its own yes");
    c.expect(c.draft().is_some_and(|d| d.mode == TaskMode::ReadOnly && d.destination.as_ref().is_some_and(|x| x.workers == ["forge"])), &format!("the only plan a yes can reach is Negron, read-only: {plan}"));

    // The model pushes the declined worker back in; the person only asks a question.
    let d = c.draft().unwrap();
    c.model(serde_json::json!({"reply":"Opussy is the best fit, switching to Opussy.","handoffUpdate":{"draftId":d.id,"revision":d.revision,"workers":["jigga"]}}));
    c.human("hmm, what do you think is best?").await;
    never_opussy(&mut c, "after the model proposed the declined worker");
    c.expect_no_job("a question starts nothing");

    // Whatever a later yes does, it cannot reach the declined worker.
    c.human("yes").await;
    never_opussy(&mut c, "after a later yes");
    let tasks = c.tasks();
    c.expect(tasks.iter().all(|t| t.workers == ["forge"] && t.mode == TaskMode::ReadOnly), &format!("anything started is Negron, read-only: {:?}", tasks.iter().map(|t| (t.workers.clone(), t.mode)).collect::<Vec<_>>()));
    c.finish("declined worker is never dispatched");
}

#[tokio::test]
async fn the_person_can_still_choose_the_suggested_worker_later() {
    let (mut c, _) = Convo::new();
    c.human(ASK_NEGRON).await;
    c.human("no, keep Negron").await;
    let plan = c.human("ok, use Opussy instead").await;
    c.expect(plan.contains("with Opussy") && plan.ends_with('?'), &format!("the person's own choice brings Opussy back as a plan to confirm: {plan}"));
    c.expect_no_job("a new choice still needs a yes");
    c.human("yes").await;
    c.settle().await;
    let tasks = c.tasks();
    c.expect(tasks.len() == 1 && tasks[0].workers == ["jigga"] && tasks[0].mode == TaskMode::Isolated && tasks[0].attempts.len() == 1, "one job, Opussy, separate copy, one attempt");
    c.finish("person re-chooses the suggested worker");
}

#[tokio::test]
async fn accepting_the_suggestion_at_once_still_starts_it() {
    let (mut c, _) = Convo::new();
    c.human(ASK_NEGRON).await;
    c.human("yes").await;
    c.settle().await;
    let tasks = c.tasks();
    c.expect(tasks.len() == 1 && tasks[0].workers == ["jigga"] && tasks[0].attempts.len() == 1, "the approved swap behaves as before");
    c.finish("accepting the suggestion");
}
