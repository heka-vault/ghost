//! Bounded Text and EditableText calls on the worker's existing connection.
//! Never type keys, submit, copy, save, or set the entire buffer.

use std::collections::HashMap;

use tokio::time::timeout;
use zbus::zvariant::{OwnedValue, Type};
use zeroize::Zeroizing;

use super::{
    Atspi, Budget, Bus, Failure, Identity, Node, REGISTRY, ROOT, Tree, id, state::*, tree,
};
use crate::desktop::edit::{
    Command, DOCUMENT_LIMIT, Editor, History, Outcome, Snapshot, Step, Target,
};
use crate::dictation::focus::{ACCESSIBLE, CALL_WAIT, EDITABLE_TEXT};

const TEXT: &str = "org.a11y.atspi.Text";
const MULTI_LINE: u32 = 17;
const ROLE_TEXT: u32 = 61;
const ROLE_ENTRY: u32 = 79;
const ROLE_INPUT_METHOD_WINDOW: u32 = 89;
type Attributes = HashMap<String, String>;

struct Field<'a> {
    bus: &'a Bus,
    node: &'a Node,
}

impl Field<'_> {
    async fn call<R: serde::de::DeserializeOwned + Type>(
        &self,
        interface: &str,
        method: &str,
        body: &(impl serde::Serialize + Type),
    ) -> Result<R, Outcome> {
        super::native::request(self.bus, self.node, interface, method, body)
            .await
            .map_err(|_| Outcome::Blocked)
    }

    async fn offset(&self, name: &str) -> Result<usize, Outcome> {
        let property: OwnedValue = self
            .call("org.freedesktop.DBus.Properties", "Get", &(TEXT, name))
            .await?;
        let offset = i32::try_from(property).map_err(|_| Outcome::Blocked)?;
        usize::try_from(offset)
            .ok()
            .filter(|v| *v <= DOCUMENT_LIMIT)
            .ok_or(Outcome::Blocked)
    }

    async fn read(&self, target: Target, epoch: u64) -> Result<Snapshot, Outcome> {
        if !matches!(target.role, ROLE_TEXT | ROLE_ENTRY) {
            return Err(Outcome::Blocked);
        }
        let interfaces = self
            .bus
            .interfaces(self.node)
            .await
            .ok_or(Outcome::Blocked)?;
        if ![TEXT, EDITABLE_TEXT]
            .iter()
            .all(|&i| interfaces.iter().any(|s| s == i))
        {
            return Err(Outcome::Blocked);
        }
        check_attributes(self.call(ACCESSIBLE, "GetAttributes", &()).await?)?;
        let count = self.offset("CharacterCount").await?;
        let caret = self.offset("CaretOffset").await?;
        if caret > count {
            return Err(Outcome::Changed);
        }
        let selection = match self.call::<i32>(TEXT, "GetNSelections", &()).await? {
            0 => None,
            1 => {
                let (start, end): (i32, i32) = self.call(TEXT, "GetSelection", &(0i32,)).await?;
                if start < 0
                    || start >= end
                    || end as usize > count
                    || (caret != start as usize && caret != end as usize)
                {
                    return Err(Outcome::Changed);
                }
                Some(start as usize..end as usize)
            }
            _ => return Err(Outcome::Blocked),
        };
        // AT-SPI has no standard preedit property. Check both the object and
        // runs on both sides of the caret for composition or masking.
        for offset in caret.saturating_sub(1)..=caret {
            let (attrs, _, _): (Attributes, i32, i32) = self
                .call(TEXT, "GetAttributeRun", &(offset as i32, false))
                .await?;
            check_attributes(attrs)?;
        }
        let text: Zeroizing<String> =
            Zeroizing::new(self.call(TEXT, "GetText", &(0i32, -1i32)).await?);
        // GTK Entry with visibility disabled can still report ROLE_TEXT.
        // Respect its rendered mask. Never query the underlying characters.
        if !text.is_empty() && text.chars().all(|c| matches!(c, '•' | '●' | '∙' | '*')) {
            return Err(Outcome::Blocked);
        }
        if text.chars().count() != count {
            return Err(Outcome::Changed);
        }
        Ok(Snapshot {
            target,
            epoch,
            text,
            caret,
            selection,
        })
    }
}

fn check_attributes(attrs: Attributes) -> Result<(), Outcome> {
    for (key, value) in attrs {
        let key = key.to_ascii_lowercase();
        let value = value.to_ascii_lowercase();
        if matches!(value.as_str(), "" | "false" | "0" | "none" | "inactive") {
            continue;
        }
        if matches!(
            key.as_str(),
            "invisible" | "hidden" | "protected" | "password"
        ) || matches!(value.as_str(), "password" | "pin")
        {
            return Err(Outcome::Blocked);
        }
        if key.contains("preedit") || key.contains("composition") || key.contains("composing") {
            return Err(Outcome::Composing);
        }
    }
    Ok(())
}

