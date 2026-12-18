//! Local pointer command and input-owner state machines, plus capture-bound
//! landmark projection.

pub use ghost_desktop_platform::pointer::{
    Button, Capabilities, Command, Direction, Event, Failure, Grid, Input, Interrupt, Mark,
    Outcome, Owner, Rect, Region, Scene, Seat, Target, map_region, parse,
};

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
