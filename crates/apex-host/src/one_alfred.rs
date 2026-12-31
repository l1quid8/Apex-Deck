//! Native One Alfred operations. No renderer command or old remote request
//! starts a transfer, admits a job or grants access to the archive.
pub mod handoff;
// Target execution is gated until there is an authenticated worker adapter.
#[allow(dead_code)]
mod jobs;
