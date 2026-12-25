//! Alfred's one control plane: a single access level with exceptions, live
//! knowledge of every thread, and the chat home built from both. Each part is
//! its own module; `Host` only wires commands to them.

pub mod board;
pub mod home;
pub(crate) mod interruptions;
pub mod policy;
pub mod projects;
pub mod proposals;
pub(crate) mod speech;
pub(crate) mod update;
