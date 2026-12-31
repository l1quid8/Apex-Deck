//! Native One Alfred operations. No renderer command or old remote request
//! starts a transfer, admits a job or grants access to the archive.
pub mod handoff;
// Native, signed thread status only. No command or advertised listener
// exposes the work queue or supplies the roster.
pub use jobs::status::protocol as status;
#[allow(dead_code)]
mod jobs;
