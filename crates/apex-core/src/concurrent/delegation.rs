//! A sender can assign a leaf turn while its provider is still running.
//! The opaque capability and its receipts live for exactly that provider turn.
use super::*;

type Checkout = Arc<Mutex<Option<crate::WriteLease>>>;

/// Builds the provider participant for a planned copy. The host supplies it,
/// since only the host knows how to start a provider and the machine-wide limit.
pub type MakeCopy<'a> = dyn Fn(crate::ParticipantConfig) -> Result<Arc<dyn crate::Participant>, String> + Send + Sync + 'a;

/// Handle to cancel still-running delegated children of a turn via their
/// per-batch cancel flags without touching unrelated agents or newer turns
/// on the same participant.
#[derive(Clone, Default)]
pub struct AssignedWorkersHandle {
    cancels: Arc<Mutex<Vec<Arc<AtomicBool>>>>,
}

/// Completion signal for one delegated child turn.
pub struct DelegationCompletion {
    sender: Option<oneshot::Sender<Result<(), String>>>,
}

impl DelegationCompletion {
    pub fn send(mut self, result: Result<(), String>) -> Result<(), Result<(), String>> {
        match self.sender.take() {
            Some(sender) => sender.send(result),
            None => Err(result),
        }
    }
}

/// All accepted children of one original post, across its concurrent speakers.
/// Host can acknowledge each child after its final checkpoint. Dropping a
/// child before acknowledgment interrupts the original post.
#[derive(Clone, Default)]
pub(super) struct AssignedWorkers {
    completions: Arc<Mutex<Vec<oneshot::Receiver<Result<(), String>>>>>,
    tracked: AssignedWorkersHandle,
}

impl AssignedWorkers {
    fn register(&self, cancel: Arc<AtomicBool>) -> DelegationCompletion {
        let (sender, receiver) = oneshot::channel();
        self.completions.lock().unwrap().push(receiver);
        self.tracked.cancels.lock().unwrap().push(cancel);
        DelegationCompletion {
            sender: Some(sender),
        }
    }

    pub(super) fn handle(&self) -> AssignedWorkersHandle {
        self.tracked.clone()
    }

    pub(super) async fn finish(&self) -> Result<(), String> {
        let workers = std::mem::take(&mut *self.completions.lock().unwrap());
        for result in futures::future::join_all(workers).await {
            result.map_err(|_| "An assigned worker stopped before completing its turn.".to_owned())??;
        }
        Ok(())
    }
}

#[derive(Clone, Default)]
pub(super) struct Delegations {
    turns: Arc<Mutex<HashMap<ParticipantId, ActiveTurn>>>,
}

struct ActiveTurn {
    token: String,
    source_generation: u64,
    roster_generations: HashMap<ParticipantId, u64>,
    input_cutoff: usize,
    source_done: Ready,
    checkout: Checkout,
    write_admission: Arc<AsyncMutex<()>>,
    write_owner: String,
    answers: bool,
    generated_ui: GeneratedUiCapability,
    assigned: HashMap<ParticipantId, String>,
    workers: AssignedWorkers,
    reply_to_client_message: Option<String>,
    runner: bool,
}

pub(super) struct DelegatedAssignment {
    source_done: Ready,
    pub(super) completion: Option<DelegationCompletion>,
}

pub(super) struct TurnGuard {
    turns: Delegations,
    sender: ParticipantId,
    token: String,
}

impl TurnGuard {
    fn remove(&self) -> Option<ActiveTurn> {
        let mut turns = self.turns.turns.lock().unwrap();
        if turns
            .get(&self.sender)
            .is_some_and(|turn| turn.token == self.token)
        {
            turns.remove(&self.sender)
        } else {
            None
        }
    }

    pub(super) fn finish(self) -> HashMap<ParticipantId, String> {
        self.remove().map(|turn| turn.assigned).unwrap_or_default()
    }
}

impl Drop for TurnGuard {
    fn drop(&mut self) {
        self.remove();
    }
}

impl Delegations {
    pub(super) fn revoke(&self, id: Option<&ParticipantId>) {
        let mut turns = self.turns.lock().unwrap();
        match id {
            Some(id) => {
                turns.remove(id);
            }
            None => turns.clear(),
        }
    }
}

