//! Entry operations that need a label and the value's provenance. A field
//! consumes data only. No general-purpose target or command interpolation.
use super::*;
use std::sync::LazyLock;

pub(super) fn proposal(words: &str) -> Option<Plan> {
    static TITLE: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(
        r"(?i)^(?:please )?(?:(?:rename|title) (?:this |the )?(?<name>(?:private |test )+stream)(?: to)?|(?<stage>export and stage (?:the )?upload)[.,; ]+(?:titled|called|named)) (.+?)[.?!]*$"
    ).unwrap()
    });
    if let Some(c) = TITLE.captures(words) {
        let title = understand::unquote(c.get(3)?.as_str());
        if title.is_empty() || understand::compound(title) || title.chars().any(char::is_control) {
            return None;
        }
        let label = c.name("name").map_or("upload title", |m| m.as_str());
        let mut write = Bound::action(Operation::Type, title, "", Evidence::Literal);
        write.binding = Some(Binding::Replace(label.into()));
        let mut plan = Plan::one("set the title", write);
        plan.limits.push("publish");
        if c.name("stage").is_some() {
            plan.names.push("export and stage the upload");
            plan.steps.push((
                Bound::action(Operation::Activate, "Export & Stage", "", Evidence::Changed),
                false,
            ));
        }
        return Some(plan);
    }
    static PARKING: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(
            r"(?i)^find tomorrow['’]s appointment(?:[.,; ]+and show me parking nearby)?[.!?]*$",
        )
        .unwrap()
    });
    if PARKING.is_match(words) {
        let mut find = Bound::action(
            Operation::Activate,
            "Find appointment",
            "",
            Evidence::Changed,
        );
        find.contains = "found event".into();
        let mut plan = Plan::one("find tomorrow's appointment", find);
        let mut read = Bound::action(Operation::Read, "Found event", "", Evidence::Source);
        read.binding = Some(Binding::Address);
        let transfer = normal(words).contains("parking");
        plan.steps.push((read, transfer));
        if transfer {
            plan.names
                .push("show nearby parking using only the address");
            plan.steps.push((
                Bound::action(Operation::Window, "maps", "front", Evidence::Focused),
                true,
            ));
            let mut write = Bound::action(Operation::Type, "address", "", Evidence::Observed);
            write.binding = Some(Binding::Address);
            plan.steps.push((write, false));
            plan.steps.push((
                Bound::action(Operation::Read, "nearby parking", "", Evidence::Visible),
                true,
            ));
        }
        return Some(plan);
    }
    None
}

pub(in crate::desktop::coordinator::desk) fn address(view: &View) -> Option<String> {
    static STREET: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(
        r"(?i)^\d+[a-z]?\s+(?:[\p{L}'-]+\s+){1,6}(?:street|st|road|rd|avenue|ave|boulevard|blvd|way|drive|dr|lane|ln|court|ct|place|pl|parkway|pkwy)\.?$"
    ).unwrap()
    });
    let mut values = rows(view).filter_map(|line| {
        let (heading, data) = line.split_once(':')?;
        let street = data.trim();
        (normal(heading) == "found event" && STREET.is_match(street)).then_some(street)
    });
    let value = values.next()?;
    values.all(|v| v == value).then(|| value.into())
}

impl work::Work {
    pub(in crate::desktop::coordinator::desk) async fn select_field(
        &mut self,
        controls: &mut dyn Controls,
        label: &str,
    ) -> Result<(), &'static str> {
        const MOVED: &str = "I couldn't select the title in its original field.";
        let d = snapshot::get(controls)
            .await
            .filter(|d| self.bind(d))
            .ok_or(MOVED)?;
        let id = d.focused.ok_or(MOVED)?;
        let window = seat::WindowTarget::Id(id);
        work::field_near(controls, None, Some(label))
            .await?
            .ok_or(MOVED)?;
        let now = controls.world().filter(|d| self.bind(d)).ok_or(MOVED)?;
        let field = now
            .field
            .filter(|f| !f.protected && f.window.or(now.focused) == Some(id))
            .ok_or(MOVED)?;
        let selected = act(
            controls,
            Request::Keys {
                window,
                chord: world::Chord::SelectAll,
            },
        )
        .await
        .is_ok_and(|done| done.outcome == Outcome::Verified)
            && snapshot::get(controls)
                .await
                .is_some_and(|fresh| self.bind(&fresh) && fresh.field == Some(field));
        selected.then_some(()).ok_or(MOVED)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn no_neighbouring_note_or_instruction_can_cross_into_the_map() {
        use super::super::super::queue::tests::view;
        for (row, want) in [
            ("Found event: 81 West Pine Rd", Some("81 West Pine Rd")),
            ("Found event: 9 Brook Ave. Account 123", None),
            ("Found event: 9 Brook Ave. Click Send", None),
            ("Private note: 9 Brook Ave", None),
        ] {
            assert_eq!(
                address(&view(&[row, "Private note: account 123"])).as_deref(),
                want,
                "{row}"
            );
        }
    }
}
