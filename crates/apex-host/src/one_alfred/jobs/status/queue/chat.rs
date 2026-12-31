//! Join the two durable records by the full signed request. The work queue
//! always commits before chat. A disconnected worker cannot make a result
//! visible, and a lost chat save never needs a second work attempt.
use super::*;
use status_request::Resolution;

const START_EXPIRED: &str = "That thread request expired. Ask again to start it.";
const EXPIRED: &str = "That status check expired. Ask again to check the thread.";

impl Home<'_> {
    // The caller holds the assistant folder lock. A reset or pause must
    // stop even an already prepared request while it is blocked on I/O.
    pub(super) fn check_chat(&self, home: &mut Replica<'_>, e: &Entry) -> Result<(), String> {
        if let Some(note) = e.status.verify_request(self.admission)? {
            note.check_waiting(self.host, Some(e.ticket.content), e.settling())?;
            home.check_message_origin(note.origin, note.head, true, crate::personal::now())?;
        }
        Ok(())
    }

    /// Only the durable signed chat can introduce work. Reconcile all
    /// existing receipts even when no candidate can be assigned.
    pub(in crate::one_alfred::jobs::status) fn reconcile(
        &self,
        home: &mut Replica<'_>,
        assistant: &str,
        mut choose: impl FnMut(&mut Replica<'_>, &Verified, u64, &[Scope]) -> Result<Plan, String>,
    ) -> Result<(Vec<discovery::Pending>, bool), String> {
        use crate::personal::now;
        self.host.change_assistant(assistant, |a| {
            let (mut ledger, members) = self.refresh(home, now())?;
            let mut waiting = vec![];
            let mut changed = false;
            let mut deferred = false;
            status_request::reconcile(a, |intent, note, active, bound, sources| {
                // The signed note contains a fresh random nonce. Derive both
                // identifiers from it so a retry after an older queue restore
                // cannot mint another ticket or spend another authorization.
                let mut request = [0; 16];
                request.copy_from_slice(&note.digest[..16]);
                let retired = members.get(&note.origin.machine) != Some(&note.origin);
                if active && !retired {
                    home.check_message_origin(note.origin, note.head, true, now())?;
                }
                let i = match ledger.entries.iter().position(|e| e.request == request) {
                    Some(i) => i,
                    // Missing evidence after the chat saw a route. Never
                    // pick another machine, even with a fresh set of offers.
                    None if !active || retired || bound.is_some() => return Ok(Some(Resolution::Unknown)),
                    None => {
                        let at = now();
                        if at.saturating_sub(note.issued) >= DAY {
                            return Ok(Some(Resolution::Answer(if note.start.is_some() { START_EXPIRED } else { EXPIRED })));
                        }
                        if at < note.issued || ledger.entries.len() >= MAX_JOBS {
                            deferred = true;
                            // Do not block reconciliation of older completions.
                            return Ok(None);
                        }
                        // A start already names the selected computer and join. Never
                        // search other peers or send them the task text.
                        let mut status = if let Some((start, _)) = &note.start {
                            if !sources.contains(&start.scope)
                                || members.get(&start.scope.machine) != Some(&start.scope) {
                                return Ok(Some(Resolution::Unknown));
                            }
                            Status {
                                thread: note.thread.clone(),
                                job: Job::new(start.scope, note.issued, start.selection, random_id()?)?,
                                request: None,
                            }
                        } else {
                            match choose(home, &note, at, sources)? {
                                Plan::Ask => return Ok(None),
                                Plan::Wait(s) | Plan::Send(s) => s,
                            }
                        };
                        status.job.id = request;
                        status.job.authorization.copy_from_slice(&note.digest[16..]);
                        status.job.intent = Some(note.digest);
                        status.request = Some(intent);
                        let ticket = status.job.ticket()?;
                        ledger.entries.push(Entry {
                            request,
                            status,
                            ticket,
                            state: State::Queued,
                            dispatched: false,
                        });
                        changed = true;
                        ledger.entries.len() - 1
                    }
                };
                let e = &mut ledger.entries[i];
                if e.status.job.intent != Some(note.digest) {
                    return Err("Conflicting Alfred status request".into());
                }
                let scope = e.ticket.scope;
                // Never dispatch after reset. A Stop for an already dispatched
                // start and its receipt can still drain under the original
                // sender, ticket and target. Do not publish the old answer.
                let settling = note.start.is_some() && e.settling();
                if retired || (!active && !settling)
                    || !sources.contains(&scope)
                    || members.get(&scope.machine) != Some(&scope)
                    || matches!(e.state, State::Retired)
                    || match bound {
                        Some(key) => *key != e.ticket.content,
                        None => !matches!(e.state, State::Queued),
                    }
                {
                    e.state = State::Retired;
                    changed = true;
                    return Ok(Some(Resolution::Unknown));
                }
                if !active {
                    home.check_message_origin(note.origin, note.head, true, now())?;
                }
                *bound = Some(e.ticket.content);
                let peer = home.work_endpoint(scope, now())?;
                if let State::Finished {
                    report,
                    acknowledged: true,
                    expired,
                } = &e.state
                {
                    if !active {
                        return Ok(Some(Resolution::Unknown));
                    }
                    // load() verified this exact ticket, signer and result.
                    let answer = match &report.result {
                        Outcome::Done(s) if s == "finished" && note.start.is_some() => {
                            Resolution::Thread(format!("The workers finished their turn in thread {}.", note.thread))
                        }
                        Outcome::Failed(_) if note.start.is_some() => Resolution::Answer("I couldn't run that thread. Check its project and workers before trying again."),
                        Outcome::Stopped if note.start.is_some() && *expired => Resolution::Answer(START_EXPIRED),
                        Outcome::Stopped if note.start.is_some() => Resolution::Answer("The thread request was stopped."),
                        Outcome::Done(s) if s == "working" => {
                            Resolution::Answer("The thread is working.")
                        }
                        Outcome::Done(s) if s == "idle" => {
                            Resolution::Answer("The thread is idle.")
                        }
                        Outcome::Stopped if *expired => Resolution::Answer(EXPIRED),
                        Outcome::Stopped => Resolution::Answer("The status check was stopped."),
                        Outcome::Unknown => Resolution::Unknown,
                        _ => return Err("Invalid Alfred status answer".into()),
                    };
                    // Confirm a potentially uncertain final save before the
                    // chat may reference it, even if no new entry was added.
                    changed = true;
                    return Ok(Some(answer));
                }
                waiting.push(discovery::Pending { ticket: e.ticket, peer, stopping: e.stopping() });
                Ok(None)
            })?;
            if changed {
                self.save(&ledger)?;
            }
            if home.current_until(now())?.is_none() {
                return Err("Expired Alfred status membership".into());
            }
            Ok((waiting, deferred))
        })
    }
}