impl ConcurrentRoom {
    pub(super) async fn open_delegation(
        &self,
        batch: &TurnBatch,
        ticket: &Ticket,
        profile: &crate::ParticipantConfig,
        request: &mut TurnRequest,
        effective_access: Access,
    ) -> Option<TurnGuard> {
        let cutoff = batch.input_cutoff?;
        let allowed_batch = batch.runner_delegation
            || (batch.human_dispatch
                && !batch.sequential
                && batch.limit != Some(0)
                && batch.runner_context.is_none());
        if !allowed_batch
            || batch.access_override.is_some()
            || ticket.origin.is_some()
            || effective_access != Access::Full
            || !profile.has_deck_cli()
            || (self.write_gate.is_some() && request.cwd.is_none())
        {
            return None;
        }
        let room = self.room.lock().await;
        // A copy is a leaf: it never assigns work.
        if !room.kind().is_work() || room.configs().len() < 2 || room.is_agent_copy(&ticket.id) {
            return None;
        }
        if batch.runner_delegation
            && (room.plan_handle().load(Ordering::SeqCst)
                || room.options().policy == TurnPolicy::RoundRobin
                || room.options().max_bot_hops == Some(0)
                || room.participant_holds().get(&ticket.id).is_some())
        {
            return None;
        }
        let mut bytes = [0u8; 24];
        getrandom::fill(&mut bytes).ok()?;
        let token: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
        let sender = ticket.id.clone();
        let mut turns = self.delegations.turns.lock().unwrap();
        if ticket.generation != ticket.slot.generation.load(Ordering::SeqCst) {
            return None;
        }
        turns.insert(
            sender.clone(),
            ActiveTurn {
                token: token.clone(),
                source_generation: ticket.generation,
                roster_generations: batch.generations.clone(),
                input_cutoff: cutoff,
                source_done: ticket.finished.clone(),
                checkout: batch.checkout.clone(),
                write_admission: batch.write_admission.clone(),
                write_owner: batch.write_owner.clone(),
                answers: batch.answers,
                generated_ui: batch.generated_ui,
                assigned: HashMap::new(),
                workers: batch.assigned_workers.clone(),
                reply_to_client_message: batch.client_message_id.clone(),
                runner: batch.runner_delegation,
            },
        );
        request.delegation_turn = Some(token.clone());
        Some(TurnGuard {
            turns: self.delegations.clone(),
            sender,
            token,
        })
    }

    /// Accept and persist a single assignment under the room's admission lock. The
    /// host runs a returned batch in the background. A repeated identical action
    /// during the same turn returns no batch and publishes no additional note.
    pub async fn begin_delegation(
        &self,
        sender: &ParticipantId,
        turn: &str,
        target: &str,
        assignment: &str,
        commit: &(dyn Fn(&crate::RoomSnapshot) -> Result<(), String> + Send + Sync),
        sink: Sink<'_>,
    ) -> Result<Option<TurnBatch>, String> {
        self.begin_delegation_with_copies(sender, turn, target, assignment, commit, sink, None).await
    }