impl Atspi {
    /// One worker-local history per owner. Cancellation drops this future
    /// and retires the worker. An interrupted exchange must never be replayed.
    pub async fn edit(&mut self, history: &mut History, command: Command) -> Outcome {
        self.last = None;
        self.expected = None;
        history.run(self, command).await
    }

    /// Whether the keyboard focus is an editable accessible text field, so a
    /// literal edit can use EditableText. None when the tree can't be read.
    /// The worker sends every other edit to the screen-only writer.
    pub async fn has_editable_focus(&mut self) -> Option<bool> {
        let scope = tree::scan(&self.bus, &self.identity, Budget::default())
            .await
            .ok()?;
        let Some(object) = scope.field() else {
            return Some(false);
        };
        Some(
            scope
                .entries
                .iter()
                .any(|e| e.node == *object && e.states.has(EDITABLE)),
        )
    }

    // A visible candidate window can belong to a separate input method
    // process, outside the active application's foreground subtree.
    async fn check_input_method(&self) -> Result<(), Outcome> {
        let root = Node {
            bus: REGISTRY.into(),
            path: ROOT.into(),
        };
        let budget = Budget::default();
        let apps = self.bus.children(&root).await.ok_or(Outcome::Blocked)?;
        if apps.len() > budget.apps {
            return Err(Outcome::Blocked);
        }
        for app in apps {
            if !app.bus.starts_with(':') {
                return Err(Outcome::Blocked);
            }
            let windows = self.bus.children(&app).await.ok_or(Outcome::Blocked)?;
            if windows.len() > budget.windows {
                return Err(Outcome::Blocked);
            }
            for window in windows {
                if window.bus != app.bus {
                    return Err(Outcome::Blocked);
                }
                let role: u32 = self
                    .bus
                    .call(&window, "GetRole")
                    .await
                    .ok_or(Outcome::Blocked)?;
                if role == ROLE_INPUT_METHOD_WINDOW
                    && self
                        .bus
                        .states(&window)
                        .await
                        .ok_or(Outcome::Blocked)?
                        .has(SHOWING)
                {
                    return Err(Outcome::Composing);
                }
            }
        }
        Ok(())
    }

    async fn editor_snapshot(&mut self, expected: Option<&Target>) -> Result<Snapshot, Outcome> {
        let epoch = self.events.generation();
        let scope = tree::scan(&self.bus, &self.identity, Budget::default())
            .await
            .map_err(|_| Outcome::Blocked)?;
        if self.events.reset_if_other(&scope.window.bus) {
            return Err(Outcome::Changed);
        }
        let object = scope.field().ok_or(Outcome::Blocked)?;
        let entry = scope
            .entries
            .iter()
            .find(|e| e.node == *object)
            .ok_or(Outcome::Blocked)?;
        let states = entry.states;
        if !states.has(EDITABLE)
            || !states.has(SENSITIVE)
            || states.has(READ_ONLY)
            || states.has(BUSY)
            || states.has(MANAGES_DESCENDANTS)
        {
            return Err(Outcome::Blocked);
        }
        self.check_input_method().await?;
        let field = Field {
            bus: &self.bus,
            node: object,
        };
        let target = Target {
            session: self.session.clone(),
            window: id(&scope.window),
            modal: scope.modal.as_ref().map(id),
            object: object.clone(),
            role: field.call(ACCESSIBLE, "GetRole", &()).await?,
            multiline: states.has(MULTI_LINE),
        };
        if expected.is_some_and(|old| *old != target) {
            return Err(Outcome::Changed);
        }
        let snapshot = field.read(target, epoch).await?;
        if self.bus.states(object).await != Some(states)
            || (matches!(self.identity, Identity::Desktop)
                && !self
                    .bus
                    .states(&scope.window)
                    .await
                    .is_some_and(|s| s.has(ACTIVE)))
        {
            return Err(Outcome::Changed);
        }
        self.events
            .check(&self.bus.0, epoch)
            .await
            .map_err(|_| Outcome::Changed)?;
        // Ghost's own spoken status may update its accessible labels.
        // Window and focus events remain global.
        self.events.scope_objects(&scope.window.bus);
        Ok(snapshot)
    }
}

impl Editor for Atspi {
    async fn snapshot(&mut self, expected: Option<&Target>) -> Result<Snapshot, Outcome> {
        timeout(Budget::default().time, self.editor_snapshot(expected))
            .await
            .unwrap_or(Err(Outcome::Blocked))
    }

