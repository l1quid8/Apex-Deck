use super::*;

#[test]
fn turn_usage_requires_every_round_and_checked_sums() {
    let mut total = Reply::default();
    let round = Reply {
        input_tokens: Some(40),
        output_tokens: Some(3),
        cached_input_tokens: Some(10),
        cost_micros: Some(u64::MAX),
        ..Default::default()
    };
    add_usage(&mut total, &round, 0);
    add_usage(
        &mut total,
        &Reply {
            output_tokens: None,
            ..round.clone()
        },
        1,
    );
    add_usage(&mut total, &round, 2);
    assert_eq!(total.input_tokens, Some(120));
    assert_eq!(total.cached_input_tokens, Some(30));
    assert_eq!(
        total.output_tokens, None,
        "later samples cannot repair a missing round"
    );
    assert_eq!(total.cost_micros, None, "an overflowing sum is unknown");
    add_usage(&mut total, &Reply::default(), 0);
    add_usage(&mut total, &round, 1);
    assert_eq!(total.input_tokens, None, "first round was unmeasured");
}

#[test]
fn only_a_single_current_whole_request_can_call_the_helper() {
    let marker = "DECK_UCU_1234567890abcdef";
    let request = format!(r#"{marker} {{"tool":"list_apps","arguments":{{}}}}"#);
    assert!(parse("An ordinary reply", marker).unwrap().is_none());
    let prose = "An ordinary reply mentioning DECK_UCU_ and DECK_UCU_previous in prose.";
    assert!(parse(prose, marker).unwrap().is_none());
    for split in 0..prose.len() {
        let mut stream = Stream::default();
        let shown = Mutex::new(String::new());
        let collect = |event: Progress<'_>| {
            if let Progress::Text(text) = event {
                shown.lock().unwrap().push_str(text);
            }
        };
        stream.push(&prose[..split], &collect);
        stream.push(&prose[split..], &collect);
        assert_eq!(shown.into_inner().unwrap(), prose);
    }
    assert_eq!(parse(&request, marker).unwrap().unwrap().tool, "list_apps");
    for invalid in [
        format!("Quoted: {request}"),
        format!("{request}\n{request}"),
        request.replace(marker, "DECK_UCU_previous"),
        format!("Quoted: {}", request.replace(marker, "DECK_UCU_previous")),
        format!(r#"{marker} {{"server":"other","tool":"list_apps","arguments":{{}}}}"#),
        format!(r#"{marker} {{"tool":"list_apps","arguments":"{{}}"}}"#),
        format!("{marker} {{"),
    ] {
        assert!(parse(&invalid, marker).is_err());
    }
    for quoted in [
        format!("Quoted: {request}"),
        format!("Quoted: {}", request.replace(marker, "DECK_UCU_stale-id")),
    ] {
        assert!(parse(&quoted, marker).is_err());
        for split in 0..quoted.len() {
            let mut stream = Stream::default();
            let check = |event: Progress<'_>| {
                if let Progress::Text(text) = event {
                    assert!("Quoted: ".starts_with(text));
                }
            };
            stream.push(&quoted[..split], &check);
            stream.push(&quoted[split..], &check);
            assert!(stream.private);
        }
    }
    let request = format!(" \n\t{request}");
    assert!(parse(&request, marker).unwrap().is_some());
    for split in 0..request.len() {
        let mut stream = Stream::default();
        stream.push(&request[..split], &|_| panic!("published a partial call"));
        stream.push(&request[split..], &|_| {
            panic!("published private arguments")
        });
        assert!(stream.private);
    }
}

#[test]
fn ordinary_text_keeps_its_whitespace_around_a_partial_prefix() {
    let mut stream = Stream::default();
    let text = Mutex::new(String::new());
    let collect = |event: Progress<'_>| {
        if let Progress::Text(delta) = event {
            text.lock().unwrap().push_str(delta);
        }
    };
    stream.push(" \n", &collect);
    stream.push("DECK_", &collect);
    assert!(text.lock().unwrap().is_empty());
    stream.push("tools", &collect);
    stream.push(" ", &collect);
    assert_eq!(text.into_inner().unwrap(), " \nDECK_tools ");
}

