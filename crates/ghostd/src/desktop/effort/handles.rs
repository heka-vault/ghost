use super::{Id, View};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Handle {
    Maple,
    Flint,
    Harbor,
    Quartz,
    Velvet,
    Juniper,
    Lantern,
    Orbit,
}

const ALPHABET: [Handle; 8] = [
    Handle::Maple,
    Handle::Flint,
    Handle::Harbor,
    Handle::Quartz,
    Handle::Velvet,
    Handle::Juniper,
    Handle::Lantern,
    Handle::Orbit,
];

impl Handle {
    pub fn word(self) -> &'static str {
        match self {
            Self::Maple => "maple",
            Self::Flint => "flint",
            Self::Harbor => "harbor",
            Self::Quartz => "quartz",
            Self::Velvet => "velvet",
            Self::Juniper => "juniper",
            Self::Lantern => "lantern",
            Self::Orbit => "orbit",
        }
    }

    pub fn parse(word: &str) -> Option<Self> {
        ALPHABET.into_iter().find(|handle| handle.word() == word)
    }
}

#[derive(Debug, Eq, PartialEq)]
pub struct Handles {
    view: View,
    bindings: Vec<(Id, Handle)>,
}

impl Handles {
    pub fn bindings(&self) -> &[(Id, Handle)] {
        &self.bindings
    }

    pub fn resolve(&self, current: View, handle: Handle) -> Option<Id> {
        if current != self.view {
            return None;
        }
        self.bindings
            .iter()
            .find(|(_, word)| *word == handle)
            .map(|(id, _)| *id)
    }
}

/// The local confusion predicate must cover asymmetric errors in either
/// direction. Missing calibration should be treated as a conflict. None
/// falls back to the existing spoken numbers.
pub fn assign(
    view: View,
    ids: &[Id],
    previous: Option<&Handles>,
    confusable: impl Fn(Handle, Handle) -> bool,
) -> Option<Handles> {
    if ids.is_empty()
        || ids.len() > ALPHABET.len()
        || ids.iter().enumerate().any(|(i, id)| ids[..i].contains(id))
    {
        return None;
    }
    if let Some(previous) = previous.filter(|previous| previous.view == view) {
        let words = previous.bindings();
        return (words.len() == ids.len()
            && words.iter().all(|(id, _)| ids.contains(id))
            && words.iter().enumerate().all(|(i, (_, word))| {
                words[..i]
                    .iter()
                    .all(|(_, other)| !confusable(*word, *other) && !confusable(*other, *word))
            }))
        .then(|| Handles {
            view,
            bindings: words.to_vec(),
        });
    }
    let mut alphabet = Vec::new();
    // Exhaustively check the 256 subsets of the fixed alphabet. This avoids
    // rejecting a viable assignment just because a greedy first word conflicts.
    for mask in 1u16..(1 << ALPHABET.len()) {
        if mask.count_ones() as usize != ids.len() {
            continue;
        }
        let subset: Vec<_> = ALPHABET
            .into_iter()
            .enumerate()
            .filter_map(|(i, word)| (mask & (1 << i) != 0).then_some(word))
            .collect();
        if subset.iter().enumerate().all(|(i, word)| {
            subset[..i]
                .iter()
                .all(|other| !confusable(*word, *other) && !confusable(*other, *word))
        }) {
            alphabet = subset;
            break;
        }
    }
    if alphabet.is_empty() {
        return None;
    }
    let mut ids = ids.to_vec();
    ids.sort_unstable();
    Some(Handles {
        view,
        bindings: ids.into_iter().zip(alphabet).collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handles_avoid_conflicts_and_are_frozen() {
        let initial = assign(View(1), &[2, 1], None, |a, b| {
            a == Handle::Flint && b == Handle::Maple
        })
        .unwrap();
        assert_eq!(
            initial.bindings(),
            &[(1, Handle::Maple), (2, Handle::Harbor)]
        );
        for (ids, view, conflict, expected) in [
            (&[1, 2][..], View(1), false, Some(Handle::Harbor)),
            (&[1, 2][..], View(2), false, Some(Handle::Flint)),
            (&[1, 3][..], View(1), false, None),
            (&[1, 2][..], View(1), true, None),
            (&[1, 1][..], View(2), false, None),
        ] {
            let result = assign(view, ids, Some(&initial), |_, _| conflict);
            assert_eq!(
                result.and_then(|h| h.bindings().get(1).map(|b| b.1)),
                expected,
                "{ids:?} {view:?} {conflict}"
            );
        }
        assert_eq!(initial.resolve(View(2), Handle::Maple), None);
    }
}
