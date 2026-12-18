use super::{Action, Code, Failure, keymap};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TextMode {
    /// For a verified editor which takes ordinary characters from its keymap.
    Direct,
    /// For a verified GTK editor with GtkIMContextSimple Unicode entry.
    GtkUnicode,
}

pub(super) fn tap(code: u32) -> [Action; 2] {
    [
        Action::Edge(Code::Key(code), true),
        Action::Edge(Code::Key(code), false),
    ]
}

fn scalar(
    sym: char,
    mode: TextMode,
    lookup: &impl Fn(u32, bool) -> Option<u32>,
) -> Option<Vec<Action>> {
    let value = u32::from(sym);
    let keysym = if value <= 0xff {
        value
    } else {
        0x0100_0000 | value
    };
    if let Some(code) = lookup(keysym, false) {
        return Some(tap(code).into());
    }
    if let Some(code) = lookup(keysym, true) {
        let shift = Code::Key(lookup(keymap::SHIFT, false)?);
        let mut actions = vec![Action::Edge(shift, true)];
        actions.extend(tap(code));
        actions.push(Action::Edge(shift, false));
        return Some(actions);
    }
    if mode != TextMode::GtkUnicode {
        return None;
    }
    let ctrl = Code::Key(lookup(keymap::CTRL, false)?);
    let shift = Code::Key(lookup(keymap::SHIFT, false)?);
    let mut actions = vec![Action::Edge(ctrl, true), Action::Edge(shift, true)];
    actions.extend(tap(lookup(u32::from('U'), true)?));
    actions.extend([Action::Edge(shift, false), Action::Edge(ctrl, false)]);
    for digit in format!("{value:x}").chars().chain([' ']) {
        actions.extend(tap(lookup(u32::from(digit), false)?));
    }
    Some(actions)
}

pub(super) fn plan(
    value: &str,
    mode: TextMode,
    lookup: impl Fn(u32, bool) -> Option<u32>,
) -> Result<Vec<Vec<Action>>, Failure> {
    if value.is_empty() || value.len() > 1024 || value.chars().count() > 128 {
        return Err(Failure::Unavailable);
    }
    value
        .chars()
        .map(|ch| {
            let value = u32::from(ch);
            if ch.is_control()
                || matches!(ch, '\u{2028}' | '\u{2029}')
                || (0xfdd0..=0xfdef).contains(&value)
                || value & 0xffff >= 0xfffe
            {
                return Err(Failure::Unavailable);
            }
            scalar(ch, mode, &lookup).ok_or(Failure::Unavailable)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ascii(sym: u32, shifted: bool) -> Option<u32> {
        if shifted {
            return (sym == u32::from('U')).then_some(u32::from('u'));
        }
        ((32..127).contains(&sym) || [keymap::CTRL, keymap::SHIFT].contains(&sym)).then_some(sym)
    }

    #[test]
    fn gtk_unicode_is_framed_as_a_complete_scalar_without_navigation_keys() {
        for (value, digits) in [
            ("é", "e9"),
            ("🙂", "1f642"),
            ("中", "4e2d"),
            ("\u{200d}", "200d"),
        ] {
            let actions = plan(value, TextMode::GtkUnicode, ascii).unwrap();
            let presses = actions[0]
                .iter()
                .filter_map(|action| match action {
                    Action::Edge(Code::Key(code), true) => Some(*code),
                    _ => None,
                })
                .collect::<Vec<_>>();
            let expected = [keymap::CTRL, keymap::SHIFT, u32::from('u')]
                .into_iter()
                .chain(digits.chars().chain([' ']).map(u32::from))
                .collect::<Vec<_>>();
            assert_eq!(presses, expected, "{value}");
        }
    }

    #[test]
    fn preflight_rejects_controls_noncharacters_and_missing_keys() {
        for value in [
            "a\nb",
            "\t",
            "\r",
            "\x1b",
            "\0",
            "\u{0085}",
            "\u{2028}",
            "\u{2029}",
            "\u{fdd0}",
            "\u{10ffff}",
        ] {
            assert!(
                plan(value, TextMode::GtkUnicode, ascii).is_err(),
                "{value:?}"
            );
        }
        assert!(plan("ascii中", TextMode::Direct, ascii).is_err());
        assert!(
            plan("🙂", TextMode::GtkUnicode, |sym, shifted| ascii(
                sym, shifted
            )
            .filter(|&v| v != 0x20))
            .is_err()
        );
        assert!(plan(&"a".repeat(129), TextMode::Direct, ascii).is_err());
    }

    #[test]
    fn direct_prefers_keymap_even_for_non_ascii() {
        for (value, keysym) in [("a", 0x61), ("é", 0xe9), ("中", 0x0100_4e2d)] {
            assert_eq!(
                plan(value, TextMode::Direct, |sym, shifted| (sym == keysym
                    && !shifted)
                    .then_some(30))
                .unwrap(),
                vec![tap(30).to_vec()],
                "{value}"
            );
        }
    }
}