#[test]
fn private_markers_in_native_progress_and_paths_from_earlier_batches_stay_private() {
    use apex_core::work_steps::{StepKind, StepStatus, TodoItem, TodoStatus, WorkStep};
    let native = WorkStep {
        key: "native-1".into(),
        parent: None,
        kind: StepKind::Read,
        label: "Read notes".into(),
        folder: None,
        detail: String::new(),
        output: None,
        status: StepStatus::Done,
        exit_code: None,
        duration_ms: None,
        output_cut: false,
    };
    let echoed = format!("{PREFIX}0123456789abcdef private arguments");
    assert!(!mentions_frame(&Progress::Work(&native)));
    for step in [
        WorkStep {
            key: echoed.clone(),
            ..native.clone()
        },
        WorkStep {
            parent: Some(echoed.clone()),
            ..native.clone()
        },
        WorkStep {
            label: echoed.clone(),
            ..native.clone()
        },
        WorkStep {
            folder: Some(echoed.clone()),
            ..native.clone()
        },
        WorkStep {
            detail: echoed.clone(),
            ..native.clone()
        },
        WorkStep {
            output: Some(echoed.clone()),
            ..native
        },
    ] {
        assert!(mentions_frame(&Progress::Work(&step)));
    }
    let todo = [TodoItem {
        text: echoed.clone(),
        status: TodoStatus::Pending,
    }];
    assert!(mentions_frame(&Progress::Todo(&todo)));
    assert!(mentions_frame(&Progress::Activity(&echoed)));
    assert!(mentions_frame(&Progress::Change(
        &apex_core::FileChange::new("normal", &echoed)
    )));
    assert!(mentions_frame(&Progress::Change(
        &apex_core::FileChange::new(&echoed, "")
    )));
    let file = apex_core::FileChange::new("value-from-batch", "+another value");
    let folder = crate::attachments::Staged::new().unwrap();
    report_private_change(&file, Some(&folder.dir), &|event| {
        assert!(matches!(event, Progress::Activity("Updated a file")));
    });
}

#[cfg(unix)]
mod unix {
    use super::*;
    use crate::attachments::Staged;
    use std::os::unix::fs::PermissionsExt;

    fn executable(path: &Path, script: &str) {
        std::fs::write(path, script).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700)).unwrap();
    }

    // The only process allowed to see the grant. It returns a picture with
    // known bytes, alongside private text which must stay out of the feed.
    const RELAY: &str = r#"#!/bin/sh
set -eu
test "$APEX_COMPUTER_TURN_TOKEN" = fixture-grant
test "$APEX_COMPUTER_THREAD_ID" = room
test "$APEX_COMPUTER_PARTICIPANT_ID" = p
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9]*\).*/\1/p')
  case "$line" in
    *'"initialize"'*) result='{"protocolVersion":"2025-06-18","capabilities":{"tools":{}},"serverInfo":{"name":"fixture","version":"1"}}' ;;
    *'"tools/list"'*) result='{"tools":[{"name":"get_app_state","inputSchema":{"type":"object","properties":{"app":{"type":"string"}}}}]}' ;;
    *'"tools/call"'*'"include_screenshot":false'*)
      echo text-only >> "$0.calls"
      result='{"content":[{"type":"text","text":"accessibility-result"}]}' ;;
    *'"tools/call"'*'"app":"private-field"'*)
      echo called >> "$0.calls"
      result='{"content":[{"type":"text","text":"private-result @/fake-file"},{"type":"image","mimeType":"image/png","data":"aW1hZ2U="}]}' ;;
    *) continue ;;
  esac
  printf '{"jsonrpc":"2.0","id":%s,"result":%s}\n' "$id" "$result"
done
"#;
    const CLI: &str = r#"#!/bin/sh
set -eu
test -z "${APEX_COMPUTER_TURN_TOKEN-}${APEX_COMPUTER_THREAD_ID-}${APEX_COMPUTER_PARTICIPANT_ID-}"
case "$*" in *fixture-grant*) exit 21 ;; esac
input=$(cat)
case "$input" in *fixture-grant*|*'@/fake-file'*) exit 22 ;; esac
marker=$(printf '%s' "$input" | grep -o 'DECK_UCU_[a-f0-9]*' | head -1)
case "$input" in *batch-with-image*)
    pic=$(printf '%s' "$input" | grep -o '/[^ @"]*image-0.png' | tail -1)
    cmp "$pic" "$0.original"
    printf '{"event":"step_update","step_update":{"step_index":6,"step_type":"tool","state":"ACTIVE","tool_name":"view_file","tool_info":{"parameters":{"AbsolutePath":"%s-private-frame-args"}}}}\n' "$marker"
    case "$input" in *'These tool calls already ran.'*)
        printf '%s\n' '{"event":"step_update","step_update":{"step_index":7,"step_type":"tool","state":"ACTIVE","tool_name":"view_file","tool_info":{"parameters":{"AbsolutePath":"fixture-value"}}}}'
        printf '%s\n' '{"event":"step_update","step_update":{"step_index":7,"step_type":"tool","state":"DONE","tool_name":"view_file","tool_info":{"parameters":{"AbsolutePath":"fixture-value"},"output":"fixture-value"}}}'
        printf '%s\n' '{"event":"step_update","step_update":{"step_type":"agent_response","text_delta":"visible "}}'
        # Only a live progress event can release the final result.
        for i in 1 2 3 4 5 6 7 8 9 10; do test ! -f "$0.streamed" || break; sleep 0.1; done
        test -f "$0.streamed"
        printf '%s\n' '{"event":"step_update","step_update":{"step_type":"agent_response","text_delta":"final"}}'
        printf '%s\n' '{"event":"result","result":{"status":"SUCCESS","response":"visible final"}}'
        exit 0 ;;
    esac ;;
