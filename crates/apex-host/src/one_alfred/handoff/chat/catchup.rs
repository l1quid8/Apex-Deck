//! Reconstruct the complete, bounded set from durable chat. A question can
//! settle behind another one, so neither a timestamp nor a history offset
//! describes which replies a reader still needs.
use super::*;

pub const MAX_CATCHUP_EXCHANGES: usize = MAX_ENTRIES;

#[derive(Clone, Copy)]
pub(in crate::one_alfred::handoff) enum ChatSelection {
    History,
    Exact(MessageRef),
    Catchup,
}

impl ChatSelection {
    pub(in crate::one_alfred::handoff) fn quotes(
        self,
        a: &PersonalAssistant,
        index: &[Manifest],
    ) -> Result<Vec<History>, String> {
        match self {
            Self::History => quotes(a, index, None, false),
            Self::Exact(message) => quotes(a, index, Some(message), false),
            Self::Catchup => quotes(a, index, None, true),
        }
    }
}

/// Only signed questions with an answer or a terminal unconfirmed status.
/// Use the same archive verification and privacy guard as an exact exchange.
pub fn catchup_page(
    home: &Host,
    id: &str,
    authorize: impl FnOnce([u8; 16], Key) -> Result<(), String>,
) -> Result<Page, String> {
    read_page(
        home,
        id,
        0,
        2 * MAX_CATCHUP_EXCHANGES,
        ChatSelection::Catchup,
        |_| false,
        |alfred, key, _, _| authorize(alfred, key),
    )
}
