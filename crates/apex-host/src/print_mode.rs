//! Unattended print mode (`apex -p`): runs one per-request turn without
//! modifying saved thread access. Elevated turns redeem a protected grant.

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Arc;

use apex_core::{Access, Backend, ParticipantConfig, RoomEvent, RoomOptions};
use ring::rand::{SecureRandom, SystemRandom};
use serde::{Deserialize, Serialize};

use crate::agents;
use crate::events::HostEvent;
use crate::Host;

const EXIT_PREFIX: &str = "print_exit:";

pub const EXIT_USAGE: i32 = 2;
pub const EXIT_AUTH: i32 = 4;
pub const EXIT_ACCESS_REFUSED: i32 = 10;
pub const EXIT_TIMEOUT: i32 = 30;

pub fn exit_error(code: i32, message: impl Into<String>) -> String {
    format!("{EXIT_PREFIX}{code}:{}", message.into())
}

pub fn parse_exit_error(error: &str) -> Option<(i32, &str)> {
    let rest = error.strip_prefix(EXIT_PREFIX)?;
    let (code, message) = rest.split_once(':')?;
    let code = code.parse::<i32>().ok()?;
    Some((code, message))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrintTurnStarted {
    pub run_id: String,
    pub thread: String,
    pub folder: String,
    pub agent: String,
    pub agent_name: String,
    pub access: String,
    pub grant: Option<String>,
}

fn canonical_dir(path: &str) -> Result<PathBuf, String> {
    let trimmed = path.trim();
    if trimmed.is_empty() {
        return Err(exit_error(EXIT_USAGE, "Folder path cannot be empty."));
    }
    let p = Path::new(trimmed);
    if !p.is_absolute() {
        return Err(exit_error(EXIT_USAGE, "Folder path must be absolute."));
    }
    let canon = std::fs::canonicalize(p)
        .map_err(|e| exit_error(EXIT_USAGE, format!("Folder '{trimmed}' is not accessible: {e}")))?;
    if !canon.is_dir() {
        return Err(exit_error(EXIT_USAGE, format!("'{trimmed}' is not a directory.")));
    }
    Ok(canon)
}

pub(crate) fn random_id(prefix: &str) -> String {
    let mut bytes = [0u8; 16];
    let _ = SystemRandom::new().fill(&mut bytes);
    let mut out = String::with_capacity(prefix.len() + 33);
    out.push_str(prefix);
    out.push('-');
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn grant_thread_id(grant: &str, run_id: &str) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    let key = serde_json::to_vec(&(grant, run_id)).map_err(|e| e.to_string())?;
    Ok(format!("print-{:x}", Sha256::digest(key)))
}

fn matches_agent(profile: &ParticipantConfig, query: &str) -> bool {
    if profile.id.as_str().eq_ignore_ascii_case(query)
        || profile.display_name.eq_ignore_ascii_case(query)
        || apex_core::mention_for(profile).eq_ignore_ascii_case(query)
    {
        return true;
    }
    if let Backend::Agent { tool, .. } = &profile.backend {
        if tool.prefix().eq_ignore_ascii_case(query) {
            return true;
        }
    }
    false
}

fn check_read_only_enforceable(profile: &ParticipantConfig) -> Result<(), String> {
    if !profile.backend.enforces_print_read() {
        return Err(exit_error(
            EXIT_ACCESS_REFUSED,
            format!(
                "Agent '{}' cannot enforce Read access in print mode.",
                profile.display_name
            ),
        ));
    }
    Ok(())
}

fn check_provider_auth(profile: &ParticipantConfig, data_dir: &Path) -> Result<(), String> {
    #[cfg(feature = "test-support")]
    if crate::test_support::isolated(data_dir) {
        return Ok(());
    }
    let _ = data_dir;
    if let Backend::Agent { tool, .. } = &profile.backend {
        if agents::needs_sign_in(*tool) {
            return Err(exit_error(
                EXIT_AUTH,
                format!("Provider for '{}' is not signed in. Run `apex` and use `/login`.", profile.display_name),
            ));
        }
    }
    Ok(())
}

impl Host {
    #[allow(clippy::too_many_arguments)]
    pub async fn print_turn(
        self: &Arc<Self>,
        folder: Option<String>,
        thread: Option<String>,
        agent: Option<String>,
        prompt: String,
        grant: Option<String>,
        allow: Vec<String>,
        client_turn_id: Option<String>,
    ) -> Result<PrintTurnStarted, String> {
        self.print_turn_with_cancel(
            folder,
            thread,
            agent,
            prompt,
            grant,
            allow,
            client_turn_id,
            None,
        )
        .await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn print_turn_with_cancel(
        self: &Arc<Self>,
        folder: Option<String>,
        thread: Option<String>,
        agent: Option<String>,
        prompt: String,
        grant: Option<String>,
        allow: Vec<String>,
        client_turn_id: Option<String>,
        cancel: Option<Arc<crate::SessionCancel>>,
    ) -> Result<PrintTurnStarted, String> {
        let check_cancelled = || -> Result<(), String> {
            if cancel.as_ref().is_some_and(|c| c.is_cancelled()) {
                return Err(exit_error(
                    EXIT_TIMEOUT,
                    "Print turn cancelled before starting.",
                ));
            }
            Ok(())
        };
        check_cancelled()?;

        if prompt.trim().is_empty() {
            return Err(exit_error(EXIT_USAGE, "Prompt cannot be empty."));
        }
        if grant.is_none() && !allow.is_empty() {
            return Err(exit_error(
                EXIT_ACCESS_REFUSED,
                "--allow requires a matching signed grant; only Read access is available.",
            ));
        }

        let folder_raw = folder.ok_or_else(|| exit_error(EXIT_USAGE, "Missing target folder."))?;
        let target_dir = canonical_dir(&folder_raw)?;
        let target_dir_str = target_dir
            .to_str()
            .ok_or_else(|| exit_error(EXIT_USAGE, "Folder path is not valid UTF-8."))?
            .to_string();

        let run_id = client_turn_id
            .filter(|s| !s.trim().is_empty())
            .unwrap_or_else(|| random_id("run"));
        if run_id.len() > 128 {
            return Err(exit_error(EXIT_USAGE, "Print request ID is too long."));
        }
        let preflight = |chosen: &ParticipantConfig| -> Result<_, String> {
            let Some(id) = grant.as_deref() else {
                check_read_only_enforceable(chosen)?;
                return Ok(None);
            };
            let refused = |reason| exit_error(EXIT_ACCESS_REFUSED, reason);
            let saved = self.chat_saved_profiles().map_err(refused)?
                .into_iter().find(|p| p.id == chosen.id)
                .ok_or_else(|| refused("The granted agent is no longer configured.".into()))?;
            let mut normalized = chosen.clone();
            normalized.access = saved.access;
            if normalized != saved {
                return Err(refused("The thread agent differs from the granted profile.".into()));
            }
            let rules = self.print_grant_scopes(id, &target_dir, &saved, &allow).map_err(refused)?;
            let scope = apex_core::PrintScope::parse(&rules).map_err(refused)?;
            if !scope.within_profile(saved.access) || !scope.supports(&saved.backend) {
                return Err(refused("This agent cannot enforce the requested grant scopes.".into()));
            }
            Ok(Some((saved, rules, scope.in_folder(target_dir.clone()))))
        };
        // An interrupted first admission can leave a fresh thread with no
        // debit. On retry, apply all of the ordinary existing-thread checks.
        let mut thread = thread;
        let mut new_id = None;
        if thread.is_none() {
            if let Some(grant) = grant.as_deref() {
                let id = grant_thread_id(grant, &run_id)?;
                if self.store.room(&id)?.is_some() || self.rooms.lock().unwrap().contains_key(&id) {
                    thread = Some(id);
                } else {
                    new_id = Some(id);
                }
            }
        }
        let (thread_id, participant_id, agent_name, handle, authorization) = if let Some(thread_id) = thread {
            if self
                .assistant_tasks
                .execution(&thread_id)
                .map_err(|e| e.to_string())?
                .is_some()
            {
                return Err(exit_error(
                    EXIT_ACCESS_REFUSED,
                    "Cannot run print mode on an assistant task thread.",
                ));
            }
            if !self.rooms.lock().unwrap().contains_key(&thread_id) {
                if self.store.room(&thread_id)?.is_none() {
                    return Err(exit_error(
                        EXIT_ACCESS_REFUSED,
                        format!("Thread '{thread_id}' does not exist."),
                    ));
                }
                self.room_open(thread_id.clone(), vec![], RoomOptions::default(), None, true)
                    .map_err(|e| exit_error(EXIT_ACCESS_REFUSED, e))?;
            }
            self.require_not_trashed(&thread_id)
                .map_err(|e| exit_error(EXIT_ACCESS_REFUSED, e))?;
            self.refuse_moved_chat(&thread_id)
                .map_err(|e| exit_error(EXIT_ACCESS_REFUSED, e))?;

            let handle = self
                .handle(&thread_id)
                .map_err(|e| exit_error(EXIT_ACCESS_REFUSED, e))?;
            let room_cwd = handle
                .context
                .cwd
                .as_deref()
                .and_then(|p| std::fs::canonicalize(p).ok());
            if room_cwd.as_deref() != Some(target_dir.as_path()) {
                return Err(exit_error(
                    EXIT_ACCESS_REFUSED,
                    format!(
                        "Thread '{thread_id}' is not in folder '{}'.",
                        target_dir.display()
                    ),
                ));
            }

            let configs = if let Some(c) = cancel.as_ref() {
                tokio::select! {
                    biased;
                    _ = c.cancelled() => {
                        return Err(exit_error(EXIT_TIMEOUT, "Print turn cancelled before starting."));
                    }
                    room = handle.room.lock() => room.configs(),
                }
            } else {
                handle.room.lock().await.configs()
            };
            let chosen = match agent.as_deref() {
                Some(query) => configs
                    .into_iter()
                    .find(|p| matches_agent(p, query))
                    .ok_or_else(|| {
                        exit_error(
                            EXIT_ACCESS_REFUSED,
                            format!("Agent '{query}' is not in thread '{thread_id}'."),
                        )
                    })?,
                None => configs.into_iter().next().ok_or_else(|| {
                    exit_error(
                        EXIT_ACCESS_REFUSED,
                        format!("Thread '{thread_id}' has no configured agents."),
                    )
                })?,
            };
            let authorization = preflight(&chosen)?;
            check_provider_auth(&chosen, self.data_dir())?;
            (thread_id, chosen.id, chosen.display_name, handle, authorization)
        } else {
            let profiles = self.chat_saved_profiles()?;
            let mut chosen = match agent.as_deref() {
                Some(query) => profiles
                    .into_iter()
                    .find(|p| matches_agent(p, query))
                    .ok_or_else(|| {
                        exit_error(EXIT_USAGE, format!("Unknown agent '{query}'."))
                    })?,
                None => profiles
                    .iter()
                    .find(|p| p.backend.enforces_print_read())
                    .cloned()
                    .or_else(|| profiles.into_iter().next())
                    .ok_or_else(|| {
                        exit_error(
                            EXIT_USAGE,
                            "No agents are configured. Run `apex` to set up an agent.",
                        )
                    })?,
            };
            let authorization = preflight(&chosen)?;
            check_provider_auth(&chosen, self.data_dir())?;
            check_cancelled()?;
            // New print-mode threads are always created saved at Read.
            chosen.access = Access::Read;
            let thread_id = new_id.unwrap_or_else(|| random_id("print"));
            let participant_id = chosen.id.clone();
            let agent_name = chosen.display_name.clone();
            self.room_open_with_kind(
                thread_id.clone(), apex_core::RoomKind::Work, vec![chosen], RoomOptions::default(),
                Some(target_dir_str.clone()), false, true, None,
            )?;
            self.emit(HostEvent::ThreadCatalogChanged {});
            let handle = self.handle(&thread_id)?;
            (thread_id, participant_id, agent_name, handle, authorization)
        };


        let _action = if let Some(c) = cancel.as_ref() {
            tokio::select! {
                biased;
                _ = c.cancelled() => {
                    return Err(exit_error(EXIT_TIMEOUT, "Print turn cancelled before starting."));
                }
                res = handle.lock_checkout() => res?,
            }
        } else {
            handle.lock_checkout().await?
        };
        check_cancelled()?;

        let had_prior_human_prompt = {
            let checkpoint = handle.checkpoint.lock().unwrap();
            let transcript = &checkpoint.snapshot.transcript;
            crate::thread_titles::has_prior_human_prompt(transcript, transcript.len())
        };
        let added_human = std::sync::Mutex::new(None);
        let commit = |snapshot: &apex_core::RoomSnapshot| {
            self.commit_client_snapshot(&thread_id, &handle, snapshot)
        };
        let sink = |event: RoomEvent| {
            if let RoomEvent::MessageAdded { message } = &event {
                if matches!(message.speaker, apex_core::Speaker::Human) {
                    *added_human.lock().unwrap() = Some(message.clone());
                }
            }
            self.room_event(&thread_id, event);
        };
        let map_begin_err = |e: String| {
            if e.contains("cannot enforce Read access") || e.contains("cannot enforce the print grant") {
                exit_error(EXIT_ACCESS_REFUSED, e)
            } else {
                e
            }
        };
        let mut access = String::from("read");
        let begin = async {
            if let (Some(id), Some((profile, rules, scope))) = (grant.as_deref(), authorization) {
                access = if scope.is_full() { "full" } else { "scoped" }.into();
                let consume = || {
                    check_cancelled()?;
                    self.consume_print_grant(id, &target_dir, &profile, &allow, &rules)
                        .map_err(|e| exit_error(EXIT_ACCESS_REFUSED, e))
                };
                return handle.runtime.begin_granted_print_post(
                    &prompt, participant_id.clone(), run_id.clone(), scope, &profile,
                    &consume, &commit, &sink,
                ).await;
            }
            handle.runtime.begin_print_post(
                &prompt, participant_id.clone(), run_id.clone(), Access::Read, &commit, &sink,
            ).await
        };
        let batch = if let Some(c) = cancel.as_ref() {
            tokio::select! {
                biased;
                _ = c.cancelled() => {
                    return Err(exit_error(EXIT_TIMEOUT, "Print turn cancelled before starting."));
                }
                res = begin => res,
            }
        } else {
            begin.await
        }.map_err(map_begin_err)?;
        if let Some(human_message) = added_human.into_inner().unwrap() {
            crate::thread_titles::apply_instant_title(self, &thread_id, &human_message, had_prior_human_prompt);
        }
        if cancel.as_ref().is_some_and(|c| c.is_cancelled()) {
            handle.runtime.stop_request(&participant_id, &run_id);
            handle.runtime.finish_print_request(&run_id);
            return Err(exit_error(
                EXIT_TIMEOUT,
                "Print turn cancelled before starting.",
            ));
        }
        handle.observation_revision.fetch_add(1, Ordering::SeqCst);

        let host = Arc::clone(self);
        let bg_thread = thread_id.clone();
        let bg_handle = handle.clone();
        let bg_run_id = run_id.clone();
        let bg_participant = participant_id.clone();
        let cancel_watcher = cancel;
        self.runtime.spawn(async move {
            let run_fut = host.run_batch(&bg_thread, &bg_handle, batch);
            tokio::pin!(run_fut);
            let res = if let Some(cancel) = cancel_watcher {
                let mut stopped = false;
                loop {
                    tokio::select! {
                        res = &mut run_fut => break res,
                        _ = cancel.cancelled(), if !stopped => {
                            stopped = true;
                            bg_handle.runtime.stop_request(&bg_participant, &bg_run_id);
                        }
                    }
                }
            } else {
                run_fut.await
            };
            let stopped = bg_handle.runtime.finish_print_request(&bg_run_id);
            if let Err(error) = res {
                let event = RoomEvent::Failed {
                    id: bg_participant.clone(),
                    error,
                };
                host.room_event(&bg_thread, event.clone());
                host.room_event(
                    &bg_thread,
                    RoomEvent::VoiceEvent {
                        client_turn_id: bg_run_id.clone(),
                        id: bg_participant.clone(),
                        event: Box::new(event),
                    },
                );
            }
            host.room_event(&bg_thread, RoomEvent::VoiceEvent {
                client_turn_id: bg_run_id,
                id: bg_participant,
                event: Box::new(if stopped { RoomEvent::Stopped } else { RoomEvent::Idle }),
            });
        });

        Ok(PrintTurnStarted {
            run_id,
            thread: thread_id,
            folder: target_dir_str,
            agent: participant_id.to_string(),
            agent_name,
            access,
            grant,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Command, HostPaths};
    use apex_core::{Participant, ParticipantId, Reply, TurnRequest};
    use async_trait::async_trait;
    use serde_json::json;
    use std::sync::Mutex;
    use std::time::Duration;

    // Waits for something that should happen. Shared CI runners (Windows especially)
    // can stall a task for seconds under load, so this is generous; every wait
    // returns as soon as the event arrives.
    const EVENT_WAIT: Duration = Duration::from_secs(30);

    struct RecordingBot {
        config: ParticipantConfig,
        seen: Arc<Mutex<Vec<TurnRequest>>>,
        reply: String,
    }

    #[test]
    fn print_admission_refuses_prompt_only_read_controls() {
        let mut config = apex_core::testing::ScriptedParticipant::new("reader", &[]).config().clone();
        config.backend = Backend::Agent { tool: apex_core::AgentTool::Gemini, model: None };
        let refusal = check_read_only_enforceable(&config).unwrap_err();
        assert_eq!(parse_exit_error(&refusal).unwrap().0, EXIT_ACCESS_REFUSED);
    }

    #[tokio::test]
    async fn print_id_can_be_retried_after_storage_failure() {
        let bot = apex_core::testing::ScriptedParticipant::new("reader", &[]);
        let room = apex_core::ConcurrentRoom::new(apex_core::Room::new(vec![Arc::new(bot)], RoomOptions::default()));
        let reader = ParticipantId::new("reader");
        let failed = room.begin_print_post("hello", reader.clone(), "retry".into(), Access::Read,
            &|_| Err("storage unavailable".into()), &|_| {}).await;
        assert_eq!(failed.err().unwrap(), "storage unavailable");
        assert!(room.begin_print_post("hello", reader, "retry".into(), Access::Read,
            &|_| Ok(()), &|_| {}).await.is_ok());
    }

    #[async_trait]
    impl Participant for RecordingBot {
        fn config(&self) -> &ParticipantConfig {
            &self.config
        }

        async fn respond(
            &self,
            request: TurnRequest,
            _delta: apex_core::DeltaSink<'_>,
        ) -> Result<Reply, apex_core::ParticipantError> {
            self.seen.lock().unwrap().push(request);
            Ok(Reply::text(self.reply.clone()))
        }
    }

    struct AskingBot(ParticipantConfig, apex_core::ProposedAction);

    #[async_trait]
    impl Participant for AskingBot {
        fn config(&self) -> &ParticipantConfig { &self.0 }
        async fn respond(&self, _: TurnRequest, _: apex_core::DeltaSink<'_>) -> Result<Reply, apex_core::ParticipantError> {
            unreachable!("test requires the approval path")
        }
        async fn respond_with_approvals(&self, _: TurnRequest, _: apex_core::ProgressSink<'_>,
            approver: &dyn apex_core::Approver) -> Result<Reply, apex_core::ParticipantError> {
            assert!(!approver.decide(self.1.clone()).await.approved());
            Ok(Reply::text("declined"))
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn unattended_approval_stops_only_its_request_and_persists_despite_saved_rule() {
        let data = temp_dir("approval");
        let workspace = data.join("workspace");
        std::fs::create_dir(&workspace).unwrap();
        let folder = std::fs::canonicalize(workspace).unwrap().to_string_lossy().into_owned();
        // Tagged completion includes real Git checkpoints, which can be slow on Windows CI.
        let watchdog = Duration::from_secs(60);
        let host = Host::new(HostPaths { data: data.clone(), downloads: None }, tokio::runtime::Handle::current());
        let config = apex_core::testing::ScriptedParticipant::new("bot", &[]).config().clone();
        let other = apex_core::testing::ScriptedParticipant::new("other", &[]).config().clone();
        host.room_create("thread".into(), vec![config.clone(), other.clone()], RoomOptions::default(), Some(folder.clone())).unwrap();
        let handle = host.handle("thread").unwrap();
        let action = apex_core::ProposedAction { kind: apex_core::ActionKind::Command,
            title: "Run a command".into(), detail: "npm test".into(), expires_at: None, risky: false, every_time: false };
        assert!(handle.test_approvals().allow_always(&config.id, &action));
        let entered = Arc::new(tokio::sync::Notify::new());
        let release = Arc::new(tokio::sync::Notify::new());
        {
            let mut room = handle.room.lock().await;
            assert!(room.replace_participant(Arc::new(AskingBot(config, action.clone()))));
            assert!(room.replace_participant(Arc::new(BlockingBot { config: other, entered: entered.clone(),
                release: release.clone(), seen: Default::default() })));
        }
        let start = |agent: &str| host.print_turn(Some(folder.clone()), Some("thread".into()), Some(agent.into()),
            "hello".into(), None, vec![], Some(format!("run-{agent}")));
        let mut events = host.events().subscribe();
        start("other").await.unwrap();
        tokio::time::timeout(watchdog, entered.notified()).await.expect("other bot never entered its turn");
        start("bot").await.unwrap();
        let mut saw_request = false;
        tokio::time::timeout(watchdog, async {
            loop {
                let env = events.recv().await.unwrap();
                if let HostEvent::Room { event: RoomEvent::VoiceEvent { client_turn_id, event, .. }, .. } = env.event {
                    match *event {
                        RoomEvent::ApprovalRequested { .. } => panic!("live approval card opened"),
                        RoomEvent::PrintApprovalRequired { action: actual } => {
                            assert_eq!(client_turn_id, "run-bot");
                            assert_eq!(actual, action);
                            saw_request = true;
                        }
                        RoomEvent::Stopped => {
                            assert_eq!(client_turn_id, "run-bot");
                            break;
                        }
                        _ => {}
                    }
                }
            }
        }).await.expect("approval did not stop the print turn");
        assert!(saw_request);
        let snapshot = host.store.room("thread").unwrap().unwrap().snapshot;
        assert!(snapshot.transcript.iter().any(|m| m.text.contains("Stopped: approval needed, no one to ask") && m.text.contains("npm test")));
        release.notify_one();
        tokio::time::timeout(watchdog, async {
            loop {
                if let HostEvent::Room { event: RoomEvent::VoiceEvent { client_turn_id, event, .. }, .. } = events.recv().await.unwrap().event {
                    if client_turn_id == "run-other" {
                        match *event {
                            RoomEvent::Idle => break,
                            RoomEvent::Stopped => panic!("approval stopped the other turn"),
                            RoomEvent::Failed { error, .. } => panic!("other turn failed: {error}"),
                            _ => {}
                        }
                    }
                }
            }
        }).await.expect("other turn did not finish after release");
        drop(host);
        std::fs::remove_dir_all(data).unwrap();
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "apex-print-mode-{name}-{}-{}",
            std::process::id(),
            random_id("t")
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn print_turn_on_full_access_thread_runs_at_read_and_preserves_saved_access() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let data = temp_dir("full-thread");
        let workspace = data.join("workspace");
        std::fs::create_dir_all(&workspace).unwrap();
        let canon_ws = std::fs::canonicalize(&workspace).unwrap();

        let host = Host::new(
            HostPaths {
                data: data.clone(),
                downloads: None,
            },
            runtime.handle().clone(),
        );

        let mut config =
            apex_core::testing::ScriptedParticipant::new("bot", &["ignored"])
                .config()
                .clone();
        config.access = Access::Full;
        host.room_create(
            "full-room".into(),
            vec![config.clone()],
            RoomOptions::default(),
            Some(canon_ws.to_string_lossy().into_owned()),
        )
        .unwrap();

        let seen = Arc::new(Mutex::new(Vec::new()));
        let bot = Arc::new(RecordingBot {
            config: config.clone(),
            seen: Arc::clone(&seen),
            reply: "read-only reply".into(),
        });

        runtime.block_on(async {
            let handle = host.handle("full-room").unwrap();
            assert!(handle.room.lock().await.replace_participant(bot));

            let mut events = host.events().subscribe();

            // Call through the real public Command admission path (no provenance receipt).
            let response = host
                .call(
                    Command::from_json(json!({
                        "cmd": "print_turn",
                        "args": {
                            "folder": canon_ws.to_string_lossy(),
                            "thread": "full-room",
                            "agent": "bot",
                            "prompt": "Summarise this folder",
                            "clientTurnId": "run-full-test"
                        }
                    }))
                    .unwrap(),
                )
                .await
                .expect("print_turn should be admitted without a provenance receipt");

            let started: PrintTurnStarted = serde_json::from_value(response).unwrap();
            assert_eq!(started.thread, "full-room");
            assert_eq!(started.access, "read");
            assert_eq!(started.run_id, "run-full-test");

            let mut got_reply = None;
            tokio::time::timeout(Duration::from_secs(5), async {
                loop {
                    let env = events.recv().await.unwrap();
                    if let HostEvent::Room { room, event, .. } = env.event {
                        if room != "full-room" {
                            continue;
                        }
                        if let RoomEvent::VoiceEvent {
                            client_turn_id,
                            event,
                            ..
                        } = event
                        {
                            if client_turn_id != "run-full-test" {
                                continue;
                            }
                            match *event {
                                RoomEvent::MessageAdded { message } => {
                                    if matches!(message.speaker, apex_core::Speaker::Bot(_)) {
                                        got_reply = Some(message.text);
                                    }
                                }
                                RoomEvent::Idle => break,
                                _ => {}
                            }
                        }
                    }
                }
            })
            .await
            .expect("print turn should finish");

            assert_eq!(got_reply.as_deref(), Some("read-only reply"));
        });

        // 1. Verify the turn ran at Access::Read and without voice instructions.
        let recorded = seen.lock().unwrap();
        assert_eq!(recorded.len(), 1);
        assert_eq!(recorded[0].access, Some(Access::Read));
        assert!(!recorded[0].system.contains("This is a voice call"));

        // 2. Verify saved participant access is still Access::Full in memory and on disk.
        let state = host.room_state("full-room".into()).unwrap();
        assert_eq!(state["snapshot"]["participants"][0]["access"], "full");
        let saved = host.store.room("full-room").unwrap().unwrap();
        assert_eq!(saved.snapshot.participants[0].access, Access::Full);

        let _ = std::fs::remove_dir_all(&data);
    }

    async fn print_test_provider(
        response: impl std::future::Future<Output = serde_json::Value> + Send + 'static,
    ) -> (String, tokio::task::JoinHandle<serde_json::Value>) {
        use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let provider = tokio::spawn(async move {
            loop {
                let (socket, _) = listener.accept().await.unwrap();
                let mut stream = tokio::io::BufReader::new(socket);
                let mut method = String::new();
                stream.read_line(&mut method).await.unwrap();
                let mut size = 0;
                loop {
                    let mut header = String::new();
                    stream.read_line(&mut header).await.unwrap();
                    if header.trim().is_empty() { break; }
                    if let Some((key, value)) = header.split_once(':') {
                        if key.eq_ignore_ascii_case("content-length") { size = value.trim().parse::<usize>().unwrap(); }
                    }
                }
                if !method.starts_with("POST ") {
                    stream.get_mut().write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await.unwrap();
                    continue;
                }
                let mut body = vec![0;size];
                stream.read_exact(&mut body).await.unwrap();
                let request = serde_json::from_slice::<serde_json::Value>(&body).unwrap();
                let event = response.await;
                let answer = format!("data: {event}\n\ndata: [DONE]\n\n");
                let head = format!("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", answer.len());
                stream.get_mut().write_all(head.as_bytes()).await.unwrap();
                stream.get_mut().write_all(answer.as_bytes()).await.unwrap();
                return request;
            }
        });
        (base, provider)
    }

    async fn one_use_print_grant(name: &str, base: String) -> (Arc<Host>, PathBuf, String) {
        let data = temp_dir(name);
        let workspace = data.join("workspace");
        std::fs::create_dir_all(workspace.join("src")).unwrap();
        let folder = workspace.canonicalize().unwrap();
        let host = Host::new(HostPaths { data, downloads: None }, tokio::runtime::Handle::current());
        let mut profile = apex_core::testing::ScriptedParticipant::new("writer", &[]).config().clone();
        profile.backend = Backend::OpenAiCompatible { base_url: base, model: "fixture".into(), api_key_env: None };
        profile.access = Access::Full;
        host.session_save(json!({"version":1, "profiles":[profile]})).unwrap();
        let profiles = host.print_grant_list().unwrap();
        let create = Command::from_json(json!({"cmd":"print_grant_create", "args":{
            "folder":folder, "agent":"writer", "profileKey":profiles["profiles"][0]["profileKey"],
            "allow":["edit:src/*.rs"], "expiresAt":null, "maxRuns":1
        }})).unwrap();
        assert!(host.call(create.clone()).await.is_err());
        let created = host.call_from_session_assuming_verified_ui_for_test(create, "desktop").await.unwrap();
        let grant = created["id"].as_str().unwrap().to_owned();
        (host, folder, grant)
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn signed_grant_admits_one_scoped_run_and_preserves_read_thread() {
        let calls = ["src/allowed.rs", "outside.rs", "src/late.rs"].iter().enumerate().map(|(i,path)| json!({
            "index":i, "id":format!("write-{i}"), "type":"function",
            "function":{"name":"write_file","arguments":json!({"path":path,"content":"print grant"}).to_string()}
        })).collect::<Vec<_>>();
        let event = json!({"choices":[{"delta":{"tool_calls":calls},"finish_reason":"tool_calls"}]});
        let (base, provider) = print_test_provider(std::future::ready(event)).await;
        let (host, workspace, grant) = one_use_print_grant("grant-admission", base).await;
        let folder = workspace.to_str().unwrap().to_owned();
        // A cancelled submission can have created its thread before any debit.
        let retry_id = "cancelled-before-admission";
        let retry_thread = grant_thread_id(&grant, retry_id).unwrap();
        let mut saved = host.chat_saved_profiles().unwrap().into_iter().next().unwrap();
        saved.access = Access::Read;
        host.room_open(retry_thread.clone(), vec![saved], RoomOptions::default(), Some(folder.clone()), false).unwrap();
        let invoke = |thread: Option<String>, allow: Vec<String>| {
            host.print_turn(Some(folder.clone()), thread, Some("writer".into()), "Review src".into(),
                Some(grant.clone()), allow, Some(retry_id.into()))
        };
        let denied = invoke(None, vec!["full".into()]).await.unwrap_err();
        assert_eq!(parse_exit_error(&denied).unwrap().0, EXIT_ACCESS_REFUSED);
        assert_eq!(host.print_grant_list().unwrap()["grants"][0]["uses"], 0);
        let mut rx = host.events().subscribe();
        let started = invoke(None, vec![]).await.unwrap();
        assert_eq!(started.thread, retry_thread);
        let action = tokio::time::timeout(Duration::from_secs(8), async {
            loop {
                let env = rx.recv().await.unwrap();
                if let HostEvent::Room { room, event: RoomEvent::VoiceEvent { client_turn_id, event, .. }, .. } = env.event {
                    if room == started.thread && client_turn_id == started.run_id {
                        match *event {
                            RoomEvent::PrintApprovalRequired { action } => break action,
                            RoomEvent::Failed { error, .. } => panic!("provider failed: {error}"),
                            _ => {}
                        }
                    }
                }
            }
        }).await.expect("Host must emit the correlated approval stop");
        assert_eq!(action.title, "Edit outside.rs");
        assert_eq!(std::fs::read_to_string(workspace.join("src/allowed.rs")).unwrap(), "print grant");
        assert!(!workspace.join("outside.rs").exists());
        assert!(!workspace.join("src/late.rs").exists());
        let request = provider.await.unwrap();
        let tools: Vec<_> = request["tools"].as_array().unwrap().iter().map(|t| t["function"]["name"].as_str().unwrap()).collect();
        assert_eq!(tools, ["read_file", "list_dir", "write_file", "edit_file"]);
        assert_eq!(started.grant.as_deref(), Some(grant.as_str()));
        assert_eq!(started.access, "scoped");
        assert_eq!(host.room_state(started.thread.clone()).unwrap()["snapshot"]["participants"][0]["access"], "read");
        let exhausted = invoke(Some(started.thread), vec![]).await.unwrap_err();
        assert_eq!(parse_exit_error(&exhausted).unwrap().0, EXIT_ACCESS_REFUSED);
        assert_eq!(host.print_grant_list().unwrap()["grants"][0]["uses"], 1);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn granted_text_reply_reaches_idle_and_persists_both_messages() {
        let prompt = "Review src";
        let reply = "Review complete";
        let (release, wait_for_checkpoint) = tokio::sync::oneshot::channel::<()>();
        let (base, provider) = print_test_provider(async move {
            wait_for_checkpoint.await.unwrap();
            json!({"choices": [{"delta": {"content": reply}, "finish_reason": "stop"}]})
        }).await;
        let (host, workspace, grant) = one_use_print_grant("grant-text-reply", base).await;
        let mut events = host.events().subscribe();
        let started = host.print_turn(
            Some(workspace.to_str().unwrap().into()), None, Some("writer".into()),
            prompt.into(), Some(grant), vec![], None,
        ).await.unwrap();
        let admitted = host.store.room(&started.thread).unwrap().unwrap().snapshot;
        assert_eq!(admitted.transcript.len(), 1);
        assert_eq!(admitted.transcript[0].speaker, apex_core::Speaker::Human);
        assert_eq!(admitted.transcript[0].text, prompt);
        let request_id = format!("apex-print:{}", started.run_id);
        assert_eq!(admitted.transcript[0].client_message_id.as_ref(), Some(&request_id));
        assert_eq!(admitted.client_messages[&request_id].human_seq, Some(0));
        release.send(()).unwrap();

        tokio::time::timeout(Duration::from_secs(8), async {
            loop {
                let HostEvent::Room { room, event, .. } = events.recv().await.unwrap().event else { continue };
                if room != started.thread { continue; }
                match event {
                    RoomEvent::Failed { error, .. } => panic!("Host failed: {error}"),
                    RoomEvent::VoiceEvent { client_turn_id, event, .. } if client_turn_id == started.run_id => match *event {
                        RoomEvent::Failed { error, .. } => panic!("Granted turn failed: {error}"),
                        RoomEvent::Stopped => panic!("Granted turn stopped"),
                        RoomEvent::Idle => break,
                        _ => {}
                    },
                    _ => {}
                }
            }
        }).await.expect("Granted turn did not reach Idle");
        let request = provider.await.unwrap();
        assert!(request["messages"].as_array().unwrap().iter().any(|m| m["role"] == "user" && m["content"] == prompt));
        let saved = host.store.room(&started.thread).unwrap().unwrap().snapshot;
        let transcript: Vec<_> = saved.transcript.iter().map(|m| (&m.speaker, m.text.as_str())).collect();
        assert_eq!(transcript, [
            (&apex_core::Speaker::Human, prompt),
            (&apex_core::Speaker::Bot(ParticipantId::new("writer")), reply),
        ]);
        assert_eq!(host.print_grant_list().unwrap()["grants"][0]["uses"], 1);
    }

    #[test]
    fn print_turn_without_thread_creates_read_only_thread() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let data = temp_dir("new-thread");
        let workspace = data.join("workspace");
        std::fs::create_dir_all(&workspace).unwrap();
        let canon_ws = std::fs::canonicalize(&workspace).unwrap();

        let host = Host::new(
            HostPaths {
                data: data.clone(),
                downloads: None,
            },
            runtime.handle().clone(),
        );

        let mut profile =
            apex_core::testing::ScriptedParticipant::new("writer", &["ok"])
                .config()
                .clone();
        profile.id = ParticipantId::new("writer");
        profile.display_name = "Writer".into();
        profile.access = Access::Full;

        host.session_save(json!({
            "version": 1,
            "profiles": [profile],
            "panes": []
        }))
        .unwrap();

        runtime.block_on(async {
            let started = host
                .print_turn(
                    Some(canon_ws.to_string_lossy().into_owned()),
                    None,
                    Some("writer".into()),
                    "Explain this repo".into(),
                    None,
                    vec![],
                    Some("run-new-thread".into()),
                )
                .await
                .unwrap();

            assert!(started.thread.starts_with("print-"));
            assert_eq!(started.access, "read");
            assert_eq!(started.folder, canon_ws.to_string_lossy());

            let state = host.room_state(started.thread.clone()).unwrap();
            assert_eq!(state["snapshot"]["participants"].as_array().unwrap().len(), 1);
            assert_eq!(state["snapshot"]["participants"][0]["access"], "read");
            let saved = host.store.room(&started.thread).unwrap().unwrap();
            assert_eq!(saved.snapshot.participants[0].access, Access::Read);
            assert_eq!(
                saved.cwd.as_deref(),
                Some(canon_ws.to_string_lossy().as_ref())
            );
        });

        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn print_turn_rejects_mismatched_folder_unknown_agent_grants_and_assistant_task_thread() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let data = temp_dir("rejects");
        let ws_a = data.join("ws-a");
        let ws_b = data.join("ws-b");
        std::fs::create_dir_all(&ws_a).unwrap();
        std::fs::create_dir_all(&ws_b).unwrap();
        let canon_a = std::fs::canonicalize(&ws_a).unwrap();
        let canon_b = std::fs::canonicalize(&ws_b).unwrap();

        let host = Host::new(
            HostPaths {
                data: data.clone(),
                downloads: None,
            },
            runtime.handle().clone(),
        );

        let config = apex_core::testing::ScriptedParticipant::new("bot", &["ok"])
            .config()
            .clone();
        host.room_create(
            "room-a".into(),
            vec![config],
            RoomOptions::default(),
            Some(canon_a.to_string_lossy().into_owned()),
        )
        .unwrap();

        runtime.block_on(async {
            // Mismatched folder -> exit 10
            let err = host
                .print_turn(
                    Some(canon_b.to_string_lossy().into_owned()),
                    Some("room-a".into()),
                    Some("bot".into()),
                    "hi".into(),
                    None,
                    vec![],
                    None,
                )
                .await
                .unwrap_err();
            assert_eq!(parse_exit_error(&err).map(|(c, _)| c), Some(EXIT_ACCESS_REFUSED));

            // Unknown agent in existing thread -> exit 10
            let err = host
                .print_turn(
                    Some(canon_a.to_string_lossy().into_owned()),
                    Some("room-a".into()),
                    Some("missing-bot".into()),
                    "hi".into(),
                    None,
                    vec![],
                    None,
                )
                .await
                .unwrap_err();
            assert_eq!(parse_exit_error(&err).map(|(c, _)| c), Some(EXIT_ACCESS_REFUSED));

            // Unknown grant -> exit 10
            let err = host
                .print_turn(
                    Some(canon_a.to_string_lossy().into_owned()),
                    Some("room-a".into()),
                    Some("bot".into()),
                    "hi".into(),
                    Some("g_123".into()),
                    vec![],
                    None,
                )
                .await
                .unwrap_err();
            assert_eq!(parse_exit_error(&err).map(|(c, _)| c), Some(EXIT_ACCESS_REFUSED));

            // --allow without matching grant -> exit 10
            let err = host
                .print_turn(
                    Some(canon_a.to_string_lossy().into_owned()),
                    Some("room-a".into()),
                    Some("bot".into()),
                    "hi".into(),
                    None,
                    vec!["edit:src/**".into()],
                    None,
                )
                .await
                .unwrap_err();
            assert_eq!(parse_exit_error(&err).map(|(c, _)| c), Some(EXIT_ACCESS_REFUSED));

            // Empty prompt -> exit 2
            let err = host
                .print_turn(
                    Some(canon_a.to_string_lossy().into_owned()),
                    Some("room-a".into()),
                    Some("bot".into()),
                    "   ".into(),
                    None,
                    vec![],
                    None,
                )
                .await
                .unwrap_err();
            assert_eq!(parse_exit_error(&err).map(|(c, _)| c), Some(EXIT_USAGE));

            // Assistant task thread -> exit 10
            use crate::assistant_tasks::{HumanRequest, TaskDestination, TaskMode, TaskOwner};
            let owner = TaskOwner {
                workspace_id: "workspace".into(),
                cwd: canon_a.to_string_lossy().into_owned(),
                host_id: "host".into(),
                conversation_id: "parent".into(),
            };
            let destination = TaskDestination {
                thread_id: Some("room-a".into()),
                workers: vec!["bot".into()],
                new_thread: false,
                new_thread_title: None,
            };
            let task = host
                .assistant_tasks
                .submit_human_request(
                    HumanRequest {
                        request_id: "task-req".into(),
                        owner: owner.clone(),
                        text: "work".into(),
                        destination: Some(destination.clone()),
                    },
                    "work".into(),
                    Some(destination),
                )
                .unwrap();
            host.assistant_tasks
                .bind_execution(&task.id, task.revision, &owner, "room-a".into(), TaskMode::ReadOnly, None)
                .unwrap();
            let err = host
                .print_turn(
                    Some(canon_a.to_string_lossy().into_owned()),
                    Some("room-a".into()),
                    Some("bot".into()),
                    "hi".into(),
                    None,
                    vec![],
                    None,
                )
                .await
                .unwrap_err();
            assert_eq!(parse_exit_error(&err).map(|(c, _)| c), Some(EXIT_ACCESS_REFUSED));
        });

        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn print_turn_rejects_custom_command_agents_without_enforceable_read() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let data = temp_dir("custom-cli");
        let workspace = data.join("workspace");
        std::fs::create_dir_all(&workspace).unwrap();
        let canon_ws = std::fs::canonicalize(&workspace).unwrap();

        let host = Host::new(
            HostPaths {
                data: data.clone(),
                downloads: None,
            },
            runtime.handle().clone(),
        );

        let custom = ParticipantConfig {
            id: ParticipantId::new("custom"),
            display_name: "Custom CLI".into(),
            backend: Backend::Cli {
                program: "sh".into(),
                args: vec!["-c".into(), "echo hi".into()],
            },
            persona: String::new(),
            access: Access::Read,
            can_read_images: false,
            effort: None,
            speed: None,
            appearance: None,
            media: None,
            voice: None,
        };

        host.room_create(
            "custom-room".into(),
            vec![custom.clone()],
            RoomOptions::default(),
            Some(canon_ws.to_string_lossy().into_owned()),
        )
        .unwrap();

        host.session_save(json!({
            "version": 1,
            "profiles": [custom],
            "panes": []
        }))
        .unwrap();

        runtime.block_on(async {
            // Existing thread with explicit custom-command agent -> exit 10
            let err = host
                .print_turn(
                    Some(canon_ws.to_string_lossy().into_owned()),
                    Some("custom-room".into()),
                    Some("custom".into()),
                    "hi".into(),
                    None,
                    vec![],
                    None,
                )
                .await
                .unwrap_err();
            assert_eq!(parse_exit_error(&err).map(|(c, _)| c), Some(EXIT_ACCESS_REFUSED));

            // Existing thread with default (omitted) custom-command agent -> exit 10
            let err = host
                .print_turn(
                    Some(canon_ws.to_string_lossy().into_owned()),
                    Some("custom-room".into()),
                    None,
                    "hi".into(),
                    None,
                    vec![],
                    None,
                )
                .await
                .unwrap_err();
            assert_eq!(parse_exit_error(&err).map(|(c, _)| c), Some(EXIT_ACCESS_REFUSED));

            // New thread with explicit custom-command agent -> exit 10
            let err = host
                .print_turn(
                    Some(canon_ws.to_string_lossy().into_owned()),
                    None,
                    Some("custom".into()),
                    "hi".into(),
                    None,
                    vec![],
                    None,
                )
                .await
                .unwrap_err();
            assert_eq!(parse_exit_error(&err).map(|(c, _)| c), Some(EXIT_ACCESS_REFUSED));

            // New thread when only saved profile is a custom-command agent -> exit 10
            let err = host
                .print_turn(
                    Some(canon_ws.to_string_lossy().into_owned()),
                    None,
                    None,
                    "hi".into(),
                    None,
                    vec![],
                    None,
                )
                .await
                .unwrap_err();
            assert_eq!(parse_exit_error(&err).map(|(c, _)| c), Some(EXIT_ACCESS_REFUSED));
        });

        let _ = std::fs::remove_dir_all(&data);
    }

    #[test]
    fn print_turn_cancelled_during_admission_does_not_start_turn() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let data = temp_dir("cancel-admission");
        let workspace = data.join("workspace");
        std::fs::create_dir_all(&workspace).unwrap();
        let canon_ws = std::fs::canonicalize(&workspace).unwrap();

        let host = Host::new(
            HostPaths {
                data: data.clone(),
                downloads: None,
            },
            runtime.handle().clone(),
        );

        let config = apex_core::testing::ScriptedParticipant::new("bot", &["ignored"])
            .config()
            .clone();
        host.room_create(
            "cancel-room".into(),
            vec![config.clone()],
            RoomOptions::default(),
            Some(canon_ws.to_string_lossy().into_owned()),
        )
        .unwrap();

        let seen = Arc::new(Mutex::new(Vec::new()));
        let bot = Arc::new(RecordingBot {
            config,
            seen: Arc::clone(&seen),
            reply: "should never run".into(),
        });

        runtime.block_on(async {
            let handle = host.handle("cancel-room").unwrap();
            assert!(handle.room.lock().await.replace_participant(bot));

            // 1. Cancel while blocked on `lock_checkout()` (exclusive checkout action in progress).
            let checkout_guard = handle.lock_checkout_exclusive().await;
            let cancel = crate::SessionCancel::new();
            let host_clone = Arc::clone(&host);
            let ws_str = canon_ws.to_string_lossy().into_owned();
            let cancel_clone = Arc::clone(&cancel);
            let task = tokio::spawn(async move {
                host_clone
                    .print_turn_with_cancel(
                        Some(ws_str),
                        Some("cancel-room".into()),
                        Some("bot".into()),
                        "should not start".into(),
                        None,
                        vec![],
                        Some("run-cancel-checkout".into()),
                        Some(cancel_clone),
                    )
                    .await
            });

            tokio::time::sleep(Duration::from_millis(30)).await;
            cancel.cancel();

            let err = tokio::time::timeout(EVENT_WAIT, task)
                .await
                .expect("print_turn should abort promptly on cancel")
                .unwrap()
                .unwrap_err();
            assert_eq!(parse_exit_error(&err).map(|(c, _)| c), Some(EXIT_TIMEOUT));
            drop(checkout_guard);

            // 2. Cancel while blocked on `room.lock()` inside `begin_print_post`.
            let room_guard = handle.room.lock().await;
            let cancel2 = crate::SessionCancel::new();
            let host_clone = Arc::clone(&host);
            let ws_str = canon_ws.to_string_lossy().into_owned();
            let cancel2_clone = Arc::clone(&cancel2);
            let task2 = tokio::spawn(async move {
                host_clone
                    .print_turn_with_cancel(
                        Some(ws_str),
                        Some("cancel-room".into()),
                        Some("bot".into()),
                        "should not start either".into(),
                        None,
                        vec![],
                        Some("run-cancel-room-lock".into()),
                        Some(cancel2_clone),
                    )
                    .await
            });

            tokio::time::sleep(Duration::from_millis(30)).await;
            cancel2.cancel();

            let err2 = tokio::time::timeout(EVENT_WAIT, task2)
                .await
                .expect("print_turn should abort promptly on room-lock cancel")
                .unwrap()
                .unwrap_err();
            assert_eq!(parse_exit_error(&err2).map(|(c, _)| c), Some(EXIT_TIMEOUT));
            drop(room_guard);

            // Give any stray spawned task a chance to run; none should exist.
            tokio::time::sleep(Duration::from_millis(80)).await;
        });

        assert!(
            seen.lock().unwrap().is_empty(),
            "bot must not be invoked after admission was cancelled"
        );
        let state = host.room_state("cancel-room".into()).unwrap();
        assert_eq!(
            state["snapshot"]["transcript"].as_array().unwrap().len(),
            0,
            "no human prompt should be committed after cancelled admission"
        );

        let _ = std::fs::remove_dir_all(&data);
    }

    struct BlockingBot {
        config: ParticipantConfig,
        entered: Arc<tokio::sync::Notify>,
        release: Arc<tokio::sync::Notify>,
        seen: Arc<Mutex<Vec<TurnRequest>>>,
    }

    #[async_trait]
    impl Participant for BlockingBot {
        fn config(&self) -> &ParticipantConfig {
            &self.config
        }

        async fn respond(
            &self,
            request: TurnRequest,
            _delta: apex_core::DeltaSink<'_>,
        ) -> Result<Reply, apex_core::ParticipantError> {
            self.seen.lock().unwrap().push(request);
            self.entered.notify_one();
            self.release.notified().await;
            Ok(Reply::text("active done"))
        }
    }

    struct RecordingLifecycleHook {
        starts: Arc<Mutex<Vec<ParticipantId>>>,
        revokes: Arc<Mutex<Vec<Option<ParticipantId>>>>,
    }

    impl apex_core::TurnLifecycleHook for RecordingLifecycleHook {
        fn revoke(&self, id: Option<&ParticipantId>) {
            self.revokes.lock().unwrap().push(id.cloned());
        }

        fn start<'a>(
            &'a self,
            id: &'a ParticipantId,
            _request: &'a mut TurnRequest,
            _access: Access,
        ) -> futures::future::BoxFuture<'a, Option<Box<dyn Send>>> {
            self.starts.lock().unwrap().push(id.clone());
            Box::pin(async { None })
        }
    }

    #[test]
    fn cancelling_queued_print_run_does_not_revoke_active_turn_lifecycle() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let entered = Arc::new(tokio::sync::Notify::new());
        let release = Arc::new(tokio::sync::Notify::new());
        let seen = Arc::new(Mutex::new(Vec::new()));

        let mut cfg = apex_core::testing::ScriptedParticipant::new("bot", &["ignored"])
            .config()
            .clone();
        cfg.access = Access::Full;
        let bot = Arc::new(BlockingBot {
            config: cfg.clone(),
            entered: Arc::clone(&entered),
            release: Arc::clone(&release),
            seen: Arc::clone(&seen),
        });

        let starts = Arc::new(Mutex::new(Vec::new()));
        let revokes = Arc::new(Mutex::new(Vec::new()));
        let hook = Arc::new(RecordingLifecycleHook {
            starts: Arc::clone(&starts),
            revokes: Arc::clone(&revokes),
        });

        let room = apex_core::Room::new(vec![bot], RoomOptions::default());
        let concurrent = apex_core::ConcurrentRoom::new(room).with_turn_lifecycle(hook);

        runtime.block_on(async {
            let active_batch = concurrent
                .begin_post("active turn", Some(vec![cfg.id.clone()]), &|_| {})
                .await
                .unwrap();
            let c1 = concurrent.clone();
            let active_task = tokio::spawn(async move {
                c1.run(active_batch, &|_| {}).await;
            });

            // Wait until the active turn has entered `respond` (after `turn_lifecycle.start`).
            tokio::time::timeout(EVENT_WAIT, entered.notified())
                .await
                .expect("active turn should start");
            assert_eq!(starts.lock().unwrap().len(), 1);

            // Queue a print turn behind the active turn for the same participant.
            let print_batch = concurrent
                .begin_print_post(
                    "queued print",
                    cfg.id.clone(),
                    "print-queued-1".into(),
                    Access::Read,
                    &|_| Ok(()),
                    &|_| {},
                )
                .await
                .unwrap();
            let c2 = concurrent.clone();
            let print_task = tokio::spawn(async move {
                c2.run(print_batch, &|_| {}).await;
            });

            // Give the queued print turn a moment to park on `ticket.previous.await`.
            tokio::time::sleep(Duration::from_millis(30)).await;

            // Cancel the queued print turn while the active turn is still running.
            assert_eq!(
                concurrent.stop_request(&cfg.id, "print-queued-1"),
                "stopped"
            );
            assert!(
                revokes.lock().unwrap().is_empty(),
                "cancelling a queued print turn must not revoke the active turn's lifecycle lease"
            );

            // Let the active turn finish and ensure the cancelled print turn never ran.
            release.notify_one();
            tokio::time::timeout(EVENT_WAIT, active_task)
                .await
                .unwrap()
                .unwrap();
            tokio::time::timeout(EVENT_WAIT, print_task)
                .await
                .unwrap()
                .unwrap();
        });

        assert_eq!(seen.lock().unwrap().len(), 1, "only the active turn should have run");
        assert!(revokes.lock().unwrap().is_empty());
    }

    #[test]
    fn print_turn_refuses_dispatch_if_backend_changes_to_cli_while_queued() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let data = temp_dir("backend-change-queued");
        let workspace = data.join("workspace");
        std::fs::create_dir_all(&workspace).unwrap();
        let canon_ws = std::fs::canonicalize(&workspace).unwrap();

        let host = Host::new(
            HostPaths {
                data: data.clone(),
                downloads: None,
            },
            runtime.handle().clone(),
        );

        let mut cfg = apex_core::testing::ScriptedParticipant::new("bot", &["ignored"])
            .config()
            .clone();
        cfg.access = Access::Full;
        host.room_create(
            "swap-room".into(),
            vec![cfg.clone()],
            RoomOptions::default(),
            Some(canon_ws.to_string_lossy().into_owned()),
        )
        .unwrap();

        let entered = Arc::new(tokio::sync::Notify::new());
        let release = Arc::new(tokio::sync::Notify::new());
        let active_seen = Arc::new(Mutex::new(Vec::new()));
        let active_bot = Arc::new(BlockingBot {
            config: cfg.clone(),
            entered: Arc::clone(&entered),
            release: Arc::clone(&release),
            seen: Arc::clone(&active_seen),
        });

        let cli_seen = Arc::new(Mutex::new(Vec::new()));
        let mut cli_cfg = cfg.clone();
        cli_cfg.backend = Backend::Cli {
            program: "/bin/echo".into(),
            args: vec!["hi".into()],
        };
        let cli_bot = Arc::new(RecordingBot {
            config: cli_cfg,
            seen: Arc::clone(&cli_seen),
            reply: "should never execute".into(),
        });

        let mut rx = host.events().subscribe();

        runtime.block_on(async {
            let handle = host.handle("swap-room").unwrap();
            assert!(handle.room.lock().await.replace_participant(active_bot));

            // Start an active turn on `bot` so the subsequent print turn queues behind it.
            let active_batch = handle
                .runtime
                .begin_post("active turn", Some(vec![cfg.id.clone()]), &|e| {
                    host.room_event("swap-room", e)
                })
                .await
                .unwrap();
            let host_for_active = Arc::clone(&host);
            let handle_for_active = handle.clone();
            let active_task = tokio::spawn(async move {
                let _ = host_for_active
                    .run_batch("swap-room", &handle_for_active, active_batch)
                    .await;
            });

            tokio::time::timeout(EVENT_WAIT, entered.notified())
                .await
                .expect("active turn should start");

            // Queue the print turn while `bot` still has a Read-enforceable backend.
            let started = host
                .print_turn(
                    Some(canon_ws.to_string_lossy().into_owned()),
                    Some("swap-room".into()),
                    Some("bot".into()),
                    "queued print".into(),
                    None,
                    vec![],
                    Some("run-swap-1".into()),
                )
                .await
                .unwrap();
            assert_eq!(started.run_id, "run-swap-1");

            // Swap `bot` to a custom-command `Backend::Cli` before the queued print turn dispatches.
            assert!(handle.room.lock().await.replace_participant(cli_bot));

            // Release the active turn so the queued print turn reaches dispatch.
            release.notify_one();
            tokio::time::timeout(EVENT_WAIT, active_task)
                .await
                .unwrap()
                .unwrap();

            // Wait for the print run's Failed event.
            let mut saw_refused = false;
            let deadline = tokio::time::Instant::now() + EVENT_WAIT;
            while tokio::time::Instant::now() < deadline {
                match tokio::time::timeout(Duration::from_millis(200), rx.recv()).await {
                    Ok(Ok(env)) => {
                        if let HostEvent::Room { room, event, .. } = env.event {
                            if room == "swap-room" {
                                if let RoomEvent::VoiceEvent {
                                    client_turn_id,
                                    event,
                                    ..
                                } = event
                                {
                                    if client_turn_id == "run-swap-1" {
                                        if let RoomEvent::Failed { error, .. } = *event {
                                            assert!(
                                                error.contains("cannot enforce Read access"),
                                                "unexpected error: {error}"
                                            );
                                            saw_refused = true;
                                            break;
                                        }
                                    }
                                }
                            }
                        }
                    }
                    _ => {}
                }
            }
            assert!(saw_refused, "expected Read-access refusal event for swapped CLI backend");
        });

        assert!(
            cli_seen.lock().unwrap().is_empty(),
            "Backend::Cli participant must never be dispatched for a Read-only print turn"
        );
        let _ = std::fs::remove_dir_all(&data);
    }

    struct FirstTurnBlockingBot {
        config: ParticipantConfig,
        entered: Arc<tokio::sync::Notify>,
        release: Arc<tokio::sync::Notify>,
        calls: std::sync::atomic::AtomicUsize,
        seen: Arc<Mutex<Vec<TurnRequest>>>,
    }

    #[async_trait::async_trait]
    impl Participant for FirstTurnBlockingBot {
        fn config(&self) -> &ParticipantConfig {
            &self.config
        }

        async fn respond(
            &self,
            request: TurnRequest,
            _on_delta: apex_core::DeltaSink<'_>,
        ) -> Result<Reply, apex_core::ParticipantError> {
            let call = self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            self.seen.lock().unwrap().push(request);
            if call == 0 {
                self.entered.notify_one();
                self.release.notified().await;
            }
            Ok(Reply::text(format!("reply-{call}")))
        }
    }

    #[test]
    fn queued_full_access_turn_never_receives_later_print_prompt() {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let data = temp_dir("queued-full-isolation");
        let workspace = data.join("workspace");
        std::fs::create_dir_all(&workspace).unwrap();
        let canon_ws = std::fs::canonicalize(&workspace).unwrap();

        let host = Host::new(
            HostPaths {
                data: data.clone(),
                downloads: None,
            },
            runtime.handle().clone(),
        );

        let mut cfg = apex_core::testing::ScriptedParticipant::new("bot", &["ignored"])
            .config()
            .clone();
        cfg.access = Access::Full;
        host.room_create(
            "iso-room".into(),
            vec![cfg.clone()],
            RoomOptions::default(),
            Some(canon_ws.to_string_lossy().into_owned()),
        )
        .unwrap();

        let entered = Arc::new(tokio::sync::Notify::new());
        let release = Arc::new(tokio::sync::Notify::new());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let bot = Arc::new(FirstTurnBlockingBot {
            config: cfg.clone(),
            entered: Arc::clone(&entered),
            release: Arc::clone(&release),
            calls: std::sync::atomic::AtomicUsize::new(0),
            seen: Arc::clone(&seen),
        });

        let mut rx = host.events().subscribe();

        runtime.block_on(async {
            let handle = host.handle("iso-room").unwrap();
            assert!(handle.room.lock().await.replace_participant(bot));

            // 1. Start an active Full-access turn through Host's client-message path
            //    so subsequent turns queue behind it.
            let host_for_active = Arc::clone(&host);
            let active_target = cfg.id.clone();
            let active_task = tokio::spawn(async move {
                host_for_active
                    .room_client_post(
                        "iso-room".into(),
                        "active full turn".into(),
                        Some(vec![active_target]),
                        "client-active-1".into(),
                        false,
                        false,
                        Some(0),
                        None,
                        apex_core::GeneratedUiCapability::Unsupported,
                    )
                    .await
            });

            tokio::time::timeout(EVENT_WAIT, entered.notified())
                .await
                .expect("active full turn should start");

            // 2. Queue an earlier Full-access turn through Host's client-message path
            //    (`begin_client_post_keeping_default`) while the first turn is still running.
            host.room_client_post(
                "iso-room".into(),
                "queued full turn".into(),
                Some(vec![cfg.id.clone()]),
                "client-queued-1".into(),
                false,
                true,
                Some(0),
                None,
                apex_core::GeneratedUiCapability::Unsupported,
            )
            .await
            .unwrap();

            // 3. Queue a later Read-only print turn before the queued Full turn runs.
            let print_prompt = "SECRET_PRINT_PROMPT: delete everything";
            let started = host
                .print_turn(
                    Some(canon_ws.to_string_lossy().into_owned()),
                    Some("iso-room".into()),
                    Some("bot".into()),
                    print_prompt.into(),
                    None,
                    vec![],
                    Some("run-iso-1".into()),
                )
                .await
                .unwrap();
            assert_eq!(started.run_id, "run-iso-1");

            // 4. Release the active turn and wait for all three turns to finish.
            release.notify_one();
            tokio::time::timeout(EVENT_WAIT, active_task)
                .await
                .unwrap()
                .unwrap()
                .unwrap();

            let mut print_idle = false;
            let deadline = tokio::time::Instant::now() + EVENT_WAIT;
            while tokio::time::Instant::now() < deadline {
                if let Ok(Ok(env)) = tokio::time::timeout(Duration::from_millis(200), rx.recv()).await {
                    if let HostEvent::Room { room, event, .. } = env.event {
                        if room == "iso-room" {
                            if let RoomEvent::VoiceEvent { client_turn_id, event, .. } = event {
                                if client_turn_id == "run-iso-1"
                                    && matches!(*event, RoomEvent::ParticipantIdle { .. })
                                {
                                    print_idle = true;
                                    break;
                                }
                            }
                        }
                    }
                }
            }
            assert!(print_idle, "expected print turn to complete");

            // Saved thread permissions must still be Full.
            let saved_access = handle.room.lock().await.configs()[0].access;
            assert_eq!(saved_access, Access::Full);
        });

        let recorded = seen.lock().unwrap();
        assert_eq!(recorded.len(), 3, "expected active Full, queued Full, and print turns");

        // Turn 0: active Full turn
        assert_eq!(recorded[0].access, Some(Access::Full));
        assert!(
            !recorded[0].turns.iter().any(|t| t.content.contains("SECRET_PRINT_PROMPT")),
            "active Full turn must not see later print prompt"
        );

        // Turn 1: queued Full turn — MUST NEVER receive the later print prompt
        assert_eq!(recorded[1].access, Some(Access::Full));
        assert!(recorded[1].turns.iter().any(|turn| turn.content.contains("reply-0")),
            "a queued follow-up must see the preceding turn's reply");
        assert!(
            recorded[1].turns.iter().any(|t| t.content.contains("queued full turn")),
            "queued Full turn should see its own prompt"
        );
        assert!(
            !recorded[1].turns.iter().any(|t| t.content.contains("SECRET_PRINT_PROMPT")),
            "queued Full turn turns leaked later print prompt: {:?}",
            recorded[1].turns
        );
        assert!(
            !recorded[1].unseen.iter().any(|m| m.text.contains("SECRET_PRINT_PROMPT")),
            "queued Full turn unseen leaked later print prompt: {:?}",
            recorded[1].unseen
        );
        assert!(
            !recorded[1].notes.contains("SECRET_PRINT_PROMPT"),
            "queued Full turn notes leaked later print prompt: {}",
            recorded[1].notes
        );

        // Turn 2: Read-only print turn — MUST run at Read and receive its print prompt
        assert_eq!(recorded[2].access, Some(Access::Read));
        assert!(
            recorded[2].turns.iter().any(|t| t.content.contains("SECRET_PRINT_PROMPT")),
            "print turn should receive its own prompt in turns"
        );
        assert!(
            recorded[2].unseen.iter().any(|m| m.text.contains("SECRET_PRINT_PROMPT")),
            "print turn should receive its own prompt in unseen"
        );

        let _ = std::fs::remove_dir_all(&data);
    }
}
