use super::*;
use crate::{assistant_tasks::{AssistantTask, DesiredState, TaskStatus}, host::{Host, HostPaths}, personal::{CreateInput, EventState}};
use apex_core::{Access, Backend, ParticipantConfig, RoomOptions};
use std::{path::PathBuf, sync::{Arc, atomic::{AtomicUsize, Ordering}}, time::{Duration, Instant}};

#[path = "new_thread_tests.rs"]
mod new_thread_tests;

struct Fixture {
    host: Arc<Host>,
    _runtime: tokio::runtime::Runtime,
    base: PathBuf,
    input: DelegationInput,
}
impl Drop for Fixture { fn drop(&mut self) { let _=std::fs::remove_dir_all(&self.base); } }

fn profile(id: &str, backend: Backend, access: Access) -> ParticipantConfig {
    serde_json::from_value(json!({"id":id,"display_name":id,"persona":"","backend":backend,"access":access})).unwrap()
}

fn fixture(access: Access, tools: ProjectTools, version: Option<u32>) -> Fixture {
    static NEXT: AtomicUsize=AtomicUsize::new(0);
    let base=std::env::temp_dir().join(format!("apex-standing-delegation-{}-{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));
    let root=base.join("repo");let data=base.join("data");
    std::fs::create_dir_all(&root).unwrap();
    for args in [vec!["init","-q"],vec!["config","user.name","Test"],vec!["config","user.email","test@example.invalid"]] {
        assert!(crate::project_process::fixture_git_command().current_dir(&root).args(args).status().unwrap().success());
    }
    std::fs::write(root.join("tracked.txt"),"baseline\n").unwrap();
    assert!(crate::project_process::fixture_git_command().current_dir(&root).args(["add","tracked.txt"]).status().unwrap().success());
    assert!(crate::project_process::fixture_git_command().current_dir(&root).args(["commit","-qm","baseline"]).status().unwrap().success());
    let runtime=tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
    let host=Host::try_new(HostPaths {data:data.clone(),downloads:None},runtime.handle().clone()).unwrap();
    std::fs::write(data.join("host-id"),"owner").unwrap();
    let cwd=root.canonicalize().unwrap().to_string_lossy().into_owned();
    host.room_create("worker-chat".into(),vec![profile("coder",Backend::Scripted {lines:vec!["The requested change is complete.".into()]},Access::Ask)],RoomOptions::default(),Some(cwd.clone())).unwrap();
    let reasoner=profile("reasoner",Backend::OpenAiCompatible {base_url:"http://127.0.0.1:9/v1".into(),model:"fixture".into(),api_key_env:None},access);
    host.monitor_assign(crate::monitor_commands::Assignment {workspace_id:"workspace".into(),cwd:cwd.clone(),host_id:"owner".into(),text:"Handle requested project work".into(),files:vec![],threads:vec![],profile:reasoner.clone()}).unwrap();
    let assistant=host.personal_create(CreateInput {name:"Ada".into(),style:String::new(),folder:cwd.clone(),profile:reasoner,workspace_version:None,look:None,projects:None,avatar_draft_id:None,avatar_generation_id:None,avatar_asset_id:None}).unwrap();
    let project=ProjectRef {host_id:assistant.host_id.clone(),workspace_id:"workspace".into(),cwd};
    host.session_save(json!({"version":1,"workspaces":[{"id":project.workspace_id,"hostId":project.host_id,"path":project.cwd}]})).unwrap();
    host.change_assistant(&assistant.id,|a| {a.workspace_config_version=version;a.projects=vec![crate::personal_workspace::AssistantProjectBinding {project:project.clone(),tools}];Ok(())}).unwrap();
    let accepted=host.personal_send(&assistant.id,"source","Please fix login in this project").unwrap();
    host.change_assistant(&assistant.id,|a| {a.events.iter_mut().find(|e|e.id==accepted.event_id).unwrap().state=EventState::Done;Ok(())}).unwrap();
    let current=host.personal_get(&assistant.id).unwrap();
    let input=DelegationInput {assistant_id:assistant.id,project,source_event_id:accepted.event_id,delegation_id:"coding-handoff".into(),brief:"Fix login".into(),destination:TaskDestination {thread_id:Some("worker-chat".into()),workers:vec!["coder".into()],new_thread: false, new_thread_title: None},mode:TaskMode::Isolated,review_criteria:vec!["Login works".into()],expected_revision:current.revision};
    Fixture {host,_runtime:runtime,base,input}
}

fn task(f:&Fixture,receipt:&Value)->AssistantTask {f.host.assistant_tasks.get(receipt["taskId"].as_str().unwrap()).unwrap().unwrap()}
fn wait_for(f:&Fixture,id:&str)->AssistantTask {
    // A Git snapshot and worktree need several process launches, and on a
    // loaded CI runner (Windows, then Linux) the worker alone has started six
    // seconds in. A passing run returns as soon as the task settles, so a
    // long deadline costs nothing; only a stalled worker waits it out.
    let deadline=Instant::now()+Duration::from_secs(60);
    loop {
        let task=f.host.assistant_tasks.get(id).unwrap().unwrap();
        if !matches!(task.status,TaskStatus::Queued|TaskStatus::Running) {return task}
        assert!(Instant::now()<deadline,"delegation did not finish: {:?}",task);
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn full_delegation_queues_and_runs_isolated_without_a_human_approval_card() {
    let f=fixture(Access::Full,ProjectTools::Full,Some(4));
    let receipt=f.host.prepare_personal_delegation(f.input.clone()).unwrap();
    assert_eq!(receipt["status"],"queued");assert_eq!(receipt["standingTrust"],true);
    let queued=task(&f,&receipt);
    assert_eq!(queued.result_data.as_ref().unwrap()["humanApproved"],false);
    assert_eq!(queued.control.desired_state,DesiredState::Running);
    f.host.redispatch_recovered_queued().unwrap();
    let finished=wait_for(&f,&queued.id);
    assert_eq!(finished.status,TaskStatus::ReadyForReview,"{:?}",finished.result);
    assert_eq!(finished.attempts.len(),1);assert_eq!(finished.mode,TaskMode::Isolated);
    let execution=f.host.store().room(finished.execution_thread_id.as_deref().unwrap()).unwrap().unwrap();
    assert_eq!(execution.snapshot.participants[0].access,Access::Edits,"sending and deleting are always asked about, so the worker isn't raised to Full");
    assert_ne!(execution.cwd.as_deref(),Some(f.input.project.cwd.as_str()));
    assert_eq!(f.host.store().room("worker-chat").unwrap().unwrap().snapshot.participants[0].access,Access::Ask);
    assert_eq!(f.host.assistant_tasks.list(None).unwrap().len(),1);
    f.host.prepare_personal_delegation(f.input.clone()).unwrap();
    f.host.redispatch_recovered_queued().unwrap();
    assert_eq!(f.host.assistant_tasks.get(&queued.id).unwrap().unwrap().attempts.len(),1);
}

#[test]
fn ask_legacy_and_project_ask_keep_one_meaningful_delegation_proposal() {
    for (access,tools,version) in [(Access::Ask,ProjectTools::Full,Some(4)),(Access::Full,ProjectTools::Ask,Some(4)),(Access::Full,ProjectTools::Full,None)] {
        let f=fixture(access,tools,version);
        let first=f.host.prepare_personal_delegation(f.input.clone()).unwrap();
        assert_eq!(first["status"],"proposed");assert_ne!(first["standingTrust"],true);
        assert_eq!(f.host.prepare_personal_delegation(f.input.clone()).unwrap(),first);
        f.host.redispatch_recovered_queued().unwrap();
        assert!(task(&f,&first).attempts.is_empty());assert_eq!(f.host.assistant_tasks.list(None).unwrap().len(),1);
    }
}

#[test]
fn switching_to_full_does_not_autoapprove_an_existing_ask_proposal() {
    let f=fixture(Access::Ask,ProjectTools::Full,Some(4));
    let first=f.host.prepare_personal_delegation(f.input.clone()).unwrap();
    f.host.change_assistant(&f.input.assistant_id,|a| {a.profile.as_mut().unwrap().access=Access::Full;Ok(())}).unwrap();
    let retry=f.host.prepare_personal_delegation(f.input.clone()).unwrap();
    assert_eq!(retry["taskId"],first["taskId"]);assert_eq!(retry["status"],"proposed");assert_ne!(retry["standingTrust"],true);
    assert!(task(&f,&retry).attempts.is_empty());
}

#[test]
fn queued_full_delegation_rechecks_saved_authority_before_any_worker_start() {
    for change in ["ask","projectAsk","folder","paused","cancelledSource","runtime","privacy","budget","workException"] {
        let f=fixture(Access::Full,ProjectTools::Full,Some(4));
        let receipt=f.host.prepare_personal_delegation(f.input.clone()).unwrap();
        let queued=task(&f,&receipt);
        assert_eq!(queued.status,TaskStatus::Queued);
        f.host.change_assistant(&f.input.assistant_id,|a| {
            match change {
                "ask"=>a.profile.as_mut().unwrap().access=Access::Ask,
                "projectAsk"=>a.projects[0].tools=ProjectTools::Ask,
                "folder"=>a.allowed_folders.clear(),
                "paused"=>a.paused=true,
                "cancelledSource"=>a.events[0].state=EventState::Failed,
                "runtime"=>a.profile.as_mut().unwrap().persona="Changed runtime".into(),
                "privacy"=>a.privacy.allowed_endpoints=vec!["no-worker.example".into()],
                "budget"=>a.budget.daily_limit_micros=Some(0),
                "workException"=>a.policy.as_mut().unwrap().always_ask.push(crate::alfred::policy::Ask::Work),
                _=>unreachable!(),
            }
            Ok(())
        }).unwrap();
        assert!(f.host.validate_standing_delegation(&queued).is_err(),"{change}");
        f.host.redispatch_recovered_queued().unwrap();
        let after=f.host.assistant_tasks.get(&queued.id).unwrap().unwrap();
        assert!(after.attempts.is_empty(),"{change}");
        assert_eq!(after.status,if change=="paused" {TaskStatus::Queued} else {TaskStatus::Cancelled},"{change}");
    }
}

#[test]
fn recovered_full_delegation_rechecks_downgrade_from_disk_before_launch() {
    let f=fixture(Access::Full,ProjectTools::Full,Some(4));
    let receipt=f.host.prepare_personal_delegation(f.input.clone()).unwrap();
    let queued=task(&f,&receipt);
    f.host.change_assistant(&f.input.assistant_id,|a| {a.profile.as_mut().unwrap().access=Access::Ask;Ok(())}).unwrap();
    let recovered=Host::try_new(HostPaths {data:f.base.join("data"),downloads:None},f._runtime.handle().clone()).unwrap();
    recovered.redispatch_recovered_queued().unwrap();
    let after=recovered.assistant_tasks.get(&queued.id).unwrap().unwrap();
    assert_eq!(after.status,TaskStatus::Cancelled);
    assert!(after.attempts.is_empty());
    assert!(after.execution_thread_id.is_none());
}

#[test]
fn full_research_delegation_runs_with_read_only_child_access() {
    let f=fixture(Access::Full,ProjectTools::Full,Some(4));
    let mut input=f.input.clone();input.mode=TaskMode::ReadOnly;
    let receipt=f.host.prepare_personal_delegation(input).unwrap();
    assert_eq!(receipt["status"],"queued");
    let queued=task(&f,&receipt);
    f.host.redispatch_recovered_queued().unwrap();
    let finished=wait_for(&f,&queued.id);
    assert_eq!(finished.status,TaskStatus::ReadyForReview,"{:?}",finished.result);
    let execution=f.host.store().room(finished.execution_thread_id.as_deref().unwrap()).unwrap().unwrap();
    assert_eq!(execution.snapshot.participants[0].access,Access::Read);
    assert_eq!(f.host.store().room("worker-chat").unwrap().unwrap().snapshot.participants[0].access,Access::Ask);
}

#[test]
fn full_delegation_reserves_remaining_daily_budget_and_retains_unknown_cost_policy() {
    let f=fixture(Access::Full,ProjectTools::Full,Some(4));
    f.host.change_assistant(&f.input.assistant_id,|a| {a.budget.daily_limit_micros=Some(50_000);a.budget.unknown_cost_ok=true;Ok(())}).unwrap();
    let mut input=f.input.clone();input.expected_revision=f.host.personal_get(&input.assistant_id).unwrap().revision;
    let first=f.host.prepare_personal_delegation(input.clone()).unwrap();
    let queued=task(&f,&first);let data=queued.result_data.as_ref().unwrap();
    assert_eq!(data["spendLimitMicros"],50_000);assert_eq!(data["unknownCostAccepted"],true);
    let assistant=f.host.personal_get(&input.assistant_id).unwrap();
    assert_eq!(f.host.effective_personal_spent_today(&assistant,crate::personal::now()),50_000);
    input.delegation_id="another-worker".into();
    assert!(f.host.prepare_personal_delegation(input).is_err());
    assert_eq!(f.host.assistant_tasks.list(None).unwrap().len(),1,"budget refusal must not leave another approval card");
}

#[test]
fn a_used_up_limit_still_leaves_work_on_the_always_ask_list_for_review() {
    let f=fixture(Access::Full,ProjectTools::Full,Some(4));
    f.host.change_assistant(&f.input.assistant_id,|assistant| {
        assistant.budget.daily_limit_micros=Some(0);
        assistant.policy.as_mut().unwrap().always_ask.push(crate::alfred::policy::Ask::Work);
        Ok(())
    }).unwrap();
    let mut input=f.input.clone();input.expected_revision=f.host.personal_get(&input.assistant_id).unwrap().revision;
    let receipt=f.host.prepare_personal_delegation(input).unwrap();
    assert_eq!(receipt["standingTrust"],false);
    f.host.redispatch_recovered_queued().unwrap();
    let proposed=task(&f,&receipt);
    assert_eq!(proposed.status,TaskStatus::Proposed);
    assert!(proposed.attempts.is_empty());
}

#[test]
fn verified_ui_full_delegation_starts_a_worker_and_ask_keeps_a_proposal() {
    for access in [Access::Full,Access::Ask] {
        let f=fixture(access,ProjectTools::Full,Some(4));
        let mut input=f.input.clone();input.source_event_id.clear();input.delegation_id="ui-handoff".into();
        let receipt=f._runtime.block_on(f.host.call_assuming_verified_ui_for_test(crate::command::Command::PersonalProjectDelegateUi {input})).unwrap();
        let queued=task(&f,&receipt);
        if access==Access::Full {
            let finished=wait_for(&f,&queued.id);
            assert_eq!(finished.status,TaskStatus::ReadyForReview,"{:?}",finished.result);
            assert_eq!(finished.attempts.len(),1);
        } else {
            assert_eq!(queued.status,TaskStatus::Proposed);
            assert!(queued.attempts.is_empty());
        }
    }
}

fn without_coordinator(f:&Fixture) {f.host.change_monitors(|monitors|{monitors.clear();Ok(())}).unwrap();}

fn assert_checks_stay_off(f:&Fixture) {
    let monitor=f.host.monitor_get("workspace").unwrap().unwrap();
    assert!(monitor.checks_off&&monitor.paused,"delegating must not start paid checks");
    assert_eq!(monitor.next_check_at,None);
    assert_eq!(monitor.pending_check_at,None);
    assert!(f.host.change_monitor("workspace",|m,at|{assert!(m.claim(at,true).is_none());Ok(())}).is_ok());
}

#[test]
fn the_delegate_form_connects_a_new_project_with_paid_checks_off() {
    for access in [Access::Full,Access::Ask] {
        let f=fixture(access,ProjectTools::Full,Some(4));without_coordinator(&f);
        let connected=f.host.monitor_connect("workspace".into(),f.input.project.cwd.clone(),"owner".into()).unwrap();
        let mut input=f.input.clone();input.source_event_id.clear();input.delegation_id="ui-off".into();
        let receipt=f._runtime.block_on(f.host.call_assuming_verified_ui_for_test(crate::command::Command::PersonalProjectDelegateUi {input})).unwrap();
        let queued=task(&f,&receipt);
        assert_eq!(queued.owner.conversation_id,connected.conversation_id);
        if access==Access::Full {assert_eq!(wait_for(&f,&queued.id).status,TaskStatus::ReadyForReview);}
        else {assert_eq!(queued.status,TaskStatus::Proposed);}
        assert_checks_stay_off(&f);
    }
}

#[test]
fn alfred_delegating_to_a_new_project_connects_it_with_paid_checks_off() {
    let f=fixture(Access::Ask,ProjectTools::Full,Some(4));without_coordinator(&f);
    let mut input=f.input.clone();input.expected_revision=f.host.personal_get(&input.assistant_id).unwrap().revision;
    let receipt=f.host.prepare_personal_delegation(input).unwrap();
    let proposed=task(&f,&receipt);
    assert_eq!(proposed.status,TaskStatus::Proposed);
    assert_eq!(proposed.owner.host_id,f.input.project.host_id,"the saved project's own host id");
    assert_checks_stay_off(&f);
}

#[test]
fn reported_finished_worker_cost_releases_unused_reserve_without_reconciliation_charging_twice() {
    let f=fixture(Access::Full,ProjectTools::Full,Some(4));
    f.host.change_assistant(&f.input.assistant_id,|a| {a.budget.daily_limit_micros=Some(50_000);a.budget.unknown_cost_ok=true;Ok(())}).unwrap();
    let mut input=f.input.clone();input.expected_revision=f.host.personal_get(&input.assistant_id).unwrap().revision;
    let receipt=f.host.prepare_personal_delegation(input.clone()).unwrap();
    let queued=task(&f,&receipt);
    f.host.redispatch_recovered_queued().unwrap();
    let finished=wait_for(&f,&queued.id);
    assert_eq!(finished.status,TaskStatus::ReadyForReview);
    // The durable usage-ingestion boundary receives the provider's known cost.
    f.host.assistant_tasks.record_run_usage(&finished.id,&finished.attempts[0].run_id,crate::assistant_tasks::TaskUsage {input_tokens:None,output_tokens:None,cost_micros:Some(10_000),unknown_cost_turns:0}).unwrap();
    f.host.reconcile_delegation_results().unwrap();
    f.host.reconcile_delegation_results().unwrap();
    let assistant=f.host.personal_get(&input.assistant_id).unwrap();
    assert_eq!(assistant.spent_today(crate::personal::now()),0,"delegated usage stays in its own ledger");
    assert_eq!(f.host.effective_personal_spent_today(&assistant,crate::personal::now()),10_000);
    input.delegation_id="next-known-cost-task".into();input.expected_revision=assistant.revision;
    let next=f.host.prepare_personal_delegation(input).unwrap();
    assert_eq!(task(&f,&next).result_data.as_ref().unwrap()["spendLimitMicros"],40_000);
    let assistant=f.host.personal_get(&f.input.assistant_id).unwrap();
    assert_eq!(f.host.effective_personal_spent_today(&assistant,crate::personal::now()),50_000);
}

fn check_ui_delegation_waits_for_inflight_cost(kind: &str) {
    let f=fixture(Access::Full,ProjectTools::Full,Some(4));
    f.host.change_assistant(&f.input.assistant_id,|assistant| {
        assistant.budget.daily_limit_micros=Some(50_000);assistant.budget.unknown_cost_ok=true;
        if kind=="reply" {
            assistant.events.iter_mut().find(|event|event.id==f.input.source_event_id).unwrap().state=EventState::Processing;
        } else {
            assistant.tasks.push(serde_json::from_value(json!({
                "id":"inflight-helper","goal":"Research","completionCriteria":[],"targetHost":assistant.host_id,
                "status":"running","operation":null,"decision":null,"receipts":[],"fromEvent":f.input.source_event_id,
                "maxAttempts":2,"createdAt":1,"updatedAt":1,"class":"read","kind":"helper","runsDone":0,
                "parent":f.input.source_event_id,"assignment":"Research the project"
            })).unwrap());
        }
        Ok(())
    }).unwrap();
    let mut input=f.input.clone();input.source_event_id.clear();input.delegation_id=format!("ui-during-{kind}");
    input.expected_revision=f.host.personal_get(&input.assistant_id).unwrap().revision;
    let result=f._runtime.block_on(f.host.call_assuming_verified_ui_for_test(crate::command::Command::PersonalProjectDelegateUi {input:input.clone()}));
    assert!(result.is_err(),"{kind}: an outstanding provider cost must prevent reserving the same allowance");
    assert!(f.host.assistant_tasks.list(None).unwrap().is_empty(),"{kind}: refusal must not create a proposal or queued task");
    f.host.change_assistant(&f.input.assistant_id,|assistant| {
        if kind=="reply" {assistant.events.iter_mut().find(|event|event.id==f.input.source_event_id).unwrap().state=EventState::Done;}
        else {assistant.tasks.iter_mut().find(|task|task.id=="inflight-helper").unwrap().status=crate::personal::TaskStatus::Done;}
        assistant.add_cost(crate::personal::CostEntry {at:crate::personal::now(),purpose:kind.into(),kind:"text".into(),source:crate::personal::CostSource::Reported,micros:Some(5_000),input_tokens:None,output_tokens:None,bytes_out:0,endpoint:"fixture".into()});
        Ok(())
    }).unwrap();
    input.expected_revision=f.host.personal_get(&input.assistant_id).unwrap().revision;
    let receipt=f._runtime.block_on(f.host.call_assuming_verified_ui_for_test(crate::command::Command::PersonalProjectDelegateUi {input})).unwrap();
    let queued=task(&f,&receipt);
    assert_eq!(queued.result_data.as_ref().unwrap()["spendLimitMicros"],45_000);
    assert_eq!(wait_for(&f,&queued.id).status,TaskStatus::ReadyForReview);
    let assistant=f.host.personal_get(&f.input.assistant_id).unwrap();
    assert_eq!(assistant.costs.len(),1);assert_eq!(assistant.budget.daily_limit_micros,Some(50_000));
    assert!(!assistant.messages.iter().any(|message|message.kind=="approval"));
}

#[test]
fn ui_delegation_waits_for_inflight_reply_cost_before_reserving_daily_budget() {
    check_ui_delegation_waits_for_inflight_cost("reply");
}

#[test]
fn ui_delegation_waits_for_inflight_helper_cost_before_reserving_daily_budget() {
    check_ui_delegation_waits_for_inflight_cost("helper");
}

#[test]
fn held_standing_delegation_resumes_on_personal_worker_wake_without_manual_retry() {
    let f=fixture(Access::Full,ProjectTools::Full,Some(4));
    f.host.change_assistant(&f.input.assistant_id,|assistant| {assistant.budget.daily_limit_micros=Some(50_000);assistant.budget.unknown_cost_ok=true;Ok(())}).unwrap();
    let mut input=f.input.clone();input.expected_revision=f.host.personal_get(&input.assistant_id).unwrap().revision;
    let receipt=f.host.prepare_personal_delegation(input).unwrap();let queued=task(&f,&receipt);
    f.host.change_assistant(&f.input.assistant_id,|assistant| {assistant.events.iter_mut().find(|event|event.id==f.input.source_event_id).unwrap().state=EventState::Processing;Ok(())}).unwrap();
    f.host.redispatch_recovered_queued().unwrap();
    let held=f.host.assistant_tasks.get(&queued.id).unwrap().unwrap();
    assert_eq!(held.status,TaskStatus::Queued);assert!(held.attempts.is_empty());
    assert!(held.result.as_deref().is_some_and(|reason|reason.contains("record its cost")));
    f.host.change_assistant(&f.input.assistant_id,|assistant| {assistant.events.iter_mut().find(|event|event.id==f.input.source_event_id).unwrap().state=EventState::Done;Ok(())}).unwrap();
    f.host.start_personal_worker_with(crate::personal_worker::WorkerTools::real(f.host.data_dir())).unwrap();
    let finished=wait_for(&f,&queued.id);
    assert_eq!(finished.status,TaskStatus::ReadyForReview,"{:?}",finished.result);
    assert_eq!(finished.attempts.len(),1);
}

#[test]
fn without_a_saved_limit_a_queued_delegation_runs_during_a_reply() {
    let f=fixture(Access::Full,ProjectTools::Full,Some(4));
    let receipt=f.host.prepare_personal_delegation(f.input.clone()).unwrap();
    let queued=task(&f,&receipt);
    assert_eq!(queued.status,TaskStatus::Queued);assert!(queued.result_data.as_ref().unwrap()["spendLimitMicros"].is_null());
    f.host.change_assistant(&f.input.assistant_id,|assistant| {assistant.events.iter_mut().find(|event|event.id==f.input.source_event_id).unwrap().state=EventState::Processing;Ok(())}).unwrap();
    f.host.redispatch_recovered_queued().unwrap();
    let finished=wait_for(&f,&queued.id);
    assert_eq!(finished.status,TaskStatus::ReadyForReview,"{:?}",finished.result);
    assert_eq!(finished.attempts.len(),1);
}

#[test]
fn changing_the_daily_limit_keeps_queued_work_that_still_fits_and_stops_work_that_does_not() {
    let f=fixture(Access::Full,ProjectTools::Full,Some(4));
    let limit=|micros:Option<u64>| {f.host.change_assistant(&f.input.assistant_id,|a| {a.budget.daily_limit_micros=micros;a.budget.unknown_cost_ok=true;Ok(())}).unwrap();};
    limit(Some(50_000));
    let mut input=f.input.clone();input.expected_revision=f.host.personal_get(&input.assistant_id).unwrap().revision;
    let queued=task(&f,&f.host.prepare_personal_delegation(input).unwrap());
    f.host.validate_standing_delegation(&queued).unwrap();
    limit(Some(80_000));
    f.host.validate_standing_delegation(&queued).expect("a higher limit still fits it");
    limit(None);
    f.host.validate_standing_delegation(&queued).expect("no limit holds nothing");
    limit(Some(40_000));
    assert!(f.host.validate_standing_delegation(&queued).unwrap_err().contains("no longer fits"));
}

#[test]
fn verified_ui_full_proposal_never_dispatches_and_replays_stably() {
    let f=fixture(Access::Full,ProjectTools::Full,Some(4));
    let mut input=f.input.clone();input.source_event_id.clear();input.delegation_id="ui-proposal".into();
    let command=||crate::command::Command::PersonalProjectProposeUi {input:input.clone()};
    let receipt=f._runtime.block_on(f.host.call_assuming_verified_ui_for_test(command())).unwrap();
    assert_eq!(receipt["status"],"proposed");assert_eq!(receipt["standingTrust"],false);
    assert_eq!(f._runtime.block_on(f.host.call_assuming_verified_ui_for_test(command())).unwrap(),receipt);
    let recovered=Host::try_new(HostPaths {data:f.base.join("data"),downloads:None},f._runtime.handle().clone()).unwrap();
    assert_eq!(f._runtime.block_on(recovered.call_assuming_verified_ui_for_test(command())).unwrap(),receipt);
    recovered.redispatch_recovered_queued().unwrap();
    assert!(recovered.assistant_tasks.get(receipt["taskId"].as_str().unwrap()).unwrap().unwrap().attempts.is_empty());
    f.host.redispatch_recovered_queued().unwrap();
    let proposed=task(&f,&receipt);
    assert_eq!(proposed.status,TaskStatus::Proposed);assert!(proposed.attempts.is_empty());
    assert!(proposed.execution_thread_id.is_none());assert_eq!(f.host.assistant_tasks.list(None).unwrap().len(),1);
}

#[test]
fn proposal_command_refuses_reusing_executable_standing_receipt() {
    let f=fixture(Access::Full,ProjectTools::Full,Some(4));
    // Save ordinary Full authority without redispatch, then retry proposal-only admission.
    let receipt=f.host.prepare_personal_delegation(f.input.clone()).unwrap();
    assert_eq!(receipt["standingTrust"],true);
    assert!(f.host.prepare_personal_delegation_internal(f.input.clone(),None,true,None).unwrap_err().contains("executable"));
    let queued=task(&f,&receipt);assert_eq!(queued.status,TaskStatus::Queued);assert!(queued.attempts.is_empty());
}

/// The chat messages about one job.
fn reports(f: &Fixture, id: &str) -> Vec<String> {
    f.host.personal_get(&f.input.assistant_id).unwrap().messages.iter()
        .filter(|message| message.task_id.as_deref() == Some(id))
        .map(|message| message.text.clone()).collect()
}

fn commit_files(f: &Fixture, files: &[(&str, &str)]) {
    let root = std::path::Path::new(&f.input.project.cwd);
    for (name, text) in files { std::fs::write(root.join(name), text).unwrap(); }
    for args in [vec!["add", "."], vec!["commit", "-qm", "more"]] {
        assert!(crate::project_process::fixture_git_command().current_dir(root).args(args).status().unwrap().success());
    }
}

fn start_full_job(f: &Fixture) -> AssistantTask {
    let receipt = f.host.prepare_personal_delegation(f.input.clone()).unwrap();
    let queued = task(f, &receipt);
    f.host.redispatch_recovered_queued().unwrap();
    wait_for(f, &queued.id)
}

fn failed_to_start(f: &Fixture) -> AssistantTask {
    std::fs::remove_dir_all(std::path::Path::new(&f.input.project.cwd).join(".git")).unwrap();
    let failed = start_full_job(f);
    assert_eq!(failed.status, TaskStatus::Failed, "{:?}", failed.result);
    assert!(failed.attempts.is_empty());
    failed
}

#[test]
fn job_that_fails_before_starting_is_reported_once() {
    let f = fixture(Access::Full, ProjectTools::Full, Some(4));
    let failed = failed_to_start(&f);
    f.host.reconcile_delegation_results().unwrap();
    f.host.reconcile_delegation_results().unwrap();
    let restarted = Host::try_new(HostPaths {data: f.base.join("data"), downloads: None}, f._runtime.handle().clone()).unwrap();
    restarted.reconcile_delegation_results().unwrap();
    let said = reports(&f, &failed.id);
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].starts_with("I couldn't start **Please fix login in this project**. "), "{said:?}");
    assert!(said[0].contains("Delegated editing requires a Git checkout"), "{said:?}");
}

#[test]
fn job_that_needs_setup_is_reported() {
    let f = fixture(Access::Full, ProjectTools::Full, Some(4));
    commit_files(&f, &[("package.json", r#"{"name":"held","version":"1.0.0"}"#), ("yarn.lock", "")]);
    let held = start_full_job(&f);
    assert_eq!(held.status, TaskStatus::NeedsYou, "{:?}", held.result);
    f.host.reconcile_delegation_results().unwrap();
    let said = reports(&f, &held.id);
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].contains("needs you before it can start. "), "{said:?}");
    assert!(said[0].ends_with(" Open the task to continue."), "{said:?}");
}

#[test]
fn second_failed_start_is_reported_again() {
    let f = fixture(Access::Full, ProjectTools::Full, Some(4));
    let failed = failed_to_start(&f);
    f.host.reconcile_delegation_results().unwrap();
    let mut data = failed.result_data.clone().unwrap();
    data["startProblem"] = json!({"atMs": data["startProblem"]["atMs"].as_u64().unwrap_or(0) + 1000, "reason": "Again."});
    f.host.assistant_tasks.set_result_data(&failed.id, failed.revision, &failed.owner, Some(data)).unwrap();
    f.host.reconcile_delegation_results().unwrap();
    assert_eq!(reports(&f, &failed.id).len(), 2);
}

#[test]
fn a_job_cancelled_before_launch_is_reported() {
    let f = fixture(Access::Full, ProjectTools::Full, Some(4));
    let receipt = f.host.prepare_personal_delegation(f.input.clone()).unwrap();
    let id = task(&f, &receipt).id;
    f.host.change_assistant(&f.input.assistant_id, |a| { a.profile.as_mut().unwrap().access = Access::Ask; Ok(()) }).unwrap();
    f.host.redispatch_recovered_queued().unwrap();
    f.host.redispatch_recovered_queued().unwrap();
    assert_eq!(f.host.assistant_tasks.get(&id).unwrap().unwrap().status, TaskStatus::Cancelled);
    let said = reports(&f, &id);
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(said[0].starts_with("I didn't start **Please fix login in this project**. "), "{said:?}");
}

/// An approved Ask job whose dispatch is still waiting for the checkout when
/// the project's tools are turned off.
fn approved_then_refused(f: &Fixture) -> AssistantTask {
    let gate = f.host.checkout_gate(std::path::Path::new(&f.input.project.cwd));
    let blocker = f._runtime.block_on(gate.acquire("test-blocker", Default::default())).unwrap();
    let receipt = f.host.prepare_personal_delegation(f.input.clone()).unwrap();
    let proposed = task(f, &receipt);
    f._runtime.block_on(f.host.assistant_task_action(crate::assistant_service::AssistantActionInput {
        task_id: proposed.id.clone(), revision: proposed.revision, owner: proposed.owner.clone(),
        action: "approve".into(), mode: None, text: None, destination: proposed.destination.clone(),
        new_worker_profiles: vec![], checks: None, spend_limit_micros: None,
    })).unwrap();
    set_tools(f, ProjectTools::Off);
    drop(blocker);
    let deadline = Instant::now() + Duration::from_secs(60);
    while f.host.assistant_runs.lock().unwrap().contains_key(&proposed.id) {
        assert!(Instant::now() < deadline, "the dispatch never gave up");
        std::thread::sleep(Duration::from_millis(5));
    }
    f.host.assistant_tasks.get(&proposed.id).unwrap().unwrap()
}

fn set_tools(f: &Fixture, tools: ProjectTools) {
    f.host.change_assistant(&f.input.assistant_id, |a| { a.projects[0].tools = tools; Ok(()) }).unwrap();
}

#[test]
fn approved_job_that_cannot_start_is_reported_once() {
    let f = fixture(Access::Ask, ProjectTools::Full, Some(4));
    let queued = approved_then_refused(&f);
    assert_eq!(queued.status, TaskStatus::Queued, "{:?}", queued.result);
    f.host.redispatch_recovered_queued().unwrap();
    let marked = f.host.assistant_tasks.get(&queued.id).unwrap().unwrap();
    f.host.redispatch_recovered_queued().unwrap();
    f.host.redispatch_recovered_queued().unwrap();
    let said = reports(&f, &queued.id);
    assert_eq!(said, vec!["**Please fix login in this project** can't start yet. Project delegation is no longer enabled.".to_owned()]);
    assert_eq!(f.host.assistant_tasks.get(&queued.id).unwrap().unwrap(), marked, "an unchanged problem is not saved again");
}

#[test]
fn a_reported_job_that_later_starts_says_nothing_stale() {
    let f = fixture(Access::Ask, ProjectTools::Full, Some(4));
    let queued = approved_then_refused(&f);
    f.host.redispatch_recovered_queued().unwrap();
    set_tools(&f, ProjectTools::Full);
    f.host.redispatch_recovered_queued().unwrap();
    let finished = wait_for(&f, &queued.id);
    assert_eq!(finished.status, TaskStatus::ReadyForReview, "{:?}", finished.result);
    assert!(finished.result_data.as_ref().unwrap().get("startProblem").is_none());
    assert_eq!(reports(&f, &queued.id).iter().filter(|text| text.contains("can't start")).count(), 1);
}

#[test]
fn a_held_paused_or_cancelled_job_is_not_reported_as_unable_to_start() {
    for change in ["assistant", "pause", "cancel", "announcement"] {
        let f = fixture(Access::Ask, ProjectTools::Full, Some(4));
        let queued = approved_then_refused(&f);
        if change == "assistant" {
            f.host.change_assistant(&f.input.assistant_id, |a| { a.paused = true; Ok(()) }).unwrap();
        } else if change == "announcement" {
            f.host.assistant_tasks.set_announcement_gate(&queued.id, crate::assistant_tasks::AnnouncementGate {
                announcement_id: "held".into(), assistant_id: f.input.assistant_id.clone(),
                source_event_id: f.input.source_event_id.clone(), message_id: None, released_at_ms: None,
            }).unwrap();
        } else {
            let desired = if change == "pause" { DesiredState::Paused } else { DesiredState::Cancelled };
            f.host.assistant_tasks.control(&queued.id, queued.revision, &queued.owner, desired, None).unwrap();
        }
        f.host.redispatch_recovered_queued().unwrap();
        assert!(reports(&f, &queued.id).is_empty(), "{change}");
        assert!(f.host.assistant_tasks.get(&queued.id).unwrap().unwrap().result_data.unwrap().get("startProblem").is_none(), "{change}");
    }
}

#[test]
fn old_start_failures_stay_quiet() {
    let f = fixture(Access::Full, ProjectTools::Full, Some(4));
    let receipt = f.host.prepare_personal_delegation(f.input.clone()).unwrap();
    let queued = task(&f, &receipt);
    f.host.assistant_tasks.transition(&queued.id, queued.revision, &queued.owner, TaskStatus::Failed, Some("Old failure.".into())).unwrap();
    f.host.redispatch_recovered_queued().unwrap();
    assert!(reports(&f, &queued.id).is_empty());
}

const TOOLS_OFF: &str = "Project delegation is no longer enabled.";

#[test]
fn a_refusal_that_cleared_before_the_save_writes_nothing() {
    let f = fixture(Access::Ask, ProjectTools::Full, Some(4));
    let queued = approved_then_refused(&f);
    set_tools(&f, ProjectTools::Full);
    assert_eq!(f.host.save_start_refusal(&queued, TOOLS_OFF), Ok(false));
    assert_eq!(f.host.assistant_tasks.get(&queued.id).unwrap().unwrap(), queued);
}

#[test]
fn a_refusal_judged_on_an_older_copy_writes_nothing() {
    let f = fixture(Access::Ask, ProjectTools::Full, Some(4));
    let queued = approved_then_refused(&f);
    let changed = f.host.assistant_tasks.set_result_data(&queued.id, queued.revision, &queued.owner, queued.result_data.clone()).unwrap();
    assert_eq!(f.host.save_start_refusal(&queued, TOOLS_OFF), Ok(false));
    assert_eq!(f.host.assistant_tasks.get(&queued.id).unwrap().unwrap(), changed);
    assert_eq!(f.host.save_start_refusal(&changed, TOOLS_OFF), Ok(true));
}

#[test]
fn a_dispatch_that_begins_while_the_save_waits_is_left_alone() {
    let f = fixture(Access::Ask, ProjectTools::Full, Some(4));
    let queued = approved_then_refused(&f);
    let saving = f.host.change_personal(|_| {
        let (host, judged) = (f.host.clone(), queued.clone());
        let saving = std::thread::spawn(move || host.save_start_refusal(&judged, TOOLS_OFF));
        // Long enough for the save to be waiting on the lock held here.
        std::thread::sleep(Duration::from_millis(300));
        f.host.assistant_runs.lock().unwrap().insert(queued.id.clone(), Arc::new(crate::assistant_service::AssistantRun::new()));
        Ok(saving)
    }).unwrap();
    assert_eq!(saving.join().unwrap(), Ok(false));
    assert_eq!(f.host.assistant_tasks.get(&queued.id).unwrap().unwrap(), queued);
}

/// Saves a note, as the person's own note action does.
fn save_note(host: &Host, id: &str) {
    let current = host.assistant_tasks.get(id).unwrap().unwrap();
    let mut data = current.result_data.clone().unwrap();
    data["queuedNotes"] = json!(["Keep the old login page."]);
    host.assistant_tasks.set_result_data(id, current.revision, &current.owner, Some(data)).unwrap();
}

fn at_step(host: &Arc<Host>, step: &'static str, run: impl FnOnce() + Send + 'static) {
    crate::assistant_service::DISPATCH_STEPS.lock().unwrap().insert((host.data_dir().to_path_buf(), step), Box::new(run));
}

fn queued_job(f: &Fixture, mode: TaskMode) -> AssistantTask {
    let receipt = f.host.prepare_personal_delegation(f.input.clone()).unwrap();
    let mut queued = task(f, &receipt);
    if mode == TaskMode::InPlace {
        let mut data = queued.result_data.clone().unwrap();
        data["mode"] = json!(mode);
        queued = f.host.assistant_tasks.set_result_data(&queued.id, queued.revision, &queued.owner, Some(data)).unwrap();
    }
    queued
}

/// An approved project job that no assistant handed out.
fn project_job(f: &Fixture) -> AssistantTask {
    let monitor = f.host.monitor_get("workspace").unwrap().unwrap();
    let owner = TaskOwner { workspace_id: monitor.workspace_id, cwd: monitor.cwd, host_id: monitor.host_id, conversation_id: monitor.conversation_id };
    let proposed = f.host.assistant_tasks.create_proposal(owner.clone(), "Fix login".into(), "Fix login".into()).unwrap();
    let queued = f.host.assistant_tasks.set_destination(&proposed.id, proposed.revision, &owner, f.input.destination.clone(), "Fix login".into()).unwrap();
    let mut data = queued.result_data.clone().unwrap();
    data["mode"] = json!(TaskMode::Isolated);
    f.host.assistant_tasks.set_result_data(&queued.id, queued.revision, &owner, Some(data)).unwrap()
}

/// Waits past the moment a dispatch gives up and leaves the job queued.
fn assert_finishes_with_the_note(f: &Fixture, id: &str, case: &str) {
    let finished = wait_for(f, id);
    let deadline = Instant::now() + Duration::from_secs(60);
    let finished = if finished.status == TaskStatus::Queued {
        loop {
            let task = f.host.assistant_tasks.get(id).unwrap().unwrap();
            if !matches!(task.status, TaskStatus::Queued | TaskStatus::Running) { break task }
            assert!(Instant::now() < deadline, "{case}: {task:?}");
            std::thread::sleep(Duration::from_millis(5));
        }
    } else { finished };
    assert_eq!(finished.status, TaskStatus::ReadyForReview, "{case}: {:?}", finished.result);
    assert_eq!(finished.attempts.len(), 1, "{case}");
    assert_eq!(finished.result_data.as_ref().unwrap()["queuedNotes"], json!(["Keep the old login page."]), "{case}");
    assert!(finished.result_data.as_ref().unwrap().get("startProblem").is_none(), "{case}");
}

#[test]
fn a_note_saved_between_the_start_check_and_its_return_is_kept() {
    for step in ["bind", "begin"] {
        for mode in [TaskMode::Isolated, TaskMode::InPlace] {
            let f = fixture(Access::Full, ProjectTools::Full, Some(4));
            let queued = queued_job(&f, mode);
            let (host, id) = (f.host.clone(), queued.id.clone());
            at_step(&f.host, step, move || {
                let inner = host.clone();
                at_step(&host, "checked", move || save_note(&inner, &id));
            });
            f.host.dispatch_queued(&queued).unwrap();
            assert_finishes_with_the_note(&f, &queued.id, &format!("{step} {mode:?}"));
        }
    }
}

#[test]
fn a_job_saved_just_before_the_dispatch_writes_is_tried_again() {
    for step in ["bound", "beginning"] {
        for mode in [TaskMode::Isolated, TaskMode::InPlace] {
            let f = fixture(Access::Full, ProjectTools::Full, Some(4));
            let queued = queued_job(&f, mode);
            let (host, id) = (f.host.clone(), queued.id.clone());
            at_step(&f.host, step, move || save_note(&host, &id));
            f.host.dispatch_queued(&queued).unwrap();
            assert_finishes_with_the_note(&f, &queued.id, &format!("{step} {mode:?}"));
            assert!(!reports(&f, &queued.id).iter().any(|text| text.contains("start")), "{step} {mode:?}");
        }
    }
}

#[test]
fn a_project_job_without_an_assistant_is_tried_again_too() {
    for step in ["bound", "beginning"] {
        let f = fixture(Access::Full, ProjectTools::Full, Some(4));
        let queued = project_job(&f);
        let (host, id) = (f.host.clone(), queued.id.clone());
        at_step(&f.host, step, move || save_note(&host, &id));
        f.host.dispatch_queued(&queued).unwrap();
        assert_finishes_with_the_note(&f, &queued.id, step);
    }
}

/// Saves the job every time a dispatch is about to write it, noting when.
fn keep_saving(host: Arc<Host>, id: String, tries: Arc<std::sync::Mutex<Vec<Instant>>>, on: Arc<std::sync::atomic::AtomicBool>) {
    at_step(&host.clone(), "bound", move || {
        if !on.load(Ordering::SeqCst) { return }
        tries.lock().unwrap().push(Instant::now());
        save_note(&host, &id);
        keep_saving(host, id, tries, on);
    });
}

#[test]
fn a_save_that_keeps_failing_is_tried_again_with_growing_pauses() {
    use crate::assistant_service::moved_start_pause;
    assert_eq!([1, 2, 3, 10, 40].map(|tries| moved_start_pause(tries).as_millis()), [100, 200, 400, 51_200, 51_200]);
    let f = fixture(Access::Full, ProjectTools::Full, Some(4));
    let queued = queued_job(&f, TaskMode::InPlace);
    let tries = Arc::new(std::sync::Mutex::new(Vec::new()));
    let on = Arc::new(std::sync::atomic::AtomicBool::new(true));
    keep_saving(f.host.clone(), queued.id.clone(), tries.clone(), on.clone());
    f.host.dispatch_queued(&queued).unwrap();
    let deadline = Instant::now() + Duration::from_secs(60);
    while tries.lock().unwrap().len() < 4 {
        assert!(Instant::now() < deadline, "{} tries", tries.lock().unwrap().len());
        std::thread::sleep(Duration::from_millis(5));
    }
    on.store(false, Ordering::SeqCst);
    for (index, pair) in tries.lock().unwrap().windows(2).enumerate() {
        let pause = moved_start_pause(index as u32 + 1);
        assert!(pair[1] - pair[0] >= pause, "try {} came after {:?}", index + 2, pair[1] - pair[0]);
    }
    assert_finishes_with_the_note(&f, &queued.id, "after the saves stop");
    assert!(f.host.assistant_moved_starts.lock().unwrap().is_empty());
}

#[test]
fn a_project_job_without_an_assistant_does_not_need_the_personal_file() {
    for (case, expected) in [("no git", TaskStatus::Failed), ("setup", TaskStatus::NeedsYou)] {
        let f = fixture(Access::Full, ProjectTools::Full, Some(4));
        if case == "setup" {
            commit_files(&f, &[("package.json", r#"{"name":"held","version":"1.0.0"}"#), ("yarn.lock", "")]);
        } else {
            std::fs::remove_dir_all(std::path::Path::new(&f.input.project.cwd).join(".git")).unwrap();
        }
        let queued = project_job(&f);
        std::fs::write(f.host.store().folder().join("personal-assistants.json.protected-fixture"), "not json").unwrap();
        assert!(f.host.store().personal().is_err());
        f.host.dispatch_queued(&queued).unwrap();
        let deadline = Instant::now() + Duration::from_secs(60);
        while f.host.assistant_runs.lock().unwrap().contains_key(&queued.id) {
            assert!(Instant::now() < deadline, "{case}");
            std::thread::sleep(Duration::from_millis(5));
        }
        let after = f.host.assistant_tasks.get(&queued.id).unwrap().unwrap();
        assert_eq!(after.status, expected, "{case}: {:?}", after.result);
        assert!(after.result.is_some(), "{case}");
    }
}

#[test]
fn a_job_saved_during_its_cancellation_does_not_stop_the_other_jobs() {
    let f = fixture(Access::Full, ProjectTools::Full, Some(4));
    let first = queued_job(&f, TaskMode::Isolated);
    let mut input = f.input.clone();
    input.delegation_id = "second".into();
    input.expected_revision = f.host.personal_get(&input.assistant_id).unwrap().revision;
    let second = task(&f, &f.host.prepare_personal_delegation(input).unwrap());
    f.host.change_assistant(&f.input.assistant_id, |a| { a.profile.as_mut().unwrap().access = Access::Ask; Ok(()) }).unwrap();
    let order: Vec<_> = f.host.assistant_tasks.list(None).unwrap().into_iter().map(|task| task.id).collect();
    assert_eq!(order.len(), 2);
    let (host, id) = (f.host.clone(), order[0].clone());
    at_step(&f.host, "cancel", move || save_note(&host, &id));
    f.host.redispatch_recovered_queued().unwrap();
    let status = |id: &str| f.host.assistant_tasks.get(id).unwrap().unwrap().status;
    assert_eq!(status(&order[1]), TaskStatus::Cancelled);
    f.host.redispatch_recovered_queued().unwrap();
    assert_eq!(status(&first.id), TaskStatus::Cancelled);
    assert_eq!(status(&second.id), TaskStatus::Cancelled);
}

/// Waits for something the retry timer does.
fn soon(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Holds the host in an update's sealed window, once nothing else is admitted.
fn seal_for_update(f: &Fixture) {
    soon("an idle host", || {
        let now = crate::maintenance::now_ms();
        f.host.maintenance.try_begin("update".into(), now + 60_000, now, || Ok(())).is_ok()
    });
}

/// Takes the standing authority away, so the next pass cancels the job.
fn take_full_access_away(f: &Fixture) {
    f.host.change_assistant(&f.input.assistant_id, |a| { a.profile.as_mut().unwrap().access = Access::Ask; Ok(()) }).unwrap();
}

#[test]
fn a_retry_due_during_maintenance_waits_until_it_ends() {
    let f = fixture(Access::Full, ProjectTools::Full, Some(4));
    let queued = queued_job(&f, TaskMode::Isolated);
    take_full_access_away(&f);
    seal_for_update(&f);
    f.host.retry_moved_start(queued.id.clone());
    std::thread::sleep(Duration::from_millis(800));
    assert_eq!(f.host.assistant_tasks.get(&queued.id).unwrap().unwrap(), queued);
    assert!(reports(&f, &queued.id).is_empty());
    f.host.maintenance.cancel("update").unwrap();
    soon("the retry after maintenance", || f.host.assistant_tasks.get(&queued.id).unwrap().unwrap().status == TaskStatus::Cancelled);
}

#[test]
fn a_job_that_is_no_longer_waiting_has_no_retry_count() {
    for case in ["cancelled", "failed", "needs you", "purged", "timer finds nothing"] {
        let f = fixture(Access::Full, ProjectTools::Full, Some(4));
        match case {
            "failed" => std::fs::remove_dir_all(std::path::Path::new(&f.input.project.cwd).join(".git")).unwrap(),
            "needs you" => commit_files(&f, &[("package.json", r#"{"name":"held","version":"1.0.0"}"#), ("yarn.lock", "")]),
            _ => {}
        }
        let queued = queued_job(&f, TaskMode::Isolated);
        f.host.retry_moved_start(queued.id.clone());
        let ledger = &f.host.assistant_tasks;
        let cancel = || ledger.transition(&queued.id, queued.revision, &queued.owner, TaskStatus::Cancelled, None).unwrap();
        match case {
            "cancelled" => {
                owner_cancel(&f, &queued);
                assert_eq!(f.host.moved_start_tries(&queued.id), None, "{case}");
            }
            "purged" => {
                let cancelled = cancel();
                ledger.purge_exact(&[(queued.id.clone(), cancelled.revision, queued.owner.clone())], None).unwrap();
                f.host.assistant_changed("workspace");
                assert_eq!(f.host.moved_start_tries(&queued.id), None, "{case}");
            }
            "timer finds nothing" => { cancel(); }
            _ => {}
        }
        soon(case, || f.host.moved_start_tries(&queued.id).is_none());
    }
}

fn owner_cancel(f: &Fixture, task: &AssistantTask) {
    f._runtime.block_on(f.host.assistant_task_action(crate::assistant_service::AssistantActionInput {
        task_id: task.id.clone(), revision: task.revision, owner: task.owner.clone(),
        action: "cancel".into(), mode: None, text: None, destination: None,
        new_worker_profiles: vec![], checks: None, spend_limit_micros: None,
    })).unwrap();
}

#[test]
fn one_job_has_one_retry_timer() {
    let f = fixture(Access::Full, ProjectTools::Full, Some(4));
    let queued = queued_job(&f, TaskMode::Isolated);
    seal_for_update(&f);
    f.host.retry_moved_start(queued.id.clone());
    f.host.retry_moved_start(queued.id.clone());
    assert_eq!(f.host.moved_start_tries(&queued.id), Some(1));
    f.host.maintenance.cancel("update").unwrap();
    assert_eq!(wait_for(&f, &queued.id).status, TaskStatus::ReadyForReview);
}

fn started_lines(f: &Fixture) -> usize {
    f.host.room_state("worker-chat".into()).unwrap()["snapshot"]["transcript"].as_array().unwrap().iter()
        .filter(|message| message["text"].as_str().is_some_and(|text| text.starts_with("Task started:")))
        .count()
}

#[test]
fn a_retried_job_posts_its_started_line_once() {
    for step in ["bound", "beginning"] {
        for mode in [TaskMode::Isolated, TaskMode::InPlace] {
            let f = fixture(Access::Full, ProjectTools::Full, Some(4));
            let queued = queued_job(&f, mode);
            let (host, id) = (f.host.clone(), queued.id.clone());
            at_step(&f.host, step, move || save_note(&host, &id));
            f.host.dispatch_queued(&queued).unwrap();
            assert_finishes_with_the_note(&f, &queued.id, &format!("{step} {mode:?}"));
            soon("the line", || started_lines(&f) > 0 || !f.host.assistant_runs.lock().unwrap().contains_key(&queued.id));
            assert_eq!(started_lines(&f), 1, "{step} {mode:?}");
        }
    }
}

#[test]
fn a_job_whose_started_line_was_claimed_does_not_post_it_again() {
    let f = fixture(Access::Full, ProjectTools::Full, Some(4));
    let queued = queued_job(&f, TaskMode::Isolated);
    let mut data = queued.result_data.clone().unwrap();
    data["sourceLinkPosted"] = json!(true);
    let queued = f.host.assistant_tasks.set_result_data(&queued.id, queued.revision, &queued.owner, Some(data)).unwrap();
    f.host.dispatch_queued(&queued).unwrap();
    assert_eq!(wait_for(&f, &queued.id).status, TaskStatus::ReadyForReview);
    assert_eq!(started_lines(&f), 0);
}

const CHECKOUT_WAIT: &str = "**Please fix login in this project** can't start yet. Something else is using this project.";

#[test]
fn a_job_waiting_for_the_checkout_says_so_once_and_then_starts() {
    for mode in [TaskMode::InPlace, TaskMode::Isolated] {
        let f = fixture(Access::Full, ProjectTools::Full, Some(4));
        let root = std::path::Path::new(&f.input.project.cwd);
        let hold = |host: &Host| f._runtime.block_on(host.checkout_gate(root).acquire("test-blocker", Default::default())).unwrap();
        let blocker = hold(&f.host);
        f.host.checkout_wait_notice_ms.store(50, Ordering::SeqCst);
        let queued = queued_job(&f, mode);
        f.host.redispatch_recovered_queued().unwrap();
        soon("the wait to be reported", || !reports(&f, &queued.id).is_empty());
        std::thread::sleep(Duration::from_millis(200));
        f.host.redispatch_recovered_queued().unwrap();
        let waiting = f.host.assistant_tasks.get(&queued.id).unwrap().unwrap();
        assert_eq!((waiting.status, waiting.attempts.len()), (TaskStatus::Queued, 0));
        assert_eq!(reports(&f, &queued.id), vec![CHECKOUT_WAIT.to_owned()], "{mode:?}");

        // The service restarts while the job still waits. Paused, so its own
        // first pass can't take the checkout before the blocker does.
        f.host.change_assistant(&f.input.assistant_id, |a| { a.paused = true; Ok(()) }).unwrap();
        let restarted = Host::try_new(HostPaths {data: f.base.join("data"), downloads: None}, f._runtime.handle().clone()).unwrap();
        let blocker_again = hold(&restarted);
        restarted.change_assistant(&f.input.assistant_id, |a| { a.paused = false; Ok(()) }).unwrap();
        restarted.checkout_wait_notice_ms.store(50, Ordering::SeqCst);
        restarted.redispatch_recovered_queued().unwrap();
        std::thread::sleep(Duration::from_millis(400));
        restarted.redispatch_recovered_queued().unwrap();
        let still = restarted.assistant_tasks.get(&queued.id).unwrap().unwrap();
        assert_eq!(still.result_data.as_ref().unwrap()["startProblem"], waiting.result_data.as_ref().unwrap()["startProblem"], "{mode:?}");
        assert_eq!(reports(&f, &queued.id), vec![CHECKOUT_WAIT.to_owned()], "{mode:?} after a restart");

        drop(blocker_again);
        let deadline = Instant::now() + Duration::from_secs(60);
        let finished = loop {
            let task = restarted.assistant_tasks.get(&queued.id).unwrap().unwrap();
            if !matches!(task.status, TaskStatus::Queued | TaskStatus::Running) { break task }
            assert!(Instant::now() < deadline, "{mode:?}: {task:?}");
            std::thread::sleep(Duration::from_millis(5));
        };
        assert_eq!(finished.status, TaskStatus::ReadyForReview, "{mode:?}: {:?}", finished.result);
        assert!(finished.result_data.as_ref().unwrap().get("startProblem").is_none(), "{mode:?}");
        // The first host stands in for the stopped service, so its wait never ends.
        f.host.assistant_runs.lock().unwrap().get(&queued.id).unwrap().stop.store(true, Ordering::SeqCst);
        drop(blocker);
    }
}

#[test]
fn a_short_or_paused_wait_for_the_checkout_says_nothing() {
    for paused in [false, true] {
        let f = fixture(Access::Full, ProjectTools::Full, Some(4));
        let gate = f.host.checkout_gate(std::path::Path::new(&f.input.project.cwd));
        let blocker = f._runtime.block_on(gate.acquire("test-blocker", Default::default())).unwrap();
        if paused { f.host.checkout_wait_notice_ms.store(500, Ordering::SeqCst); }
        let queued = queued_job(&f, TaskMode::InPlace);
        f.host.dispatch_queued(&queued).unwrap();
        // A pause before this would end the dispatch at its first check, and
        // the personal worker that tries again does not run here.
        soon("the dispatch to wait for the checkout", || gate.queued() == 1);
        if paused { f.host.change_assistant(&f.input.assistant_id, |a| { a.paused = true; Ok(()) }).unwrap(); }
        std::thread::sleep(Duration::from_millis(1_200));
        assert!(reports(&f, &queued.id).is_empty(), "paused={paused}");
        if paused {
            // It is said once the assistant runs again and the wait goes on.
            f.host.change_assistant(&f.input.assistant_id, |a| { a.paused = false; Ok(()) }).unwrap();
            soon("the wait to be reported", || !reports(&f, &queued.id).is_empty());
        }
        f.host.assistant_runs.lock().unwrap().get(&queued.id).unwrap().stop.store(true, Ordering::SeqCst);
        drop(blocker);
    }
}

/// An approved job the person has been told is waiting for the checkout. The
/// other work holds it until the lease is dropped.
fn told_to_wait(f: &Fixture) -> (AssistantTask, apex_core::WriteLease) {
    let blocker = hold_checkout(f, &f.host);
    f.host.checkout_wait_notice_ms.store(50, Ordering::SeqCst);
    let receipt = f.host.prepare_personal_delegation(f.input.clone()).unwrap();
    let proposed = task(f, &receipt);
    act(f, &proposed, "approve");
    soon("the wait to be reported", || reports(f, &proposed.id).len() == 1);
    (f.host.assistant_tasks.get(&proposed.id).unwrap().unwrap(), blocker)
}

fn hold_checkout(f: &Fixture, host: &Host) -> apex_core::WriteLease {
    f._runtime.block_on(host.checkout_gate(std::path::Path::new(&f.input.project.cwd)).acquire("test-blocker", Default::default())).unwrap()
}

fn act(f: &Fixture, task: &AssistantTask, action: &str) -> AssistantTask {
    f._runtime.block_on(f.host.assistant_task_action(crate::assistant_service::AssistantActionInput {
        task_id: task.id.clone(), revision: task.revision, owner: task.owner.clone(),
        action: action.into(), mode: None, text: None, destination: task.destination.clone(),
        new_worker_profiles: vec![], checks: None, spend_limit_micros: None,
    })).unwrap()
}

/// Stops a job and sets it going again while the checkout is still in use.
fn a_wait_after(stop: &str, go: &str) {
    let f = fixture(Access::Ask, ProjectTools::Full, Some(4));
    let (waiting, blocker) = told_to_wait(&f);
    let stopped = act(&f, &waiting, stop);
    assert!(stopped.result_data.as_ref().unwrap().get("startProblem").is_none(), "{stop}");
    f.host.checkout_wait_notice_ms.store(1_000, Ordering::SeqCst);
    let again = act(&f, &stopped, go);
    assert_eq!(again.status, TaskStatus::Queued);
    assert!(again.result_data.as_ref().unwrap().get("startProblem").is_none(), "{go}");
    soon("the new wait to be reported", || reports(&f, &waiting.id).len() == 2);
    assert_eq!(reports(&f, &waiting.id), vec![CHECKOUT_WAIT.to_owned(); 2]);
    drop(blocker);
    assert_eq!(wait_for(&f, &waiting.id).status, TaskStatus::ReadyForReview);
}

#[test]
fn a_wait_after_cancel_and_retry_is_reported_again() { a_wait_after("cancel", "retry"); }

#[test]
fn a_wait_after_pause_and_resume_is_reported_again() { a_wait_after("pause", "resume"); }

#[test]
fn a_wait_interrupted_by_another_start_problem_is_reported_once() {
    let f = fixture(Access::Ask, ProjectTools::Full, Some(4));
    let (waiting, _blocker) = told_to_wait(&f);
    // The service restarts while the project's tools are off for a moment.
    set_tools(&f, ProjectTools::Off);
    let restarted = Host::try_new(HostPaths {data: f.base.join("data"), downloads: None}, f._runtime.handle().clone()).unwrap();
    let blocker = hold_checkout(&f, &restarted);
    restarted.checkout_wait_notice_ms.store(50, Ordering::SeqCst);
    let reason = || restarted.assistant_tasks.get(&waiting.id).unwrap().unwrap().result_data.unwrap()["startProblem"]["reason"].clone();
    restarted.redispatch_recovered_queued().unwrap();
    assert_eq!(reason(), TOOLS_OFF);
    restarted.change_assistant(&f.input.assistant_id, |a| { a.projects[0].tools = ProjectTools::Full; Ok(()) }).unwrap();
    restarted.redispatch_recovered_queued().unwrap();
    soon("the wait to be shown again", || reason() == crate::assistant_service::CHECKOUT_BUSY);
    restarted.reconcile_delegation_results().unwrap();
    let said = reports(&f, &waiting.id);
    assert_eq!(said, vec![CHECKOUT_WAIT.to_owned(), format!("**Please fix login in this project** can't start yet. {TOOLS_OFF}")]);
    for host in [&f.host, &restarted] {
        host.assistant_runs.lock().unwrap().get(&waiting.id).unwrap().stop.store(true, Ordering::SeqCst);
    }
    drop(blocker);
}

#[test]
fn a_wait_after_the_checkout_was_acquired_is_reported_again() {
    let f = fixture(Access::Ask, ProjectTools::Full, Some(4));
    let (waiting, blocker) = told_to_wait(&f);
    // It gets the checkout, but may not start while the assistant is paused.
    let pause = |paused| f.host.change_assistant(&f.input.assistant_id, |a| { a.paused = paused; Ok(()) }).unwrap();
    pause(true);
    drop(blocker);
    soon("the dispatch to give up", || !f.host.assistant_runs.lock().unwrap().contains_key(&waiting.id));
    let held = f.host.assistant_tasks.get(&waiting.id).unwrap().unwrap();
    assert_eq!((held.status, held.attempts.len()), (TaskStatus::Queued, 0));
    let blocker = hold_checkout(&f, &f.host);
    pause(false);
    f.host.redispatch_recovered_queued().unwrap();
    soon("the new wait to be reported", || reports(&f, &waiting.id).len() == 2);
    drop(blocker);
    let finished = wait_for(&f, &waiting.id);
    assert_eq!(finished.status, TaskStatus::ReadyForReview, "{:?}", finished.result);
    assert!(finished.result_data.unwrap().get("checkoutWaitAtMs").is_none());
}

#[test]
fn a_start_problem_ends_as_a_sentence() {
    let f = fixture(Access::Full, ProjectTools::Full, Some(4));
    let mut job = queued_job(&f, TaskMode::Isolated);
    job.status = TaskStatus::NeedsYou;
    let said = |reason: &str| crate::personal_worker::delegation_reports::start_report(&job, reason);
    for (reason, shown) in [
        ("npm ci failed", "npm ci failed."),
        ("fatal: bad object (exit 128)\n", "fatal: bad object (exit 128)."),
        ("It stopped.", "It stopped."),
        ("Which one?", "Which one?"),
        ("Git said \"no.\"", "Git said \"no.\""),
    ] {
        assert_eq!(said(reason), format!("**Please fix login in this project** needs you before it can start. {shown} Open the task to continue."));
    }
}

#[test]
fn a_worker_gets_full_access_only_when_nothing_it_could_do_is_always_asked_about() {
    use crate::alfred::policy::Ask;
    for (list,access) in [(vec![],Access::Full),(vec![Ask::Tidy,Ask::Deck],Access::Full),(vec![Ask::Commands],Access::Edits),(vec![Ask::Files],Access::Ask)] {
        let f=fixture(Access::Full,ProjectTools::Full,Some(4));
        f.host.change_assistant(&f.input.assistant_id,|a|{a.policy.as_mut().unwrap().always_ask=list.clone();Ok(())}).unwrap();
        let mut input=f.input.clone();input.expected_revision=f.host.personal_get(&input.assistant_id).unwrap().revision;
        let receipt=f.host.prepare_personal_delegation(input).unwrap();
        f.host.redispatch_recovered_queued().unwrap();
        let finished=wait_for(&f,&task(&f,&receipt).id);
        assert_eq!(finished.status,TaskStatus::ReadyForReview,"{list:?}: {:?}",finished.result);
        let execution=f.host.store().room(finished.execution_thread_id.as_deref().unwrap()).unwrap().unwrap();
        assert_eq!(execution.snapshot.participants[0].access,access,"{list:?}");
    }
}

#[test]
fn a_handoff_queued_before_an_update_still_starts_and_takes_the_always_ask_list() {
    let f=fixture(Access::Full,ProjectTools::Full,Some(4));
    let receipt=f.host.prepare_personal_delegation(f.input.clone()).unwrap();
    let queued=task(&f,&receipt);
    // As the older Deck left it: no policy, and a hash over its own fields.
    let earlier=earlier_standing_policy_hash(&f.host.personal_get(&f.input.assistant_id).unwrap());
    let mut data=queued.result_data.clone().unwrap();
    data["standingTrustPolicy"]=json!(earlier);data.as_object_mut().unwrap().remove("alwaysAsk");
    f.host.assistant_tasks.set_result_data(&queued.id,queued.revision,&queued.owner,Some(data)).unwrap();
    f.host.change_assistant(&f.input.assistant_id,|a|{a.policy=None;Ok(())}).unwrap();
    f.host.personal_tick(crate::personal::now()).unwrap();
    let carried=task(&f,&receipt).result_data.unwrap();
    assert_ne!(carried["standingTrustPolicy"],json!(earlier));
    assert_eq!(carried["alwaysAsk"],json!(["send","delete"]));
    f.host.redispatch_recovered_queued().unwrap();
    assert_eq!(wait_for(&f,&queued.id).status,TaskStatus::ReadyForReview);
}

#[test]
fn a_linked_machine_reporting_in_takes_nothing_from_a_job_queued_here() {
    let f=fixture(Access::Full,ProjectTools::Full,Some(4));
    let id=&f.input.assistant_id;
    let machine=|value:serde_json::Value|f.host.change_assistant(id,|a|{a.machines=vec![serde_json::from_value(value).unwrap()];Ok(())}).unwrap();
    let hash=||{let a=f.host.personal_get(id).unwrap();standing_policy_hash(&a,&f.input.project)};
    machine(json!({"hostId":"pc","name":"PC","folder":"/w","linkId":"l","carrierId":"c","lastSeen":1,"threadsCapable":true}));
    let linked=hash();
    machine(json!({"hostId":"pc","name":"PC","folder":"/w","linkId":"l","carrierId":"c","lastSeen":90,"threadsCapable":true,
        "projects":[{"workspaceId":"w","cwd":"/r","name":"R","tools":"full","agents":[],"threads":[]}]}));
    assert_eq!(hash(),linked);
    machine(json!({"hostId":"pc","name":"PC","folder":"/w","linkId":"l2","carrierId":"c2","lastSeen":90,"threadsCapable":true}));
    assert_ne!(hash(),linked,"another link is another permission");
    // A machine linked by an earlier Deck is hashed as that Deck wrote it.
    machine(json!({"hostId":"pc","name":"PC","folder":"/w","lastSeen":7}));
    let a=f.host.personal_get(id).unwrap();
    assert_eq!(serde_json::to_string(&standing_machines(&a)).unwrap(),r#"[{"hostId":"pc","name":"PC","folder":"/w","lastSeen":7}]"#);
}

#[test]
fn a_job_approved_by_hand_counts_toward_the_daily_limit() {
    let f=fixture(Access::Ask,ProjectTools::Full,Some(4));
    let receipt=f.host.prepare_personal_delegation(f.input.clone()).unwrap();
    let proposed=task(&f,&receipt);
    f._runtime.block_on(f.host.assistant_task_action(crate::assistant_service::AssistantActionInput {
        task_id:proposed.id.clone(),revision:proposed.revision,owner:proposed.owner.clone(),
        action:"approve".into(),mode:None,text:None,destination:proposed.destination.clone(),
        new_worker_profiles:vec![],checks:None,spend_limit_micros:None,
    })).unwrap();
    let finished=wait_for(&f,&proposed.id);
    let assistant=f.host.personal_get(&f.input.assistant_id).unwrap();
    let started=finished.attempts[0].started_at_ms;
    let before=f.host.effective_personal_spent_today(&assistant,started);
    f.host.assistant_tasks.record_run_usage(&finished.id,&finished.attempts[0].run_id,crate::assistant_tasks::TaskUsage {input_tokens:None,output_tokens:None,cost_micros:Some(70_000),unknown_cost_turns:0}).unwrap();
    assert_eq!(f.host.effective_personal_spent_today(&assistant,started),before+70_000);
    assert_eq!(f.host.effective_personal_spent_today(&assistant,started+2*86_400_000),0,"it counts on the day it ran");
}

#[test]
fn a_queued_handoff_loses_a_permission_for_unknown_costs_that_is_taken_back() {
    let f=fixture(Access::Full,ProjectTools::Full,Some(4));
    f.host.change_assistant(&f.input.assistant_id,|a|{a.budget.daily_limit_micros=Some(1_000_000);a.budget.unknown_cost_ok=true;Ok(())}).unwrap();
    let mut input=f.input.clone();input.expected_revision=f.host.personal_get(&input.assistant_id).unwrap().revision;
    let receipt=f.host.prepare_personal_delegation(input).unwrap();
    assert_eq!(task(&f,&receipt).result_data.unwrap()["unknownCostAccepted"],true);
    f.host.personal_configure(&f.input.assistant_id,serde_json::from_value(json!({"budget":{"dailyLimitMicros":1_000_000,"unknownCostOk":false}})).unwrap()).unwrap();
    let queued=task(&f,&receipt);
    assert_eq!(queued.status,TaskStatus::Queued);
    assert_eq!(queued.result_data.unwrap()["unknownCostAccepted"],false);
}
