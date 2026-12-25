//! The JSON shapes the UI depends on. If one of these tests fails, update
//! `src/types.ts` to match.

use apex_core::{
    Access, AgentTool, Backend, Message, ModelChoice, ParticipantConfig, ParticipantId, RoomEvent, RoomOptions,
    Speaker, TurnPolicy,
};
use serde_json::{json, to_value};

#[test]
fn participant_config_shapes() {
    let api = ParticipantConfig {
        can_read_images: false,
        id: ParticipantId::new("opus"),
        display_name: "Opus".into(),
        backend: Backend::OpenAiCompatible {
            base_url: "http://localhost:11434/v1".into(),
            model: "m".into(),
            api_key_env: None,
        },
        persona: "Be brief.".into(),
        access: Access::Edits,
        effort: Some("high".into()),
        speed: None,
        voice: None,
        appearance: None, media: None
    };
    assert_eq!(
        to_value(&api).unwrap(),
        json!({
            "id": "opus",
            "display_name": "Opus",
            "backend": {
                "kind": "open_ai_compatible",
                "base_url": "http://localhost:11434/v1",
                "model": "m",
                "api_key_env": null
            },
            "persona": "Be brief.",
            "access": "edits",
            "can_read_images": false,
            "effort": "high"
        })
    );

    let cli = Backend::Cli { program: "claude".into(), args: vec!["-p".into()] };
    assert_eq!(to_value(&cli).unwrap(), json!({ "kind": "cli", "program": "claude", "args": ["-p"] }));

    let agent = Backend::Agent { tool: AgentTool::ClaudeCode, model: Some("sonnet".into()) };
    assert_eq!(to_value(&agent).unwrap(), json!({ "kind": "agent", "tool": "claude_code", "model": "sonnet" }));
    assert_eq!(to_value(AgentTool::Codex).unwrap(), json!("codex"));
    assert_eq!(to_value(AgentTool::Gemini).unwrap(), json!("gemini"));
    assert_eq!(to_value(AgentTool::Grok).unwrap(), json!("grok"));
    assert_eq!(to_value(AgentTool::Muse).unwrap(), json!("muse"));
    let default_model: Backend = serde_json::from_value(json!({ "kind": "agent", "tool": "codex" })).unwrap();
    assert_eq!(default_model, Backend::Agent { tool: AgentTool::Codex, model: None });

    let scripted = Backend::Scripted { lines: vec!["hi".into()] };
    assert_eq!(to_value(&scripted).unwrap(), json!({ "kind": "scripted", "lines": ["hi"] }));
}

#[test]
fn participant_config_keeps_its_voice() {
    let saved = json!({
        "id": "null", "display_name": "Null",
        "backend": { "kind": "agent", "tool": "codex" },
        "voice": "bf_emma"
    });
    let config: ParticipantConfig = serde_json::from_value(saved).unwrap();
    assert_eq!(config.voice.as_deref(), Some("bf_emma"));
    assert_eq!(to_value(&config).unwrap()["voice"], json!("bf_emma"));
    let none: ParticipantConfig = serde_json::from_value(json!({
        "id": "null", "display_name": "Null", "backend": { "kind": "agent", "tool": "codex" }
    })).unwrap();
    assert_eq!(none.voice, None);
    assert!(to_value(&none).unwrap().get("voice").is_none());
}

#[test]
fn participant_config_accepts_the_minimum_the_ui_sends() {
    let parsed: ParticipantConfig = serde_json::from_value(json!({
        "id": "cli",
        "display_name": "Tool",
        "backend": { "kind": "cli", "program": "mytool" }
    }))
    .unwrap();
    assert_eq!(parsed.access, Access::Read);
    assert_eq!(parsed.persona, "");
    assert_eq!(parsed.effort, None);
    assert_eq!(parsed.appearance, None);
    assert_eq!(parsed.backend, Backend::Cli { program: "mytool".into(), args: vec![] });
}

