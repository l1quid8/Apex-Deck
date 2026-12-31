use super::*;

fn chat(n: usize) -> History {
    History::SavedReply {
        id: format!("event-{n}"),
        at: n as u64 + 1,
        text: "A saved reply".into(),
    }
}

fn memory(n: usize) -> History {
    History::Memory {
        id: format!("memory-{n}"),
        at: n as u64 + 1,
        expires: Some(n as u64 + 200),
        text: format!("Fixture {n}"),
    }
}

#[test]
fn page_limits_apply_to_each_class_and_the_earliest_memory_wins() {
    let mut rows: Vec<_> = (0..PER_CLASS)
        .map(chat)
        .chain((0..PER_CLASS).rev().map(memory))
        .collect();
    assert_eq!(validate(&rows).unwrap(), Some(200));
    rows.insert(PER_CLASS, chat(PER_CLASS));
    assert!(validate(&rows).is_err());
    rows.drain(..=PER_CLASS);
    rows.insert(0, memory(PER_CLASS));
    assert!(validate(&rows).is_err());
}

#[test]
fn an_invalid_tail_rejects_the_entire_page() {
    for tail in [
        chat(1),
        chat(0),
        History::Waiting {
            id: "event".into(),
            at: 3,
            text: "request".into(),
        },
        History::Interrupted {
            id: "event".into(),
            at: 3,
        },
        History::Quote {
            id: "quote".into(),
            role: "tool".into(),
            at: 3,
            text: "tool".into(),
        },
        History::Memory {
            id: "memory".into(),
            at: 3,
            expires: Some(3),
            text: "old".into(),
        },
    ] {
        assert!(validate(&[chat(1), tail]).is_err());
    }
    assert!(validate(&[memory(1), chat(1)]).is_err());
    assert!(validate(&[memory(1), memory(2)]).is_err());
    assert!(validate(&[memory(1), memory(1)]).is_err());
}

#[tokio::test]
async fn only_a_complete_catchup_for_the_selected_assistant_can_replace_a_checkpoint() {
    let key = assistant_key("local selection");
    let page = |rows| {
        let mut line = serde_json::to_vec(&CatchupHeader {
            assistant: key,
            rows,
        })
        .unwrap();
        line.push(b'\n');
        line
    };
    assert!(read_page(&[][..], Some(key), || Ok(1)).await.is_err());
    for count in [1, 2, MAX_CATCHUP_EXCHANGES * 2 + 2] {
        assert!(read_page(&page(count)[..], Some(key), || Ok(1))
            .await
            .is_err());
    }
    let mut empty = page(0);
    assert!(read_page(&empty[..], Some(key), || Ok(1))
        .await
        .unwrap()
        .is_empty());
    assert!(read_page(&empty[..], Some([1; 32]), || Ok(1))
        .await
        .is_err());
    assert!(read_page(&empty[..], None, || Ok(1)).await.is_err());
    empty.extend_from_slice(&serde_json::to_vec(&chat(1)).unwrap());
    empty.push(b'\n');
    assert!(read_page(&empty[..], Some(key), || Ok(1)).await.is_err());
}

#[tokio::test]
async fn partial_rows_expiry_and_overflow_never_count_as_clean_fin() {
    let mut line = serde_json::to_vec(&memory(0)).unwrap();
    assert!(read_page(&line[..], None, || Ok(199)).await.is_err());
    line.push(b'\n');
    assert!(read_page(&line[..], None, || Ok(200)).await.is_err());
    assert_eq!(
        read_page(&line[..], None, || Ok(199)).await.unwrap(),
        [memory(0)]
    );
    line.extend_from_slice(b"{\"command\":true}\n");
    assert!(read_page(&line[..], None, || Ok(199)).await.is_err());
    let oversized = vec![b'x'; PAGE_BYTES + 1];
    assert!(
        read_page(&oversized[..], None, || panic!("unchecked oversize input"))
            .await
            .is_err()
    );
}
