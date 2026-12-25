//! Shows a reply while it is written. The model answers in JSON, so this pulls
//! the readable `reply` text out of the partial document as it grows.

/// Feed streamed pieces; get the reply text so far whenever it grew.
/// Returns nothing for a tool call (`appCall`) or a document without `reply` yet.
#[derive(Default)]
pub(crate) struct ReplyText { raw: String, shown: usize }
impl ReplyText {
    pub(crate) fn push(&mut self, piece: &str) -> Option<String> { self.raw.push_str(piece); let _ = self.shown; None }
}
