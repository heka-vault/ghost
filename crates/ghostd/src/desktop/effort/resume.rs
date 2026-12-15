use super::Id;

pub const MAX_BOOKMARKS: usize = 16;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Place {
    Thread(Id),
    Document(Id),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Location {
    pub app: Id,
    pub place: Place,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Bookmark {
    pub location: Location,
    /// Verified revision, including any cursor/hunk identity needed to resume.
    pub revision: Id,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Live {
    Verified(Id),
    Missing,
    Ambiguous,
    Unknown,
}

#[derive(Debug, Eq, PartialEq)]
pub enum Resume {
    Navigate(Bookmark),
    Choose(Location),
    None,
}

/// Newest interruption is last. The caller owns the stack and removes its
/// top only after observing the intended navigation. No action is recorded.
pub fn decide(
    stack: &[Bookmark],
    pending_question: bool,
    observed: impl FnOnce(Location) -> Live,
) -> Resume {
    if stack.len() > MAX_BOOKMARKS {
        return Resume::None;
    }
    let Some(&bookmark) = stack.last() else {
        return Resume::None;
    };
    match observed(bookmark.location) {
        Live::Verified(revision) if revision == bookmark.revision && !pending_question => {
            Resume::Navigate(bookmark)
        }
        Live::Verified(_) | Live::Ambiguous | Live::Unknown => Resume::Choose(bookmark.location),
        Live::Missing => Resume::None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stack_only_resumes_a_verified_revision() {
        let older = Bookmark {
            location: Location {
                app: 1,
                place: Place::Document(2),
            },
            revision: 3,
        };
        let latest = Bookmark {
            location: Location {
                app: 1,
                place: Place::Thread(2),
            },
            revision: 4,
        };
        let stack = [older, latest];
        for (live, pending, expected) in [
            (Live::Verified(4), false, Resume::Navigate(latest)),
            (Live::Verified(4), true, Resume::Choose(latest.location)),
            (Live::Verified(3), false, Resume::Choose(latest.location)),
            (Live::Unknown, false, Resume::Choose(latest.location)),
            (Live::Ambiguous, false, Resume::Choose(latest.location)),
            (Live::Missing, false, Resume::None),
        ] {
            assert_eq!(
                decide(&stack, pending, |location| {
                    assert_eq!(location, latest.location);
                    live
                }),
                expected,
                "{live:?} {pending}"
            );
        }
    }
}
