//! One dedicated bus owner per drawing. Cancellation at any await, worker
//! death or an accessibility event closes it. Shell also expires the drawing
//! if the worker or toolkit stalls.
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::time::{sleep, timeout};
use tokio_util::task::AbortOnDropHandle;
use zbus::Connection;

use super::{Atspi, Choice, Failure, Page};
use crate::desktop::atspi::Geometry;

const NAME: &str = "dev.heka.Ghost.Desktop";
const PATH: &str = "/dev/heka/Ghost/Desktop";
const BUDGET: Duration = Duration::from_millis(400);
type Frame = [i32; 4];

#[derive(Deserialize)]
struct Anchor {
    version: u32,
    revision: String,
    pid: u32,
    frame: Frame,
}

impl Anchor {
    // Both sources must agree on the logical window size. Never infer a
    // decoration offset or multiply by monitor scale a second time.
    fn project(&self, pid: u32, window: Frame, rect: Frame) -> Option<Frame> {
        let [left, top, width, height] = self.frame;
        let [x, y, w, h] = rect;
        if pid == 0
            || self.pid != pid
            || window != [0, 0, width, height]
            || x < 0
            || y < 0
            || w <= 0
            || h <= 0
            || x.checked_add(w)? > width
            || y.checked_add(h)? > height
        {
            return None;
        }
        Some([left.checked_add(x)?, top.checked_add(y)?, w, h])
    }
}

#[derive(Serialize)]
struct Mark {
    number: String,
    rect: Frame,
    highlight: bool,
    pin: bool,
}

#[derive(Serialize)]
struct Drawing {
    size: u8,
    marks: Vec<Mark>,
}

struct Lease {
    bus: Connection,
    revision: String,
    geometry: Geometry,
}

impl Lease {
    async fn maintain(self) {
        loop {
            sleep(Duration::from_millis(350)).await;
            let renew = async {
                if !self.geometry.unchanged().await {
                    return None;
                }
                let reply = self
                    .bus
                    .call_method(
                        Some(NAME),
                        PATH,
                        Some(NAME),
                        "KeepOverlay",
                        &(self.revision.as_str(),),
                    )
                    .await
                    .ok()?;
                reply.body().deserialize::<bool>().ok()
            };
            if !matches!(timeout(BUDGET, renew).await, Ok(Some(true))) {
                return;
            }
        }
    }
}

async fn anchor(bus: &Connection) -> Option<Anchor> {
    let reply = bus
        .call_method(Some(NAME), PATH, Some(NAME), "Anchor", &())
        .await
        .ok()?;
    let body = reply.body();
    if body.len() > 1024 {
        return None;
    }
    let anchor: Anchor = serde_json::from_str(body.deserialize::<&str>().ok()?).ok()?;
    (anchor.version == 1 && !anchor.revision.is_empty()).then_some(anchor)
}

async fn show(bus: &Connection, revision: &str, drawing: &Drawing) -> Option<Vec<u64>> {
    let json = serde_json::to_string(drawing).ok()?;
    let reply = bus
        .call_method(
            Some(NAME),
            PATH,
            Some(NAME),
            "ShowOverlay",
            &(revision, json.as_str()),
        )
        .await
        .ok()?;
    let mask: u32 = reply.body().deserialize().ok()?;
    let drawn: Vec<_> = drawing
        .marks
        .iter()
        .enumerate()
        .filter(|(i, _)| mask & (1 << i) != 0)
        .filter_map(|(_, mark)| mark.number.parse().ok())
        .collect();
    (!drawn.is_empty()).then_some(drawn)
}

async fn start(
    backend: &mut Atspi,
    choices: &[&Choice],
    page: &mut Page,
) -> Result<Option<Lease>, Failure> {
    let Ok(bus) = Connection::session().await else {
        return Ok(None);
    };
    let Some(anchor) = anchor(&bus).await else {
        return Ok(None);
    };
    let Some(geometry) = backend
        .geometry(choices)
        .await
        .map_err(|_| Failure::Changed)?
    else {
        return Ok(None);
    };
    let marks: Vec<_> = geometry
        .controls
        .iter()
        .filter_map(|&(number, rect)| {
            Some(Mark {
                number: number.to_string(),
                rect: anchor.project(geometry.pid, geometry.window, rect)?,
                highlight: page.selected == Some(number),
                pin: page.pin.as_ref().is_some_and(|p| p.number == number),
            })
        })
        .collect();
    if marks.is_empty() {
        return Ok(None);
    }
    let drawing = Drawing {
        size: page.size,
        marks,
    };
    let Some(drawn) = show(&bus, &anchor.revision, &drawing).await else {
        return Ok(None);
    };
    page.drawn = drawn;
    Ok(Some(Lease {
        bus,
        revision: anchor.revision,
        geometry,
    }))
}

pub(super) async fn draw(
    backend: &mut Atspi,
    choices: &[&Choice],
    page: &mut Page,
) -> Result<Option<AbortOnDropHandle<()>>, Failure> {
    let mut invalidated = Box::pin(backend.invalidated().map_err(|_| Failure::Changed)?);
    let lease = tokio::select! {
        biased;
        () = &mut invalidated => return Err(Failure::Changed),
        result = timeout(BUDGET, start(backend, choices, page)) => result.unwrap_or(Ok(None))?,
    };
    Ok(lease.map(|lease| {
        AbortOnDropHandle::new(tokio::spawn(async move {
            tokio::select! {
                () = invalidated => (),
                () = lease.maintain() => (),
            }
        }))
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn logical_coordinates_follow_a_new_frame_only_with_matching_geometry() {
        let mut anchor = Anchor {
            version: 1,
            revision: "first".into(),
            pid: 42,
            frame: [-980, 100, 420, 295],
        };
        let window = [0, 0, 420, 295];
        let button = [0, 177, 420, 34];
        assert_eq!(
            anchor.project(42, window, button),
            Some([-980, 277, 420, 34])
        );
        anchor.frame = [400, 20, 420, 295];
        assert_eq!(
            anchor.project(42, window, button),
            Some([400, 197, 420, 34])
        );
        for (pid, frame, rect) in [
            (43, window, button),
            (42, [0, 0, 630, 442], button),
            (42, [0, 39, 420, 295], button),
            (42, window, [-1, 0, 30, 30]),
            (42, window, [0, 280, 30, 30]),
            (42, window, [0, 0, 0, 30]),
            (42, window, [i32::MAX, 0, 30, 30]),
        ] {
            assert_eq!(
                anchor.project(pid, frame, rect),
                None,
                "{pid} {frame:?} {rect:?}"
            );
        }
    }
}
