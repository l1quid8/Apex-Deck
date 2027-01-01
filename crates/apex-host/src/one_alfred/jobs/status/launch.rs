//! A remote start names a local selection, never a path, executable or
//! profile definition. The existing target ledger owns admission and replay.
//! Provider work runs outside the journal and assistant transactions.
use super::*;
use crate::{
    assistant_delegation::standing_authority,
    assistant_tasks::TaskMode,
    personal_workspace::{ProjectRef, ProjectTools},
};
use apex_core::{
    concurrent::{PostOutcome, PostStop},
    ParticipantConfig, RoomKind,
};
use futures::FutureExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};
use tokio::sync::oneshot;

pub use status_request::ThreadTarget;

pub(super) struct Selection {
    project: ProjectRef,
    profiles: Vec<ParticipantConfig>,
    commitment: Key,
}

impl Selection {
    fn read(
        host: &Host,
        a: &PersonalAssistant,
        workspace: &str,
        workers: &[String],
    ) -> Result<Self, String> {
        let local = host.local_host_id()?;
        let mut bindings = a
            .projects
            .iter()
            .filter(|b| b.project.workspace_id == workspace && b.project.host_id == local);
        let binding = bindings.next().ok_or("Missing local project")?;
        if bindings.next().is_some() || binding.tools != ProjectTools::Full {
            return Err("The project needs local authorization".into());
        }
        let project = binding.project.clone();
        projects::may_work_in(a, &project)?;
        let session = host.store().session()?.ok_or("No local session")?;
        let mut entries = session["workspaces"]
            .as_array()
            .ok_or("Missing workspaces")?
            .iter()
            .filter(|w| w["id"] == workspace);
        let entry = entries.next().ok_or("Missing workspace")?;
        let cwd = std::path::Path::new(&project.cwd)
            .canonicalize()
            .map_err(|e| e.to_string())?;
        if !cwd.is_dir()
            || entries.next().is_some()
            || (!entry["hostId"].is_null()
                && entry["hostId"] != "local"
                && entry["hostId"] != local)
            || entry["path"]
                .as_str()
                .and_then(|p| std::path::Path::new(p).canonicalize().ok())
                .as_ref()
                != Some(&cwd)
            || cwd != std::path::Path::new(&project.cwd)
        {
            return Err("The local workspace changed".into());
        }
        if !(1..=10).contains(&workers.len())
            || workers.iter().collect::<BTreeSet<_>>().len() != workers.len()
        {
            return Err("Choose one to ten distinct workers".into());
        }
        let available = host.saved_handoff_profiles()?;
        let mut profiles = Vec::new();
        for id in workers {
            let mut matches = available.iter().filter(|p| p.id.as_str() == id);
            let profile = matches.next().ok_or("Missing local worker")?;
            if matches.next().is_some() {
                return Err("Ambiguous local worker".into());
            }
            profiles.push(profile.clone());
        }
        let authority = standing_authority(a, &project, &profiles, TaskMode::InPlace, &[])?
            .ok_or("Local approval required to start work")?;
        if !authority.always_ask.is_empty() {
            return Err("This project requires supervised work".into());
        }
        // Ordinary room turns have no standing-task reservation to debit.
        // A point-in-time balance check alone can't enforce a daily cap.
        if authority.remaining_budget_micros.is_some() {
            return Err("A daily limit requires a budgeted handoff".into());
        }
        let bytes = serde_json::to_vec(&(
            DOMAIN,
            "alfred.thread-selection.v1",
            &project,
            &profiles,
            authority.policy_hash,
        ))
        .map_err(|e| e.to_string())?;
        Ok(Self {
            project,
            profiles,
            commitment: Sha256::digest(bytes).into(),
        })
    }
}

impl ThreadTarget {
    /// Produce the opaque choice on the project computer. A snapshot alone
    /// cannot start a thread, and never includes a folder or worker settings.
    pub fn local(
        host: &Host,
        assistant: &str,
        workspace: &str,
        workers: Vec<String>,
    ) -> Result<Self, String> {
        let a = host.personal_get(assistant)?;
        let route = joined_route(&a)?;
        let scope = Scope {
            machine: route.source,
            agreement: route.agreement,
            home: route.home,
            alfred: route.alfred,
        };
        let selection = Selection::read(host, &a, workspace, &workers)?.commitment;
        Ok(Self {
            scope,
            workspace: workspace.into(),
            workers,
            selection,
        })
    }

