//! The structure source's one hand-in to the worker: `FocusField`'s offered
//! areas (desktop::structure), with the window's toplevel surface taken from
//! a current receipt so the tree's coordinates are bound to the right origin.
//! Included in the worker's `Desk` (worker/desk.rs).

use super::*;

use super::field_actions::OfferedArea;
use crate::desktop::structure;
use crate::desktop::world::Desktop;
use seat::WindowTarget;

/// `FocusField`'s structural candidates, started before its pixel work and
/// collected at its ranking point (`Offers::collect`).
pub struct Offers(structure::Pending);

/// What arrived: the areas to offer, and the tree's word on pixel candidates.
pub struct Collected {
    pub areas: Vec<OfferedArea>,
    found: structure::Found,
}

impl Collected {
    /// The veto: the tree says this pixel candidate is a button (or a link,
    /// toggle, menu item), not a place to type, so it is never pressed as
    /// one. `rect` is in buffer pixels of `stamp`'s output. False whenever
    /// the tree had nothing to say (switch off, late, disagreeing).
    pub fn vetoes(&self, stamp: &Stamp, rect: [u32; 4]) -> bool {
        let scale = f64::from(stamp.scale_milli.max(1)) / 1000.;
        let l = |v: u32, o: i32| o + (f64::from(v) / scale).round() as i32;
        let layout = [
            l(rect[0], stamp.origin[0]),
            l(rect[1], stamp.origin[1]),
            (f64::from(rect[2]) / scale).round() as i32,
            (f64::from(rect[3]) / scale).round() as i32,
        ];
        self.found.vetoes(layout)
    }
}

impl Offers {
    pub fn none() -> Self {
        Self(structure::Pending::Ready(structure::Found::default()))
    }

    /// What has arrived, waiting at most `structure::GRACE` more.
    pub async fn collect(self) -> Collected {
        let found = self.0.within_grace().await;
        debug(format_args!(
            "field: {} structural areas and {} pressed controls arrived",
            found.areas.len(),
            found.pressed.len()
        ));
        Collected {
            areas: found
                .areas
                .iter()
                .map(|a| OfferedArea {
                    bounds: a.bounds,
                    words: a.label.as_str().into(),
                })
                .collect(),
            found,
        }
    }
}

impl Desk {
    /// Start reading the editable areas of the window `target` names, where
    /// the tree and the compositor agree. Nothing while the session's switch
    /// is off (no receipt is asked for then). Nothing is pressed here.
    pub(super) async fn structural_offers(&self, target: &WindowTarget) -> Offers {
        if structure::shared().is_none() {
            return Offers::none();
        }
        let Some(d) = self.model_now() else {
            return Offers::none();
        };
        let Ok(id) = key_actions::model_window(target, &d) else {
            return Offers::none();
        };
        let (surface, content) = self.window_rects(&d, id).await;
        debug(format_args!(
            "field: structural read for window {id}: surface {} content {} focused {}",
            surface.is_some(),
            content.is_some(),
            d.focused == Some(id)
        ));
        Offers(structure::editable_areas_start(&d, id, surface, content))
    }

    /// Window `id`'s toplevel surface, from the newest receipt of its
    /// output, and its content box, from the newest plain frame there; both
    /// in layout coordinates.
    pub(super) async fn window_rects(
        &self,
        d: &Desktop,
        id: u64,
    ) -> (Option<[i32; 4]>, Option<[i32; 4]>) {
        let Some(node) = d
            .window(id)
            .and_then(|w| w.output)
            .and_then(|o| u32::try_from(o).ok())
        else {
            return (None, None);
        };
        let content = self.capture.observe(node).and_then(|o| {
            o.frame
                .windows()
                .iter()
                .find(|g| g.id == id)
                .map(|g| g.content)
        });
        let surface = match self.inspect(node).await {
            Some((_, receipt)) => receipt.stack.iter().find(|s| s.id == id).map(|s| s.bounds),
            None => None,
        };
        (surface, content)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stamp(scale_milli: u32) -> Stamp {
        Stamp {
            output: 3,
            sequence: 1,
            epoch: 1,
            generation: 1,
            sample_ns: 1,
            commit: 1,
            origin: [800, 0],
            size: [1600, 1200],
            scale_milli,
            transform: 0,
            pointer: [0.0, 0.0],
        }
    }

    /// With the switch off `structural_offers` returns `Offers::none()`
    /// before anything else (no receipt, no read): `focus_field_among` then
    /// gets no offered area and no veto, at once, so it ranks, hovers and
    /// presses exactly as PROOF's version with `&[]`.
    #[tokio::test(start_paused = true)]
    async fn with_the_switch_off_focus_field_is_the_pixels_alone() {
        assert!(
            std::env::var(structure::SWITCH).as_deref() != Ok("on"),
            "the test binary runs with the switch off"
        );
        assert!(
            structure::shared().is_none(),
            "no source, so no read starts"
        );
        let started = tokio::time::Instant::now();
        let collected = Offers::none().collect().await;
        assert_eq!(started.elapsed(), Duration::ZERO, "nothing waited on");
        assert!(collected.areas.is_empty());
        for (scale, rect) in [
            (1000, [0, 0, 10, 10]),
            (1000, [100, 400, 600, 80]),
            (2000, [200, 800, 1200, 160]),
            (2000, [0, 0, 1600, 1200]),
        ] {
            assert!(!collected.vetoes(&stamp(scale), rect), "{scale} {rect:?}");
        }
    }

    #[test]
    fn the_veto_maps_a_buffer_box_to_layout_at_the_outputs_scale() {
        // A Send button at layout [1300, 400, 200, 40] on the 2x output whose
        // left edge is at layout x 800.
        let collected = Collected {
            areas: Vec::new(),
            found: structure::Found {
                areas: Vec::new(),
                pressed: vec![[1300, 400, 200, 40]],
            },
        };
        for (case, rect, want) in [
            ("the button's own pixels", [1000, 800, 400, 80], true),
            ("mostly on it", [1040, 810, 400, 80], true),
            ("beside it", [0, 800, 400, 80], false),
            ("the button read at 1x", [500, 400, 200, 40], false),
        ] {
            assert_eq!(
                collected.vetoes(&stamp(2000), rect),
                want,
                "{case}: {rect:?}"
            );
        }
    }
}
