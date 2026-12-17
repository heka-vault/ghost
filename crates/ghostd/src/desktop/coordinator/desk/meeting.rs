//! A duration correction applies to the original pair of drafts. Read the
//! meeting URL once, then verify both buffers independently. No send step.
use super::super::skills::{Evidence, Operation};
use super::*;
use queue::Bound;
use snapshot::Binding;
use work::{Source, Value};

pub(super) struct Meeting {
    generation: u64,
    reply: u64,
    invite: u64,
    start: u32,
    selected: Option<u32>,
    link: Option<Value>,
    filled: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Part {
    Source,
    Duration,
    Invite,
    Reply,
    VerifyInvite,
    VerifyReply,
}

/// The first OCR page after raising a window can contain just its title.
/// Re-read only a partial page, without repeating the focus or any input.
async fn invite_view(controls: &mut dyn Controls, generation: u64, window: u64) -> Option<View> {
    for attempt in 0..3 {
        let v = observe(controls, Scope::Window(window)).await?;
        if !v.windows.iter().any(|w| w.id == window && w.focused)
            || v.focused_field.is_some_and(|f| f.protected)
            || controls
                .world()
                .is_none_or(|d| d.generation != generation || d.focused != Some(window))
        {
            return None;
        }
        if !v.partial || attempt == 2 {
            return Some(v);
        }
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
    None
}

fn clock(minutes: u32) -> String {
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

fn link(view: &View) -> Option<String> {
    let mut links = rows(view).filter_map(|line| {
        let (label, url) = line.split_once(':')?;
        let url = url.trim();
        let (scheme, path) = url.split_once("://")?;
        (normal(label).ends_with("meeting link")
            && !scheme.is_empty()
            && scheme.chars().all(|c| c.is_ascii_alphabetic())
            && !path.is_empty()
            && url.len() <= 512
            && !url.chars().any(|c| c.is_whitespace() || c.is_control()))
        .then_some(url)
    });
    let first = links.next()?;
    links.all(|other| other == first).then(|| first.into())
}

fn step(op: Operation, label: &str, part: Part) -> Bound {
    let mut b = Bound::action(op, label, "", Evidence::Changed);
    b.binding = Some(Binding::Meeting(part));
    b
}

impl Meeting {
    pub(super) fn new(d: &world::Desktop, words: &str, range: &str) -> Option<Self> {
        let plain = normal(words);
        if !plain.contains("same link") || !plain.contains("reply") || !plain.contains("invite") {
            return None;
        }
        let unique = |names: &[&str]| {
            let mut matches = d.windows.iter().filter(|w| {
                normal(&w.title)
                    .split_whitespace()
                    .any(|word| names.contains(&word))
            });
            let id = matches.next()?.id;
            matches.next().is_none().then_some(id)
        };
        let reply = unique(&["mail", "reply"])?;
        let invite = unique(&["invite", "invitation"])?;
        (reply != invite).then_some(Self {
            generation: d.generation,
            reply,
            invite,
            start: queue::minute(range.split_once(" to ")?.0)?,
            selected: None,
            link: None,
            filled: false,
        })
    }

    pub(super) fn plan(
        &mut self,
        d: &world::Desktop,
        words: &str,
        answering: bool,
    ) -> Option<intent::Plan> {
        use Operation::*;
        use Part::*;
        if d.generation != self.generation
            || d.window(self.invite).is_none()
            || d.window(self.reply).is_none()
        {
            return None;
        }
        let mut plan = intent::Plan::default();
        plan.limits.push("send");
        if !answering {
            if !self.filled
                || !matches!(
                    words.split_whitespace().next(),
                    Some("check" | "confirm" | "verify")
                )
                || !words.contains("both drafts")
                || !(words.contains("same meeting link") || words.contains("same meeting length"))
            {
                return None;
            }
            plan.names.push("compare the two meeting drafts");
            plan.steps.extend([
                (review::focus(self.invite), true),
                (step(Read, "meeting link", VerifyInvite), true),
                (review::focus(self.reply), true),
                (step(Read, "meeting link", VerifyReply), false),
            ]);
            return Some(plan);
        }
        let minutes: u32 = words.strip_suffix(" minutes")?.parse().ok()?;
        if self.selected.is_some() || minutes == 0 || self.start.checked_add(minutes)? >= 1440 {
            return None;
        }
        self.selected = Some(minutes);
        let end = clock(self.start + minutes);
        let mut choose = step(Activate, &format!("{minutes} min ({end})"), Duration);
        choose.contains = format!("end time {end}");
        plan.names
            .push("put the same meeting link in the invite and reply");
        plan.steps.extend([
            (review::focus(self.reply), true),
            (step(Read, "meeting link", Source), true),
            (review::focus(self.invite), true),
            (choose, false),
            (step(Type, "invite link", Invite), true),
            (review::focus(self.reply), true),
            (step(Type, "meeting time and link", Reply), false),
        ]);
        Some(plan)
    }

    pub(super) async fn prepare(
        &mut self,
        controls: &mut dyn Controls,
        part: Part,
        b: &mut Bound,
    ) -> Result<Option<String>, &'static str> {
        const MOVED: &str = "I couldn't verify the original meeting drafts. I stopped there.";
        let window = match part {
            Part::Source | Part::Reply | Part::VerifyReply => self.reply,
            _ => self.invite,
        };
        let same =
            |d: &world::Desktop| d.generation == self.generation && d.focused == Some(window);
        if !controls.world().is_some_and(|d| same(&d)) {
            return Err(MOVED);
        }
        if part == Part::Source {
            let v = observe(controls, Scope::Window(window))
                .await
                .filter(|v| {
                    v.frame_ns != 0
                        && v.windows.iter().any(|w| w.id == window && w.focused)
                        && !v.focused_field.is_some_and(|f| f.protected)
                })
                .ok_or(MOVED)?;
            self.link = Some(Value {
                text: link(&v).ok_or("I couldn't read one meeting link in the reply window.")?,
                source: Source::Screen {
                    window,
                    frame: v.frame_ns,
                },
            });
            return Ok(Some(String::new()));
        }
        if matches!(part, Part::Duration | Part::VerifyInvite) {
            let v = invite_view(controls, self.generation, window)
                .await
                .ok_or(MOVED)?;
            let start = clock(self.start);
            if !rows(&v).any(|line| {
                let row = normal(line);
                row.contains("start") && row.contains(&normal(&start))
            }) {
                return Err("I couldn't confirm the meeting start in the invite.");
            }
            if part == Part::VerifyInvite {
                let end = clock(self.start + self.selected.ok_or(MOVED)?);
                if !rows(&v).any(|line| {
                    let row = normal(line);
                    row.contains("end") && row.contains(&normal(&end))
                }) {
                    return Err("I couldn't verify the invite end time.");
                }
            } else if choices(&v, &b.target).1.len() != 1 {
                return Err("I couldn't identify the selected meeting duration.");
            }
        }
        if part == Part::Duration {
            return Ok(None);
        }
        let url = &self.link.as_ref().ok_or(MOVED)?.text;
        let start = clock(self.start);
        let end = clock(self.start + self.selected.ok_or(MOVED)?);
        let body = if matches!(part, Part::Invite | Part::VerifyInvite) {
            url.clone()
        } else {
            format!("{start}-{end} {url}")
        };
        if matches!(part, Part::VerifyReply | Part::VerifyInvite) {
            // Reading never presses anything in either draft. The original
            // editor may still have the keyboard after a window switch.
            if !work::holds(controls, &body, (self.generation, window)).await
                && !observe(controls, Scope::Window(window))
                    .await
                    .is_some_and(|v| {
                        v.frame_ns != 0
                            && v.windows.iter().any(|w| w.focused && w.id == window)
                            && !v.focused_field.is_some_and(|f| f.protected)
                            && rows(&v).any(|row| row.trim() == body)
                            && controls.world().is_some_and(|d| same(&d))
                    })
            {
                return Err("I couldn't confirm the matching link in both drafts.");
            }
            return Ok(Some(if part == Part::VerifyReply {
                format!("Both drafts have {url}. The meeting is {start}-{end}.")
            } else {
                String::new()
            }));
        }
        let near = if part == Part::Reply {
            "reply"
        } else {
            "invite"
        };
        work::field_near(controls, None, Some(near))
            .await?
            .ok_or(MOVED)?;
        let d = controls.world().filter(|d| same(d)).ok_or(MOVED)?;
        if !d
            .field
            .is_some_and(|f| !f.protected && f.nonempty == Some(false))
        {
            return Err("I couldn't confirm that the meeting field is empty. I left it alone.");
        }
        b.target = body;
        Ok(None)
    }

    pub(super) async fn verify(
        &mut self,
        controls: &mut dyn Controls,
        part: Part,
        text: &str,
    ) -> bool {
        let window = if part == Part::Reply {
            self.reply
        } else {
            self.invite
        };
        let ok = work::holds(controls, text, (self.generation, window)).await;
        self.filled = part == Part::Reply && ok;
        ok
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test(start_paused = true)]
    async fn only_a_partial_read_of_the_same_invite_is_repeated() {
        use super::super::tests::Seat;
        for (owner, partial, reads) in [(1, true, 2), (1, false, 1), (2, true, 1)] {
            let mut seat = Seat::default();
            seat.desktop = Some(Arc::new(world::Desktop {
                generation: 3,
                focused: Some(1),
                ..Default::default()
            }));
            for (id, incomplete) in [(owner, partial), (1, false)] {
                let mut view = queue::tests::view(&["Invite"]);
                view.windows.push(seat::WindowInfo {
                    id,
                    focused: true,
                    title: "Invite".into(),
                    output: 1,
                    app_id: "calendar".into(),
                    bounds: [0, 0, 800, 600],
                });
                view.partial = incomplete;
                seat.script.push_back(Some(SeatReply::Look(Some(view))));
            }
            let got = invite_view(&mut seat, 3, 1).await;
            assert_eq!(got.is_some_and(|v| !v.partial), owner == 1);
            assert_eq!(seat.script.len(), 2 - reads);
            assert_eq!(seat.inputs, 0);
        }
    }

    #[test]
    fn meeting_links_are_verbatim_data_and_the_pair_is_bound_before_writing() {
        let mut v = queue::tests::view(&["Call — Meeting Link: https://Example.org/A?a=2&B=x-y"]);
        assert_eq!(link(&v).as_deref(), Some("https://Example.org/A?a=2&B=x-y"));
        v.readings = vec![
            "Meeting link: https://a".into(),
            "Meeting link: https://b".into(),
        ];
        assert!(link(&v).is_none());
        let mut d = world::Desktop::default();
        for (id, title) in [(1, "Mail Reply"), (2, "Invite")] {
            d.windows.push(world::Win {
                id,
                title: title.into(),
                ..Default::default()
            });
        }
        let words = "Put the same link in the reply and invite.";
        let mut meeting = Meeting::new(&d, words, "8:45 to 9:15").unwrap();
        let plan = meeting.plan(&d, "30 minutes", true).unwrap();
        assert_eq!(plan.steps[3].0.target, "30 min (09:15)");
        assert_eq!(
            plan.steps
                .iter()
                .filter(|(b, _)| b.op == Operation::Type)
                .count(),
            2
        );
        assert!(plan.steps.iter().all(|(b, _)| b.op != Operation::Send));
        assert!(meeting.plan(&d, "30 minutes", true).is_none());
        d.windows.push(world::Win {
            id: 3,
            title: "Other invite".into(),
            ..Default::default()
        });
        assert!(Meeting::new(&d, words, "8:45 to 9:15").is_none());
    }
}