    pub(super) fn resolve(&self, local: &Local<'_>, at: u64) -> Result<Selection, String> {
        if self.scope != local.scope || !local.available(at) {
            return Err("Unavailable Alfred target".into());
        }
        let selected =
            Selection::read(local.host, local.assistant, &self.workspace, &self.workers)?;
        if selected.commitment != self.selection {
            return Err("Changed Alfred worker or project".into());
        }
        Ok(selected)
    }
}

struct Policy<'a> {
    local: &'a Local<'a>,
    target: &'a ThreadTarget,
}
impl LocalPolicy for Policy<'_> {
    fn current(&self, scope: Scope, at: u64) -> Result<(), String> {
        self.local.current(scope, at)
    }
    fn authorize(&self, job: &Job, at: u64) -> Result<(), String> {
        self.target.resolve(self.local, at)?;
        if self.target.selection != job.operation {
            return Err("Changed Alfred selection".into());
        }
        Ok(())
    }
}

struct Active {
    stops: Vec<PostStop>,
    done: oneshot::Receiver<Outcome>,
}

impl Drop for Active {
    fn drop(&mut self) {
        // A reconnect retains the worker. Retiring or replacing its owner
        // must not leave an orphaned turn after its stop handles disappear.
        for token in &self.stops {
            token.cancel();
        }
    }
}

type Runs = Mutex<BTreeMap<Id, Active>>;

// A live replacement Host may open the same folder while the old provider
// is still running. The folder authority lock serializes retire and claim.
// Weak entries keep neither the workers nor their Hosts alive.
static OWNERS: Mutex<BTreeMap<PathBuf, (Scope, Weak<Runs>)>> = Mutex::new(BTreeMap::new());

#[derive(Default)]
pub(crate) struct TurnOwner(Mutex<Weak<Runs>>);

impl TurnOwner {
    pub(super) fn retire(folder: &Path, scope: Scope) {
        let key = crate::personal::canonical_personal_lock_key(folder);
        let mut owners = OWNERS.lock().unwrap();
        if owners.get(&key).is_some_and(|(active, _)| *active == scope) {
            if let Some(runs) = owners.remove(&key).and_then(|(_, weak)| weak.upgrade()) {
                runs.lock().unwrap().clear();
            }
        }
    }

    pub(super) fn claim(&self, folder: &Path, scope: Scope) -> Runner<'static> {
        let key = crate::personal::canonical_personal_lock_key(folder);
        let runner = Runner::default();
        let weak = Arc::downgrade(&runner.active);
        let mut owners = OWNERS.lock().unwrap();
        owners.retain(|_, (_, runs)| runs.strong_count() != 0);
        owners.insert(key, (scope, weak.clone()));
        *self.0.lock().unwrap() = weak;
        runner
    }

    // Shutdown of a replaced Host must never cancel its successor.
    pub(crate) fn shutdown(&self) {
        if let Some(runs) = self.0.lock().unwrap().upgrade() {
            runs.lock().unwrap().clear();
        }
    }
}

#[derive(Default, Clone)]
pub(super) struct Runner<'a> {
    pub(super) host: Option<&'a Arc<Host>>,
    active: Arc<Runs>,
}

