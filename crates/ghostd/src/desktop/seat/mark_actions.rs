use super::pointer_actions::CachedActionView;
use super::window_actions::{resolve_window, window};
use super::*;
use crate::desktop::vision::annotation::{self as placement, Placement};
use crate::desktop::{output, world::DrawnKind};
use compositor::{Drawing, Mark};
use seat::{Annotation, MarkAction};

impl Desk {
    pub(super) async fn draw_answer(&mut self, mut command: output::Drawing) -> Done {
        let desktop = self.live.current();
        let focused_output = desktop
            .as_ref()
            .and_then(|d| d.outputs.iter().find(|o| o.focused).map(|o| o.id as u32));
        let stamp = focused_output
            .or_else(|| self.capture.nodes().first().copied())
            .and_then(|node| self.capture.stamp(node));
        let Some(stamp) = stamp else {
            return Done::refused(Outcome::Unavailable);
        };
        let mut anchor = 0;
        if let output::Drawing::Show {
            kind,
            text,
            geometry,
            ..
        } = &mut command
        {
            match kind {
                DrawnKind::Applications => {
                    let total = self.live.apps().entries.len();
                    *text = format!(
                        "{total} installed {}",
                        if total == 1 {
                            "application"
                        } else {
                            "applications"
                        }
                    );
                }
                DrawnKind::Items => {
                    let total = geometry.len();
                    *text = format!("{total} {}", if total == 1 { "item" } else { "items" });
                    geometry.truncate(output::MAX_ITEMS);
                }
                DrawnKind::Point => text.clear(),
                _ => {}
            }
            if matches!(kind, DrawnKind::Point | DrawnKind::Items) {
                anchor = desktop.as_ref().and_then(|d| d.focused).unwrap_or(0);
            }
        }
        let began = now_ns();
        let result = lock(&self.client).answer(stamp, anchor, &command);
        let token = match result {
            Ok(token) => token,
            Err(Failure::Changed) => return Done::refused(Outcome::Changed),
            Err(_) => return Done::refused(Outcome::Unavailable),
        };
        if token == 0 {
            if matches!(command, output::Drawing::Dismiss) {
                self.live.show_launcher(None);
            }
            return Done::refused(Outcome::Verified);
        }
        let accepted = now_ns();
        let until = Instant::now() + self.patient(EFFECT);
        while Instant::now() < until {
            match self.live.painted_answer(stamp.generation, token) {
                Some(true) => {
                    return Done {
                        times: Times {
                            permit_ns: began,
                            input_ns: accepted,
                            verified_ns: now_ns(),
                            ..Times::default()
                        },
                        ..Done::refused(Outcome::Verified)
                    };
                }
                Some(false) => sleep(Duration::from_millis(8)).await,
                None => return Done::refused(Outcome::Changed),
            }
        }
        Done::refused(Outcome::Unverified)
    }

    pub(super) async fn mark_action(&mut self, action: MarkAction) -> Done {
        match action {
            MarkAction::Add(target, new) => self.add_marks(&target, &new, None).await,
            MarkAction::PlaceNote(target, note) => {
                let Some(seen) = self.action_view.take() else {
                    return Done::refused(Outcome::Changed);
                };
                self.add_marks(
                    &target,
                    std::slice::from_ref(&note.note),
                    Some((&note, &seen)),
                )
                .await
            }
            MarkAction::Clear => self.clear_marks().await,
        }
    }

