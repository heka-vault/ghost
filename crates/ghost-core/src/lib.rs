//! Ghost core: passwords/vault, redaction, settings/environment, model connection for
//! dictation tidy, Claude Code CLI detection, AppImage/command paths, listening switch,
//! and uninstall inventory. Imports nothing from the other workspace crates.

pub mod appimage;
pub mod connection;
pub mod envfile;
pub mod environment;
pub mod ghostd_command;
pub mod leftovers;
pub mod listening;
pub mod other_tools;
pub mod passwords;
pub mod redact;
pub mod time;

pub use passwords::{
    Keyring, MemoryKeyring, PasswordMeta, Passwords, PasswordsError, SecretServiceKeyring,
};
pub use redact::{also_redact, child_env, password_names, redact_json, redact_text};
