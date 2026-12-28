//! Pairing proof, code and link format. Pure functions, no networking.
mod link;
mod proof;

pub use link::{is_official_relay, normalize_relay_url, Invite, LEGACY_RELAY, OFFICIAL_RELAYS, RELAY};
pub use proof::{code, proof, verify, Transcript};
