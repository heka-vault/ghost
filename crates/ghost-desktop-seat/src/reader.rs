//! Short-lived AT-SPI foreground document snapshot shared between `atspi::reading`,
//! `worker`, and the daemon's intentional local `reader`.

use ghost_core::redact::redact_text;
use serde::{Deserialize, Serialize};

/// Short-lived worker response. Never send this to the event bus or to chat.
/// None means unknown, distinct from an empty string or a count of zero.
#[derive(Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Document {
    pub context: String,
    pub role: String,
    pub name: String,
    pub state: String,
    pub actions: String,
    pub masked: bool,
    pub value: Option<String>,
    pub text: Option<String>,
    pub caret: Option<usize>,
    pub selection: Option<String>,
    pub headings: Vec<String>,
    pub links: Option<i32>,
}

impl std::fmt::Debug for Document {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Document(..)")
    }
}

impl Document {
    // The daemon holds the vault redactor. Check *before* chunking or
    // spelling, so splitting a word cannot defeat the redactor.
    pub fn protect(&mut self) {
        if self.masked {
            *self = Self {
                context: std::mem::take(&mut self.context),
                role: "Protected field".into(),
                masked: true,
                ..Self::default()
            };
            return;
        }
        for part in [
            &mut self.role,
            &mut self.name,
            &mut self.state,
            &mut self.actions,
        ]
        .into_iter()
        .chain(&mut self.value)
        .chain(&mut self.selection)
        .chain(&mut self.headings)
        {
            *part = redact_text(part);
        }
        if let Some(text) = &mut self.text {
            let safe = redact_text(text);
            if safe != *text {
                self.caret = None;
                self.selection = None;
                *text = safe;
            }
        }
    }

    pub fn summary(&self) -> String {
        if self.masked {
            return "Protected field. Its contents are hidden.".into();
        }
        let mut parts = vec![self.name.clone(), self.role.clone(), self.state.clone()];
        if let Some(value) = &self.value {
            parts.push(format!("Value {value}"));
        }
        if !self.actions.is_empty() {
            parts.push(format!("Available actions include {}", self.actions));
        }
        if let Some(n) = self.links {
            parts.push(format!("Links, {n}"));
        }
        parts.retain(|p| !p.is_empty());
        format!("Focus summary. {}.", parts.join(". "))
    }

    pub fn changes(&self, previous: Option<&Self>) -> String {
        let Some(old) = previous else {
            return format!("This is my first look. {}", self.summary());
        };
        if old.context != self.context {
            return format!("Focus moved. {}", self.summary());
        }
        if old == self {
            return "No change detected here.".into();
        }
        let mut changes = vec![];
        if old.text != self.text {
            changes.push("Text changed.");
        }
        if old.selection != self.selection || old.caret != self.caret {
            changes.push("Selection or caret changed.");
        }
        if old.headings != self.headings {
            changes.push("Headings changed.");
        }
        if old.summary() != self.summary() {
            changes.push("Control changed.");
        }
        format!("{} {}", changes.join(" "), self.summary())
    }
}
