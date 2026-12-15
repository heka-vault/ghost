//! One overlay per worker. Keep it with the complete View for the current
//! control observation. Call stop before replacing that observation, dispatch,
//! window navigation or cancellation. A missing renderer never renumbers or
//! removes spoken choices. Neither drawing nor a pin authorizes an action.

mod shell;
#[cfg(test)]
mod tests;

use serde::{Deserialize, Serialize};
use tokio_util::task::AbortOnDropHandle;

use super::{
    atspi::Atspi,
    targets::{Choice, View},
};

pub(super) const GROUP: usize = 5;

#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
pub enum Command {
    Show,
    Buttons,
    Next,
    Previous,
    Hide,
    Describe(u64),
    Highlight(u64),
    Pin(u64),
    Undo,
    Size(u8),
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Failure {
    Changed,
    LastGroup,
    NoPin,
}

// A private local readout. App words are data, never commands. No object
// paths, worker identities or application text go to Shell.
#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    pub number: u64,
    pub name: String,
    pub role: String,
    pub verbs: Vec<String>,
}

impl From<&Choice> for Item {
    fn from(c: &Choice) -> Self {
        let target = &c.target;
        let name = if target.name.trim().is_empty() {
            c.labels.first().map_or("", String::as_str)
        } else {
            &target.name
        };
        Self {
            number: c.number,
            name: name.chars().take(256).collect(),
            role: target.role.clone(),
            verbs: target.verbs.iter().cloned().collect(),
        }
    }
}

#[derive(Default, Debug, Serialize, Deserialize)]
pub struct Page {
    pub items: Vec<Item>,
    pub more: bool,
    pub selected: Option<u64>,
    pub pin: Option<Item>,
    pub size: u8,
    /// Aliases actually placed at draw time. Empty for audio-only navigation.
    pub drawn: Vec<u64>,
}

#[derive(Default)]
pub struct Overlay {
    buttons: bool,
    offset: usize,
    selected: Option<u64>,
    pin: Option<u64>,
    size: Option<u8>,
    lease: Option<AbortOnDropHandle<()>>,
}

impl Overlay {
    /// Retire provisional state and drop the dedicated Shell owner. Keep the
    /// person's label size across observations for this worker.
    pub fn stop(&mut self) {
        *self = Self {
            size: self.size,
            ..Self::default()
        };
    }

    pub async fn present(
        &mut self,
        view: &View,
        command: Command,
        backend: Option<&mut Atspi>,
    ) -> Result<Page, Failure> {
        let choices = view.choices();
        let find = |number| {
            choices
                .iter()
                .find(|c| c.number == number)
                .ok_or(Failure::Changed)
        };
        let matches = |buttons: bool| {
            choices
                .iter()
                .filter(move |c| !buttons || c.target.role == "button")
        };
        let mut selected = None;
        match command {
            Command::Show | Command::Buttons => {
                self.buttons = matches!(command, Command::Buttons);
                self.offset = 0;
            }
            Command::Hide => {
                self.stop();
                return Ok(Page::default());
            }
            Command::Previous => self.offset = self.offset.saturating_sub(GROUP),
            Command::Next => {
                if matches(self.buttons).nth(self.offset + GROUP).is_none() {
                    return Err(Failure::LastGroup);
                }
                self.offset += GROUP;
            }
            Command::Describe(number) | Command::Highlight(number) => {
                find(number)?;
                selected = Some(number);
            }
            Command::Pin(number) => {
                find(number)?;
                self.pin = Some(number);
            }
            Command::Undo => {
                self.pin.take().ok_or(Failure::NoPin)?;
            }
            Command::Size(size) => {
                self.size = Some(size.clamp(16, 40));
                selected = self.selected;
            }
        }
        self.selected = selected;
        self.lease = None;
        let pin = self.pin.map(find).transpose()?;
        let mut visible: Vec<_> = match selected {
            Some(number) => vec![find(number)?],
            None => matches(self.buttons)
                .skip(self.offset)
                .take(GROUP)
                .collect(),
        };
        let mut page = Page {
            items: visible.iter().copied().map(Item::from).collect(),
            more: matches(self.buttons).nth(self.offset + GROUP).is_some(),
            selected,
            pin: pin.map(Item::from),
            size: self.size.unwrap_or(22),
            drawn: Vec::new(),
        };
        if let Some(choice) = pin
            && !visible.contains(&choice)
        {
            visible.push(choice);
        }
        if let Some(backend) = backend {
            self.lease = shell::draw(backend, &visible, &mut page).await?;
        }
        Ok(page)
    }
}
