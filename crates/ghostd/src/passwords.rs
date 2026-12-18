//! Password vault wiring and `ghostd passwords` CLI (ADR 0036).
//!
//! Secrets are stored in the encrypted vault (`vault_path`) keyed by the login keyring
//! (`SecretServiceKeyring`) and never echoed or logged.

use std::io::{IsTerminal, Write};
use std::sync::Arc;

use ghost_core::passwords::{
    Keyring, Passwords, PasswordsError, SecretServiceKeyring, check_name, check_value,
};
use zeroize::Zeroizing;

use crate::config::Config;

/// Open Ghost's password vault for `cfg` using the system keyring.
pub fn open_passwords(cfg: &Config) -> Arc<Passwords> {
    let ring: Arc<dyn Keyring> = Arc::new(SecretServiceKeyring);
    let vault = Passwords::new(cfg.vault_path(), ring);
    let _ = vault.open();
    Arc::new(vault)
}

/// Environment for child processes (e.g., `notify-send`): strips every secret.
pub fn child_env() -> Vec<(String, String)> {
    ghost_core::redact::child_env(std::env::vars())
}

/// `ghostd passwords [list|set <NAME>|delete <NAME>|unlock]` CLI.
pub async fn cli(args: &[String], cfg: &Config, out: &mut dyn Write) -> i32 {
    let vault = open_passwords(cfg);
    match args.first().map(String::as_str) {
        None | Some("list") => {
            if !vault.is_open() {
                let _ = writeln!(
                    out,
                    "passwords ({}): {}",
                    vault.path().display(),
                    vault
                        .problem()
                        .unwrap_or_else(|| "vault is not open".into())
                );
                return 1;
            }
            let list = vault.info();
            if list.is_empty() {
                let _ = writeln!(out, "no passwords stored in vault");
            } else {
                for m in list {
                    let _ = writeln!(
                        out,
                        "{} (updated {})",
                        m.name,
                        ghost_core::time::iso(&m.updated)
                    );
                }
            }
            0
        }
        Some("set") => {
            let Some(name) = args.get(1) else {
                let _ = writeln!(out, "usage: ghostd passwords set <NAME>");
                return 2;
            };
            if let Err(e) = check_name(name) {
                let _ = writeln!(out, "passwords: {e}");
                return 2;
            }
            let value = match read_secret(name) {
                Ok(v) => v,
                Err(e) => {
                    let _ = writeln!(out, "passwords: {e}");
                    return 1;
                }
            };
            if let Err(e) = check_value(&value) {
                let _ = writeln!(out, "passwords: {e}");
                return 2;
            }
            match vault.set(name, &value) {
                Ok(()) => {
                    let _ = writeln!(out, "saved {name}");
                    0
                }
                Err(e) => {
                    let _ = writeln!(out, "passwords: {e}");
                    1
                }
            }
        }
        Some("delete") | Some("rm") => {
            let Some(name) = args.get(1) else {
                let _ = writeln!(out, "usage: ghostd passwords delete <NAME>");
                return 2;
            };
            match vault.delete(&[name.as_str()]) {
                Ok(_) => {
                    let _ = writeln!(out, "deleted {name}");
                    0
                }
                Err(e) => {
                    let _ = writeln!(out, "passwords: {e}");
                    1
                }
            }
        }
        Some("unlock") => {
            if vault.unlock() {
                let _ = writeln!(out, "vault unlocked");
                0
            } else {
                let _ = writeln!(
                    out,
                    "passwords: {}",
                    vault
                        .problem()
                        .unwrap_or_else(|| "could not unlock vault".into())
                );
                1
            }
        }
        Some(other) => {
            let _ = writeln!(
                out,
                "unknown: ghostd passwords {other}; expected list|set|delete|unlock"
            );
            2
        }
    }
}

fn read_secret(name: &str) -> Result<Zeroizing<String>, PasswordsError> {
    let stdin = std::io::stdin();
    let mut line = Zeroizing::new(String::new());
    if stdin.is_terminal() {
        eprint!("Enter value for {name}: ");
        let _ = std::io::stderr().flush();
        let fd = &stdin;
        let orig = rustix::termios::tcgetattr(fd).ok();
        if let Some(mut mode) = orig.clone() {
            mode.local_modes.remove(rustix::termios::LocalModes::ECHO);
            let _ = rustix::termios::tcsetattr(fd, rustix::termios::OptionalActions::Now, &mode);
        }
        let read = stdin.read_line(&mut line);
        if let Some(mode) = orig {
            let _ = rustix::termios::tcsetattr(fd, rustix::termios::OptionalActions::Now, &mode);
        }
        eprintln!();
        read?;
    } else {
        stdin.read_line(&mut line)?;
    }
    let trimmed = line.trim_end_matches(['\r', '\n']).to_string();
    Ok(Zeroizing::new(trimmed))
}
