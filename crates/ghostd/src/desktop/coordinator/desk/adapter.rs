//! The seat's typed operations as the coordinator's planners name them.
use super::*;
pub(super) use seat::{
    ActionLabel, ActionView, Annotation, DragAction, DragEffect, MarkAction, Request as Plan,
    ScrollDirection, ScrollPage, Viewport, WindowAction, WindowTarget,
};

pub(super) fn request(plan: Plan) -> Option<Request> {
    Some(plan)
}

pub(super) async fn inspect(
    controls: &mut dyn Controls,
    target: WindowTarget,
) -> Option<ActionView> {
    match controls.seat(Request::ActionView(target)).await {
        Some(SeatReply::ActionView(view)) => view,
        _ => None,
    }
}
