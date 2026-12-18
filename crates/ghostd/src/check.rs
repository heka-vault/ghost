//! `ghostd check [--json]`: verify local dictation prerequisites (ONNX Runtime, Silero VAD,
//! Parakeet ASR, PipeWire microphone, and password vault).

use std::io::Write;

use serde::Serialize;

use crate::config::Config;

#[derive(Debug, Clone, Serialize)]
pub struct CheckItem {
    pub name: &'static str,
    pub ok: bool,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct CheckReport {
    pub ok: bool,
    pub checks: Vec<CheckItem>,
}

/// Run local dictation environment checks without printing any secrets.
pub fn run(cfg: &Config) -> CheckReport {
    let mut checks = Vec::new();

    // 1. ONNX Runtime dynamic library
    let ort = match ghost_infer::runtime::resolve_for_process() {
        Ok(p) => CheckItem {
            name: "onnxruntime",
            ok: true,
            detail: p.display().to_string(),
        },
        Err(e) => CheckItem {
            name: "onnxruntime",
            ok: false,
            detail: e.to_string(),
        },
    };
    checks.push(ort);

    // 2. Silero VAD
    let silero = match ghost_infer::models::resolve_for_process(ghost_infer::models::SILERO) {
        Ok(p) => CheckItem {
            name: "silero_vad",
            ok: true,
            detail: p.display().to_string(),
        },
        Err(e) => CheckItem {
            name: "silero_vad",
            ok: false,
            detail: e.to_string(),
        },
    };
    checks.push(silero);

    // 3. Parakeet ASR
    let missing = crate::speech_models::missing(cfg);
    let parakeet = if missing.is_empty() {
        CheckItem {
            name: "parakeet",
            ok: true,
            detail: cfg.parakeet_dir.display().to_string(),
        }
    } else {
        CheckItem {
            name: "parakeet",
            ok: false,
            detail: format!(
                "{} file(s) missing; run `ghostd models fetch`",
                missing.len()
            ),
        }
    };
    checks.push(parakeet);

    // 4. PipeWire microphone
    let mic = match crate::microphone::live_facts() {
        Some(facts) => {
            let sources = facts.nodes.iter().filter(|n| n.is_source()).count();
            CheckItem {
                name: "microphone",
                ok: sources > 0,
                detail: if sources > 0 {
                    format!("{sources} PipeWire input(s) available")
                } else {
                    "no PipeWire input source found".into()
                },
            }
        }
        None => CheckItem {
            name: "microphone",
            ok: false,
            detail: "pw-dump unavailable".into(),
        },
    };
    checks.push(mic);

    // 5. Password vault
    let vault = crate::passwords::open_passwords(cfg);
    let vault_state = vault.state();
    let vault_ok = vault_state == ghost_core::passwords::State::Open;
    let vault_detail = match vault.problem() {
        Some(p) => format!("(unavailable) {p}; Ghost starts anyway and waits for it"),
        None => format!("{:?} ({})", vault_state, vault.path().display()),
    };
    checks.push(CheckItem {
        name: "vault",
        ok: vault_ok,
        detail: vault_detail,
    });

    let ok = checks.iter().all(|c| c.ok);
    CheckReport { ok, checks }
}

/// CLI entrypoint for `ghostd check [--json]`.
pub fn cli(cfg: &Config, json: bool, out: &mut dyn Write) -> i32 {
    let report = run(cfg);
    if json {
        let _ = writeln!(
            out,
            "{}",
            serde_json::to_string_pretty(&report).unwrap_or_default()
        );
    } else {
        for c in &report.checks {
            let mark = if c.ok { "ok" } else { "FAIL" };
            let _ = writeln!(out, "[{mark}] {}: {}", c.name, c.detail);
        }
    }
    if report.ok { 0 } else { 1 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn check_reports_missing_parakeet_in_empty_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let cfg = Config::for_dir(tmp.path());
        let report = run(&cfg);
        let parakeet = report.checks.iter().find(|c| c.name == "parakeet").unwrap();
        assert!(!parakeet.ok);
        assert!(parakeet.detail.contains("ghostd models fetch"));
    }
}
