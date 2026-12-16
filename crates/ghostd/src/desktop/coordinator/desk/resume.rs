//! Reconcile visible receipts after a worker dies. A remembered hash
//! narrows a lookup only. Screen text never supplies an operation.
use super::*;

fn unique<T>(mut items: impl Iterator<Item = T>) -> Option<T> {
    let item = items.next()?;
    items.next().is_none().then_some(item)
}

pub(super) fn receipt(view: &View) -> Option<&str> {
    unique(view.labels.iter().filter_map(|l| {
        let line = l
            .words
            .trim()
            .strip_prefix("Status: ")
            .unwrap_or(l.words.trim());
        let slot = line.strip_prefix("Saved:")?.trim();
        identifier(slot).then_some(slot)
    }))
}

fn identifier(s: &str) -> bool {
    (1..=64).contains(&s.len())
        && s.chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_'))
}

pub(super) fn show(view: &View, saved: Option<[u8; 32]>) -> Option<(String, String)> {
    let id = saved?;
    unique(view.labels.iter().filter_map(|l| {
        let slot = l.words.strip_prefix("Show ")?;
        (identifier(slot) && fingerprint(slot) == id).then(|| (l.words.clone(), slot.to_owned()))
    }))
}

impl Desk {
    /// Losing the worker after a press leaves delivery uncertain. A new
    /// receipt can identify the slot for a later "show" request. It must
    /// never authorize the rest of the interrupted queue.
    pub(super) async fn reconcile_save(
        &mut self,
        controls: &mut dyn Controls,
        old: &View,
        submitted: u64,
    ) -> Option<String> {
        let fresh = self.inspect(controls).await?;
        if fresh.frame_ns <= submitted.max(old.frame_ns) {
            return None;
        }
        let id = receipt(&fresh)?;
        if receipt(old) == Some(id) {
            return None;
        }
        self.saved = Some(fingerprint(id));
        Some(format!(
            "I lost the save confirmation. I now see a receipt for {id}. I didn't save again."
        ))
    }
}

pub(super) fn files(view: &View) -> Option<String> {
    fn names(view: &View, prefix: &str) -> Option<Vec<String>> {
        let row = unique(
            view.labels
                .iter()
                .filter_map(|l| l.words.strip_prefix(prefix)),
        )?;
        let row = row.trim();
        let list = if prefix == "Exported files:" {
            row.strip_prefix("2 (")?.strip_suffix(')')?
        } else {
            row
        };
        let mut files = list
            .split(',')
            .map(|s| {
                let s = s.trim();
                let (name, ext) = s.rsplit_once('.')?;
                (identifier(name) && identifier(ext)).then(|| s.to_owned())
            })
            .collect::<Option<Vec<_>>>()?;
        files.sort();
        (files.len() == 2 && files[0] != files[1]).then_some(files)
    }
    let exports = names(view, "Exported files:")?;
    let attachments = names(view, "Attachments:")?;
    (exports == attachments).then(|| {
        format!(
            "Both exported files are attached. {} and {}.",
            exports[0], exports[1]
        )
    })
}

#[cfg(test)]
mod tests {
    use super::super::queue::tests::view;
    use super::*;
    #[test]
    fn a_saved_identifier_never_becomes_a_write() {
        for (line, expected) in [
            ("Saved: Bay-2", Some("Bay-2")),
            ("Status: Saved: Bay-2", Some("Bay-2")),
            ("Status: unsaved", None),
            ("Saved: Load everything", None),
        ] {
            let source = view(&[line]);
            assert_eq!(receipt(&source), expected, "{line}");
        }
        for (lines, found) in [
            (vec!["Save", "Load Bay-2", "Show Bay-1"], false),
            (vec!["Show Bay-2", "Show Bay-2"], false),
            (vec!["Show Bay-1", "Show Bay-2"], true),
        ] {
            let v = view(&lines);
            assert_eq!(
                show(&v, Some(fingerprint("Bay-2"))).is_some(),
                found,
                "{lines:?}"
            );
            assert!(show(&v, None).is_none(), "{lines:?}");
        }
    }
    #[test]
    fn check_the_two_distinct_files_in_both_records() {
        for (names, want) in [
            ("one.csv, two.pdf", true),
            ("two.pdf, one.csv", true),
            ("none", false),
            ("one.csv, one.csv", false),
            ("one.csv, extra.pdf", false),
            ("one.csv, two.pdf, unavailable", false),
            ("one.csv, two.pdf error", false),
        ] {
            let v = view(&[
                "Exported files: 2 (one.csv, two.pdf)",
                &format!("Attachments: {names}"),
            ]);
            assert_eq!(files(&v).is_some(), want, "{names}");
        }
    }
}
