//! Claude Code CLI detection (for dictation Tidy) and small path/shell helpers.

pub mod program;

use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// Render `path` with `~/` when it is under `home`.
pub fn shown_path(home: &Path, path: &Path) -> String {
    match path.strip_prefix(home) {
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    }
}

/// Shell-quote argv elements for display to the operator.
pub fn shell_words(argv: &[String]) -> String {
    argv.iter()
        .map(|a| {
            let plain = !a.is_empty()
                && a.chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-_./:=@,+%".contains(c));
            if plain {
                a.clone()
            } else {
                format!("'{}'", a.replace('\'', r"'\''"))
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Find an executable `binary` on `PATH` or `~/.local/bin` from `started`.
pub fn which(binary: &str, started: &HashMap<String, String>) -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let executable = |p: &Path| {
        std::fs::metadata(p)
            .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
    };
    let on_path = started.get("PATH").and_then(|path| {
        std::env::split_paths(path)
            .filter(|d| d.is_absolute())
            .map(|d| d.join(binary))
            .find(|p| executable(p))
    });
    on_path.or_else(|| {
        let home = started.get("HOME").filter(|h| h.starts_with('/'))?;
        let p = Path::new(home).join(".local/bin").join(binary);
        executable(&p).then_some(p)
    })
}
