//! A Full-access coding agent can hand Deck a long command during its turn
//! and be woken with the result after the turn ends. The opaque token proves
//! which turn asked; it lives for exactly that provider turn.
use super::*;

#[derive(Clone, Default)]
pub(super) struct CommandTurns {
    turns: Arc<Mutex<HashMap<ParticipantId, (String, u64)>>>,
}

pub(super) struct CommandTurnGuard {
    turns: CommandTurns,
    sender: ParticipantId,
    token: String,
}

impl Drop for CommandTurnGuard {
    fn drop(&mut self) {
        let mut turns = self.turns.turns.lock().unwrap();
        if turns.get(&self.sender).is_some_and(|(token, _)| *token == self.token) {
            turns.remove(&self.sender);
        }
    }
}

impl CommandTurns {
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
    /// Any ordinary Full, non-Plan coding-agent turn gets a token: single-agent
    /// threads, delegated workers and agents Deck woke all qualify. Voice,
    /// print, review, scoped remote posts and Runner turns do not.
    pub(super) async fn open_command_turn(
        &self,
        ticket: &Ticket,
        profile: &crate::ParticipantConfig,
        request: &mut TurnRequest,
        effective_access: Access,
        runner: bool,
    ) -> Option<CommandTurnGuard> {
        if effective_access != Access::Full
            || request.plan
            || runner
            || ticket.origin.is_some()
            // A detached command could outlive the signed post and its Stop.
            || ticket.post_stop.is_some()
            || !ticket.uses_room_capabilities()
            || !profile.has_deck_cli()
        {
            return None;
        }
        if !self.room.lock().await.kind().is_work() {
            return None;
        }
        let mut bytes = [0u8; 24];
        getrandom::fill(&mut bytes).ok()?;
        let token: String = bytes.iter().map(|byte| format!("{byte:02x}")).collect();
        let mut turns = self.command_turns.turns.lock().unwrap();
        if ticket.generation != ticket.slot.generation.load(Ordering::SeqCst) {
            return None;
        }
        turns.insert(ticket.id.clone(), (token.clone(), ticket.generation));
        request.command_turn = Some(token.clone());
        Some(CommandTurnGuard { turns: self.command_turns.clone(), sender: ticket.id.clone(), token })
    }

    /// Admit one background command for `sender`'s live turn. Checks the token,
    /// that the turn was not stopped, and that the agent is still a Full coding
    /// agent outside Plan mode.
    pub async fn admit_command_turn(&self, sender: &ParticipantId, turn: &str) -> Result<(), String> {
        let room = self.room.lock().await;
        self.check_open()?;
        let live = self.command_turns.turns.lock().unwrap().get(sender).is_some_and(|(token, generation)| {
            token == turn && *generation == self.slot(sender).generation.load(Ordering::SeqCst)
        });
        if !live {
            return Err("This agent turn is no longer authorized to run commands. The ID expires when the turn ends.".into());
        }
        if !room.configs().iter().any(|p| &p.id == sender && p.access == Access::Full && p.has_deck_cli()) {
            return Err("Background commands require a Full-access coding agent.".into());
        }
        if room.plan_handle().load(Ordering::SeqCst) {
            return Err("Plan mode is on, so Deck won't run commands.".into());
        }
        Ok(())
    }
}
