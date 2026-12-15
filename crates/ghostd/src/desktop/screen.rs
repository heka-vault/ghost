//! Keep the current monitor's reading ready while the operator speaks.
//! Only bounded text crosses the command socket. No image, provider call
//! or OCR process is awaited by the voice coordinator or the input worker.
use std::sync::{Arc, Weak};
use std::time::Duration;

use tokio::sync::watch;
use tokio::time::sleep;

use super::capture::{Capture, Frame};
use super::perception::Index;
use super::portal::Session;

pub(super) type Publisher = watch::Sender<Option<Arc<Reading>>>;

pub(super) struct Reading {
    capture: Weak<Capture>,
    frame: Weak<Frame>,
    node: u32,
    text: Option<String>,
    changes: Option<String>,
}

pub(super) struct Screen(watch::Receiver<Option<Arc<Reading>>>);

pub(super) fn channel() -> (Publisher, Screen) {
    let (tx, rx) = watch::channel(None);
    (tx, Screen(rx))
}

impl Screen {
    pub async fn read(&self, changes: bool) -> Option<String> {
        // Clearing the previous status or menu invalidates the underlying
        // image. Give an active producer one bounded chance to replace it.
        // A missing portal closes the channel immediately.
        let mut rx = self.0.clone();
        tokio::time::timeout(Duration::from_secs(1), async {
            loop {
                let ready = rx.borrow_and_update().clone();
                if let Some(ready) = ready
                    && self.current(&ready).await
                {
                    return if changes {
                        ready.changes.clone()
                    } else {
                        ready.text.clone()
                    };
                }
                rx.changed().await.ok()?;
            }
        })
        .await
        .ok()
        .flatten()
    }

    async fn current(&self, ready: &Reading) -> bool {
        let Some(frame) = ready.frame.upgrade() else {
            return false;
        };
        let Some(capture) = ready.capture.upgrade() else {
            return false;
        };
        let current = capture.latest(ready.node).await;
        // A new frame, different Shell generation or closed portal revokes
        // the old observation, even when the OCR text happens to match.
        current.is_some_and(|current| Arc::ptr_eq(&frame, &current))
            && self.0.has_changed().is_ok()
            && self
                .0
                .borrow()
                .as_deref()
                .is_some_and(|latest| std::ptr::eq(latest, ready))
    }
}

/// Poll at most one frame at a time. Replacing a slot never queues another
/// OCR task. Dropping this future on session loss drops the pipe and index.
pub(super) async fn track(session: &Session, tx: Publisher) {
    let Some(capture) = Capture::start(session) else {
        return;
    };
    let capture = Arc::new(capture);
    let sources = session.sources();
    let mut index = Index::default();
    let mut previous = Weak::new();
    let mut monitor = None;
    loop {
        sleep(Duration::from_millis(200)).await;
        if tx.is_closed() {
            return;
        }
        for source in &sources {
            let Some(frame) = capture.latest(source.node).await else {
                continue;
            };
            if !frame.focused_monitor() || frame.transform() != 0 {
                continue;
            }
            if Weak::ptr_eq(&Arc::downgrade(&frame), &previous) {
                break;
            }
            tx.send_replace(None);
            if monitor != Some(source.node) {
                index = Index::default();
                monitor = Some(source.node);
            }
            // An ambiguous crop clears the index. Retry that image once
            // as a full baseline, even on a perfectly still desktop.
            let incremental = previous.strong_count() > 0;
            previous = Arc::downgrade(&frame);
            if index.update(frame.clone()).await.is_some() {
                tx.send_replace(Some(Arc::new(Reading {
                    capture: Arc::downgrade(&capture),
                    frame: previous.clone(),
                    node: source.node,
                    text: index.summary(&frame),
                    changes: index.changes(&frame),
                })));
            } else if incremental {
                previous = Weak::new();
            }
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::time::Instant;

    #[tokio::test(start_paused = true)]
    async fn expired_readings_never_escape_and_missing_portal_does_not_wait() {
        let (tx, screen) = channel();
        tx.send_replace(Some(Arc::new(Reading {
            capture: Weak::new(),
            frame: Weak::new(),
            node: 1,
            text: Some("stale".into()),
            changes: Some("stale change".into()),
        })));
        let start = Instant::now();
        assert!(screen.read(false).await.is_none());
        assert_eq!(start.elapsed(), Duration::from_secs(1));
        drop(tx);
        let start = Instant::now();
        assert!(screen.read(true).await.is_none());
        assert_eq!(start.elapsed(), Duration::ZERO);
    }
}
