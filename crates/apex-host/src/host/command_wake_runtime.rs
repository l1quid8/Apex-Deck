//! Host wiring for `task run`: admit the command against the agent's live
//! turn, hand it to `command_wake`, and deliver each result by waking the
//! same agent in the same thread.
use super::*;

use crate::command_wake::{self, Outcome, Record, Request};

/// Why a wake could not happen now.
enum Retry {
    Later,
    Never(String),
}

impl Host {
    pub(super) fn start_command_wake(self: &Arc<Self>) {
        let weak = Arc::downgrade(self);
        self.runtime.spawn(async move {
            // Results saved before a restart, including `Lost` ones.
            loop {
                let Some(host) = weak.upgrade() else { break };
                for record in host.command_wake.pending() {
                    host.deliver_command_result(&record.id).await;
                }
                drop(host);
                tokio::time::sleep(command_wake::RETRY_EVERY).await;
            }
        });
    }

    /// `"$APEX_DECK_BIN" task run --turn <id> -- <command>`.
    pub(crate) async fn task_run(
        self: &Arc<Self>, room: String, bot: String, turn: String, cwd: String, argv: Vec<String>, env: Vec<(String, String)>,
    ) -> Result<String, String> {
        self.refuse_moved_chat(&room)?;
        if self.assistant_tasks.execution(&room).map_err(|e| e.to_string())?.is_some() {
            return Err("Background commands aren't available in a task's own thread; the task runs its steps itself.".into());
        }
        let handle = self.handle(&room)?;
        handle.runtime.admit_command_turn(&ParticipantId::new(&bot), &turn).await?;
        let cwd = self.command_folder(&cwd)?;
        self.run_command(room, bot, cwd, argv, env)
    }

    /// Emit the authoritative active background commands for `room`.
    pub(crate) fn background_commands_changed(&self, room: &str) {
        let commands = self.command_wake.views_for_room(room);
        self.events.emit(HostEvent::RoomBackgroundCommandsChanged {
            room: room.to_owned(),
            commands,
            host_now: command_wake::now_ms(),
        });
    }

    /// Every thread's active background commands, keyed by room id, for sidebar
    /// and phone thread list indicators on closed threads.
    pub fn room_background_commands_list(&self) -> serde_json::Value {
        serde_json::json!({
            "commands": self.command_wake.views_all(),
            "hostNow": command_wake::now_ms(),
        })
    }

    fn mark_command_delivered(&self, id: &str, room: &str) {
        self.command_wake.delivered(id);
        self.background_commands_changed(room);
    }

    /// Start an admitted command; its result is delivered when it exits.
    pub(super) fn run_command(
        self: &Arc<Self>, room: String, bot: String, cwd: PathBuf, argv: Vec<String>, env: Vec<(String, String)>,
    ) -> Result<String, String> {
        let weak = Arc::downgrade(self);
        let runtime = self.runtime.clone();
        let room_for_done = room.clone();
        let room_for_emit = room.clone();
        let record = self.command_wake.start(Request { room, bot, argv, cwd, env }, move |id| {
            let Some(host) = weak.upgrade() else { return };
            host.background_commands_changed(&room_for_done);
            runtime.spawn(async move { host.deliver_command_result(&id).await });
        })?;
        self.background_commands_changed(&room_for_emit);
        Ok(format!(
            "Deck is running {} in {}. Log: {}. End your turn now and don't promise to carry on yourself: when the command finishes (at most {} hours), Deck wakes you in this thread with the exit code and the last {} lines. Stop in the thread cancels it.",
            record.command, record.cwd.display(), record.log.display(), command_wake::TIMEOUT.as_secs() / 3600, command_wake::TAIL_LINES,
        ))
    }

