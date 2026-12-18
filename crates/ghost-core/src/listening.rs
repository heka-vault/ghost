//! Not listening (ADR 0057): the operator's switch that disables command-triggered dictation
//! and keeps the microphone closed until turned back on or its timer expires. A direct press
//! of the dictation key still opens the microphone for that dictation only.

use std::io;
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard, OnceLock};

use chrono::{DateTime, Duration, Utc};
use tokio::sync::watch;

use crate::time::{iso, parse_iso};

/// File name under Ghost's data directory where the listening switch is persisted.
pub const FILE: &str = "not_listening";
const OFF: &str = "off";
/// The longest "for …" the switch takes: a day. Longer is "until I turn it back on".
pub const MOST_MINUTES: u32 = 24 * 60;

/// Whether Ghost may open its microphone on command.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Listening {
    #[default]
    On,
    /// Not listening; `until` when it ends by itself, `None` until the operator turns it on.
    Off { until: Option<DateTime<Utc>> },
}

impl Listening {
    /// What holds at `now`: an `Off` whose end has passed is `On`.
    pub fn at(self, now: DateTime<Utc>) -> Self {
        match self {
            Self::Off { until: Some(t) } if t <= now => Self::On,
            other => other,
        }
    }

    pub fn is_off(self, now: DateTime<Utc>) -> bool {
        matches!(self.at(now), Self::Off { .. })
    }

    fn encode(self) -> String {
        match self {
            Self::On => String::new(),
            Self::Off { until: None } => OFF.into(),
            Self::Off { until: Some(t) } => iso(&t),
        }
    }

    fn decode(v: Option<&str>) -> Self {
        match v.map(str::trim) {
            None | Some("") => Self::On,
            Some(OFF) => Self::Off { until: None },
            // A value this build does not read is the careful one: off.
            Some(t) => Self::Off {
                until: parse_iso(t),
            },
        }
    }
}

/// The switch, shared by the daemon and the control API.
pub struct Mic {
    tx: watch::Sender<Listening>,
    path: OnceLock<PathBuf>,
    gate: Mutex<()>,
}

impl Default for Mic {
    fn default() -> Self {
        Self::new()
    }
}

impl Mic {
    pub fn new() -> Self {
        Self {
            tx: watch::Sender::new(Listening::On),
            path: OnceLock::new(),
            gate: Mutex::new(()),
        }
    }

    fn lock(&self) -> MutexGuard<'_, ()> {
        self.gate.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Reads the switch back from `path` and persists future changes there.
    pub fn attach(&self, path: PathBuf) -> io::Result<Listening> {
        let _g = self.lock();
        let stored = match std::fs::read_to_string(&path) {
            Ok(s) => Listening::decode(Some(&s)).at(Utc::now()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Listening::On,
            Err(e) => return Err(e),
        };
        let now = *self.tx.borrow();
        let _ = self.path.set(path.clone());
        let keep = if now == Listening::On { stored } else { now };
        write_state(&path, keep)?;
        self.tx.send_replace(keep);
        Ok(keep)
    }

    /// The switch as set, an end that has passed included (see [`Mic::now`]).
    pub fn get(&self) -> Listening {
        *self.tx.borrow()
    }

    /// The switch as it holds now.
    pub fn now(&self) -> Listening {
        self.get().at(Utc::now())
    }

    pub fn is_off(&self) -> bool {
        self.now() != Listening::On
    }

    /// Turn listening off, for `minutes` (at most a day) or until turned back on.
    pub fn off(&self, minutes: Option<u32>) -> io::Result<Listening> {
        let until = minutes
            .filter(|m| *m > 0)
            .map(|m| Utc::now() + Duration::minutes(i64::from(m.min(MOST_MINUTES))))
            .and_then(|t| DateTime::from_timestamp(t.timestamp(), 0));
        self.set(Listening::Off { until })
    }

    /// Turn listening off until `until`.
    pub fn off_until(&self, until: DateTime<Utc>) -> io::Result<Listening> {
        self.set(Listening::Off { until: Some(until) })
    }

    pub fn on(&self) -> io::Result<Listening> {
        self.set(Listening::On)
    }

    fn set(&self, to: Listening) -> io::Result<Listening> {
        let _g = self.lock();
        if let Some(path) = self.path.get() {
            write_state(path, to)?;
        }
        self.tx.send_replace(to);
        Ok(to)
    }

    /// A receiver that sees every change.
    pub fn watch(&self) -> watch::Receiver<Listening> {
        self.tx.subscribe()
    }
}

fn write_state(path: &PathBuf, state: Listening) -> io::Result<()> {
    let encoded = state.encode();
    if encoded.is_empty() {
        match std::fs::remove_file(path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e),
        }
    } else {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(path, encoded)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn off_holds_over_a_restart_and_on_clears_it() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join(FILE);
        let mic = Mic::new();
        mic.attach(path.clone()).unwrap();
        assert!(!mic.is_off());
        mic.off(None).unwrap();
        let again = Mic::new();
        assert_eq!(
            again.attach(path.clone()).unwrap(),
            Listening::Off { until: None }
        );
        assert!(again.is_off());
        again.on().unwrap();
        let third = Mic::new();
        assert_eq!(third.attach(path.clone()).unwrap(), Listening::On);

        // A click before attach is kept.
        let mic = Mic::new();
        mic.off(None).unwrap();
        let path2 = tmp.path().join("second");
        assert_eq!(
            mic.attach(path2.clone()).unwrap(),
            Listening::Off { until: None }
        );
        assert_eq!(std::fs::read_to_string(&path2).unwrap(), OFF);
    }

    #[test]
    fn a_timed_off_ends_by_itself_and_is_kept_with_its_end() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join(FILE);
        let mic = Mic::new();
        mic.attach(path.clone()).unwrap();
        let set = mic.off(Some(30)).unwrap();
        let Listening::Off { until: Some(t) } = set else {
            panic!("{set:?}")
        };
        assert!(t > Utc::now() + Duration::minutes(29));
        assert!(set.is_off(Utc::now()));
        assert!(!set.is_off(t + Duration::seconds(1)));
        assert_eq!(Mic::new().attach(path).unwrap(), set);

        // An end that passed while Ghost was down is listening.
        let path2 = tmp.path().join("expired");
        std::fs::write(&path2, iso(&(Utc::now() - Duration::minutes(1)))).unwrap();
        assert_eq!(Mic::new().attach(path2).unwrap(), Listening::On);

        // More than a day is a day, and an unreadable value is off.
        let mic = Mic::new();
        let Listening::Off { until: Some(t) } = mic.off(Some(100_000)).unwrap() else {
            panic!()
        };
        assert!(t <= Utc::now() + Duration::minutes(i64::from(MOST_MINUTES)));
        assert_eq!(
            Listening::decode(Some("soon")),
            Listening::Off { until: None }
        );
    }

    #[tokio::test]
    async fn a_change_wakes_the_watcher() {
        let mic = Mic::new();
        let mut rx = mic.watch();
        mic.off(None).unwrap();
        rx.changed().await.unwrap();
        assert!(rx.borrow().is_off(Utc::now()));
    }
}
