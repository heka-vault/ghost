//! Join the worker's *current* OCR index to window-relative AT-SPI extents.
//! Only run in a cancellable observer, never on the Stop or input task.
use std::sync::Arc;
use std::time::Duration;

use serde::Deserialize;
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;

use super::atspi::Atspi;
use super::capture::{Capture, Frame};
use super::fusion::{Bounds, Label, Map, Source, Stamp};
use super::perception::{Index, Rect};
use super::targets::{Choice, View};
use super::windows::Navigator;

pub mod annotation;
pub mod cursor;
pub mod describe;
pub mod field;
mod icon;
pub mod locate;
#[cfg(test)]
mod tests;

#[derive(Deserialize)]
struct Anchor {
    version: u32,
    revision: String,
    pid: u32,
    frame: Bounds,
}

async fn anchor(bus: &zbus::Connection) -> Option<Anchor> {
    let reply = bus
        .call_method(
            Some("dev.heka.Ghost.Desktop"),
            "/dev/heka/Ghost/Desktop",
            Some("dev.heka.Ghost.Desktop"),
            "Anchor",
            &(),
        )
        .await
        .ok()?;
    let body = reply.body();
    if body.len() > 1024 {
        return None;
    }
    let a: Anchor = serde_json::from_str(body.deserialize::<&str>().ok()?).ok()?;
    (a.version == 1 && a.pid != 0 && !a.revision.is_empty()).then_some(a)
}

// Capture has already verified scale, orientation, crop and monitor identity.
// Map logical controls inward to complete pixels, preserving fractional scale
// and negative stage origins. Never assume a decoration or content inset.
struct Plane {
    monitor: Bounds,
    window: Bounds,
    pixels: [u32; 2],
}

impl Plane {
    fn pixels(&self, [x, y, w, h]: Bounds) -> Option<Rect> {
        let axis = |i: usize, start: i32, size: i32| {
            let extent = self.window[i + 2];
            let scale = i64::from(self.pixels[i]);
            let unit = i64::from(self.monitor[i + 2]);
            if start < 0 || size <= 0 || start.checked_add(size)? > extent || unit <= 0 {
                return None;
            }
            let origin = i64::from(self.window[i]) - i64::from(self.monitor[i]);
            let a = origin + i64::from(start);
            let b = a + i64::from(size);
            if a < 0 || b > unit {
                return None;
            }
            let left = (a * scale + unit - 1) / unit;
            let right = b * scale / unit;
            (left < right).then_some((left as u32, (right - left) as u32))
        };
        let (a, c) = axis(0, x, w)?;
        let (b, d) = axis(1, y, h)?;
        Some([a, b, c, d])
    }
}

/// Borrow the exact frame used by Index::update. Stamp at acquisition. The
/// epoch must be retired on a frame change, accessibility event or Stop.
pub struct Observation<'a> {
    pub frame: &'a Arc<Frame>,
    pub capture: &'a Capture,
    pub node: u32,
    pub index: &'a Index,
    pub stamp: Stamp,
    /// Frame::changed_since the last indexed frame, excluding full resets.
    pub damage: Option<Rect>,
}

