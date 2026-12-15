//! Read one stable foreground observation. Inspect protection *before*
//! asking for a name, action, value, text range or selected child.
use std::collections::HashMap;

use zbus::zvariant::OwnedObjectPath;

use super::{
    Atspi, Budget, Bus, Failure, Node, Scope, Tree, id,
    native::{self, property, request},
    state::*,
    timeout, tree,
};
use crate::desktop::reader::Document;
use crate::dictation::focus::ACCESSIBLE;

const TEXT: &str = "org.a11y.atspi.Text";
const HYPERTEXT: &str = "org.a11y.atspi.Hypertext";
const SELECTION: &str = "org.a11y.atspi.Selection";
const VALUE: &str = "org.a11y.atspi.Value";
const ACTION: &str = "org.a11y.atspi.Action";
const HEADING: u32 = 83;
const PASSWORD_TEXT: u32 = 40;
const UNKNOWN: u32 = 67;
// Bound both text and a possible copy as the selection, even with JSON
// escapes. Do not silently call a truncated prefix the entire document.
const MAX_CHARS: i32 = 12_000;

fn protected(role: u32, attributes: &HashMap<String, String>) -> bool {
    matches!(role, 0 | PASSWORD_TEXT | UNKNOWN)
        || attributes.iter().any(|(key, value)| {
            let key = key.to_ascii_lowercase();
            let value = value.to_ascii_lowercase();
            match key.as_str() {
                "password" | "protected" | "masked" | "hidden" => {
                    !matches!(value.as_str(), "false" | "0" | "no")
                }
                "text-security" | "-webkit-text-security" => value != "none",
                _ => value.contains("password"),
            }
        })
}

async fn safe(bus: &Bus, scope: &Scope, node: &Node) -> bool {
    let mut current = Some(node);
    while let Some(n) = current {
        let Some(entry) = scope.entries.iter().find(|e| &e.node == n) else {
            return false;
        };
        let Some(role) = bus.call::<u32>(n, "GetRole").await else {
            return false;
        };
        let Ok(attrs) = request(bus, n, ACCESSIBLE, "GetAttributes", &()).await else {
            return false;
        };
        if protected(role, &attrs) {
            return false;
        }
        if entry.states.has(MODAL) {
            break;
        }
        current = entry.parent.as_ref();
    }
    true
}

async fn number(bus: &Bus, n: &Node, interface: &str, key: &str) -> Option<i32> {
    i32::try_from(property(bus, n, interface, key).await.ok()?)
        .ok()
        .filter(|v| *v >= 0)
}

async fn name(bus: &Bus, node: &Node) -> Option<String> {
    let label = String::try_from(property(bus, node, ACCESSIBLE, "Name").await.ok()?).ok()?;
    (!label.is_empty() && label.len() <= 1024).then_some(label)
}

fn byte(text: &str, offset: i32) -> Option<usize> {
    text.char_indices()
        .map(|(i, _)| i)
        .chain([text.len()])
        .nth(usize::try_from(offset).ok()?)
}

fn selected(text: &str, (start, end): (i32, i32)) -> Option<String> {
    let range = byte(text, start)?..byte(text, end)?;
    text.get(range).filter(|s| !s.is_empty()).map(str::to_owned)
}

async fn text(bus: &Bus, node: &Node, doc: &mut Document) -> Result<(), Failure> {
    let Some(count) = number(bus, node, TEXT, "CharacterCount").await else {
        return Ok(());
    };
    if count > MAX_CHARS {
        return Err(Failure::Limit);
    }
    let Ok(words) = request::<String>(bus, node, TEXT, "GetText", &(0i32, count)).await else {
        return Ok(());
    };
    if words.chars().count() != count as usize {
        return Err(Failure::Changed);
    }
    doc.caret = number(bus, node, TEXT, "CaretOffset")
        .await
        .and_then(|i| byte(&words, i));
    if matches!(
        request::<i32>(bus, node, TEXT, "GetNSelections", &()).await,
        Ok(1)
    ) && let Ok(range) = request(bus, node, TEXT, "GetSelection", &(0i32,)).await
    {
        doc.selection = selected(&words, range);
    }
    doc.text = Some(words);
    Ok(())
}

async fn child_selection(bus: &Bus, scope: &Scope, node: &Node) -> Option<String> {
    if number(bus, node, SELECTION, "NSelectedChildren").await != Some(1) {
        return None;
    }
    let (owner, path): (String, OwnedObjectPath) =
        request(bus, node, SELECTION, "GetSelectedChild", &(0i32,))
            .await
            .ok()?;
    let child = scope.entries.iter().find(|e| {
        e.node.bus == owner
            && e.node.path == path.as_str()
            && e.parent.as_ref() == Some(node)
            && e.states.has(SELECTED)
    })?;
    if !safe(bus, scope, &child.node).await {
        return None;
    }
    name(bus, &child.node).await
}