#[test]
fn saved_agent_appearance_survives_a_config_round_trip() {
    let value = json!({
        "id": "null",
        "display_name": "Null",
        "backend": { "kind": "agent", "tool": "codex" },
        "appearance": { "seed": "saved-random-seed", "color": "#2dd4bf" }
    });
    let parsed: ParticipantConfig = serde_json::from_value(value.clone()).unwrap();
    let saved = to_value(&parsed).unwrap();
    assert_eq!(saved["appearance"], value["appearance"]);
    let restored: ParticipantConfig = serde_json::from_value(saved).unwrap();
    assert_eq!(restored, parsed);
}

#[test]
fn new_threads_have_no_round_limit() {
    assert_eq!(RoomOptions::default().max_bot_hops, None);
    let saved: RoomOptions =
        serde_json::from_value(json!({ "policy": "mention", "max_bot_hops": 3 })).unwrap();
    assert_eq!(saved.max_bot_hops, Some(3));
}

#[test]
fn room_options_shape() {
    let options = RoomOptions { policy: TurnPolicy::RoundRobin, max_bot_hops: Some(2), status_emojis: true };
    assert_eq!(to_value(options).unwrap(), json!({ "policy": "round_robin", "max_bot_hops": 2, "status_emojis": true }));
    assert!(!RoomOptions::default().status_emojis, "status emojis are off by default");
    // An older thread without the key keeps status emojis off.
    let old: RoomOptions = serde_json::from_value(json!({ "policy": "mention", "max_bot_hops": 3 })).unwrap();
    assert!(!old.status_emojis);
    // Unlimited travels as null, and old snapshots without the field keep the default of 3.
    let unlimited = RoomOptions { policy: TurnPolicy::Mention, max_bot_hops: None, status_emojis: false };
    assert_eq!(to_value(unlimited).unwrap(), json!({ "policy": "mention", "max_bot_hops": null }));
    let parsed: RoomOptions = serde_json::from_value(json!({ "policy": "mention", "max_bot_hops": null })).unwrap();
    assert_eq!(parsed.max_bot_hops, None);
    let missing: RoomOptions = serde_json::from_value(json!({ "policy": "mention" })).unwrap();
    assert_eq!(missing.max_bot_hops, Some(3));
    assert_eq!(to_value(TurnPolicy::Mention).unwrap(), json!("mention"));
    assert_eq!(to_value(TurnPolicy::Everyone).unwrap(), json!("everyone"));
}

