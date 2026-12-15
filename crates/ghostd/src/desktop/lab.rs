//! Native GTK contract check. The Python launcher owns the isolated session and
//! independently checks the edit, the modal and the number of fake receipts.
use std::{env, os::unix::fs::FileTypeExt, path::Path, process::Command};

use super::{
    atspi::Atspi,
    targets::{Outcome, View},
};

#[tokio::test]
#[ignore = "requires headless Mutter, GTK 4 and AT-SPI (tools/desktop-access)"]
async fn gtk_actions() {
    let Ok(bus) = env::var("DESKTOP_LAB_BUS") else {
        let launcher =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/desktop-access/smoke.py");
        let status = Command::new(launcher)
            .arg("--rust-probe")
            .arg(env::current_exe().unwrap())
            .status()
            .expect("start the isolated GTK lab");
        assert!(status.success(), "GTK lab failed: {status}");
        return;
    };

    // Only use the fixture identity override under the private test compositor.
    let root = env::current_dir().unwrap();
    assert_eq!(env::var("WAYLAND_DISPLAY").unwrap(), "ghost-lab");
    for key in ["XDG_RUNTIME_DIR", "HOME"] {
        assert_eq!(Path::new(&env::var_os(key).unwrap()), root);
    }
    assert!(
        root.join("ghost-lab")
            .metadata()
            .unwrap()
            .file_type()
            .is_socket()
    );
    assert!(bus.starts_with(':'));

    let action = env::var("DESKTOP_LAB_ACTION").unwrap();
    assert!(matches!(action.as_str(), "Review draft" | "Keep editing"));
    let mut backend = Atspi::fixture(&bus).await.unwrap();
    let (context, candidates) = backend.observe().await.unwrap();
    let mut view = View::new(context.clone());
    view.refresh(context, candidates);
    if action == "Keep editing" {
        assert!(view.named("Review draft", "button", "click").is_empty());
        assert_eq!(view.named("Save draft", "button", "click").len(), 1);
    }
    let matches = view.named(&action, "button", "click");
    assert_eq!(matches.len(), 1, "{action}: {:?}", view.choices());
    let ticket = view.ticket(matches[0].number, "click").unwrap();
    let (context, candidates) = backend.observe().await.unwrap();
    view.refresh(context, candidates);
    if action == "Review draft" {
        backend.expect_label("Waiting", "Reviewed locally");
    }
    let outcome = ticket
        .dispatch(&view, async |candidate, verb| {
            backend.perform(candidate, verb).await
        })
        .await;
    assert_eq!(outcome, Outcome::Done, "{action}");
}