impl Runner<'_> {
    fn start(
        &self,
        policy: &Policy<'_>,
        job: &Job,
        text: &str,
        current: &mut dyn FnMut() -> Result<u64, String>,
    ) -> Result<(), String> {
        let host = self.host.ok_or("No thread executor")?;
        let check = |at: u64| {
            if !at.checked_sub(job.asked).is_some_and(|age| age < DAY) {
                return Err(String::from("Expired Alfred start"));
            }
            policy.target.resolve(policy.local, at)
        };
        let selection = check(current()?)?;
        let id = policy.local.thread.to_owned();
        let recipients = selection.profiles.iter().map(|p| p.id.clone()).collect();
        // Create-only under the room lifecycle lock. Never adopt an existing
        // conversation, even after restoring an older job ledger.
        host.room_open_with_kind(
            id.clone(),
            RoomKind::Work,
            selection.profiles.clone(),
            Default::default(),
            Some(selection.project.cwd.clone()),
            false,
            true,
            None,
        )?;
        let handle = host.handle(&id)?;
        let _checkout = handle
            .lock_checkout()
            .now_or_never()
            .ok_or("Busy Alfred workspace")??;
        check(current()?)?;
        // This room is new. Refuse contention instead of suspending with
        // authority locks held. The room saves its client ID before launch.
        let (batch, _) = handle
            .runtime
            .begin_client_post_with_skills(
                text,
                vec![],
                Some(recipients),
                id.clone(),
                false,
                Some(0),
                false,
                &|snapshot| {
                    if snapshot.participants != selection.profiles
                        || snapshot.transcript.len() != 1
                        || handle.checkpoint.lock().unwrap().cwd.as_ref()
                            != Some(&selection.project.cwd)
                    {
                        return Err("Changed Alfred destination".into());
                    }
                    host.commit_client_snapshot(&id, &handle, snapshot)
                },
                &|event| host.room_event(&id, event),
            )
            .now_or_never()
            .ok_or("Busy Alfred thread")??;
        let mut batch = batch.ok_or("Already posted")?;
        let stops = batch.bind_post_stops(&selection.profiles)?;
        let (tx, done) = oneshot::channel();
        check(current()?)?;
        self.active.lock().unwrap().insert(
            job.id,
            Active {
                stops: stops.clone(),
                done,
            },
        );
        drop(_checkout);
        host.events()
            .emit(crate::events::HostEvent::ThreadCatalogChanged {});
        let runner = Arc::clone(host);
        host.runtime().spawn(async move {
            let result = runner.run_batch(&id, &handle, batch).await;
            let outcomes: Vec<_> = stops.iter().map(PostStop::outcome).collect();
            let outcome = if result.is_err()
                || outcomes.contains(&None)
                || outcomes.contains(&Some(PostOutcome::CleanupIncomplete))
            {
                Outcome::Unknown
            } else if outcomes.contains(&Some(PostOutcome::Stopped)) {
                Outcome::Stopped
            } else if outcomes.iter().all(|o| *o == Some(PostOutcome::Succeeded)) {
                Outcome::Done("finished".into())
            } else {
                Outcome::Failed("unavailable".into())
            };
            let _ = tx.send(outcome);
        });
        Ok(())
    }

    fn poll(&self, id: Id, stop: bool) -> Option<Outcome> {
        let mut active = self.active.lock().unwrap();
        let Some(run) = active.get_mut(&id) else {
            return Some(Outcome::Unknown);
        };
        match run.done.try_recv() {
            Ok(result) => {
                active.remove(&id);
                Some(result)
            }
            Err(oneshot::error::TryRecvError::Closed) => {
                active.remove(&id);
                Some(Outcome::Unknown)
            }
            Err(oneshot::error::TryRecvError::Empty) => {
                if stop {
                    for token in &run.stops {
                        token.cancel();
                    }
                }
                None
            }
        }
    }
}

impl Worker<'_> {
    pub(super) fn thread_action(
        &mut self,
        session: &mut impl Current,
        request: &Status,
        action: &Action,
        note: Verified,
        now: u64,
    ) -> Result<Reply, String> {
        let (selection, text) = note.start.ok_or("Expected signed start")?;
        let runner = self.runner.clone();
        let service = self.service;
        let job = &request.job;
        let ticket = job.ticket()?;
        self.locked(session, &request.thread, now, |target, local, current| {
            if local.route.home_id != note.home_id || local.scope != selection.scope {
                return Err("Wrong Alfred conversation or target".into());
            }
            let policy = Policy {
                local,
                target: &selection,
            };
            let at = current()?;
            match action {
                Action::Ack(proof) => {
                    target.acknowledge(ticket, proof)?;
                    return Ok(Reply::Saved);
                }
                Action::Stop => target.stop(ticket)?,
                Action::Accept => {
                    target.accept(job, &policy, at)?;
                }
                Action::Resume(boot, proof)
                    if target.book.boot == *boot
                        && target.book.rows[target.index(ticket)?].phase == Phase::Held =>
                {
                    target.check(job, &policy, at)?;
                    target.resume(ticket, proof)?;
                }
                Action::Dispatch
                    if target.book.rows[target.index(ticket)?].phase == Phase::Accepted =>
                {
                    target.start(job, &policy, at)?;
                    if runner.start(&policy, job, &text, current).is_err() {
                        target.finish(ticket, Outcome::Failed("unavailable".into()))?;
                    }
                }
                _ => {}
            }
            let i = target.index(ticket)?;
            let phase = &target.book.rows[i].phase;
            if matches!(phase, Phase::Attempted | Phase::Stopping) {
                if let Some(outcome) = runner.poll(ticket.id, *phase == Phase::Stopping) {
                    target.finish(ticket, outcome)?;
                }
            }
            match &target.book.rows[i].phase {
                Phase::Held => Ok(Reply::Held(target.book.boot)),
                Phase::Accepted => Ok(Reply::Saved),
                Phase::Attempted | Phase::Stopping => Ok(Reply::Running),
                Phase::Finished(result) => Ok(Reply::Pending(Some(Report {
                    proof: sign(service, &Report::document(ticket, result))?,
                    result: result.clone(),
                }))),
            }
        })
    }
}