async fn inspect(bus: &Bus, scope: &Scope, session: &str) -> Result<Document, Failure> {
    let node = scope.field().ok_or(Failure::NoFocus)?;
    let entry = scope
        .entries
        .iter()
        .find(|e| &e.node == node)
        .ok_or(Failure::NoFocus)?;
    let mut doc = Document {
        context: format!(
            "{session}|{}|{}|{}",
            id(&scope.window),
            scope.modal.as_ref().map(id).unwrap_or_default(),
            id(node)
        ),
        ..Document::default()
    };
    if !safe(bus, scope, node).await {
        doc.masked = true;
        return Ok(doc);
    }
    let role: String = bus
        .call(node, "GetRoleName")
        .await
        .ok_or(Failure::Changed)?;
    if role.is_empty() || role.len() > 128 || role.to_ascii_lowercase().contains("password") {
        doc.masked = true;
        return Ok(doc);
    }
    doc.role = role;
    doc.name = name(bus, node).await.unwrap_or_default();
    let mut states = vec![];
    let flags = entry.states;
    for (bit, label) in [
        (BUSY, "busy"),
        (EDITABLE, "editable"),
        (READ_ONLY, "read only"),
        (CHECKED, "checked"),
        (SELECTED, "selected"),
        (PRESSED, "pressed"),
        (EXPANDED, "expanded"),
    ] {
        if flags.has(bit) {
            states.push(label);
        }
    }
    if !flags.has(SENSITIVE) {
        states.push("unavailable");
    }
    let interfaces = bus.interfaces(node).await.ok_or(Failure::Changed)?;
    let has = |interface: &str| interfaces.iter().any(|i| i == interface);
    if has(ACTION)
        && let Ok(c) = native::describe(bus, entry, None).await
    {
        doc.actions = c.verbs.into_iter().take(4).collect::<Vec<_>>().join(", ");
        if !doc.actions.is_empty()
            && let Ok(key) = request::<String>(bus, node, ACTION, "GetKeyBinding", &(0i32,)).await
            && !key.trim_matches(';').is_empty()
            && key.len() <= 128
        {
            doc.actions
                .push_str(&format!(". Shortcut {}", key.trim_matches(';')));
        }
    }
    if has(VALUE) {
        doc.value = property(bus, node, VALUE, "CurrentValue")
            .await
            .ok()
            .and_then(|v| f64::try_from(v).ok())
            .filter(|v| v.is_finite())
            .map(|v| v.to_string());
        if doc.value.is_none() {
            states.push("value unavailable");
        }
    }
    if has(TEXT) {
        text(bus, node, &mut doc).await?;
        if doc.text.is_none() {
            states.push("text unavailable");
        }
    }
    if has(SELECTION) && doc.selection.is_none() {
        doc.selection = child_selection(bus, scope, node).await;
    }
    if has(HYPERTEXT) {
        doc.links = request::<i32>(bus, node, HYPERTEXT, "GetNLinks", &())
            .await
            .ok()
            .filter(|n| *n >= 0);
    }
    doc.state = states.join(", ");
    for item in &scope.entries {
        if bus.call::<u32>(&item.node, "GetRole").await == Some(HEADING)
            && safe(bus, scope, &item.node).await
            && let Some(label) = name(bus, &item.node).await
        {
            if doc.headings.len() >= 32
                || doc.headings.iter().map(String::len).sum::<usize>() + label.len() > 8192
            {
                return Err(Failure::Limit);
            }
            doc.headings.push(label);
        }
    }
    Ok(doc)
}

impl Atspi {
    async fn document(&mut self, epoch: u64) -> Result<Document, Failure> {
        let mut scope = tree::scan(&self.bus, &self.identity, Budget::default()).await?;
        if self.events.reset_if_other(&scope.window.bus) {
            scope = tree::scan(&self.bus, &self.identity, Budget::default()).await?;
        }
        let doc = inspect(&self.bus, &scope, &self.session).await?;
        self.events.check(&self.bus.0, epoch).await?;
        Ok(doc)
    }

    pub async fn reading(&mut self) -> Result<Document, Failure> {
        self.last = None;
        self.expected = None;
        timeout(Budget::default().time, async {
            // One fresh read after an event burst, under the original deadline.
            let epoch = self.events.generation();
            match self.document(epoch).await {
                Err(Failure::Changed) if self.events.generation() != epoch => {
                    self.document(self.events.generation()).await
                }
                other => other,
            }
        })
        .await
        .map_err(|_| Failure::Limit)?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deny_protected_and_unknown_roles_before_requesting_any_content() {
        for (role, key, value, expected) in [
            (PASSWORD_TEXT, "type", "text", true),
            (0, "", "", true),
            (67, "", "", true),
            (61, "text-input-type", "Password", true),
            (61, "protected", "true", true),
            (61, "-webkit-text-security", "disc", true),
            (61, "masked", "false", false),
            (61, "type", "text", false),
        ] {
            assert_eq!(
                protected(role, &HashMap::from([(key.into(), value.into())])),
                expected,
                "{role} {key} {value}"
            );
        }
    }

    #[test]
    fn selection_offsets_are_characters_and_invalid_ranges_are_unknown() {
        for (range, expected) in [
            ((1, 3), Some("ö🦊")),
            ((3, 4), Some("!")),
            ((-1, 3), None),
            ((2, 1), None),
            ((1, 5), None),
            ((0, 0), None),
        ] {
            assert_eq!(selected("Hö🦊!", range).as_deref(), expected, "{range:?}");
        }
    }
}
