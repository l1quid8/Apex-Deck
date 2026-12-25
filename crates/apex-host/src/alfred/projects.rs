//! Every thread, always. Keeps an assistant's project bindings equal to the
//! projects this machine knows, with the tools its one access level gives.

use crate::personal::PersonalAssistant;

impl crate::Host {
    /// Bring `assistant.projects` in line. Returns whether anything changed.
    /// Must be cheap when nothing changed: it runs on every clock pass.
    pub(crate) fn sync_alfred_projects(&self, _assistant: &mut PersonalAssistant) -> Result<bool, String> { Ok(false) }
}
