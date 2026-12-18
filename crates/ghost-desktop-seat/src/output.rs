//! Wire types for compositor-drawn desktop answers.

use serde::{Deserialize, Serialize};

use crate::world::DrawnKind;

pub const MAX_TEXT: usize = 3000;
pub const MAX_ITEMS: usize = 32;

#[derive(Serialize, Deserialize)]
pub enum Drawing {
    Begin,
    Dismiss,
    Resolve,
    Show {
        kind: DrawnKind,
        text: String,
        geometry: Vec<[[u16; 2]; 2]>,
        lifetime_ms: u32,
    },
}

// The worker protocol's Debug path can report the operation, never its words.
impl std::fmt::Debug for Drawing {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Begin => "Begin",
            Self::Dismiss => "Dismiss",
            Self::Resolve => "Resolve",
            Self::Show { .. } => "Show",
        })
    }
}
