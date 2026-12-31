//! Native One Alfred operations. No renderer command or old remote request
//! starts a transfer, admits a job or grants access to the archive.
pub mod handoff;
// The status-only trial is reachable from disposable test deployments only.
// Ordinary Deck requests cannot inject a job, ticket, or roster.
#[cfg(any(test, feature = "test-support"))]
pub use jobs::status::protocol as status;
#[allow(dead_code)]
mod jobs;
