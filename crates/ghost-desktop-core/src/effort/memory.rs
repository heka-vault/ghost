//! Adapter contract for the desktop memory store. Pure decisions consume
//! snapshots; the coordinator calls this adapter outside command dispatch.

use super::{Cues, Id, resume::Bookmark};

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Adoption {
    pub cues: Cues,
    /// IDs of explicitly adopted application aliases in the memory store.
    /// Alias phrase matching and target reacquisition belong to their owner.
    pub aliases: Vec<Id>,
}

pub trait EffortMemory {
    type Error;

    fn load_adoption(&self, app: Id) -> Result<Option<Adoption>, Self::Error>;
    fn save_adoption(&mut self, app: Id, adoption: &Adoption) -> Result<(), Self::Error>;
    fn load_resume_stack(&self) -> Result<Vec<Bookmark>, Self::Error>;
    fn save_resume_stack(&mut self, stack: &[Bookmark]) -> Result<(), Self::Error>;
}

#[cfg(test)]
mod tests {
    use std::{collections::HashMap, convert::Infallible};

    use super::super::resume::{Location, Place};
    use super::*;

    #[derive(Default)]
    struct Memory {
        apps: HashMap<Id, Adoption>,
        stack: Vec<Bookmark>,
    }

    impl EffortMemory for Memory {
        type Error = Infallible;

        fn load_adoption(&self, app: Id) -> Result<Option<Adoption>, Self::Error> {
            Ok(self.apps.get(&app).cloned())
        }

        fn save_adoption(&mut self, app: Id, adoption: &Adoption) -> Result<(), Self::Error> {
            self.apps.insert(app, adoption.clone());
            Ok(())
        }

        fn load_resume_stack(&self) -> Result<Vec<Bookmark>, Self::Error> {
            Ok(self.stack.clone())
        }

        fn save_resume_stack(&mut self, stack: &[Bookmark]) -> Result<(), Self::Error> {
            self.stack = stack.to_vec();
            Ok(())
        }
    }

    #[test]
    fn adoption_is_per_app_and_bookmarks_have_no_commands() {
        let mut memory = Memory::default();
        let adoption = Adoption {
            cues: Cues {
                read: true,
                ..Cues::default()
            },
            aliases: vec![9],
        };
        memory.save_adoption(1, &adoption).unwrap();
        for (app, expected) in [(1, Some(adoption)), (2, None)] {
            assert!(memory.load_adoption(app).unwrap() == expected, "app {app}");
        }
        let bookmark = Bookmark {
            location: Location {
                app: 1,
                place: Place::Document(2),
            },
            revision: 3,
        };
        memory.save_resume_stack(&[bookmark]).unwrap();
        assert_eq!(memory.load_resume_stack().unwrap(), [bookmark]);
    }
}