#[test]
fn room_event_shapes() {
    let id = ParticipantId::new("opus");
    let human = Message { origin_seq: None, origin: None, client_message_id: None, reply_to_client_message_id: None, late_reply_from: None, model: None, servers: vec![], skills: vec![], dropped_skills: vec![], seq: 0, speaker: Speaker::Human, text: "hi".into(), at: None };
    let bot = Message { origin_seq: None, origin: None, client_message_id: None, reply_to_client_message_id: None, late_reply_from: None, model: None, servers: vec![], skills: vec![], dropped_skills: vec![], seq: 1, speaker: Speaker::Bot(id.clone()), text: "hello".into(), at: None };

    assert_eq!(
        to_value(RoomEvent::MessageAdded { message: human }).unwrap(),
        json!({ "type": "message_added", "message": { "seq": 0, "speaker": { "kind": "human" }, "text": "hi" } })
    );
    assert_eq!(
        to_value(RoomEvent::MessageAdded { message: bot }).unwrap(),
        json!({ "type": "message_added", "message": { "seq": 1, "speaker": { "kind": "bot", "id": "opus" }, "text": "hello" } })
    );
    // Replies saved before the model was recorded still load, and say nothing about it.
    let old: Message = serde_json::from_value(json!({ "seq": 1, "speaker": { "kind": "bot", "id": "opus" }, "text": "hello" })).unwrap();
    assert_eq!(old.model, None);
    assert_eq!(to_value(Message { model: Some("claude-opus-5-5".into()), ..old }).unwrap()["model"], "claude-opus-5-5");
    assert_eq!(to_value(RoomEvent::TurnStarted { id: id.clone() }).unwrap(), json!({ "type": "turn_started", "id": "opus" }));
    assert_eq!(
        to_value(RoomEvent::Delta { id: id.clone(), text: "he".into() }).unwrap(),
        json!({ "type": "delta", "id": "opus", "text": "he" })
    );
    assert_eq!(
        to_value(RoomEvent::Activity { id: id.clone(), text: "Reading a.rs".into() }).unwrap(),
        json!({ "type": "activity", "id": "opus", "text": "Reading a.rs" })
    );
    assert_eq!(
        to_value(RoomEvent::Usage { id: id.clone(), input_tokens: Some(10), output_tokens: None, cost_micros: None, cost_estimated: false, cached_input_tokens: None }).unwrap(),
        json!({ "type": "usage", "id": "opus", "input_tokens": 10, "output_tokens": null })
    );
    let action = apex_core::ProposedAction { kind: apex_core::ActionKind::Command, title: "Run a command".into(), detail: "ls".into(), expires_at: None, risky: false, every_time: false };
    assert_eq!(
        to_value(RoomEvent::ApprovalRequested { id: id.clone(), request: "ask-1".into(), action }).unwrap(),
        json!({ "type": "approval_requested", "id": "opus", "request": "ask-1", "action": { "kind": "command", "title": "Run a command", "detail": "ls", "risky": false } })
    );
    let mut rule = apex_core::AllowedRule::new(&id, &apex_core::ProposedAction { kind: apex_core::ActionKind::Command, title: "Run a command".into(), detail: "npm test".into(), expires_at: None, risky: false, every_time: false });
    rule.allowed_at = 1_791_100_800;
    assert_eq!(
        to_value(RoomEvent::AllowedChanged { allowed: vec![rule] }).unwrap(),
        json!({ "type": "allowed_changed", "allowed": [{ "by": "opus", "kind": "command", "title": "Run a command", "what": "npm test", "allowed_at": 1791100800, "risky": false }] })
    );
    assert_eq!(
        to_value(RoomEvent::ApprovalResolved { id: id.clone(), request: "ask-1".into(), approved: false }).unwrap(),
        json!({ "type": "approval_resolved", "id": "opus", "request": "ask-1", "approved": false })
    );
    assert_eq!(
        to_value(RoomEvent::Changed { id: id.clone(), change: apex_core::FileChange::new("a.rs", "-x\n+y\n+z\n") }).unwrap(),
        json!({ "type": "changed", "id": "opus", "change": { "path": "a.rs", "diff": "-x\n+y\n+z\n", "added": 2, "removed": 1 } })
    );
    assert_eq!(to_value(Access::Ask).unwrap(), json!("ask"));
    assert_eq!(to_value(RoomEvent::Passed { id: id.clone() }).unwrap(), json!({ "type": "passed", "id": "opus" }));
    assert_eq!(
        to_value(RoomEvent::Failed { id, error: "boom".into() }).unwrap(),
        json!({ "type": "failed", "id": "opus", "error": "boom" })
    );
    assert_eq!(
        to_value(RoomEvent::HopLimitReached { limit: 3, next: vec![ParticipantId::new("null")] }).unwrap(),
        json!({ "type": "hop_limit_reached", "limit": 3, "next": ["null"] })
    );
    assert_eq!(
        to_value(RoomEvent::Compacted { id: ParticipantId::new("opus"), summary: "s".into(), upto: 4 }).unwrap(),
        json!({ "type": "compacted", "id": "opus", "summary": "s", "upto": 4 })
    );
    assert_eq!(
        to_value(RoomEvent::ContextUsage { id: ParticipantId::new("opus"), used_tokens: 36_000, window_tokens: 200_000, estimated: false }).unwrap(),
        json!({ "type": "context_usage", "id": "opus", "used_tokens": 36000, "window_tokens": 200000 })
    );
    let plan = apex_core::PlanUsage {
        provider: AgentTool::ClaudeCode,
        windows: vec![
            apex_core::PlanWindow { name: "five_hour".into(), used_percent: 65, window_minutes: Some(300), resets_at: Some(1791063000) },
            apex_core::PlanWindow { name: "secondary".into(), used_percent: 19, window_minutes: None, resets_at: None },
        ],
        partial: false,
        reset_credits: None,
    };
    assert_eq!(
        to_value(RoomEvent::plan(&plan)).unwrap(),
        json!({ "type": "plan_usage", "provider": "claude_code", "partial": false, "windows": [
            { "name": "five_hour", "used_percent": 65, "window_minutes": 300, "resets_at": 1791063000 },
            { "name": "secondary", "used_percent": 19, "window_minutes": null, "resets_at": null }
        ] })
    );
    // A provider's own quota group says which model it belongs to.
    assert_eq!(
        to_value(RoomEvent::plan_for(&plan, Some(" Gemini-4-Argon ".into()))).unwrap()["model"],
        json!("gemini-4-argon")
    );
    assert_eq!(to_value(RoomEvent::plan_for(&plan, Some("  ".into()))).unwrap().get("model"), None);
    // Reset credits ride along only when the report listed them.
    let credits = apex_core::ResetCredits {
        available: 1,
        credits: vec![apex_core::ResetCredit { id: "c1".into(), title: Some("Full reset".into()), description: None, granted_at: 1790710015, expires_at: Some(1793302015) }],
        account: Some("mark".into()),
    };
    assert_eq!(
        to_value(RoomEvent::plan(&apex_core::PlanUsage { reset_credits: Some(credits), ..plan })).unwrap()["reset_credits"],
        json!({ "available": 1, "credits": [{ "id": "c1", "title": "Full reset", "granted_at": 1790710015, "expires_at": 1793302015 }], "account": "mark" })
    );
    assert_eq!(to_value(RoomEvent::Stopped).unwrap(), json!({ "type": "stopped" }));
    assert_eq!(to_value(RoomEvent::Idle).unwrap(), json!({ "type": "idle" }));
    assert_eq!(
        to_value(RoomEvent::ReadOnlyTurn {
            id: ParticipantId::new("opus"),
            editor: ParticipantId::new("opus"),
            reason: "no copy available".into(),
            line: "opus is read-only this turn: opus is editing and Deck couldn't make a separate copy (no copy available).".into(),
        }).unwrap(),
        json!({
            "type": "read_only_turn",
            "id": "opus",
            "editor": "opus",
            "reason": "no copy available",
            "line": "opus is read-only this turn: opus is editing and Deck couldn't make a separate copy (no copy available)."
        })
    );
}