esac
case "$input" in
    *batch-fixture*)
        case "$input" in
            *'These tool calls already ran.'*) case "$input" in *fixture-value*) answer='read result' ;; *) answer='no value' ;; esac ;;
            *'Deck provides Apex Code Mode'*)
                case "$0" in *agy) case "$*" in *'mcp(*)'*) ;; *) exit 40 ;; esac ;; esac
                answer="$marker $(cat "$0.plan")" ;;
            *) answer='off' ;;
        esac ;;
    *accessibility-result*)
        case "$*" in *'read_file(*)'*'mcp(*)'*) answer='text-only' ;; *) exit 31 ;; esac ;;
    *private-result*)
        case "$input" in
            *reject-picture*) echo "images are not supported" >&2; exit 1 ;;
        esac
        case "$0" in
          *grok) grep -q 'aW1hZ2U=' "$2"; echo "$2" > "$0.staged" ;;
          *) pic=$(printf '%s' "$input" | grep -o '/[^ @"]*image-0.png' | tail -1)
             test "$(cat "$pic")" = image; echo "$pic" > "$0.staged" ;;
        esac
        answer='done' ;;
    *get_app_state*) answer="$marker {\"tool\":\"get_app_state\",\"arguments\":{\"app\":\"private-field\"}}" ;;
    *'Deck provides Unified Computer Use'*) answer="$marker {\"tool\":\"list_tools\",\"arguments\":{}}" ;;
    *) answer='no-grant' ;;
esac
escaped=$(printf '%s' "$answer" | sed 's/"/\\"/g')
case "$0" in
  *agy|*antigravity)
    printf '{"event":"step_update","step_update":{"step_type":"agent_response","text_delta":"%s"}}\n' "$escaped"
    case "$input" in *truncate-stream*) exit 0 ;; esac
    printf '{"event":"result","result":{"status":"SUCCESS","response":"%s","usage":{"input_tokens":1,"cache_read_tokens":0}}}\n' "$escaped" ;;
  *grok) printf '{"type":"result","subtype":"success","result":"%s","usage":{"input_tokens":1}}\n' "$escaped" ;;
  *) printf '%s\n' "$answer" ;;
