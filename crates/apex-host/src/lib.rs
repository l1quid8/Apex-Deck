//! The UI-free core of Apex Deck. The desktop shell and the daemon both
//! drive it; neither owns any logic of its own.

mod authority_file;
mod authority_reads;
mod computer;
mod helper_channel;
#[cfg(all(target_os = "macos", feature = "apexdriver-preview", not(feature = "dev-computer-use")))]
mod apex_driver;
pub mod cursor_overlay;
mod journal;
#[cfg(feature="test-support")]
pub mod test_support;
#[cfg(feature="dev-hmr")]
pub mod dev_hmr;
pub mod agents;
pub mod changes;
pub mod git_changes;
pub mod thread_git;
pub mod triage;
mod triage_review_dispatch;
mod triage_review_ledger;
mod plan_refresh;
mod deck_notes;
pub mod pr_watch;
pub mod command_wake;
pub mod task_branches;
mod low_disk;
pub mod merged_task_folders;
mod plain_file;
pub mod search;
pub mod checkpoints;
pub mod export;
pub mod images;
pub mod mods;
pub mod preview;
pub mod print_mode;
pub mod print_grants;
pub mod pty;
pub mod reply_images;
pub mod storage;
pub mod sub_threads;
pub mod parent_read;
pub mod assistant_service;
pub mod assistant_overview;
pub mod assistant_git;
pub mod assistant_isolation;
pub mod assistant_tasks;
pub mod assistant_delegation;
mod assistant_watchdog;
pub mod assistant_conversation;
pub mod legacy_import;
mod legacy_personal;
pub mod monitor;
pub mod monitor_evidence;
pub mod monitor_commands;
pub mod monitor_check;
pub mod monitor_clock;
pub mod persona_draft;
mod assistant_inference;
pub mod personal;
pub mod personal_admin;
pub mod personal_responsibilities;
pub mod personal_design;
pub mod personal_settings;
pub mod personal_sendblue;
mod personal_sendblue_media;
mod personal_sendblue_presence;
pub mod personal_workspace;
pub mod assistant_avatar;
pub mod project_memory;
mod memory_lifecycle;
pub mod project_memory_service;
pub mod personal_worker;
pub mod personal_handoff;
pub mod assistant_handoff_reply;
mod personal_task_lifecycle;
mod personal_questions;
mod personal_todos;
mod personal_archive;
mod personal_voice;
mod model_metrics;
pub mod events;
pub mod quit;
pub mod maintenance;
pub mod host;
pub mod command;
#[cfg(test)]
mod work_post_routing_tests;
pub mod documents;
pub mod agent_profiles;
pub mod folders;
pub mod project_files;
mod design_files;
pub mod worktrees;
pub mod bot_copies;
pub mod chat_bots;
pub mod project_check;
pub mod phone;
pub mod lock;
pub mod private_data;
pub mod runner;
pub mod folder_trust;
pub mod project_process;
pub mod tool_inventory;
pub mod skills;
pub mod skill_draft;
pub mod usage;
pub mod finance;

/// True only when this build compiled the in-process test fixtures. Production
/// builds, and `cargo test -p apex-host-production-check`, must see false.
pub const TEST_SUPPORT_COMPILED: bool = cfg!(feature = "test-support");

/// True only when this build compiled the debug-only unprivileged Dev HMR seam.
/// Production builds, and `cargo test -p apex-host-production-check`, must see false.
pub const DEV_HMR_COMPILED: bool = cfg!(feature = "dev-hmr");

/// Held by any test that saves keys. `apex_adapters::keys` keeps one store for
/// the whole process, and tests run in parallel inside it.
#[cfg(test)]
pub(crate) static KEYS_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub use storage::LAYOUT_SAVE_CHANGES_PROFILES;
pub use command::{Caller, Command, SessionCancel, attested_on_linux, local_linux_cli_admitted, local_linux_cli_surface};
pub use host::{Host, HostPaths};
pub use apex_core::{ClientCapabilities, GeneratedUiCapability};

mod next_steps;
pub(crate) mod thread_titles;
pub mod reply_suggestions;
pub mod ship_relay;
mod ship_adopt;
mod step_buffers;

pub mod bot_copies_ui;

/// Mac device grants share the protected ledger boundary with assistant authority.
/// Legacy devices.json is never imported here. Linux daemon storage uses its
/// existing local registry directly instead of these protected helpers.
pub fn read_device_registry(data: &std::path::Path) -> std::io::Result<Vec<u8>> {
    authority_file::read(&data.join("devices.json"))
}
pub fn write_device_registry(data: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    authority_file::write(&data.join("devices.json"), bytes)
}

#[cfg(all(target_os = "macos", debug_assertions, feature = "driver-practice", not(feature = "dev-computer-use")))]
pub use apex_driver::practice::serve_practice;

#[cfg(all(target_os = "macos", debug_assertions, feature = "driver-full-dev", not(feature = "dev-computer-use")))]
pub use apex_driver::full_dev::{
    add_agent_from_stdin as full_dev_add_agent,
    check_isolation as full_dev_check_isolation,
    init_providers as full_dev_init_providers,
    list_agents as full_dev_list_agents,
    serve_full_dev,
    set_key_from_stdin as full_dev_set_key,
    validate_agent_from_stdin as full_dev_validate_agent,
};
