//! Keeps each thread's pull request state current while the machine runs, so its
//! icon follows GitHub even when the merge happens there.
use super::*;
use crate::thread_git::Workflow;
use crate::thread_pulls::{self, Note, PullState, ThreadPull};
use std::time::{Duration, Instant};

const EVERY: Duration = Duration::from_secs(60);
/// After GitHub couldn't be asked: offline, or no `gh` signed in here.
const AFTER_FAILURE: Duration = Duration::from_secs(600);
/// How often to ask about closed ones too, which someone may reopen. They only
/// pile up, so the rounds in between leave them out.
const CLOSED_EVERY: Duration = Duration::from_secs(3600);

impl Host {
    pub(super) fn start_thread_pulls(self: &Arc<Self>) {
        let (weak, wake) = (Arc::downgrade(self), self.thread_pulls_wake.clone());
        self.runtime.spawn(async move {
            // The last round that asked about closed ones too.
            let mut full: Option<Instant> = None;
            loop {
                let Some(host) = weak.upgrade() else { break };
                let closed_too = full.is_none_or(|at| at.elapsed() >= CLOSED_EVERY);
                let wait = match host.refresh_thread_pulls(closed_too).await {
                    Ok(asked) => {
                        if asked && closed_too {
                            full = Some(Instant::now());
                        }
                        EVERY
                    }
                    Err(why) => {
                        eprintln!("[apex-deck] could not read pull request states: {why}");
                        AFTER_FAILURE
                    }
                };
                drop(host);
                tokio::select! {
                    _ = tokio::time::sleep(wait) => {}
                    _ = wake.notified() => {}
                }
            }
        });
    }

    /// `room` sent, or is working on, this pull request. `state` is None when only
    /// GitHub can say, which is then asked right away.
    pub(crate) fn note_thread_pull(&self, room: &str, repo: String, number: u64, state: Option<PullState>) {
        let note = Note { room: room.to_owned(), pull: ThreadPull { repo, number, state } };
        if self.save_pull_notes(&[note]) && state.is_none() {
            self.thread_pulls_wake.notify_one();
        }
    }

    pub(crate) fn note_workflow_pull(&self, room: &str, w: &Workflow) {
        if let Some(Note { pull, .. }) = Note::of(room, w) {
            self.note_thread_pull(room, pull.repo, pull.number, pull.state);
        }
    }

    /// Save what was learned and tell the lists, once for the whole batch.
    fn save_pull_notes(&self, notes: &[Note]) -> bool {
        match self.store.note_thread_pulls(notes) {
            Ok(changed) => {
                if changed {
                    self.emit(HostEvent::ThreadCatalogChanged {});
                }
                changed
            }
            Err(why) => {
                eprintln!("[apex-deck] could not save pull request states: {why}");
                false
            }
        }
    }

    /// One round. Returns whether GitHub was asked. An update to this machine may
    /// start while it is, so only the saving needs the maintenance permit.
    pub(super) async fn refresh_thread_pulls(&self, closed_too: bool) -> Result<bool, String> {
        // One at a time, so a slower round can't save an older answer over a newer one.
        let _round = self.thread_pulls_round.lock().await;
        let mut shown = {
            let Ok(_maintenance) = self.maintenance.enter() else { return Ok(false) };
            // Threads whose pull request was sent before this was kept, or found by the merge worker.
            self.save_pull_notes(&self.thread_git.pulls()?);
            self.store.unmerged_pulls()?
        };
        shown.retain(|note| closed_too || thread_pulls::unfinished(&note.pull));
        if shown.is_empty() {
            return Ok(false);
        }
        let mut pulls: Vec<ThreadPull> = shown.iter().map(|note| ThreadPull { state: None, ..note.pull.clone() }).collect();
        pulls.sort_by(|a, b| (&a.repo, a.number).cmp(&(&b.repo, b.number)));
        pulls.dedup();
        let answers = thread_pulls::ask(&self.paths.data, &pulls).await?;
        let learned: Vec<Note> = shown
            .into_iter()
            .filter_map(|note| {
                let pull = answers.iter().find(|answer| answer.repo == note.pull.repo && answer.number == note.pull.number)?;
                Some(Note { room: note.room, pull: pull.clone() })
            })
            .collect();
        let Ok(_maintenance) = self.maintenance.enter() else { return Ok(true) };
        self.save_pull_notes(&learned);
        Ok(true)
    }
}
