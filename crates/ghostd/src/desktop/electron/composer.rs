//! The visible T3 or Electron composer, seen through AT-SPI: the secondary
//! path, for text already sitting in it.
//!
//! Measured in the Electron lab (`tools/desktop-access/electron.py`) with
//! Electron 35 (Chromium 134) and Chrome 158 on a headless Wayland Mutter:
//!
//! - Chromium registers on the accessibility bus only when started with
//!   `ACCESSIBILITY_ENABLED=1` or while `org.a11y.Status.ScreenReaderEnabled`
//!   is true. `--force-renderer-accessibility` or
//!   `app.setAccessibilitySupportEnabled(true)` alone register nothing.
//!   Once registered, the web tree appears about 60 to 80 ms after an
//!   assistive client first asks a node for its interfaces or attributes.
//! - A `contenteditable` composer with `role=textbox` is an `entry` (79) with
//!   `editable` and `multi-line`, and Text, Hypertext and Action, but no
//!   EditableText. Neither has a `<textarea>`. Nothing can be inserted or
//!   deleted through AT-SPI in either version.
//! - Its own Text is one U+FFFC per paragraph. The characters are in each
//!   paragraph's Text. A mention chip (`contenteditable=false`) reads as its
//!   visible text, so offsets disagree with the editor's own model.
//! - Caret and selection read, and SetCaretOffset and SetSelection on the
//!   paragraph work: the DOM selection moved to exactly the offsets asked.
//! - Switching threads in a view that keeps its element leaves the same
//!   accessible path and, for equal drafts, the same text. Only the
//!   children-changed and text-changed events show it. The visible thread is
//!   not exposed, so this path can never prove which thread a composer is.
//! - A Send button's action is `press`.
//!
//! So the visible composer is read, never written, and never identified with
//! the linked thread. Writing and sending go through Ghost's draft.

use std::collections::HashMap;

use zeroize::Zeroizing;

use crate::desktop::edit::DOCUMENT_LIMIT;

pub const ROLE_ENTRY: u32 = 79;
pub const ROLE_TEXT: u32 = 61;
pub const ROLE_DOCUMENT_WEB: u32 = 95;
const OBJECT: char = '\u{FFFC}';
const PARAGRAPHS: usize = 200;

/// What the worker saw of the focused field and its application.
pub struct Facts<'a> {
    pub role: u32,
    pub interfaces: &'a [String],
    pub editable: bool,
    pub attributes: &'a HashMap<String, String>,
    /// Whether the application exposes a web document at all.
    pub web_document: bool,
}

/// Whether this field can take Ghost's verified edits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    /// EditableText is there: the native editor applies.
    Native,
    /// Write in Ghost's draft. The composer can at most be read.
    Draft(Gap),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gap {
    /// Chromium started without accessibility: only its frame is visible.
    AccessibilityOff,
    /// A Chromium or Electron editor: readable, no EditableText.
    ReadOnly,
    /// Not an editable text field.
    NotText,
}

impl Gap {
    pub fn sentence(self) -> &'static str {
        match self {
            Self::AccessibilityOff => {
                "This app started without accessibility, so I can't see its message box. Your words are in Ghost's draft. Restart the app with accessibility on to let me read it."
            }
            Self::ReadOnly => {
                "This message box can be read but not edited through accessibility. Your words are in Ghost's draft, and send goes to the linked thread."
            }
            Self::NotText => "That isn't a text field. Your words are in Ghost's draft.",
        }
    }
}

/// Chromium names the element behind an accessible with `tag`.
pub fn is_chromium(attributes: &HashMap<String, String>) -> bool {
    attributes.contains_key("tag")
        && ["xml-roles", "text-model", "display"]
            .iter()
            .any(|k| attributes.contains_key(*k))
}

/// T3's Tiptap composer, by its own class. Identity, never a thread.
pub fn is_t3_composer(attributes: &HashMap<String, String>) -> bool {
    is_chromium(attributes)
        && attributes
            .get("class")
            .is_some_and(|c| c.split_ascii_whitespace().any(|t| t == "composer-tiptap"))
}

pub fn classify(facts: &Facts<'_>) -> Route {
    let has = |name: &str| facts.interfaces.iter().any(|i| i == name);
    if facts.role == 0 && !facts.web_document {
        return Route::Draft(Gap::AccessibilityOff);
    }
    if !facts.editable || !matches!(facts.role, ROLE_ENTRY | ROLE_TEXT) || !has("Text") {
        return Route::Draft(Gap::NotText);
    }
    if has("EditableText") {
        return Route::Native;
    }
    Route::Draft(Gap::ReadOnly)
}

