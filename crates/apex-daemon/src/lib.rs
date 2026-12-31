//! `apex-daemon`: the Apex Deck host without a window. Clients (the desktop
//! app, a phone, an SSH session) drive it over one JSON protocol.

pub mod authority;
#[cfg(feature = "remote")]
pub mod alfred_link;
pub mod build_info;
pub mod cli;
pub mod devices;
pub mod entry;
pub mod devices_cli;
pub mod files;
pub mod gateway_admin;
pub mod gateway_cli;
pub mod promote_cli;
pub mod provider_keys_cli;
pub mod gateway_http;
pub mod gateway_keys;
pub mod identity;
pub mod ipc;
pub mod local_call;
pub mod log_time;
pub mod maintenance;
pub mod logging;
pub mod doctor;
pub mod pair_cli;
pub mod pair_commands;
pub mod paths;
pub mod shared_store;
#[cfg(feature = "remote")]
pub mod pairing;
pub mod phone_cli;
pub mod task_cli;
pub mod skill_cli;
pub mod thread_cli;
pub mod protocol;
#[cfg(feature = "remote")]
pub mod remote;
#[cfg(feature = "remote")]
mod owner_transfer;
#[cfg(feature = "remote")]
pub mod remote_control;
pub mod remote_config;
pub mod remote_settings;
#[cfg(all(target_os = "macos", feature = "apexdriver-preview", not(feature = "dev-computer-use")))]
mod driver_preview;
pub mod serve;
pub mod signals;
pub mod stdio;
pub mod websocket;

pub mod voice;
pub mod trust_host;

#[cfg(feature = "test-support")]
pub mod test_support;
#[cfg(feature = "dev-hmr")]
pub mod dev_hmr;