    /// The folder the command runs in: the agent's own working folder, as
    /// long as Full access is allowed there and Deck won't remove it when the
    /// agent's turn ends.
    pub(super) fn command_folder(&self, cwd: &str) -> Result<PathBuf, String> {
        let path = Path::new(cwd);
        if !path.is_absolute() {
            return Err("Deck needs the command's full folder path.".into());
        }
        let path = path.canonicalize().map_err(|e| format!("Can't use {cwd}: {e}"))?;
        if !path.is_dir() {
            return Err(format!("{cwd} is not a folder."));
        }
        if let Ok(data) = self.paths.data.canonicalize() {
            if path.starts_with(&data) {
                return Err("Commands can't run inside Deck's data folder.".into());
            }
        }
        crate::project_process::check_full_allowed(&self.paths.data, &path)?;
        if path.ancestors().any(crate::bot_copies::is_copy_work_path) {
            return Err("This is your temporary copy, and Deck removes it when your turn ends. Run \"$APEX_DECK_BIN\" task start <type>/<name> first, then run the command from the folder it prints.".into());
        }
        // Windows canonical paths are verbatim (\\?\C:\...), which cmd.exe
        // refuses as its working folder. The checks above used the canonical form.
        Ok(crate::assistant_git::external_path(&path).into_owned())
    }

    /// Wake the agent with one finished result, or keep it for the next pass.
    pub(super) async fn deliver_command_result(self: &Arc<Self>, id: &str) {
        let Some(_claim) = self.command_wake.claim(id) else { return };
        let Some(record) = self.command_wake.get(id).filter(|r| r.finished.is_some()) else { return };
        if self.store.room(&record.room).ok().flatten().is_none() && !self.rooms.lock().unwrap().contains_key(&record.room) {
            self.mark_command_delivered(id, &record.room);
            return;
        }
        // Archived, trashed or moved: nobody is working there, and a note would
        // reopen it. Drop the result; the log stays on disk.
        if self.store.chat_meta(&record.room).ok().flatten().is_some_and(|m| m.archived || m.trashed_at.is_some() || m.promoted_to.is_some() || m.moved_to.is_some()) {
            self.mark_command_delivered(id, &record.room);
            return;
        }
        let stopped = record.finished.as_ref().is_some_and(|f| f.outcome == Outcome::Stopped || f.silenced);
        let result = if stopped {
            // The person pressed Stop; waking the agent would undo that.
            Err(Retry::Never(command_wake::note(&record, false)))
        } else {
            self.wake_for_command(&record).await
        };
        match result {
            Ok(()) => self.mark_command_delivered(id, &record.room),
            Err(Retry::Later) => return,
            Err(Retry::Never(note)) => match self.deck_note(&record.room, note).await {
                Ok(()) => self.mark_command_delivered(id, &record.room),
                Err(why) => {
                    eprintln!("[apex-deck] could not post a command result in {}: {why}", record.room);
                    if self.command_wake.failed_attempt(id) >= command_wake::MAX_ATTEMPTS {
                        self.mark_command_delivered(id, &record.room);
                    }
                }
            },
        }
        // A copy waiting on this result was kept for it. The woken turn may
        // already have ended (its own sweep saw the record), or no turn ran.
        if self.command_wake.get(id).is_none() {
            self.sweep_agent_copies(&record.room).await;
        }
    }

    async fn wake_for_command(self: &Arc<Self>, record: &Record) -> Result<(), Retry> {
        if self.handle(&record.room).is_ok_and(|h| h.busy()) || self.active_runner(&record.room).unwrap_or(true) {
            return Err(Retry::Later);
        }
        let agent = ParticipantId::new(&record.bot);
        match self.wake_agent(&record.room, &agent, command_wake::note(record, true)).await {
            Ok(()) => Ok(()),
            Err(why) if why.starts_with("Wait for the current work") => Err(Retry::Later),
            // Plan mode came on or access was lowered while it ran.
            Err(why) if why.starts_with("The owner cannot take") => Err(Retry::Never(command_wake::note(record, false))),
            Err(why) => {
                eprintln!("[apex-deck] could not wake {} for its command in {}: {why}", record.bot, record.room);
                if self.command_wake.failed_attempt(&record.id) >= command_wake::MAX_ATTEMPTS {
                    Err(Retry::Never(command_wake::note(record, false)))
                } else {
                    Err(Retry::Later)
                }
            }
        }
    }
}
