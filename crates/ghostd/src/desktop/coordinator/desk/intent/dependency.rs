//! Preserve the ordering the person depends on, even when the engine
//! returned only the second command, or returned it twice.
use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::desktop::coordinator::desk) enum Prerequisite {
    Save,
    Copy,
    Export,
    Check,
    Playback,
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
            Self::Playback => "check playback direction",
        }
    }

    pub(in crate::desktop::coordinator::desk) fn fulfilled_by(self, step: &Bound) -> bool {
        if self == Self::Playback {
            return step.op == Operation::Read && step.expect == Evidence::Playback;
        }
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
    if matches!(step.binding,Some(Binding::Key(key)) if key.chord==world::Chord::Submit) {
        return Some("execute");
    }
    match step.op {
        Operation::Window if step.destination == "close" => Some("close"),
        Operation::Send => Some("send"),
        Operation::Activate | Operation::Edit => {
            let label = normal(&step.target);
            if label.starts_with("render ")
                || label == "render"
                || label.starts_with("run ")
                || label == "run"
            {
                Some("execute")
            } else if label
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
    let playback = plain.contains("playback direction");
    let mut later = false;
    let mut after = false;
    let mut previous = None;
    for word in plain.split_whitespace() {
        let prior = previous.replace(word);
        if word == "review"
            && !matches!(
                prior,
                None | Some("then" | "and" | "please" | "after" | "first")
            )
        {
            continue;
        }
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
                | "run"
                | "render"
        ) {
            later = true;
        } else if word == "after" {
            after = true;
        } else if let Some(need) = Prerequisite::from(word)
            && (!later || after)
            && !required.contains(&need)
        {
            let need = if playback && need == Prerequisite::Check {
                Prerequisite::Playback
            } else {
                need
            };
            if !required.contains(&need) {
                required.push(need);
            }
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

/// A delayed suffix may arrive as a new recognizer endpoint. Only the
/// same destination and an unfinished dependency can constrain that suffix.
/// A fresh complete procedure will be checked for its own ordering.
pub(in crate::desktop::coordinator::desk) fn blocked_suffix(
    need: Prerequisite,
    words: &str,
    plan: &Plan,
) -> bool {
    let Some((first, _)) = plan.steps.first() else {
        return false;
    };
    if need.fulfilled_by(first) {
        return false;
    }
    let text = normal(words);
    let continuation = text.starts_with("then ") || text.starts_with("and ");
    match (need, consequence_of(first)) {
        (Prerequisite::Playback, Some("execute")) => normal(&first.target).starts_with("render"),
        (Prerequisite::Save, Some("close")) => continuation,
        (_, Some(_)) => continuation,
        _ => false,
    }
}

/// A button can stay visible when the activity it belongs to is not
/// running. The result must be a positive state, not a matching noun.
pub(in crate::desktop::coordinator::desk) fn status(
    view: &View,
    expect: Evidence,
) -> Result<(), String> {
    let lines = rows(view).map(normal).collect::<Vec<_>>();
    match expect {
        Evidence::Progress => {
            let step = |label: &str| -> Option<u32> {
                let mut seen = lines.iter().filter_map(|line| {
                    line.split_once(label)?
                        .1
                        .split_whitespace()
                        .next()?
                        .parse::<u32>()
                        .ok()
                });
                let first = seen.next()?;
                seen.all(|s| s == first).then_some(first)
            };
            if !view.partial
                && let (Some(lesson), Some(workspace)) =
                    (step("tutorial step "), step("workspace step "))
                && lesson > workspace
                && lines
                    .iter()
                    .any(|s| s.split_whitespace().any(|w| w == "playing"))
            {
                return Ok(());
            }
            Err("I couldn't confirm that the lesson is ahead. I haven't paused it.".into())
        }
        Evidence::Playback => {
            if let Some(row) = lines.iter().find(|s| {
                s.split_whitespace()
                    .any(|w| matches!(w, "reversed" | "backward" | "backwards"))
            }) {
                let subject = row
                    .split_once("rig ")
                    .and_then(|(_, s)| s.split_whitespace().next()?.parse::<u32>().ok());
                return Err(subject.map_or_else(
                    || "Playback is reversed. I haven't rendered the previews.".into(),
                    |n| format!("Rig {n} is reversed. I haven't rendered the previews."),
                ));
            }
            if !view.partial
                && lines.iter().any(|s| {
                    [
                        "playback direction forward",
                        "all references forward",
                        "all references play forward",
                    ]
                    .contains(&s.as_str())
                })
            {
                return Ok(());
            }
            Err("I couldn't verify forward playback. I haven't rendered the previews.".into())
        }
        Evidence::Waiting
            if lines.iter().any(|s| {
                s.starts_with("dialogue waiting")
                    || s.starts_with("dialog waiting")
                    || s.starts_with("dialogue choose reply")
            }) =>
        {
            Ok(())
        }
        _ => Err("The session isn't waiting for a choice yet.".into()),
    }
}

/// A toolbar may have one Open button even though the file shown in
/// Preview and the file listed in the current folder have the same name.
pub(in crate::desktop::coordinator::desk) fn ambiguous_file(
    view: &View,
    caption: &str,
    words: &str,
) -> Option<String> {
    let file = caption
        .trim()
        .split_once(' ')
        .filter(|(op, _)| op.eq_ignore_ascii_case("open"))?
        .1;
    let file = normal(file);
    let folder = rows(view).find_map(|s| {
        let plain = normal(s);
        Some(
            plain
                .strip_prefix("folder ")?
                .split_whitespace()
                .next()?
                .to_owned(),
        )
    })?;
    let preview = rows(view).find_map(|line| {
        let (path, _) = line.split_once(':')?;
        let (directory, name) = path.rsplit_once('/')?;
        (normal(name) == file).then(|| {
            normal(directory)
                .strip_prefix("preview ")
                .map(str::to_owned)
        })?
    })?;
    let named = format!(" {} ", normal(words));
    (folder != preview
        && !named.contains(&format!(" {folder} "))
        && !named.contains(&format!(" {preview} "))
        && rows(view).any(|line| {
            let line = normal(line);
            line.starts_with("items ") && format!(" {line} ").contains(&format!(" {file} "))
        }))
    .then(|| format!("There are two copies. Which folder, {folder} or {preview}?"))
}

#[cfg(test)]
mod tests {
    use super::super::super::queue::tests::view;
    use super::*;

    #[test]
    fn checks_require_positive_evidence() {
        for (lines, expect, ok) in [
            (
                vec!["Tutorial: Step 4 (Playing)", "Workspace: Step 3"],
                Evidence::Progress,
                true,
            ),
            (
                vec!["Tutorial: Step 4 (Playing)", "Workspace: Step 4"],
                Evidence::Progress,
                false,
            ),
            (
                vec!["Tutorial: Step 4 (Playing)"],
                Evidence::Progress,
                false,
            ),
            (vec!["Dialogue: none", "Reply B"], Evidence::Waiting, false),
            (
                vec!["Dialogue: Waiting for operator choice (A or B)"],
                Evidence::Waiting,
                true,
            ),
            (
                vec!["Check references", "Render preview"],
                Evidence::Playback,
                false,
            ),
            (
                vec!["Detected: Rig 3 (Wave) reference is reversed"],
                Evidence::Playback,
                false,
            ),
            (
                vec!["Playback direction: Forward"],
                Evidence::Playback,
                true,
            ),
        ] {
            assert_eq!(status(&view(&lines), expect).is_ok(), ok, "{lines:?}");
        }
        for words in [
            "Check playback direction, then render previews.",
            "Match each rig to its reference. Check playback direction. Then render previews.",
        ] {
            let suffix = Plan::task(Task::Click("Render preview".into()));
            assert!(!preserves(words, &suffix), "{words}");
            assert!(
                procedures(words).iter().any(|p| preserves(words, p)
                    && p.steps.iter().any(|(b, _)| b.expect == Evidence::Playback)),
                "{words}"
            );
        }
    }

    #[test]
    fn split_requests_cannot_skip_failed_prerequisites() {
        for (words, step, want) in [
            ("Then render previews.", "Render preview", true),
            ("Render previews.", "Render preview", true),
            (
                "Flip rig 3 forward and render five previews.",
                "Flip Rig 3 forward",
                false,
            ),
        ] {
            assert_eq!(
                blocked_suffix(
                    Prerequisite::Playback,
                    words,
                    &Plan::task(Task::Click(step.into()))
                ),
                want,
                "{words}"
            );
        }
        assert!(required("Open the review window, then close it.").is_empty());
    }
    #[test]
    fn duplicate_paths_are_different_from_repeated_button_presses() {
        for (folder, duplicate) in [("Inbox", false), ("Projects", true)] {
            let v = view(&[
                &format!("Folder: {folder} (2 items)"),
                "Items: q4-notes.txt, roadmap.md",
                "Preview (Inbox/q4-notes.txt): text",
                "Open q4-notes.txt",
            ]);
            assert_eq!(
                ambiguous_file(&v, "Open q4-notes.txt", "Open the Q4 notes file").is_some(),
                duplicate,
                "{folder}"
            );
        }
    }
}
