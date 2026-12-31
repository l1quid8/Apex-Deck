use apex_core::work_steps::{TodoItem, TodoStatus};
use apex_core::{testing::ScriptedParticipant, *};
use std::sync::{Arc, Mutex};

struct Bot {
    config: ParticipantConfig,
    requests: Mutex<Vec<TurnRequest>>,
    checklists: Vec<Vec<TodoItem>>,
}
impl Bot {
    fn new() -> Arc<Self> {
        Self::with_checklists(vec![vec![TodoItem {
            text: "Distinctive original wording".into(),
            status: TodoStatus::InProgress,
        }]])
    }
    fn with_checklists(checklists: Vec<Vec<TodoItem>>) -> Arc<Self> {
        Arc::new(Self {
            config: ScriptedParticipant::new("bot", &[]).config().clone(),
            requests: Mutex::new(vec![]),
            checklists,
        })
    }
}
#[async_trait::async_trait]
impl Participant for Bot {
    fn config(&self) -> &ParticipantConfig {
        &self.config
    }
    async fn respond(&self, _: TurnRequest, _: DeltaSink<'_>) -> Result<Reply, ParticipantError> {
        unreachable!()
    }
    async fn respond_with_progress(
        &self,
        request: TurnRequest,
        sink: ProgressSink<'_>,
    ) -> Result<Reply, ParticipantError> {
        let mut requests = self.requests.lock().unwrap();
        requests.push(request);
        if let Some(items) = self.checklists.get(requests.len() - 1) {
            sink(Progress::Todo(items));
        }
        Ok(Reply::text("Ready"))
    }
}

#[test]
fn finished_checklist_stays_in_history_but_out_of_new_requests() {
    futures::executor::block_on(async {
        let items: Vec<_> = (1..=41)
            .map(|n| TodoItem {
                text: format!("Previous project step {n}"),
                status: TodoStatus::Completed,
            })
            .collect();
        let replacement = vec![TodoItem {
            text: "Inspect the new project".into(),
            status: TodoStatus::InProgress,
        }];
        let bot = Bot::with_checklists(vec![items.clone(), replacement.clone()]);
        let mut room = Room::new(vec![bot.clone()], RoomOptions::default());
        room.post_human("finish the project", &|_| {}).await;
        let saved = room.snapshot();
        assert_eq!(saved.checklists[&bot.config.id].items, items);
        room.post_human("start another project", &|_| {}).await;
        assert_eq!(
            room.snapshot().checklists[&bot.config.id].items,
            replacement
        );
        let runtime = ConcurrentRoom::new(Room::restore(vec![bot.clone()], saved));
        let batch = runtime.begin_post("new work", None, &|_| {}).await.unwrap();
        runtime.run(batch, &|_| {}).await;
        let requests = bot.requests.lock().unwrap();
        assert_eq!(requests.len(), 3);
        for request in &requests[1..] {
            assert!(!request.system.contains("Previous project step"));
            assert!(request.system.contains("fresh checklist"));
        }
    });
}

#[test]
fn only_lists_with_open_steps_get_continuation_guidance() {
    futures::executor::block_on(async {
        for (status, open) in [
            (TodoStatus::Pending, true),
            (TodoStatus::InProgress, true),
            (TodoStatus::Cancelled, false),
            (TodoStatus::Failed, true),
        ] {
            let items = vec![
                TodoItem {
                    text: "[S1] Inspect".into(),
                    status: TodoStatus::Completed,
                },
                TodoItem {
                    text: "[S2] Verify the previous project".into(),
                    status,
                },
            ];
            let bot = Bot::with_checklists(vec![items.clone()]);
            let mut room = Room::new(vec![bot.clone()], RoomOptions::default());
            room.post_human("start", &|_| {}).await;
            let mut restored = Room::restore(vec![bot.clone()], room.snapshot());
            restored.post_human("retry step 2", &|_| {}).await;
            let requests = bot.requests.lock().unwrap();
            let system = &requests[1].system;
            if open {
                assert!(system.contains(&serde_json::to_string(&items).unwrap()));
                assert!(system.contains("same task"));
                assert!(system.contains("fresh checklist"));
            } else {
                assert!(!system.contains("Verify the previous project"));
            }
        }
    });
}

#[test]
fn checklist_context_survives_turns_and_restart_but_clear_removes_it() {
    futures::executor::block_on(async {
        let bot = Bot::new();
        let mut room = Room::new(vec![bot.clone()], RoomOptions::default());
        room.post_human("create", &|_| {}).await;
        let other = Arc::new(ScriptedParticipant::new("other", &["Ready"]));
        room.add_participant(other.clone());
        room.post_human("@other check", &|_| {}).await;
        assert!(!other.requests()[0]
            .system
            .contains("Distinctive original wording"));
        room.post_human("@bot update", &|_| {}).await;
        assert!(bot.requests.lock().unwrap()[1]
            .system
            .contains("Distinctive original wording"));
        assert!(room.snapshot().fork(0).checklists.is_empty());
        let mut rewound = Room::restore(vec![bot.clone()], room.snapshot());
        rewound.rewind(0);
        assert!(rewound.snapshot().checklists.is_empty());
        let saved = serde_json::from_slice(&serde_json::to_vec(&room.snapshot()).unwrap()).unwrap();
        let mut restored = Room::restore(vec![bot.clone()], saved);
        restored.post_human("update again", &|_| {}).await;
        assert!(bot.requests.lock().unwrap()[2]
            .system
            .contains("Distinctive original wording"));
        restored.clear();
        restored.post_human("new task", &|_| {}).await;
        assert!(!bot.requests.lock().unwrap()[3]
            .system
            .contains("Distinctive original wording"));
    });
}
#[test]
fn concurrent_turns_restore_checklist_context() {
    futures::executor::block_on(async {
        let bot = Bot::new();
        let runtime = ConcurrentRoom::new(Room::new(vec![bot.clone()], RoomOptions::default()));
        for text in ["create", "update"] {
            let batch = runtime.begin_post(text, None, &|_| {}).await.unwrap();
            runtime.run(batch, &|_| {}).await;
        }
        assert!(bot.requests.lock().unwrap()[1]
            .system
            .contains("Distinctive original wording"));
    });
}
