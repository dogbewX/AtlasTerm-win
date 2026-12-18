//! Core platform-agnostic domain library for AtlasTerm-Win.
//!
//! Direct Rust counterpart to macOS `AtlasTermKit`: models, agent manifests &
//! detection, command-log parsing, SQLite registry, JSON-RPC API router, CLI
//! parsing, themes, and update policy.

pub mod agents;
pub mod api;
pub mod command_log;
pub mod config;
pub mod eula;
pub mod git;
pub mod integrations;
pub mod modals;
pub mod notify;
pub mod registry;
pub mod session;
pub mod sessions_view;
pub mod settings_view;
pub mod terminal;
pub mod theme;
pub mod ui_kit;
pub mod update;

pub const APP_NAME: &str = "AtlasTerm";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