    /// As `begin_delegation`, but `make_copy` can build a temporary copy for a
    /// new numbered handle, a busy original, or an original already assigned a
    /// different job this turn. The copy joins the roster in the same save as
    /// the assignment note.
    #[allow(clippy::too_many_arguments)]
    pub async fn begin_delegation_with_copies(
        &self,
        sender: &ParticipantId,
        turn: &str,
        target: &str,
        assignment: &str,
        commit: &(dyn Fn(&crate::RoomSnapshot) -> Result<(), String> + Send + Sync),
        sink: Sink<'_>,
        make_copy: Option<(&MakeCopy<'_>, usize)>,
    ) -> Result<Option<TurnBatch>, String> {
        let mut room = self.room.lock().await;
        self.check_open()?;
        let mut turns = self.delegations.turns.lock().unwrap();
        let active = turns
            .get_mut(sender)
            .filter(|active| {
                active.token == turn
                    && active.source_generation == self.slot(sender).generation.load(Ordering::SeqCst)
            })
            .ok_or("This agent turn is no longer authorized to delegate.")?;
        let roster = room.configs();
        let profile = roster
            .iter()
            .find(|p| &p.id == sender && p.access == Access::Full && p.has_deck_cli() && !room.is_agent_copy(&p.id))
            .ok_or("Delegation requires a Full-access coding agent.")?;
        if room.plan_handle().load(Ordering::SeqCst)
            || room.options().policy == TurnPolicy::RoundRobin
            || room.options().max_bot_hops == Some(0)
            || room.participant_holds().get(sender).is_some()
        {
            return Err("This thread or agent is paused for delegation.".into());
        }
        let target = target.trim();
        let handle = target.strip_prefix('@').unwrap_or(target).to_lowercase();
        if handle.is_empty() || handle == "all" || handle == "everyone" {
            return Err("Name one participant in this thread.".into());
        }
        let mut matches = roster.iter().filter(|p| {
            crate::mention_for(p) == handle || (!target.starts_with('@') && p.id.as_str() == target)
        });
        let (recipient, requested_number) = if let Some(recipient) = matches.next() {
            if matches.next().is_some() {
                return Err("That participant name is ambiguous. Use an exact @mention.".into());
            }
            (recipient.clone(), None)
        } else {
            let (original, number) = crate::agent_copies::requested_copy(&room, &handle)
                .ok_or("Unknown participant in this thread.")?;
            let recipient = roster.iter().find(|p| p.id == original).ok_or("Unknown participant in this thread.")?;
            (recipient.clone(), Some(number))
        };
        if &recipient.id == sender {
            return Err("Choose a different participant for the assignment.".into());
        }
        let assignment = assignment.trim();
        if assignment.is_empty() || assignment.len() > 16_384 {
            return Err("Give the participant a short, nonempty assignment (up to 16384 bytes).".into());
        }
        // The same job sent again, to the original or any of its copies, is a no-op.
        let family_root = room.copy_of(&recipient.id).unwrap_or(&recipient.id);
        let family = |id: &ParticipantId| room.copy_of(id).unwrap_or(id) == family_root;
        if active.assigned.iter().any(|(id, previous)| family(id) && previous == assignment) {
            return Ok(None);
        }
        if requested_number.is_some() && make_copy.is_none() {
            return Err("Agent copies are off on this machine. Turn them on in Settings.".into());
        }
        let can_copy = make_copy.is_some() && !room.is_agent_copy(&recipient.id);
        if active.assigned.contains_key(&recipient.id) && !can_copy {
            return Err("This participant already has a different assignment from this turn.".into());
        }
        if room.named_only(&recipient.id) {
            return Err("Only the user can call this participant.".into());
        }
        if room.participant_holds().get(&recipient.id).is_some() {
            return Err("This participant is paused.".into());
        }
        if self.cleanup_holds.lock().unwrap().contains_key(&recipient.id) {
            return Err("This participant still needs cleanup.".into());
        }
        let generation = self.slot(&recipient.id).generation.load(Ordering::SeqCst);
        if active.roster_generations.get(&recipient.id) != Some(&generation) {
            return Err("This participant was stopped or added after the sender's turn began.".into());
        }
        // Explicit request, busy original, or already given another job this turn.
        let original = recipient.clone();
        let mut recipient = recipient;
        let mut generation = generation;
        let mut copied = false;
        if can_copy && (requested_number.is_some()
            || active.assigned.contains_key(&recipient.id)
            || self.participant_slot_busy(&recipient.id))
        {
            let (make, max_per_agent) = make_copy.unwrap();
            let config = crate::agent_copies::plan_copy_limited(&room, &recipient.id, requested_number, max_per_agent)?;
            let participant = make(config)?;
            let config = participant.config().clone();
            if !room.add_agent_copy(participant, &original.id) {
                return Err("Deck couldn't add the copy to this thread.".into());
            }
            generation = self.slot(&config.id).generation.load(Ordering::SeqCst);
            recipient = config;
            copied = true;
        }
        let note = if copied {
            format!(
                "{} assigned @{} (a copy of {}):\n{assignment}",
                profile.display_name,
                crate::mention_for(&recipient),
                original.display_name
            )
        } else {
            format!("{} assigned @{}:\n{assignment}", profile.display_name, crate::mention_for(&recipient))
        };
        let undo = |room: &mut crate::Room| {
            if copied {
                room.remove_participant(&recipient.id);
            }
        };
        let id = recipient.id.clone();
        let roster = room.configs();
        // Reserve before the durable append. If saving fails, the unstarted
        // batch drops and the participant slot and room reservation are released.
        let mut batch = self.batch(
            vec![id.clone()],
            true,
            Some(0),
            roster.iter().map(|p| p.id.clone()).collect(),
            active.answers,
        );
        if batch.tickets[0].previous.clone().now_or_never().is_none() {
            drop(batch);
            undo(&mut room);
            return Err("This participant is already working or queued.".into());
        }
        // A Stop racing the persist must invalidate this original ticket even if
        // the slot generation advanced between validation and reservation.
        batch.tickets[0].generation = generation;
        let message = match room.accept_post(
            Speaker::Bot(ParticipantId::new("deck")),
            &note,
            vec![id.clone()],
            true,
            commit,
        ) {
            Ok(message) => message,
            Err(error) => {
                drop(batch);
                undo(&mut room);
                return Err(error);
            }
        };
        batch.input_cutoff = Some(active.input_cutoff);
        batch.hop_seqs.push(message.seq);
        let cancel = batch.cancel_handle();
        batch.assignment = Some(DelegatedAssignment {
            source_done: active.source_done.clone(),
            completion: Some(active.workers.register(cancel)),
        });
        batch.client_message_id = active.reply_to_client_message.clone();
        batch.checkout = active.checkout.clone();
        batch.write_admission = active.write_admission.clone();
        batch.write_owner = active.write_owner.clone();
        batch.generated_ui = active.generated_ui;
        active.assigned.insert(id, assignment.to_owned());
        drop(turns);
        if copied {
            sink(RoomEvent::ParticipantsChanged { participants: room.configs() });
        }
        sink(RoomEvent::MessageAdded { message });
        Ok(Some(batch))
    }

    /// Whether `(sender, turn)` is a live delegation capability belonging to a
    /// runner turn rather than an ordinary human-dispatched turn.
    pub fn is_runner_delegation(&self, sender: &ParticipantId, turn: &str) -> bool {
        let turns = self.delegations.turns.lock().unwrap();
        turns.get(sender).is_some_and(|active| {
            active.runner
                && active.token == turn
                && active.source_generation == self.slot(sender).generation.load(Ordering::SeqCst)
        })
    }

    /// Cancel only delegated children of a turn via their per-batch cancel
    /// flags, never touching unrelated agents or newer turns on the same slot.
    pub fn stop_assigned(&self, handle: &AssignedWorkersHandle) {
        let cancels = handle.cancels.lock().unwrap().clone();
        for cancel in cancels {
            cancel.store(true, Ordering::SeqCst);
        }
    }

    /// Freeze the worker's normal profile and transcript together, just as a
    /// concurrent wave does. A reader keeps the parent's checkout reference:
    /// if its Access is raised before it starts, it writes under the parent's
    /// reservation instead of queueing for a gate its own parent holds.
    pub(super) async fn prepare_delegated_request(&self, batch: &mut TurnBatch) -> Option<Prepared> {
        batch.assignment.as_ref()?;
        let room = self.room.lock().await;
        let (participant, request, shown) = batch.request_for(&room, &batch.tickets[0].id)?;
        Some((participant, request, shown, room.approvals_handle()))
    }

    /// The parent and its workers keep one checkout guard. Acquiring another
    /// guard here could deadlock a later parent hop queued on this worker.
    pub(super) async fn reserve_assignment_editor(
        &self,
        ticket: &Ticket,
        assignment: &DelegatedAssignment,
        cancel: &AtomicBool,
    ) -> Result<ReservedEditor, Option<String>> {
        let stopped = || {
            cancel.load(Ordering::SeqCst)
                || ticket.generation != ticket.slot.generation.load(Ordering::SeqCst)
        };
        let done = assignment.source_done.clone();
        while !stopped() && done.clone().now_or_never().is_none() {
            futures::future::select(
                done.clone(),
                futures_timer::Delay::new(std::time::Duration::from_millis(10)),
            )
            .await;
        }
        while !stopped() {
            if self.has_cleanup_holds() {
                return Err(Some("The shared folder is waiting for worker cleanup.".into()));
            }
            {
                let mut editor = self.editor.lock().unwrap();
                if editor.is_none() {
                    *editor = Some(ticket.id.clone());
                    return Ok(ReservedEditor {
                        editor: self.editor.clone(),
                        held: true,
                    });
                }
            }
            futures_timer::Delay::new(std::time::Duration::from_millis(10)).await;
        }
        Err(None)
    }
}