#[test]
fn model_choice_shape() {
    let known = ModelChoice { id: "m".into(), label: Some("Model".into()), efforts: Some(vec!["low".into()]) };
    assert_eq!(to_value(known).unwrap(), json!({ "id": "m", "label": "Model", "efforts": ["low"] }));
    let bare = ModelChoice { id: "m".into(), label: None, efforts: None };
    assert_eq!(to_value(bare).unwrap(), json!({ "id": "m", "label": null, "efforts": null }));
}

#[test]
fn old_snapshots_without_pins_still_load() {
    let old = json!({ "participants": [], "transcript": [], "options": { "policy": "mention", "max_bot_hops": 3 } });
    let snapshot: apex_core::RoomSnapshot = serde_json::from_value(old).unwrap();
    assert!(snapshot.pins.is_empty());
    assert!(snapshot.changes.is_empty());
    assert!(snapshot.baseline.is_none());
    assert!(snapshot.usage.is_empty());
}

#[test]
fn change_records_shape() {
    let record = apex_core::ChangeRecord { by: ParticipantId::new("a"), path: "x.rs".into(), added: 1, removed: 2, seq: 3 };
    assert_eq!(to_value(&record).unwrap(), json!({ "by": "a", "path": "x.rs", "added": 1, "removed": 2, "seq": 3 }));
}