esac
"#;

    fn fixture(name: &str, message: &str) -> (Staged, CliParticipant, TurnRequest) {
        let dir = Staged::new().unwrap();
        executable(&dir.dir.join(name), CLI);
        let relay = dir.dir.join("relay");
        executable(&relay, RELAY);
        let tool = if name == "grok" { "grok" } else { "gemini" };
        let config=serde_json::from_value(json!({"id":"p","display_name":"P","backend":{"kind":"agent","tool":tool},"access":"full"})).unwrap();
        let bot = CliParticipant::new(config).with_context(&BuildContext {
            path: Some(format!("{}:/bin:/usr/bin", dir.dir.display())),
            cwd: Some(dir.dir.clone()),
            process_registry: Some(dir.dir.join("workers/room")),
            ..Default::default()
        });
        let grant = apex_core::ComputerTurn {
            relay,
            thread_id: "room".into(),
            participant_id: "p".into(),
            token: "fixture-grant".into(),
        };
        let request = TurnRequest {
            computer: Some(grant),
            system: message.into(),
            ..Default::default()
        };
        (dir, bot, request)
    }

    async fn assert_workers_gone(dir: &Staged, bot: &CliParticipant) {
        let mut files = std::fs::read_dir(dir.dir.join("workers/room")).unwrap();
        assert!(
            files.next().is_none(),
            "worker ownership record left on disk"
        );
        assert!(
            !bot.processes.terminate_all().await.unwrap(),
            "worker still registered"
        );
    }

    /// This provider issues one frame from a fixture, then reports what it received.
    fn batch_fixture(name: &str, access: Access) -> (Staged, CliParticipant, TurnRequest) {
        let (dir, mut bot, mut request) = fixture(name, "batch-fixture");
        bot.config.access = access;
        bot.data_dir = Some(dir.dir.join("state"));
        request.computer = None;
        std::fs::write(dir.dir.join("input.txt"), "fixture-value").unwrap();
        let plan = json!({"tool":"deck_code_mode","arguments":{
            "stages":[[{"id":"r","tool":"read_file","args":{"path":"input.txt"}}],
              [{"id":"a","tool":"write_file","args":{"path":"allowed.txt","content":"yes"}}],
              [{"id":"b","tool":"write_file","args":{"path":"denied.txt","content":"no"}}]],
            "output":{"$ref":"r"}
        }});
        std::fs::write(dir.dir.join(format!("{name}.plan")), plan.to_string()).unwrap();
        (dir, bot, request)
    }

    #[derive(Default)]
    struct BatchApprover(Mutex<Vec<String>>);
    #[async_trait]
    impl Approver for BatchApprover {
        async fn decide(&self, action: ProposedAction) -> Decision {
            let decline = action.title.contains("denied.txt");
            self.0.lock().unwrap().push(action.title);
            if decline {
                Decision::Reject
            } else {
                Decision::Approve
            }
        }
    }

    #[cfg(not(target_os = "linux"))]
    #[tokio::test]
    async fn gemini_batches_use_the_worker_folder_and_keep_read_ask_and_off_effective() {
        for name in ["agy", "gemini"] {
            for access in [Access::Read, Access::Ask] {
                let (dir, bot, request) = batch_fixture(name, access);
                let approvals = BatchApprover::default();
                let reports = Mutex::new(Vec::new());
                let progress = |event: Progress<'_>| {
                    if let Progress::Work(step) = event {
                        if step.label.starts_with("Run Code Mode batch") && step.output.is_some() {
                            reports.lock().unwrap().push(
                                serde_json::from_str::<Value>(step.output.as_deref().unwrap())
                                    .unwrap(),
                            );
                        }
                    }
                };
                let response = bot
                    .respond_with_approvals(request.clone(), &progress, &approvals)
                    .await
                    .unwrap();
                assert_eq!(response.text, "read result");
                let reports = reports.into_inner().unwrap();
                assert_eq!(reports.len(), 1);
                assert_eq!(reports[0]["runtime"], "native");
                assert_eq!(reports[0]["status"], "partial");
                assert_eq!(reports[0]["steps"][2]["status"], "refused");
                assert_eq!(dir.dir.join("allowed.txt").exists(), access == Access::Ask);
                assert!(!dir.dir.join("denied.txt").exists());
                let actions = approvals.0.into_inner().unwrap();
                if access == Access::Ask {
                    assert_eq!(actions.len(), 3);
                    assert_eq!(actions[0], "apex-code-mode: deck_code_mode");
                    assert!(
                        actions[1].contains("allowed.txt") && actions[2].contains("denied.txt")
                    );
                } else {
                    assert!(actions.is_empty());
                }
                crate::set_code_mode_enabled(bot.data_dir.as_deref().unwrap(), false);
                let off = bot.respond(request, &|_| {}).await.unwrap();
                assert_eq!(off.text, "off");
                assert!(!dir.dir.join("relay.calls").exists());
            }
        }
    }

    #[cfg(not(target_os = "linux"))]
    #[tokio::test]
    async fn native_file_changes_survive_computer_and_batch_rounds_without_their_private_diff() {
        let edit = r#"
case "$input" in *'These tool calls already ran.'*)
    case "$0" in *grok)
        printf '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"write-1","name":"write","input":{"file_path":"changed.txt","content":"%s private-from-history"}}]}}\n' "$marker"
        printf 'private-from-history\n' > changed.txt
        printf '%s\n' '{"type":"user","message":{"content":[{"type":"tool_result","tool_use_id":"write-1","is_error":false}]}}'
        printf '%s\n' '{"type":"result","subtype":"success","result":"edited"}'
        exit 0 ;;
    esac
    printf 'private-from-history\n' > changed.txt
    printf '{"event":"step_update","step_update":{"step_index":9,"step_type":"tool","state":"DONE","tool_name":"write_file","tool_info":{"parameters":{"Path":"changed.txt","Content":"%s private-from-history"}}}}\n' "$marker"
    printf '%s\n' '{"event":"result","result":{"status":"SUCCESS","response":"edited"}}'
    exit 0 ;;