impl Observation<'_> {
    async fn current(&self) -> bool {
        self.capture
            .latest(self.node)
            .await
            .is_some_and(|f| Arc::ptr_eq(&f, self.frame))
    }

    pub async fn fuse(
        &self,
        backend: &mut Atspi,
        choices: &[Choice],
        stop: &CancellationToken,
    ) -> Option<Map> {
        bounded(stop, self.build(backend, choices)).await
    }

    async fn build(&self, backend: &mut Atspi, choices: &[Choice]) -> Option<Map> {
        if choices.len() > 512
            || self.frame.transform() != 0
            || !self.frame.focused_monitor()
            || !self.current().await
        {
            return None;
        }
        let lines = self.index.lines(self.frame)?;
        let bus = zbus::Connection::session().await.ok()?;
        let mut nav = Navigator::new(bus.clone());
        let scene = nav.observe().await.ok()?;
        let a = anchor(&bus).await?;
        let focus = scene.focus.as_ref()?;
        if scene.revision != a.revision || focus.frame != Some(a.frame) {
            return None;
        }
        let [_, _, width, height] = self.frame.crop();
        let plane = Plane {
            monitor: scene.monitors.get(focus.monitor? as usize)?.frame?,
            window: a.frame,
            pixels: [width, height],
        };
        let refs = choices.iter().collect::<Vec<_>>();
        let geometry = backend.geometry(&refs).await.ok()??;
        if geometry.pid != a.pid || geometry.window != [0, 0, a.frame[2], a.frame[3]] {
            return None;
        }
        let invalidated = backend.invalidated().ok()?;
        let mut map = Map::new(self.stamp, choices, &geometry.controls)?;
        let mut boxes = Vec::new();
        for c in map.controls(self.stamp)? {
            boxes.push(plane.pixels(c.bounds)?);
        }
        if let Some([x, y, w, h]) = self.damage
            && x.checked_add(w)? <= width
            && y.checked_add(h)? <= height
            && w > 0
            && h > 0
            && [w, h] != [width, height]
        {
            map.mark_damage(&boxes, [x, y, w, h]);
        }
        for (i, line) in lines.iter().enumerate() {
            if i % 64 == 63 {
                tokio::task::yield_now().await;
            }
            let text = line
                .words
                .iter()
                .map(|w| w.text.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            let source = if line.confidence >= 85.0 {
                Source::Optical
            } else {
                Source::Uncertain
            };
            map.attach(
                &boxes,
                line.rect,
                Label {
                    source,
                    text,
                    observed: self.stamp,
                },
            );
        }
        // Look only at small, still unexplained controls. Bound total work
        // even on a grid full of overlapping widgets.
        let mut budget = 256 * 1024;
        for (i, &rect) in boxes.iter().enumerate() {
            if !map.controls(self.stamp)?[i].labels.is_empty() {
                continue;
            }
            let [_, _, w, h] = rect;
            if w * h > budget {
                continue;
            }
            budget -= w * h;
            if icon::magnifier(self.frame.pixels(), width, rect) {
                map.attach(
                    &boxes,
                    rect,
                    Label {
                        source: Source::Inference,
                        text: "Search".into(),
                        observed: self.stamp,
                    },
                );
            }
        }
        tokio::select! {
            biased;
            _ = invalidated => None,
            result = async {
                if !geometry.unchanged().await
                    || anchor(&bus).await?.revision != a.revision
                    || !self.current().await
                {
                    return None;
                }
                Some(map)
            } => result,
        }
    }
}

/// Read-only fallback for a screen question without a numbered target.
/// Use an independent connection so the input owner's View stays intact.
/// A fresh proof starts only after the exact frame has been revalidated.
/// The private epoch never escapes this call.
pub async fn explain(
    capture: &Capture,
    frame: &Arc<Frame>,
    node: u32,
    index: &Index,
    stop: &CancellationToken,
) -> Option<String> {
    bounded(stop, async {
        let start = tokio::time::Instant::now();
        let stamp = Stamp {
            epoch: 1,
            at: Duration::ZERO,
        };
        let observation = Observation {
            frame,
            capture,
            node,
            index,
            stamp,
            damage: None,
        };
        if !observation.current().await {
            return None;
        }
        let mut backend = Atspi::connect().await.ok()?;
        let (context, candidates) = backend.observe().await.ok()?;
        let mut view = View::new(context.clone());
        view.refresh(context, candidates);
        let mut unknown = view
            .choices()
            .iter()
            .filter(|c| c.target.name.is_empty() && c.labels.iter().all(String::is_empty));
        let number = unknown.next()?.number;
        if unknown.next().is_some() {
            return Some("There are several unnamed controls. Say show choices.".into());
        }
        let map = observation.build(&mut backend, view.choices()).await?;
        map.speak(
            Stamp {
                at: start.elapsed(),
                ..stamp
            },
            number,
        )
    })
    .await
}

async fn bounded<T>(stop: &CancellationToken, task: impl Future<Output = Option<T>>) -> Option<T> {
    tokio::select! {
        biased;
        _ = stop.cancelled() => None,
        result = timeout(Duration::from_millis(500), task) => result.ok().flatten(),
    }
}
