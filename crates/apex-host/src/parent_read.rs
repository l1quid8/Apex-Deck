//! `"$APEX_DECK_BIN" thread parent`: a sub-thread's agent reads its parent's
//! summary and latest messages. Read-only, and only ever the direct parent.
//! `Host::thread_parent_read` decides who may ask; this module picks and
//! bounds what they get.

use serde::{Deserialize, Serialize};

use apex_core::RoomSnapshot;

use crate::sub_threads::{sanitize_manifest_title, truncate_bytes};

pub const DEFAULT_RECENT: usize = 10;
pub const MAX_RECENT: usize = 50;
const AROUND: usize = 2;
const MAX_SUMMARY_BYTES: usize = 8 * 1024;
const MAX_MESSAGE_CHARS: usize = 2_000;
const MAX_TOTAL_BYTES: usize = 32 * 1024;

/// The answer to one read. Reasons the parent can't be shown are answers, not
/// errors, so the command line can give each its own exit code.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum ParentRead {
    Ok(ParentPage),
    NotSubThread,
    Unavailable,
    MessageNotFound,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParentPage {
    pub id: String,
    /// The parent's title now, which may differ from the one the sub-thread started with.
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch_origin_seq: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    pub messages: Vec<ParentMessage>,
    /// Something asked for was cut to fit.
    #[serde(default)]
    pub partial: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParentMessage {
    /// The message's stable position, as in the sub-thread's `reply seq:<n>`.
    pub seq: usize,
    pub speaker: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<u64>,
    pub text: String,
}

/// What to show: the latest messages, or one message with its neighbours.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Pick {
    Recent(usize),
    Around(String),
}

impl Pick {
    pub fn from_request(recent: Option<usize>, message: Option<String>) -> Result<Self, String> {
        match (recent, message) {
            (Some(_), Some(_)) => Err("Ask for recent messages or for one message, not both.".into()),
            (None, Some(message)) => Ok(Self::Around(message)),
            (recent, None) => match recent.unwrap_or(DEFAULT_RECENT) {
                n @ 1..=MAX_RECENT => Ok(Self::Recent(n)),
                _ => Err(format!("Ask for 1 to {MAX_RECENT} recent messages.")),
            },
        }
    }
}

/// The page of `parent` that `pick` names.
pub fn read(id: &str, title: &str, branch_origin_seq: Option<usize>, parent: &RoomSnapshot, pick: &Pick) -> ParentRead {
    let transcript = &parent.transcript;
    // Most wanted first, so the byte limit drops the least useful.
    let wanted: Vec<usize> = match pick {
        Pick::Recent(n) => (0..transcript.len()).rev().take(*n).collect(),
        Pick::Around(reference) => {
            let seq = reference.strip_prefix("seq:").and_then(|n| n.parse::<usize>().ok());
            let Some(at) = transcript.iter().position(|m| {
                seq == Some(m.stable_seq()) || m.client_message_id.as_deref() == Some(reference)
            }) else {
                return ParentRead::MessageNotFound;
            };
            let mut near: Vec<usize> = (at.saturating_sub(AROUND)..transcript.len().min(at + AROUND + 1)).collect();
            near.sort_by_key(|index| index.abs_diff(at));
            near
        }
    };
    let mut partial = false;
    let summary = parent.compaction.as_ref().map(|c| c.summary.trim()).filter(|s| !s.is_empty()).map(|summary| {
        partial |= summary.len() > MAX_SUMMARY_BYTES;
        truncate_bytes(summary, MAX_SUMMARY_BYTES)
    });
    let mut left = MAX_TOTAL_BYTES - summary.as_ref().map_or(0, String::len);
    let mut kept = Vec::new();
    for index in wanted {
        let message = &transcript[index];
        let mut chars = message.text.chars();
        let mut text: String = chars.by_ref().take(MAX_MESSAGE_CHARS).collect();
        if chars.next().is_some() {
            text.push('…');
            partial = true;
        }
        if text.len() > left {
            partial = true;
            break;
        }
        left -= text.len();
        kept.push((index, ParentMessage { seq: message.stable_seq(), speaker: message.speaker_label(&parent.participants), at: message.at, text }));
    }
    kept.sort_by_key(|(index, _)| *index);
    ParentRead::Ok(ParentPage {
        id: id.to_owned(),
        title: sanitize_manifest_title(title),
        branch_origin_seq,
        summary,
        messages: kept.into_iter().map(|(_, message)| message).collect(),
        partial,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parent(texts: &[&str]) -> RoomSnapshot {
        let mut snapshot = apex_core::Room::new(vec![], Default::default()).snapshot();
        snapshot.transcript = texts.iter().enumerate().map(|(seq, text)| {
            serde_json::from_value(serde_json::json!({ "seq": seq, "speaker": serde_json::to_value(apex_core::Speaker::Human).unwrap(), "text": text })).unwrap()
        }).collect();
        snapshot
    }

    fn page(read: ParentRead) -> ParentPage {
        match read { ParentRead::Ok(page) => page, other => panic!("{other:?}") }
    }

    fn texts(page: &ParentPage) -> Vec<&str> {
        page.messages.iter().map(|m| m.text.as_str()).collect()
    }

    #[test]
    fn recent_returns_the_latest_in_order_and_is_bounded() {
        let page = page(read("p", "T", None, &parent(&["a", "b", "c"]), &Pick::Recent(2)));
        assert_eq!((texts(&page), page.partial), (vec!["b", "c"], false));
        assert_eq!(Pick::from_request(None, None), Ok(Pick::Recent(DEFAULT_RECENT)));
        for wrong in [0, MAX_RECENT + 1] { assert!(Pick::from_request(Some(wrong), None).is_err()); }
        assert!(Pick::from_request(Some(1), Some("seq:1".into())).is_err());
    }

    #[test]
    fn one_message_is_found_by_its_stable_position_or_id_with_two_either_side() {
        let mut parent = parent(&["a", "b", "c", "d", "e", "f", "g"]);
        parent.transcript[3].origin_seq = Some(42);
        parent.transcript[0].client_message_id = Some("m-0".into());
        assert_eq!(texts(&page(read("p", "T", None, &parent, &Pick::Around("seq:42".into())))), ["b", "c", "d", "e", "f"]);
        assert_eq!(texts(&page(read("p", "T", None, &parent, &Pick::Around("m-0".into())))), ["a", "b", "c"]);
        for gone in ["seq:3", "seq:99", "nope", "3"] {
            assert_eq!(read("p", "T", None, &parent, &Pick::Around(gone.into())), ParentRead::MessageNotFound, "{gone}");
        }
    }

    #[test]
    fn long_text_is_cut_and_the_total_keeps_the_newest() {
        let long = "é".repeat(MAX_MESSAGE_CHARS + 1);
        let mut parent = parent(&vec![long.as_str(); 30]);
        parent.compaction = Some(apex_core::Compaction { summary: "s".repeat(MAX_SUMMARY_BYTES + 1), upto: 1 });
        let page = page(read("p", "T", None, &parent, &Pick::Recent(30)));
        assert!(page.partial && page.messages.len() < 30);
        assert_eq!(page.messages.last().unwrap().seq, 29);
        let total = page.summary.as_ref().unwrap().len() + page.messages.iter().map(|m| m.text.len()).sum::<usize>();
        assert!(page.summary.unwrap().len() <= MAX_SUMMARY_BYTES && total <= MAX_TOTAL_BYTES, "{total}");
    }
}
