//! Local pointer command and input-owner state machines.
mod grid;
mod input;
mod spoken;

pub use grid::{Grid, Mark, Rect, Region, Scene, Target};
pub use input::{Capabilities, Event, Failure, Input, Interrupt, Outcome, Owner, Seat};
pub use spoken::{Button, Command, Direction, parse};

use super::capture::{Capture, Frame};
use std::sync::Arc;

/// Resolve an OCR/canvas landmark in crop-local pixels through capture's
/// freshness, focus, transform and scale checks.
pub async fn landmark(
    capture: &Capture,
    frame: &Arc<Frame>,
    pixel: [u32; 2],
    scene: &Scene,
    focused_window: &str,
) -> Option<Target> {
    let point = capture.project(frame, pixel).await?;
    if point.window != focused_window {
        return None;
    }
    scene.target_on(point.node, point.stage)
}

/// Match a monitor source to a single absolute region reported by the
/// selected EIS seat. The caller must reject duplicate IDs across the
/// complete live device catalog before calling this function.
pub fn map_region(
    source: &super::portal::Source,
    shell_stage: Rect,
    mapping_id: &str,
    eis_origin: [u32; 2],
    eis_size: [u32; 2],
    device: u64,
) -> Option<Region> {
    let (x, y) = source.position?;
    let (w, h) = source.size?;
    if source.source_type != Some(1)
        || source.node == 0
        || source.node == u32::MAX
        || mapping_id.is_empty()
        || source.mapping_id.as_deref() != Some(mapping_id)
        || shell_stage != Rect([x, y, w, h])
        || w <= 0
        || h <= 0
        || [w as u32, h as u32] != eis_size
    {
        return None;
    }
    x.checked_add(w)?;
    y.checked_add(h)?;
    eis_origin[0].checked_add(eis_size[0])?;
    eis_origin[1].checked_add(eis_size[1])?;
    Some(Region {
        node: source.node,
        stage: shell_stage,
        device,
        eis_origin,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mapping_requires_joined_monitor_identity_and_logical_size() {
        let source = super::super::portal::Source {
            node: 8,
            source_type: Some(1),
            id: None,
            mapping_id: Some("synthetic-monitor".into()),
            position: Some((-1440, 10)),
            size: Some((1440, 900)),
        };
        let stage = Rect([-1440, 10, 1440, 900]);
        for (id, rect, size, accepted) in [
            ("synthetic-monitor", stage, [1440, 900], true),
            ("other-monitor", stage, [1440, 900], false),
            ("synthetic-monitor", stage, [2160, 1350], false),
            (
                "synthetic-monitor",
                Rect([0, 10, 1440, 900]),
                [1440, 900],
                false,
            ),
        ] {
            assert_eq!(
                map_region(&source, rect, id, [0, 10], size, 2).is_some(),
                accepted,
                "{id} {rect:?} {size:?}"
            );
        }
    }
}