#[test]
fn tool_server_event_carries_canonical_tokens_and_aliases() {
    let event = RoomEvent::ToolServers {
        id: ParticipantId::new("null"),
        servers: vec![apex_core::server_request::ToolServer {
            token: "computer-use".into(), label: "Computer Use".into(), aliases: vec!["cua_repl".into()],
        }],
    };
    assert_eq!(to_value(event).unwrap(), json!({"type":"tool_servers", "id":"null",
        "servers":[{"token":"computer-use", "label":"Computer Use", "aliases":["cua_repl"]}]}));
}

#[test]
fn a_card_from_codexs_hook_says_when_it_is_denied() {
    let mut action = apex_core::ProposedAction {
        kind: apex_core::ActionKind::Tool,
        title: "x-mcp: post_tweet".into(),
        detail: "{}".into(),
        expires_at: None,
        risky: false,
        every_time: false,
    };
    assert_eq!(to_value(&action).unwrap(), json!({ "kind": "tool", "title": "x-mcp: post_tweet", "detail": "{}", "risky": false }), "no deadline, no field");
    action.expires_at = Some(1_791_100_000_000);
    assert_eq!(
        to_value(RoomEvent::ApprovalRequested { id: ParticipantId::new("null"), request: "ask-2".into(), action }).unwrap(),
        json!({ "type": "approval_requested", "id": "null", "request": "ask-2",
                "action": { "kind": "tool", "title": "x-mcp: post_tweet", "detail": "{}", "expires_at": 1_791_100_000_000u64, "risky": false } })
    );
    let older: apex_core::ProposedAction = serde_json::from_value(json!({ "kind": "command", "title": "Run a command", "detail": "ls" })).unwrap();
    assert_eq!(older.expires_at, None, "JSON without the field still reads");
}

#[test]
fn proposed_actions_say_whether_they_are_risky() {
    let risky = apex_core::ProposedAction { kind: apex_core::ActionKind::Tool, title: "x-mcp: post_tweet".into(), detail: "{}".into(), expires_at: None, risky: true, every_time: false };
    assert_eq!(
        to_value(&risky).unwrap(),
        json!({ "kind": "tool", "title": "x-mcp: post_tweet", "detail": "{}", "risky": true })
    );
    // Actions written before `risky` existed read as not risky.
    let old: apex_core::ProposedAction =
        serde_json::from_value(json!({ "kind": "command", "title": "Run a command", "detail": "ls" })).unwrap();
    assert!(!old.risky);
    assert!(!old.every_time);
    // Only an action asked every time carries the field, so older apps read the rest unchanged.
    let order = apex_core::ProposedAction { title: "robinhood: place_order".into(), every_time: true, ..risky };
    assert_eq!(
        to_value(&order).unwrap(),
        json!({ "kind": "tool", "title": "robinhood: place_order", "detail": "{}", "risky": true, "every_time": true })
    );
}

#[test]
fn rules_saved_before_dates_and_risk_still_load_and_match() {
    let old: Vec<apex_core::AllowedRule> = serde_json::from_value(json!([
        { "by": "null", "kind": "tool", "title": "x-mcp: post_tweet", "what": "x-mcp: post_tweet" },
        { "by": "null", "kind": "command", "title": "Run a command", "what": "npm test" }
    ]))
    .unwrap();
    assert_eq!((old[0].allowed_at, old[0].risky), (0, true), "only risky tools ever reached a card");
    assert_eq!((old[1].allowed_at, old[1].risky), (0, false));
    let null = ParticipantId::new("null");
    let run = apex_core::ProposedAction { kind: apex_core::ActionKind::Command, title: "Run a command".into(), detail: "npm test".into(), expires_at: None, risky: false, every_time: false };
    assert!(old[1].covers(&null, &run), "an old rule still answers");
    let desk = apex_core::ApprovalDesk::default();
    desk.set_allowed(old.clone());
    assert!(desk.forget(&old[1]), "Remove still works on an old rule");
    assert!(!desk.always_allowed(&null, &run));
}

