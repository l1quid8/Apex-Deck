//! What is waiting for the person's approval, thread by thread, so a client
//! that just connected can say so without opening every thread.

use super::*;

impl Host {
    /// Every open thread's pending approvals, with the event number each list
    /// is current to. Only IDs: the command text stays in the thread. A thread
    /// that isn't open has nothing pending.
    pub fn room_approvals_list(&self) -> serde_json::Value {
        // Copied out so no thread's event lock is taken under the room list.
        let open: Vec<(String, RoomHandle)> = self
            .rooms
            .lock()
            .unwrap()
            .iter()
            .map(|(id, handle)| (id.clone(), handle.clone()))
            .collect();
        let rooms: serde_json::Map<String, serde_json::Value> = open
            .into_iter()
            .filter(|(_, handle)| !handle.deleted.load(Ordering::SeqCst))
            .map(|(id, handle)| {
                let seq = handle.recovery.lock().unwrap();
                let approvals: Vec<serde_json::Value> = handle
                    .live
                    .lock()
                    .unwrap()
                    .view
                    .approvals
                    .iter()
                    .map(|card| serde_json::json!({"id":card["id"],"request":card["request"]}))
                    .collect();
                let list = serde_json::json!({"recovery_seq":*seq,"approvals":approvals});
                (id, list)
            })
            .collect();
        serde_json::json!({ "rooms": rooms })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_pending_ids_by_thread_without_the_command_and_never_counts_backwards() {
        let runtime = tokio::runtime::Builder::new_multi_thread().enable_all().build().unwrap();
        let data = std::env::temp_dir().join(format!("apex-host-pending-approvals-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&data);
        let host = Host::new(HostPaths { data: data.clone(), downloads: None }, runtime.handle().clone());
        let open = |id: &str| {
            host.room_create(id.into(), vec![], RoomOptions::default(), None).unwrap();
        };
        open("waiting");
        open("quiet");
        let bot = ParticipantId::new("bot");
        host.room_event("waiting", RoomEvent::ApprovalRequested {
            id: bot.clone(),
            request: "ask-1".into(),
            action: apex_core::ProposedAction { kind: apex_core::ActionKind::Command, title: "Run a command".into(), detail: "secret-command".into(), expires_at: None, risky: false, every_time: false },
        });

        let list = host.room_approvals_list();
        let waiting = &list["rooms"]["waiting"];
        assert_eq!(waiting["approvals"], serde_json::json!([{"id":"bot","request":"ask-1"}]));
        assert_eq!(list["rooms"]["quiet"]["approvals"], serde_json::json!([]));
        assert!(!list.to_string().contains("secret-command"));
        let seq = waiting["recovery_seq"].as_u64().unwrap();
        assert_eq!(host.room_state("waiting".into()).unwrap()["recovery_seq"], seq);

        host.room_close("waiting".into());
        assert!(host.room_approvals_list()["rooms"].get("waiting").is_none());
        host.room_state("waiting".into()).unwrap();
        host.room_event("waiting", RoomEvent::TurnStarted { id: bot });
        let reopened = host.room_approvals_list()["rooms"]["waiting"]["recovery_seq"].as_u64().unwrap();
        assert!(reopened > seq, "reopened at {reopened}, was {seq}");

        host.shutdown();
        let _ = std::fs::remove_dir_all(data);
    }
}