/// The composer's text from its paragraphs' Text, in order, one line each.
/// None when a paragraph still holds an object Ghost can't read, or when it
/// is longer than any edit may be.
pub fn flatten<'a>(paragraphs: impl IntoIterator<Item = &'a str>) -> Option<Zeroizing<String>> {
    let mut text = Zeroizing::new(String::new());
    for (i, paragraph) in paragraphs.into_iter().enumerate() {
        if i >= PARAGRAPHS || paragraph.contains(OBJECT) {
            return None;
        }
        if i > 0 {
            text.push('\n');
        }
        text.push_str(paragraph);
        if text.chars().count() > DOCUMENT_LIMIT {
            return None;
        }
    }
    Some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn attributes(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).into(), (*v).into()))
            .collect()
    }

    #[test]
    fn measured_fields_route_to_the_draft_unless_editable_text_is_there() {
        let chromium = [
            "Accessible",
            "Action",
            "Collection",
            "Component",
            "Document",
            "Hypertext",
            "Hyperlink",
            "Text",
        ];
        let textarea = [
            "Accessible",
            "Action",
            "Collection",
            "Component",
            "Document",
            "Text",
        ];
        let gtk = ["Accessible", "Action", "Component", "Text", "EditableText"];
        for (case, role, interfaces, editable, web, expected) in [
            (
                "composer",
                ROLE_ENTRY,
                &chromium[..],
                true,
                true,
                Route::Draft(Gap::ReadOnly),
            ),
            (
                "textarea",
                ROLE_ENTRY,
                &textarea[..],
                true,
                true,
                Route::Draft(Gap::ReadOnly),
            ),
            (
                "no text",
                ROLE_ENTRY,
                &chromium[..6],
                true,
                true,
                Route::Draft(Gap::NotText),
            ),
            ("gtk entry", ROLE_TEXT, &gtk[..], true, false, Route::Native),
            (
                "button",
                43,
                &chromium[..],
                false,
                true,
                Route::Draft(Gap::NotText),
            ),
            (
                "off",
                0,
                &[][..],
                false,
                false,
                Route::Draft(Gap::AccessibilityOff),
            ),
        ] {
            let interfaces: Vec<String> = interfaces.iter().map(|s| s.to_string()).collect();
            let attrs = HashMap::new();
            let facts = Facts {
                role,
                interfaces: &interfaces,
                editable,
                attributes: &attrs,
                web_document: web,
            };
            assert_eq!(classify(&facts), expected, "{case}");
        }
    }

    #[test]
    fn t3_composer_is_known_by_its_class_only_on_chromium() {
        for (case, pairs, chromium, t3) in [
            (
                "t3",
                &[
                    ("tag", "div"),
                    ("xml-roles", "textbox"),
                    ("class", "composer-tiptap -m-1 block"),
                ][..],
                true,
                true,
            ),
            (
                "lab",
                &[
                    ("tag", "div"),
                    ("xml-roles", "textbox"),
                    ("class", "composer"),
                ][..],
                true,
                false,
            ),
            ("gtk", &[("class", "composer-tiptap")][..], false, false),
            (
                "textarea",
                &[("tag", "textarea"), ("text-model", "a1")][..],
                true,
                false,
            ),
        ] {
            let attrs = attributes(pairs);
            assert_eq!(is_chromium(&attrs), chromium, "{case}");
            assert_eq!(is_t3_composer(&attrs), t3, "{case}");
        }
    }

    #[test]
    fn composer_text_joins_paragraphs_and_refuses_hidden_objects() {
        let long = "x".repeat(DOCUMENT_LIMIT);
        for (case, paragraphs, expected) in [
            (
                "one",
                vec!["Meet on Tuesday. @notes.md"],
                Some("Meet on Tuesday. @notes.md"),
            ),
            (
                "two",
                vec!["let a = 1;", "let b = 2;"],
                Some("let a = 1;\nlet b = 2;"),
            ),
            ("empty", vec![], Some("")),
            ("object", vec!["see \u{FFFC} here"], None),
            ("too long", vec![long.as_str(), "y"], None),
        ] {
            assert_eq!(
                flatten(paragraphs.iter().copied())
                    .as_deref()
                    .map(String::as_str),
                expected,
                "{case}"
            );
        }
    }
}
