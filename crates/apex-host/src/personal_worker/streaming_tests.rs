use super::*;

fn streamed(fake: &Arc<Fake>) -> WorkerTools {
    let mut tools = fake.tools();
    let reason = tools.reason.clone();
    tools.reason = Arc::new(move |config, request, roots| {
        let listener = request.admin.clone();
        let answer = reason(config, request, roots);
        Box::pin(async move {
            let out = answer.await?;
            if let Some(listener) = listener {
                let at = out
                    .text
                    .find(",\"handoffDraft\"")
                    .unwrap_or_else(|| out.text.trim_end_matches('}').len());
                let (first, rest) = out.text.split_at(at);
                listener.report(apex_core::Progress::Text(first));
                listener.report(apex_core::Progress::Text(rest));
            }
            Ok(out)
        })
    });
    tools
}

async fn drafts(f: &Fixture, tools: &WorkerTools, id: &str, words: &str) -> Vec<String> {
    let mut events = f.host.events().subscribe();
    let sent = f.host.personal_send(&f.id, id, words).unwrap();
    f.drain(tools).await;
    let mut drafts = Vec::new();
    while let Ok(envelope) = events.try_recv() {
        if let crate::events::HostEvent::PersonalStream {
            event_id,
            kind,
            text: Some(text),
            ..
        } = envelope.event
        {
            if event_id == sent.event_id && kind == "text" && !text.is_empty() {
                drafts.push(text);
            }
        }
    }
    drafts
}

#[tokio::test]
async fn warm_plain_chat_streams_but_an_indirect_handoff_waits_for_the_host_question() {
    for (words, response) in [
        ("How about we get Methos to double-check another avatar size in its own conversation under slice? I’ll give you the name in a sec. Just tell me how many more pixels 9×9 has than 7×7. Read-only, no tools, no edits.",
         r#"{"reply":"What name should we use for this conversation?","handoffDraft":{"brief":"Review the math","destination":{"workers":["mythos"],"newThread":true}}}"#),
        ("Think Methos could look over the avatar math in a conversation of his own? No changes.",
         r#"{"reply":"What name should we use for this conversation?"}"#),
    ] {
        let f = Fixture::new();
        older_outside_text(&f);
        let fake = Fake::new(true);
        let tools = streamed(&fake);
        fake.say(r#"{"reply":"Nine squared is eighty-one pixels."}"#);
        let plain = drafts(&f, &tools, "mac:plain", "What is nine squared?").await;
        let saved = last_reply(&f);
        assert!(plain.iter().any(|s| s != &saved && saved.starts_with(s)), "{plain:?}");
        assert_eq!(plain.last(), Some(&saved));
        assert_eq!(fake.reason_calls.load(Ordering::SeqCst), 1);

        fake.say(response);
        fake.say(r#"{"intent":"handoff","newThread":true,"workers":["mythos"],"readOnly":true}"#);
        let leaked = drafts(&f, &tools, "phone:indirect", words).await;
        assert!(leaked.is_empty(), "{words}: {leaked:?}");
        assert!(last_reply(&f).contains("call the new thread"), "{}", last_reply(&f));
        assert!(f.host.assistant_tasks.list(None).unwrap().is_empty());
        if !response.contains("handoffDraft") {
            assert_eq!(fake.reason_calls.load(Ordering::SeqCst), 3);
        }
    }
}
