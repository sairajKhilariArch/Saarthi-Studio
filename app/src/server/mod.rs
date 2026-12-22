//! HTTP host, desktop shell, persistence and system modules.

pub mod diagnostics;
pub mod events;
#[cfg(feature = "gui")]
pub mod gui;
pub mod host_api;
pub mod host_auth;
pub mod host_monitor;
pub mod host_security;
pub mod host_transport;
pub mod installer;
pub mod keychain;
pub mod oplog;
pub mod platform;
pub mod schema;
pub mod uninstall;
pub mod update;
