use super::{
    cost_entry, endpoint, now, read_only_request, reply_stopped, Host, ModelReply,
    ParticipantConfig, PersonalAssistant, ReasonOut, WorkerTools,
};

pub(super) struct Interpretation {
    reply: String,
    helper: bool,
    plain: bool,
    revision: Option<u64>,
}

impl Interpretation {
    pub(super) fn unavailable(primary: &ModelReply) -> Option<Self> {
        primary.proposes_anything().then(|| Self {
            revision: None,
            helper: !primary.helpers.is_empty(),
            plain: false,
            reply: String::new(),
        })
    }
}

impl Host {
    pub(super) async fn interpret_work_request(
        &self,
        tools: &WorkerTools,
        a: &PersonalAssistant,
        event_id: &str,
        profile: &ParticipantConfig,
        primary: &ReasonOut,
        parsed: &ModelReply,
        seen: bool,
        routing: Option<&crate::personal_handoff::InitialHandoff>,
    ) -> Result<Option<Interpretation>, String> {
        let choices = parsed.delegations.len() + usize::from(parsed.handoff_draft.is_some());
        let helper = !parsed.helpers.is_empty();
        if choices > 1
            || helper && choices > 0
            || parsed.handoff_update.is_some()
            || parsed.task.is_some()
            || parsed.bad_delegations > 0
            || parsed.schedule.is_some()
            || !parsed.remember.is_empty()
            || !parsed.forget.is_empty()
            || primary.computer_used
            || primary.text_only_computer
        {
            return Ok(None);
        }
        let Some(system) = routing.and_then(|c| c.prompt(a, event_id, choices == 1, helper, seen))
        else {
            return Ok(None);
        };
        let plain = choices == 0 && !helper;
        let live = self.personal_get(&a.id)?;
        let Some(event) = live
            .events
            .last()
            .filter(|e| e.id == event_id && !e.spend_approved && !e.admin_started && !e.computer_started)
        else {
            return Ok(Interpretation::unavailable(parsed));
        };
        let crate::personal::EventSource::Human { text, .. } = &event.source else {
            return Ok(None);
        };
        if live.paused
            || live.profile.as_ref() != Some(profile)
            || live.messages != a.messages
            || live.conversation_from != a.conversation_from
            || live.projects != a.projects
            || !live.pending_handoffs.is_empty()
            || reply_stopped(&live, event_id)
        {
            return Ok(Interpretation::unavailable(parsed));
        }
        let mut attempt = Interpretation {
            reply: String::new(),
            helper,
            plain,
            revision: Some(live.revision),
        };
        let charge = primary.cost_micros.unwrap_or(0);
        if !self.admit_model_call_with_primary(
            &a.id,
            event_id,
            profile,
            false,
            Some((live.revision, charge)),
        )? {
            return Ok(Some(attempt));
        }
        let mut request = read_only_request(system);
        request.turns.push(apex_core::ViewTurn {
            role: apex_core::Role::User,
            content: text.clone(),
        });
        let bytes = request.system.len() + text.len();
        let Ok(second) = self
            .personal_reason(tools, &a.id, profile, request, vec![])
            .await
        else {
            return Ok(Some(attempt));
        };
        let valid = self.change_assistant(&a.id, |current| {
            let valid = current.revision == live.revision && !reply_stopped(current, event_id);
            current.add_cost(cost_entry(
                "reply",
                &second,
                bytes,
                endpoint(profile),
                now(),
            ));
            Ok(valid)
        })?;
        if valid && !second.computer_used && !second.text_only_computer {
            attempt.reply = second.text;
            attempt.revision = live.revision.checked_add(1);
        }
        Ok(Some(attempt))
    }

    pub(super) fn settle_interpretation(
        &self,
        id: &str,
        event_id: &str,
        trial: Interpretation,
    ) -> Result<Option<String>, String> {
        let live = self.personal_get(id)?;
        if Some(live.revision) != trial.revision
            || reply_stopped(&live, event_id)
            || live.events.last().is_none_or(|e| {
                e.id != event_id || e.state != crate::personal::EventState::Processing
            })
        {
            return Ok(Some(
                "The conversation changed before I could check that. I haven’t started anything."
                    .into(),
            ));
        }
        self.resolve_initial_handoff(&live, event_id, &trial.reply, trial.helper, trial.plain)
    }
}