esac"#;
        for (name, batch) in [("agy", false), ("grok", false), ("agy", true)] {
            let (dir, bot, request) = if batch {
                batch_fixture(name, Access::Ask)
            } else {
                fixture(name, "inspect")
            };
            executable(
                &dir.dir.join(name),
                &CLI.replace(
                    "case \"$input\" in *batch-with-image*)",
                    &format!("{edit}\ncase \"$input\" in *batch-with-image*)"),
                ),
            );
            let changes = Mutex::new(Vec::new());
            let reply = bot
                .respond_with_approvals(
                    request,
                    &|event| {
                        let shown = format!("{event:?}");
                        assert!(!shown.contains(PREFIX) && !shown.contains("private-from-history"));
                        if let Progress::Change(file) = event {
                            if file.path == "changed.txt" {
                                changes.lock().unwrap().push(file.clone());
                            }
                        }
                    },
                    &BatchApprover::default(),
                )
                .await
                .unwrap();
            assert_eq!(reply.text, "edited");
            assert_eq!(
                std::fs::read_to_string(dir.dir.join("changed.txt")).unwrap(),
                "private-from-history\n"
            );
            let changes = changes.into_inner().unwrap();
            assert_eq!(changes.len(), 1);
            assert!(changes[0].diff.is_empty());
            assert_eq!((changes[0].added, changes[0].removed), (1, 0));
        }
    }

    #[cfg(not(target_os = "linux"))]
    #[tokio::test]
    async fn gemini_code_mode_streams_ordinary_text_before_exit() {
        let (dir, bot, request) = batch_fixture("gemini", Access::Read);
        executable(
            &dir.dir.join("gemini"),
            r#"#!/bin/sh
set -eu
input=$(cat)
case "$input" in *'Deck provides Apex Code Mode'*) ;; *) exit 1 ;; esac
printf 'live '
for i in 1 2 3 4 5 6 7 8 9 10; do test ! -f "$0.streamed" || break; sleep 0.1; done
test -f "$0.streamed"
printf 'answer mentioning DECK_UCU_ in prose.'
"#,
        );
        let streamed = Mutex::new(String::new());
        let reply = bot
            .respond_with_progress(request, &|event| {
                if let Progress::Text(text) = event {
                    if text == "live " {
                        std::fs::write(dir.dir.join("gemini.streamed"), "yes").unwrap();
                    }
                    streamed.lock().unwrap().push_str(text);
                }
            })
            .await
            .unwrap();
        assert_eq!(reply.text, "live answer mentioning DECK_UCU_ in prose.");
        assert_eq!(streamed.into_inner().unwrap(), reply.text);
    }

    #[cfg(not(target_os = "linux"))]
    #[tokio::test]
    async fn code_mode_only_round_zero_preserves_normal_errors_and_hides_echoed_frames() {
        for (name, failure) in [
            (
                "agy",
                r#"printf '%s\n' '{"event":"result","result":{"status":"ERROR","error":"configuration file is unreadable"}}'"#,
            ),
            (
                "gemini",
                "echo 'configuration file is unreadable' >&2; exit 1",
            ),
        ] {
            let (dir, bot, request) = batch_fixture(name, Access::Read);
            executable(
                &dir.dir.join(name),
                &format!("#!/bin/sh\ncat >/dev/null\n{failure}\n"),
            );
            let error = bot
                .respond(request.clone(), &|_| {})
                .await
                .unwrap_err()
                .to_string();
            assert!(error.contains("configuration file is unreadable"));
            let state = bot.data_dir.as_deref().unwrap();
            crate::set_code_mode_enabled(state, false);
            let plain = bot
                .respond(request.clone(), &|_| {})
                .await
                .unwrap_err()
                .to_string();
            assert_eq!(plain, error);
            crate::set_code_mode_enabled(state, true);
            executable(
                &dir.dir.join(name),
                r#"#!/bin/sh
marker=$(cat | grep -o 'DECK_UCU_[a-f0-9]*' | head -1)
echo "$marker private-frame-detail" >&2
exit 1
"#,
            );
            let private = bot.respond(request, &|_| {}).await.unwrap_err().to_string();
            assert!(private.contains("Private error details are hidden"));
            assert!(!private.contains(PREFIX) && !private.contains("private-frame-detail"));
        }
    }

    #[cfg(not(target_os = "linux"))]
    #[tokio::test]
    async fn code_mode_followup_keeps_errors_with_private_results_out_of_the_feed() {
        for name in ["gemini", "agy"] {
            let (dir, bot, request) = batch_fixture(name, Access::Read);
            let failure = r#"case "$input" in *'These tool calls already ran.'*)
    case "$0" in
        *agy) echo '{"event":"result","result":{"status":"ERROR","error":"HTTP 403 private-followup-error"}}' ;;
        *) echo 'HTTP 403 private-followup-error'; exit 1 ;;
    esac
    exit 0 ;;
