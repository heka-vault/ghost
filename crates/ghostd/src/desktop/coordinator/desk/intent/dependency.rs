//! Preserve the ordering the person depends on, even when the engine
//! returned only the second command, or returned it twice.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::desktop::coordinator::desk) enum Prerequisite {
    Save,
    Copy,
    Export,
    Check,
}

impl Prerequisite {
    fn from(word: &str) -> Option<Self> {
        match word {
            "save" | "saving" => Some(Self::Save),
            "copy" | "copying" | "duplicate" => Some(Self::Copy),
            "export" | "exporting" | "backup" => Some(Self::Export),
            "check" | "checking" | "review" | "verify" | "read" => Some(Self::Check),
            _ => None,
        }
    }

    pub(in crate::desktop::coordinator::desk) fn name(self) -> &'static str {
        match self {
            Self::Save => "save",
            Self::Copy => "copy",
            Self::Export => "export",
            Self::Check => "check",
        }
    }

    pub(in crate::desktop::coordinator::desk) fn fulfilled_by(self, step: &Bound) -> bool {
        if self == Self::Check && matches!(step.op, Operation::Read | Operation::Answer) {
            return !step.target.is_empty() || step.expect != Evidence::Visible;
        }
        step.op == Operation::Activate
            && normal(&step.target)
                .split_whitespace()
                .next()
                .and_then(Self::from)
                == Some(self)
            && consequence_of(step).is_none()
    }
}

fn consequence_of(step: &Bound) -> Option<&'static str> {
    match step.op {
        Operation::Window if step.destination == "close" => Some("close"),
        Operation::Send => Some("send"),
        Operation::Activate | Operation::Edit => {
            let label = normal(&step.target);
            if label
                .split_whitespace()
                .any(|w| matches!(w, "quit" | "close" | "exit"))
            {
                Some("close")
            } else {
                consequence(&label)
            }
        }
        _ => None,
    }
}

pub(in crate::desktop::coordinator::desk) fn required(words: &str) -> Vec<Prerequisite> {
    if !addressed(words) || understand::literal(words) {
        return Vec::new();
    }
    let plain = normal(words);
    let mut required = Vec::new();
    let mut later = false;
    let mut after = false;
    for word in plain.split_whitespace() {
        if matches!(
            word,
            "close"
                | "quit"
                | "exit"
                | "send"
                | "delete"
                | "overwrite"
                | "submit"
                | "publish"
                | "post"
                | "discard"
                | "pay"
                | "remove"
                | "erase"
                | "trash"
                | "wipe"
                | "replace"
        ) {
            later = true;
        } else if word == "after" {
            after = true;
        } else if let Some(need) = Prerequisite::from(word)
            && (!later || after)
            && !required.contains(&need)
        {
            required.push(need);
        }
    }
    if later { required } else { Vec::new() }
}

pub(in crate::desktop::coordinator::desk) fn preserves(words: &str, plan: &Plan) -> bool {
    let mut needed = required(words).into_iter().peekable();
    let mut closed = false;
    for (step, _) in &plan.steps {
        if let Some(effect) = consequence_of(step) {
            if needed.peek().is_some() || effect == "close" && closed {
                return false;
            }
            closed |= effect == "close";
        }
        if needed.peek().is_some_and(|p| p.fulfilled_by(step)) {
            needed.next();
        }
    }
    needed.peek().is_none()
}