#[test]
fn token_totals_are_saved_per_bot() {
    let mut snapshot: apex_core::RoomSnapshot = serde_json::from_value(
        json!({ "participants": [], "transcript": [], "options": { "policy": "mention", "max_bot_hops": 3 } }),
    )
    .unwrap();
    assert!(to_value(&snapshot).unwrap().get("usage").is_none(), "nothing written until a bot reports");
    let mut totals = apex_core::TokenTotals::default();
    totals.add(Some(1840), None, None);
    snapshot.usage.insert(ParticipantId::new("opus"), totals);
    // No reported cost field yet; the turn is counted as unknown cost instead of $0.
    assert_eq!(to_value(&snapshot).unwrap()["usage"], json!({ "opus": { "input": 1840, "output": 0, "turns": 1, "unknown_cost_turns": 1, "input_reported_turns": 1, "output_reported_turns": 0 } }));
    let mut paid = apex_core::TokenTotals::default();
    paid.add(Some(10), Some(2), Some(423));
    assert_eq!(to_value(paid).unwrap(), json!({ "input": 10, "output": 2, "turns": 1, "cost_micros": 423, "input_reported_turns": 1, "output_reported_turns": 1 }));
}

#[test]
fn work_step_and_todo_events_round_trip() {
    use apex_core::work_steps::{StepKind, StepStatus, TodoItem, TodoStatus, WorkStep};
    let step = WorkStep {
        key: "t1".into(),
        parent: None,
        kind: StepKind::Command,
        label: "git status".into(),
        folder: None,
        detail: "git status".into(),
        output: None,
        status: StepStatus::Running,
        exit_code: None,
        duration_ms: None,
        output_cut: false,
    };
    let event = RoomEvent::WorkStep { id: ParticipantId::new("opus"), step };
    let value = to_value(&event).unwrap();
    assert_eq!(value["type"], "work_step");
    assert_eq!(value["step"]["kind"], "command");
    assert_eq!(value["step"]["status"], "running");
    assert!(value["step"].get("output_cut").is_none());
    assert_eq!(serde_json::from_value::<RoomEvent>(value).unwrap(), event);

    let todo = RoomEvent::Todo {
        id: ParticipantId::new("opus"),
        items: vec![TodoItem { text: "Write tests".into(), status: TodoStatus::InProgress }],
    };
    let value = to_value(&todo).unwrap();
    assert_eq!(value["type"], "todo");
    assert_eq!(value["items"][0]["status"], "in_progress");
    assert_eq!(serde_json::from_value::<RoomEvent>(value).unwrap(), todo);
}

#[test]
fn old_config_without_the_field_loads() {
    let config: ParticipantConfig = serde_json::from_value(json!({
        "id":"old", "display_name":"Old", "backend":{"kind":"scripted","lines":[]}
    })).unwrap();
    assert_eq!(to_value(&config).unwrap()["can_read_images"], false);
}

/// The per-agent switch is gone (App permissions is one setting for the whole
/// Mac). A room saved with the old key still loads, the key grants nothing,
/// and the next save drops it.
#[test]
fn old_untethered_field_is_ignored() {
    let saved = json!({"id":"a","display_name":"A","backend":{"kind":"scripted"},"access":"full","untethered_computer":true});
    let config: ParticipantConfig = serde_json::from_value(saved).expect("an old saved agent still loads");
    assert_eq!(config.access, Access::Full);
    assert!(to_value(&config).unwrap().get("untethered_computer").is_none(), "the old key is not written back");
}
