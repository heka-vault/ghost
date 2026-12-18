//! `ghostd check --json`: isolated environment check smoke test.

use std::path::Path;
use std::process::Command;

const GHOSTD: &str = env!("CARGO_BIN_EXE_ghostd");
const NO_BUS: &str = "unix:path=/nonexistent/ghost-test-bus";

fn isolated(cmd: &mut Command, dir: &Path, socket: &Path) {
    std::fs::create_dir_all(dir.join("config")).unwrap();
    cmd.env("GHOST_API_SOCKET", socket)
        .env("GHOST_DATA_DIR", dir)
        .env("GHOST_CACHE_DIR", dir.join("cache"))
        .env("GHOST_CONFIG_DIR", dir.join("config"))
        .env("GHOST_SETTINGS_PATH", dir.join("config/settings.env"))
        .env("DBUS_SESSION_BUS_ADDRESS", NO_BUS)
        .env_remove("GHOST_PARENT_PID");
}

#[test]
fn check_json_reports_structured_checks() {
    let dir = tempfile::tempdir().unwrap();
    let mut check = Command::new(GHOSTD);
    isolated(&mut check, dir.path(), &dir.path().join("api.sock"));
    let out = check.args(["check", "--json"]).output().unwrap();
    let text = String::from_utf8_lossy(&out.stdout);
    let v: serde_json::Value = serde_json::from_str(&text).unwrap();
    let checks = v["checks"].as_array().unwrap();
    assert!(
        checks.iter().any(|c| c["name"] == "parakeet"),
        "missing parakeet check: {v}"
    );
    assert!(
        checks.iter().any(|c| c["name"] == "silero_vad"),
        "missing silero_vad check: {v}"
    );
    assert_eq!(v["ok"].as_bool().unwrap(), out.status.success(), "{v}");
}