    async fn apply(&mut self, before: &Snapshot, step: &Step<'_>) -> bool {
        if before.epoch != self.events.generation() || before.target.session != self.session {
            return false;
        }
        let field = Field {
            bus: &self.bus,
            node: &before.target.object,
        };
        let accepted: Result<bool, Outcome> = match step {
            Step::Insert(offset, text) => {
                field
                    .call(
                        EDITABLE_TEXT,
                        "InsertText",
                        &(*offset as i32, *text, text.len() as i32),
                    )
                    .await
            }
            Step::Delete(range) => {
                field
                    .call(
                        EDITABLE_TEXT,
                        "DeleteText",
                        &(range.start as i32, range.end as i32),
                    )
                    .await
            }
            Step::Caret(offset) => field.call(TEXT, "SetCaretOffset", &(*offset as i32,)).await,
        };
        // Drain signals emitted before the method reply. They normally
        // advance the epoch. A full fresh snapshot still has to prove the
        // exact effect before another step can run.
        accepted == Ok(true)
            && matches!(
                timeout(CALL_WAIT, self.events.check(&self.bus.0, before.epoch)).await,
                Ok(Ok(()) | Err(Failure::Changed))
            )
    }
}

#[test]
fn reject_exposed_composition_and_masking_before_reading_text() {
    for (key, value, expected) in [
        ("preedit", "true", Err(Outcome::Composing)),
        ("ime-composing", "yes", Err(Outcome::Composing)),
        ("composition", "active", Err(Outcome::Composing)),
        ("invisible", "true", Err(Outcome::Blocked)),
        ("input-purpose", "password", Err(Outcome::Blocked)),
        ("preedit", "false", Ok(())),
    ] {
        assert_eq!(
            check_attributes(Attributes::from([(key.into(), value.into())])),
            expected,
            "{key}={value}"
        );
    }
}

#[tokio::test]
#[ignore = "requires headless Mutter, GTK 4, GNOME Text Editor and AT-SPI"]
async fn native_editing() {
    use crate::desktop::edit::parse;
    use std::{env, os::unix::fs::FileTypeExt, path::Path, process::Command as Launch};

    let Ok(bus) = env::var("DESKTOP_LAB_BUS") else {
        let launcher =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tools/desktop-access/edit.py");
        let status = Launch::new(launcher)
            .arg("--rust-probe")
            .arg(env::current_exe().unwrap())
            .status()
            .expect("start isolated editors");
        assert!(status.success(), "editor lab failed: {status}");
        return;
    };
    let root = env::current_dir().unwrap();
    assert_eq!(env::var("WAYLAND_DISPLAY").unwrap(), "ghost-lab");
    for key in ["HOME", "XDG_RUNTIME_DIR"] {
        assert_eq!(Path::new(&env::var_os(key).unwrap()), root);
    }
    assert!(
        root.join("ghost-lab")
            .metadata()
            .unwrap()
            .file_type()
            .is_socket()
    );
    assert!(env::var_os("DBUS_SESSION_BUS_ADDRESS").is_some());
    let mut backend = Atspi::fixture(&bus).await.unwrap();
    let mut history = History::default();
    let initial = backend.snapshot(None).await.unwrap();
    assert_eq!(&*initial.text, "Meet on Tuesday.");
    assert_eq!(initial.selection, Some(5..7));
    let document = backend.reading().await.unwrap();
    assert_eq!(document.text.as_deref(), Some("Meet on Tuesday."));
    assert_eq!(document.selection.as_deref(), Some("on"));
    assert_eq!(
        backend
            .edit(&mut history, Command::Insert("日".into()))
            .await,
        Outcome::Done
    );
    assert_eq!(
        &*backend.snapshot(None).await.unwrap().text,
        "Meet 日 Tuesday."
    );
    assert_eq!(
        backend.edit(&mut history, Command::Undo).await,
        Outcome::Undone
    );
    let restored = backend.snapshot(None).await.unwrap();
    assert_eq!(restored.text, initial.text);
    assert_eq!(restored.caret, initial.caret);
    // GtkEntry and GtkTextView put the caret at opposite ends of a selection.
    if restored.caret != 5 {
        assert!(backend.apply(&restored, &Step::Caret(5)).await);
    }
    let insert = Command::Insert("café 東京 Tuesday ".into());
    assert_eq!(backend.edit(&mut history, insert).await, Outcome::Done);
    assert_eq!(
        backend.edit(&mut history, Command::ReadBack).await,
        Outcome::ReadBack("café 東京 Tuesday ".into())
    );
    let ambiguous = parse("change Tuesday to 木曜").unwrap();
    assert!(matches!(
        backend.edit(&mut history, ambiguous).await,
        Outcome::Ambiguous(_)
    ));
    let change = parse("change the second Tuesday to 木曜").unwrap();
    assert_eq!(backend.edit(&mut history, change).await, Outcome::Done);
    assert_eq!(
        &*backend.snapshot(None).await.unwrap().text,
        "Meet café 東京 Tuesday on 木曜."
    );
    assert_eq!(
        backend.edit(&mut history, Command::Undo).await,
        Outcome::Undone
    );
    let document = backend.reading().await.unwrap();
    assert_eq!(
        document.text.as_deref(),
        Some("Meet café 東京 Tuesday on Tuesday.")
    );
    assert_eq!(document.caret, Some("Meet café 東京 Tuesday ".len()));
    // The Python side independently checks the final buffer, caret and file.
}
