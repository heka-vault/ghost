use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use super::*;

fn places(home: &Path) -> Places {
    let mut env = BTreeMap::new();
    env.insert(
        "XDG_RUNTIME_DIR".to_string(),
        home.join("rt").display().to_string(),
    );
    Places::standard(home, &env)
}

fn write(path: &Path, bytes: &[u8]) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, bytes).unwrap();
}

#[derive(Default)]
struct Recorded {
    calls: Mutex<Vec<String>>,
    key: Mutex<bool>,
}

impl Hands for Recorded {
    fn systemctl(&self, args: &[&str]) -> Result<(), String> {
        self.calls
            .lock()
            .unwrap()
            .push(format!("systemctl --user {}", args.join(" ")));
        Ok(())
    }
    fn program(&self, _name: &str) -> Option<PathBuf> {
        None
    }
    fn run(&self, argv: &[String]) -> Result<(), String> {
        self.calls.lock().unwrap().push(argv.join(" "));
        Ok(())
    }
    fn delete_keyring_key(&self) -> Result<bool, String> {
        let mut k = self.key.lock().unwrap();
        let was = *k;
        *k = false;
        Ok(was)
    }
}

fn used_home(home: &Path) {
    let h = |rel: &str| home.join(rel);
    write(
        &h(".config/autostart/heka-ghost-desktop.desktop"),
        b"[Desktop Entry]\n",
    );
    write(&h(".config/ghost/settings.env"), b"GHOST_CHIME=1\n");
    write(&h(".local/share/ghost/dictation.json"), b"{}");
    write(&h(".local/share/ghost/passwords.vault"), b"sealed");
    write(&h(".local/share/ghost/passwords.vault.lock"), b"");
    write(
        &h(".local/share/applications/heka-ghost-desktop.Cancel.desktop"),
        b"[Desktop Entry]\n",
    );
    write(
        &h(".local/share/dev.heka.ghost/localstorage/tauri_localhost_0.localstorage"),
        b"l",
    );
    write(
        &h(".cache/ghost/models/parakeet-tdt-0.6b-v3/encoder-model.onnx"),
        &[2; 1000],
    );
    write(&h("rt/ghost/api.sock"), b"");
    write(&h("notes.txt"), b"a file the person made");
}

fn files(root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    fn walk(root: &Path, dir: &Path, out: &mut Vec<String>) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let p = e.path();
            if e.file_type().unwrap().is_dir() {
                walk(root, &p, out);
            } else {
                out.push(p.strip_prefix(root).unwrap().display().to_string());
            }
        }
    }
    walk(root, root, &mut out);
    out.sort();
    out
}

#[test]
fn the_inventory_finds_what_a_used_install_left_with_sizes() {
    let tmp = tempfile::tempdir().unwrap();
    used_home(tmp.path());
    let items = inventory(&places(tmp.path()), &FilesOnly);
    let get = |k: &str| items.iter().find(|i| i.key == k).unwrap();
    for k in [
        "autostart",
        "escape-entry",
        "speech-models",
        "app-storage",
        "ghost-folder",
        "data-folder",
        "vault",
    ] {
        assert!(get(k).exists, "{k} should exist");
    }
    assert_eq!(get("speech-models").size, 1000);
    assert_eq!(get("vault").size, 6);
    assert_eq!(get("data-folder").size, 2);
}

#[test]
fn removing_all_categories_leaves_only_the_persons_own_files() {
    let tmp = tempfile::tempdir().unwrap();
    used_home(tmp.path());
    let p = places(tmp.path());
    let items = inventory(&p, &FilesOnly);
    let hands = Recorded::default();
    *hands.key.lock().unwrap() = true;
    let outcomes = remove(&p, &items, &Category::ALL, &hands);
    assert!(outcomes.iter().all(|o| o.done), "{outcomes:?}");
    assert!(!*hands.key.lock().unwrap());
    assert_eq!(files(tmp.path()), vec!["notes.txt"]);
}

#[test]
fn keep_data_leaves_config_dictation_settings_and_vault() {
    let tmp = tempfile::tempdir().unwrap();
    used_home(tmp.path());
    let p = places(tmp.path());
    let items = inventory(&p, &FilesOnly);
    let hands = Recorded::default();
    *hands.key.lock().unwrap() = true;
    let outcomes = remove(&p, &items, &all_but_data(), &hands);
    assert!(outcomes.iter().all(|o| o.done), "{outcomes:?}");
    assert!(*hands.key.lock().unwrap());
    assert!(tmp.path().join(".config/ghost/settings.env").exists());
    assert!(
        tmp.path()
            .join(".local/share/ghost/dictation.json")
            .exists()
    );
    assert!(
        tmp.path()
            .join(".local/share/ghost/passwords.vault")
            .exists()
    );
    assert!(!tmp.path().join(".cache/ghost").exists());
    assert!(!tmp.path().join("rt/ghost/api.sock").exists());
}

#[test]
fn removing_data_without_vault_keeps_the_vault_files() {
    let tmp = tempfile::tempdir().unwrap();
    used_home(tmp.path());
    let p = places(tmp.path());
    let items = inventory(&p, &FilesOnly);
    let hands = Recorded::default();
    let outcomes = remove(&p, &items, &[Category::Data], &hands);
    assert!(outcomes.iter().all(|o| o.done), "{outcomes:?}");
    assert!(
        !tmp.path()
            .join(".local/share/ghost/dictation.json")
            .exists()
    );
    assert!(
        tmp.path()
            .join(".local/share/ghost/passwords.vault")
            .exists()
    );
}

#[test]
fn check_path_refuses_home_itself_paths_outside_home_and_escaping_symlinks() {
    let tmp = tempfile::tempdir().unwrap();
    let home = tmp.path().join("home");
    let outside = tmp.path().join("outside");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&outside).unwrap();
    let p = places(&home);

    assert_eq!(check_path(&p, &home), Err(Refused::Outside(home.clone())));
    assert_eq!(
        check_path(&p, &outside.join("file")),
        Err(Refused::Outside(outside.join("file")))
    );
    assert_eq!(
        check_path(&p, &home.join("../outside/file")),
        Err(Refused::Outside(home.join("../outside/file")))
    );

    let link = home.join(".cache");
    std::os::unix::fs::symlink(&outside, &link).unwrap();
    let escaped = link.join("ghost/model");
    assert_eq!(
        check_path(&p, &escaped),
        Err(Refused::ThroughALink(escaped))
    );
}