    async fn add_marks(
        &self,
        target: &seat::WindowTarget,
        new: &[Annotation],
        placement: Option<(&Placement, &CachedActionView)>,
    ) -> Done {
        if new.is_empty() || new.len() > 64 {
            return Done::refused(Outcome::Refused);
        }
        let Some(output) = self.capture.nodes().first().copied() else {
            return Done::refused(Outcome::Unavailable);
        };
        let Some(mut scene) = self.window_scene(output, 0).await else {
            return Done::refused(Outcome::Changed);
        };
        let reference = self
            .window_reference
            .filter(|(generation, _)| *generation == scene.stamp.generation)
            .map(|(_, id)| id);
        let id = match resolve_window(target, &scene.list, reference) {
            Ok(id) => id,
            Err(reason) => return Done::because(Outcome::Refused, reason),
        };
        let Some(node) = window(&scene.list, id).and_then(|w| u32::try_from(w.output).ok()) else {
            return Done::refused(Outcome::Changed);
        };
        if node != output {
            let Some(current) = self.window_scene(node, 0).await else {
                return Done::refused(Outcome::Changed);
            };
            if scene.stamp.generation != current.stamp.generation
                || scene.stamp.epoch != current.stamp.epoch
            {
                return Done::refused(Outcome::Changed);
            }
            scene = current;
        }
        if !scene.visible.contains(&id) || scene.stamp.transform != 0 {
            return Done::refused(Outcome::Changed);
        }
        // The compositor binds LIST_MARKS to this exact export. Read it
        // before inspecting the pixels, while the export is still current.
        let marks = lock(&self.client).marks_at(scene.stamp, id);
        let marks = if matches!(marks, Err(Failure::Changed)) && placement.is_some() {
            let Some((stamp, frame)) = self.action_frame(node, scene.stamp.sample_ns, HOVER).await
            else {
                return Done::refused(Outcome::Changed);
            };
            if stamp.generation != scene.stamp.generation || stamp.epoch != scene.stamp.epoch {
                return Done::refused(Outcome::Changed);
            }
            scene.stamp = stamp;
            scene.frame = frame;
            lock(&self.client).marks_at(stamp, id)
        } else {
            marks
        };
        let Ok(mut marks) = marks else {
            debug(format_args!(
                "annotate: could not list existing marks on the current export"
            ));
            return Done::refused(Outcome::Changed);
        };
        if let Some((p, seen)) = placement {
            let ready = p.view == seen.key
                && p.view.surface == id
                && placement::ready(&seen.frame, &scene.frame, p, seen.surface_origin);
            if !ready {
                return Done::refused(Outcome::Changed);
            }
        } else if new
            .iter()
            .any(|mark| matches!(mark, Annotation::PlacedNote(..)))
        {
            return Done::refused(Outcome::Refused);
        }
        let first = marks.items.len();
        marks.items.extend(new.iter().map(annotation));
        let Some(list) = marks
            .items
            .iter()
            .map(|mark| mark.drawing())
            .collect::<Option<Vec<Drawing<'_>>>>()
        else {
            return Done::refused(Outcome::Refused);
        };
        let expected = marks.items.len() as u64;
        let mut times = Times {
            evidence_ns: scene.stamp.sample_ns,
            permit_ns: now_ns(),
            ..Times::default()
        };
        match self
            .submit(
                node,
                scene.stamp.sample_ns.saturating_sub(1),
                |stamp| {
                    stamp.generation == scene.stamp.generation && stamp.epoch == scene.stamp.epoch
                },
                |client| client.anchor(id, marks.style, &list),
            )
            .await
        {
            Ok(_) => times.input_ns = now_ns(),
            Err(Failure::Uncertain) => return uncertain(times),
            Err(reason) => {
                debug(format_args!("annotate: anchor refused: {reason:?}"));
                return Done::refused(Outcome::Changed);
            }
        }
        let effect = self
            .confirm_marks(node, scene.stamp.generation, &mut times, |client, stamp| {
                let saved = client.marks_at(stamp, id)?;
                if saved.items != marks.items || saved.style != marks.style {
                    return Ok(false);
                }
                let Some((p, _)) = placement else {
                    return client
                        .rendered_marks(stamp, id)
                        .map(|[_, painted]| painted == expected);
                };
                let (painted, ink) = client.rendered_note(stamp, id)?;
                Ok(painted == expected
                    && ink.is_some_and(|ink| {
                        self.capture.observe(node).is_some_and(|observed| {
                            observed.arrival.pts as u64 == stamp.sample_ns
                                && placement::verify(&scene.frame, &observed.frame, p, ink)
                        })
                    }))
            })
            .await;
        Done {
            times,
            count: if effect == Outcome::Verified {
                (marks.items.len() - first) as u32
            } else {
                0
            },
            ..Done::refused(effect)
        }
    }

    async fn clear_marks(&self) -> Done {
        let outputs = self.capture.nodes();
        let Some(&node) = outputs.first() else {
            return Done::refused(Outcome::Unavailable);
        };
        let Some(stamp) = self.export(node, 0, HOVER, |s| s.commit != 0).await else {
            return Done::refused(Outcome::Changed);
        };
        let mut times = Times {
            evidence_ns: stamp.sample_ns,
            permit_ns: now_ns(),
            ..Times::default()
        };
        match self
            .submit(
                node,
                stamp.sample_ns.saturating_sub(1),
                |s| s.generation == stamp.generation,
                Client::clear_annotations,
            )
            .await
        {
            Ok(_) => times.input_ns = now_ns(),
            Err(Failure::Uncertain) => return uncertain(times),
            Err(_) => return Done::refused(Outcome::Changed),
        }
        for output in outputs {
            let effect = self
                .confirm_marks(output, stamp.generation, &mut times, |client, frame| {
                    client
                        .rendered_marks(frame, 0)
                        .map(|[layers, _]| layers == 0)
                })
                .await;
            if effect != Outcome::Verified {
                return Done {
                    times,
                    ..Done::refused(effect)
                };
            }
        }
        Done {
            times,
            ..Done::refused(Outcome::Verified)
        }
    }

    async fn confirm_marks(
        &self,
        node: u32,
        generation: u64,
        times: &mut Times,
        check: impl Fn(&mut Client, Stamp) -> Result<bool, Failure>,
    ) -> Outcome {
        let mut after = times.input_ns;
        let until = Instant::now() + self.patient(EFFECT);
        while Instant::now() < until {
            let Some(stamp) = self
                .export(node, after, Duration::from_millis(125), |s| s.commit != 0)
                .await
            else {
                continue;
            };
            after = stamp.sample_ns;
            times.fresh_ns = times.fresh_ns.max(after);
            if stamp.generation != generation {
                return Outcome::Uncertain;
            }
            if check(&mut lock(&self.client), stamp).is_ok_and(|painted| painted) {
                times.verified_ns = now_ns();
                return Outcome::Verified;
            }
        }
        Outcome::Unverified
    }
}

fn annotation(note: &Annotation) -> Mark {
    let (brush, points, number, text) = match note {
        Annotation::Note(pts, text) => (10, pts.to_vec(), 0, text.0.clone()),
        Annotation::PlacedNote(pt, text) => (6, vec![*pt], 0, text.0.clone()),
        Annotation::Ring(pts) => (3, pts.to_vec(), 0, String::new()),
        Annotation::Arrow(pts) => (4, pts.to_vec(), 0, String::new()),
        Annotation::Number(point, n) => (1, vec![*point], *n, String::new()),
    };
    Mark {
        brush,
        points,
        number,
        text,
    }
}
