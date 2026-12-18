//! Ghost's local dictation daemon (`ghostd`).

pub mod build_info;
pub mod check;
pub mod config;
pub mod controller;
pub mod daemon;
pub mod dictation;
pub mod ghostd_command;
pub mod microphone;
pub mod parent;
pub mod passwords;
pub mod players;
pub mod reports;
pub mod speech_models;
pub mod uninstall;

pub use config::Config;
pub use daemon::Daemon;