esac"#;
            executable(
                &dir.dir.join(name),
                &CLI.replace(
                    "case \"$input\" in *batch-with-image*)",
                    &format!("{failure}\ncase \"$input\" in *batch-with-image*)"),
                ),
            );
            let error = bot
                .respond_with_progress(request, &|event| {
                    let shown = format!("{event:?}");
                    assert!(!shown.contains("private-followup-error") && !shown.contains(PREFIX));
                })
                .await
                .unwrap_err()
                .to_string();
            assert!(
                error.contains("access is forbidden") && !error.contains("private-followup-error")
            );
        }
    }

    #[cfg(not(target_os = "linux"))]
    #[tokio::test]
    async fn gemini_batch_followup_keeps_original_image_and_streams_native_work_and_text() {
        let (dir, mut bot, mut request) = batch_fixture("agy", Access::Read);
        bot.attachment_roots = vec![dir.dir.canonicalize().unwrap()];
        let original = dir.dir.join("agy.original");
        std::fs::write(&original, b"\x89PNG\r\n\x1a\nfixture").unwrap();
        request.turns = vec![apex_core::ViewTurn {
            role: apex_core::Role::User,
            content: format!("batch-with-image\nAttached image: {}", original.display()),
        }];
        let saw_work = AtomicBool::new(false);
        let response = bot
            .respond_with_progress(request, &|event| {
                assert!(!format!("{event:?}").contains("private-frame-args"));
                match event {
                    Progress::Work(step) if step.key.starts_with("gemini-1-") => {
                        assert_eq!(step.label, "Read a file");
                        assert!(step.detail.is_empty() && step.output.is_none());
                        saw_work.store(true, Ordering::Relaxed);
                    }
                    Progress::Text("visible ") => {
                        std::fs::write(dir.dir.join("agy.streamed"), "yes").unwrap()
                    }
                    Progress::Activity(text) => assert!(!text.contains("fixture-value")),
                    _ => {}
                }
            })
            .await
            .unwrap();
        assert_eq!(response.text, "visible final");
        assert!(saw_work.load(Ordering::Relaxed));
    }

    #[cfg(not(target_os = "linux"))]
    #[tokio::test]
    async fn gemini_stop_drops_a_pending_batch_write_and_never_starts_the_next_one() {
        struct WaitAtWrite(tokio::sync::Notify);
        #[async_trait]
        impl Approver for WaitAtWrite {
            async fn decide(&self, action: ProposedAction) -> Decision {
                if action.title == "apex-code-mode: deck_code_mode" {
                    return Decision::Approve;
                }
                assert!(action.title.contains("allowed.txt"));
                self.0.notify_one();
                std::future::pending().await
            }
        }
        let (dir, bot, request) = batch_fixture("agy", Access::Ask);
        let approver = WaitAtWrite(tokio::sync::Notify::new());
        let stop = async {
            approver.0.notified().await;
            bot.cancel_active_turn().await.unwrap();
        };
        let result = tokio::time::timeout(Duration::from_secs(10), async {
            tokio::join!(
                bot.respond_with_approvals(request, &|_| {}, &approver),
                stop
            )
            .0
        })
        .await
        .unwrap();
        assert!(result.is_err());
        assert!(!dir.dir.join("allowed.txt").exists() && !dir.dir.join("denied.txt").exists());
        assert_workers_gone(&dir, &bot).await;
    }

    // Opt in with the named subscription. Only a solid red test raster and
    // fixed text are sent. No real helper, app access or screen capture.
    #[tokio::test]
    #[ignore = "live subscription test, set DECK_TEST_COMPUTER_CLI to agy or grok"]
    async fn live_subscription_reads_synthetic_picture() {
        let name = std::env::var("DECK_TEST_COMPUTER_CLI").unwrap();
        assert!(matches!(name.as_str(), "agy" | "grok"));
        let (dir,mut bot,request)=fixture(&name,
            "Use Unified Computer Use. First list its tools. Then call get_app_state once with app private-field. Answer with only the dominant color of the returned image and the short reference word in its text. If you cannot see a picture, say unavailable. This is a synthetic test. Use no other tools.");
        bot.path = Some(std::env::var("PATH").unwrap());
        bot.config.access = Access::Read;
        if let Backend::Agent { model, .. } = &mut bot.config.backend {
            *model = std::env::var("DECK_TEST_COMPUTER_MODEL").ok();
        }
        const RED:&str="iVBORw0KGgoAAAANSUhEUgAAAIAAAACACAIAAABMXPacAAAAxElEQVR42u3RMQ0AAAjAsPk3DTLgaDIFa1M6zAIAAAQAgAAAEAAAAgBAAAAIAAABACAAAAQAgAAAEAAAAgBAAAAIAAABACAAAAQAgAAAEAAAAgBAAAAIAAABACAAAAQAgAAAEAAAAgBAAAAIAAABAADAAgAABACAAAAQAAACAEAAAAgAAAEAIAAABACAAAAQAAACAEAAAAgAAAEAIAAABACAAAAQAAACAEAAAAgAAAEAIAAABACAAAAQAAACAEAAAAjAixYgaMOy89oM6gAAAABJRU5ErkJggg==";
        executable(
            &dir.dir.join("relay"),
            &RELAY
                .replace("aW1hZ2U=", RED)
                .replace("private-result @/fake-file", "reference word: cedar"),
        );
        let progress = |event: Progress<'_>| {
            if let Progress::Work(step) = event {
                if step.key.starts_with("computer-") {
                    eprintln!("{} {:?}", step.label, step.status);
                }
            }
        };
        let reply = tokio::time::timeout(
            Duration::from_secs(100),
            bot.respond_with_progress(request, &progress),
        )
        .await
        .unwrap()
        .unwrap();
        let text = reply.text.to_lowercase();
        assert_eq!(
            std::fs::read_to_string(dir.dir.join("relay.calls")).unwrap_or_default(),
            "called\n"
        );
        assert!(text.contains("cedar"), "missing synthetic text");
        assert!(
            text.split(|c: char| !c.is_alphabetic()).any(|w| w == "red"),
            "missing synthetic image color"
        );
    }

    #[tokio::test]
    async fn subscription_tools_reach_the_relay_and_return_images_privately() {
        for name in ["agy", "antigravity", "gemini", "grok"] {
            let (dir, bot, request) = fixture(name, "inspect this app");
            let shown = Mutex::new(String::new());
            let delta = Mutex::new(String::new());
            let progress = |event: Progress<'_>| {
                assert!(
                    !matches!(event, Progress::ToolServers(_)),
                    "bridge replaced {name} inventory"
                );
                shown.lock().unwrap().push_str(&format!("{event:?}"));
                if let Progress::Text(text) = event {
                    delta.lock().unwrap().push_str(text);
                }
            };
            let reply = bot.respond_with_progress(request, &progress).await.unwrap();
            assert_eq!(reply.text, "done", "{name}");
            assert_workers_gone(&dir, &bot).await;
            if name != "gemini" {
                assert_eq!(reply.input_tokens, Some(3));
            }
            assert_eq!(delta.into_inner().unwrap().trim_end(), "done");
            let shown = shown.into_inner().unwrap();
            assert!(shown.contains("Read app state"));
            assert!(shown.contains("computer-0") && shown.contains("computer-1"));
            for secret in [
                "private-result",
                "private-field",
                "fixture-grant",
                "aW1hZ2U=",
                PREFIX,
            ] {
                assert!(!shown.contains(secret), "leak from {name}");
            }
            let staged = std::fs::read_to_string(dir.dir.join(format!("{name}.staged"))).unwrap();
            assert!(!Path::new(staged.trim()).exists());
            let plain = bot.respond(TurnRequest::default(), &|_| {}).await.unwrap();
            assert_eq!(plain.text, "no-grant");
            assert_eq!(
                std::fs::read_to_string(dir.dir.join("relay.calls")).unwrap(),
                "called\n"
            );
        }
    }

    #[tokio::test]
    async fn stop_during_a_pending_relay_call_cannot_start_a_follow_up() {
        let (dir, bot, request) = fixture("agy", "wait on relay");
        executable(
            &dir.dir.join("relay"),
            &RELAY.replace(
                "echo called >> \"$0.calls\"",
                "echo called >> \"$0.calls\"; sleep 30",
            ),
        );
        let running = bot.respond(request, &|_| {});
        tokio::pin!(running);
        let stop = async {
            // The shell creates this file before it writes to it, so wait for the
            // line itself. Stopping in between left an empty file on a busy Mac.
            while !std::fs::read_to_string(dir.dir.join("relay.calls"))
                .is_ok_and(|calls| calls.ends_with('\n'))
            {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            bot.cancel_active_turn().await.unwrap();
        };
        let (result, ()) = tokio::time::timeout(Duration::from_secs(10), async {
            tokio::join!(running, stop)
        })
        .await
        .unwrap();
        assert!(result.is_err());
        assert_eq!(
            std::fs::read_to_string(dir.dir.join("relay.calls")).unwrap(),
            "called\n"
        );
        assert!(!dir.dir.join("agy.staged").exists());
        assert_workers_gone(&dir, &bot).await;
    }

    #[tokio::test]
    async fn failed_relay_start_clears_ownership_even_if_connection_was_never_pooled() {
        let (dir, bot, request) = fixture("grok", "inspect this app");
        executable(
            &dir.dir.join("relay"),
            "#!/bin/sh\nIFS= read -r line\necho started > \"$0.calls\"\nexit 1\n",
        );
        let error = bot.respond(request, &|_| {}).await.unwrap_err();
        assert!(error.to_string().contains("repeated computer calls"));
        assert!(dir.dir.join("relay.calls").exists());
        assert_workers_gone(&dir, &bot).await;
    }

    #[tokio::test]
    async fn relay_cleanup_failure_cannot_be_reported_as_a_successful_reply() {
        let (dir, bot, request) = fixture("grok", "inspect this app");
        // Make just the test relay's record impossible to unlink as a file.
        executable(
            &dir.dir.join("relay"),
            &RELAY.replace(
                "set -eu",
                r#"set -eu
record="$(dirname "$0")/workers/room/$$.json"
mv "$record" "$record.saved"
mkdir "$record""#,
            ),
        );
        let error = bot.respond(request, &|_| {}).await.unwrap_err();
        assert!(matches!(error, ParticipantError::CleanupIncomplete(_)));
        assert!(dir.dir.join("grok.staged").exists());
    }

    #[tokio::test]
    async fn off_and_review_turns_discard_an_incoming_grant() {
        for name in ["agy", "grok"] {
            let (dir, mut bot, mut request) = fixture(name, "disabled");
            bot.computer = request.computer.clone();
            assert!(bot.bridges_computer());
            assert!(!bot.clone().with_mcp_disabled().bridges_computer());
            assert!(!bot.clone().with_tools_disabled().bridges_computer());
            let review = bot.for_review(&mut request);
            assert!(!review.bridges_computer());
            assert!(request.computer.is_none());
            assert!(!dir.dir.join("relay.calls").exists());
        }
    }

    #[tokio::test]
    async fn gemini_private_errors_show_only_a_fixed_category() {
        for (name, script, expected) in [
            (
                "agy",
                r#"echo '{"event":"result","result":{"status":"ERROR","error":"RESOURCE_EXHAUSTED private-file-value"}}'"#,
                "quota or rate limit",
            ),
            (
                "agy",
                "echo 'UNAUTHENTICATED private-file-value' >&2; exit 1",
                "is not signed in",
            ),
            (
                "agy",
                "echo 'HTTP 503 private-file-value' >&2; exit 1",
                "model or service is unavailable",
            ),
            (
                "gemini",
                "echo 'HTTP 403 private-file-value'; exit 1",
                "access is forbidden",
            ),
            (
                "gemini",
                "echo 'private-file-value'; exit 1",
                "Private error details are hidden",
            ),
        ] {
            let (dir, bot, request) = fixture(name, "classify");
            executable(&dir.dir.join(name), &format!("#!/bin/sh\n{script}\n"));
            let progress = Mutex::new(String::new());
            let error = bot
                .respond_with_progress(request, &|event| {
                    progress.lock().unwrap().push_str(&format!("{event:?}"));
                })
                .await
                .unwrap_err()
                .to_string();
            assert!(error.contains(expected), "{name} missed fixed category");
            assert!(!error.contains("private-file-value"));
            assert!(!progress
                .into_inner()
                .unwrap()
                .contains("private-file-value"));
        }
    }

    #[tokio::test]
    async fn a_private_sign_in_failure_shows_only_the_local_hint() {
        let (dir, bot, request) = fixture("grok", "login");
        for script in [
            "#!/bin/sh\necho 'run grok login, PRIVATE_DETAIL' >&2\nexit 1\n",
            r#"#!/bin/sh
echo '{"type":"result","is_error":true,"api_error_status":403,"result":"run grok login, PRIVATE_DETAIL"}'
"#,
        ] {
            executable(&dir.dir.join("grok"), script);
            let error = bot
                .respond(request.clone(), &|_| {})
                .await
                .unwrap_err()
                .to_string();
            assert!(error.contains("grok login"));
            assert!(!error.contains("PRIVATE_DETAIL"));
            if script.contains("api_error_status") {
                assert!(error.contains("Grok API returned HTTP 403"));
            }
        }
    }

    /// Runs itself again with an empty home folder. A private turn copies the Antigravity
    /// sign-in it finds there and refuses one about to run out, so with this Mac's real
    /// home the test failed whenever `agy` had not been used in the last hour.
    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn isolated_agy_assistant_reads_accessibility_without_file_tools() {
        const NAME: &str = "cli::computer_bridge::tests::unix::isolated_agy_assistant_reads_accessibility_without_file_tools";
        if std::env::var_os("APEX_TEST_AGY_CHILD").is_none() {
            let home = Staged::new().unwrap();
            let output = std::process::Command::new(std::env::current_exe().unwrap())
                .args([NAME, "--exact"])
                .env_remove("APEX_GATEWAY_AGY_HOME")
                .env("HOME", &home.dir)
                .env("APEX_TEST_AGY_CHILD", "own")
                .output()
                .unwrap();
            let shown = String::from_utf8_lossy(&output.stdout);
            assert!(
                output.status.success() && shown.contains("1 passed"),
                "{shown}"
            );
            return;
        }
        let (dir, bot, request) = fixture("agy", "read this app");
        let mut bot = bot.with_computer_tools_only();
        bot.isolation = Some(std::sync::Arc::new(
            crate::gateway_sandbox::Isolation::new(&Backend::Scripted { lines: vec![] }).unwrap(),
        ));
        let notice = AtomicBool::new(false);
        let reply = bot
            .respond_with_progress(request, &|event| {
                if matches!(event,Progress::Work(step) if step.key=="computer-text-only") {
                    notice.store(true, Ordering::Relaxed);
                }
            })
            .await
            .unwrap();
        assert_eq!(reply.text, "text-only");
        assert!(notice.load(Ordering::Relaxed));
        assert_eq!(
            std::fs::read_to_string(dir.dir.join("relay.calls")).unwrap(),
            "text-only\n"
        );
    }

    #[tokio::test]
    async fn incomplete_stream_never_executes_a_call() {
        let (dir, bot, request) = fixture("agy", "truncate-stream");
        let error = bot
            .respond(request, &|_| panic!("leaked a partial call"))
            .await
            .unwrap_err();
        assert!(error.to_string().contains("Incomplete"));
        assert!(!dir.dir.join("relay.calls").exists());
    }

    #[tokio::test]
    async fn vision_refusal_does_not_repeat_computer_actions() {
        for name in ["agy", "grok"] {
            let (dir, bot, request) = fixture(name, "reject-picture");
            let error = bot.respond(request, &|_| {}).await.unwrap_err();
            assert!(error.to_string().contains("screenshots"));
            assert_workers_gone(&dir, &bot).await;
            assert_eq!(
                std::fs::read_to_string(dir.dir.join("relay.calls")).unwrap(),
                "called\n"
            );
        }
    }
}
