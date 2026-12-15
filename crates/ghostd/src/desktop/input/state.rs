use std::collections::BTreeMap;
use std::time::Duration;

const HOLD: Duration = Duration::from_millis(500);
const FRAME_COST: Duration = Duration::from_millis(4);
const BURST: Duration = Duration::from_millis(128);

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Code {
    Button(u32),
    Key(u32),
}

#[derive(Clone, Default)]
pub(super) struct State {
    held: BTreeMap<Code, (u64, Duration)>,
    debt_until: Duration,
}

impl State {
    pub fn charge(&mut self, now: Duration, frames: u32) -> bool {
        let end = self.debt_until.max(now).saturating_add(FRAME_COST * frames);
        if end > now.saturating_add(BURST) {
            return false;
        }
        self.debt_until = end;
        true
    }

    /// None rejects a duplicate down or an up without a recorded down.
    pub fn edge(&mut self, code: Code, down: bool, device: u64, now: Duration) -> Option<u64> {
        if down {
            if self.held.contains_key(&code) || self.held.len() >= 16 {
                return None;
            }
            self.held.insert(code, (device, now.saturating_add(HOLD)));
            Some(device)
        } else {
            self.held.remove(&code).map(|(original, _)| original)
        }
    }

    pub fn held(&self) -> impl Iterator<Item = (Code, u64)> + '_ {
        self.held.iter().map(|(&code, &(device, _))| (code, device))
    }

    pub fn expired(&self, now: Duration) -> bool {
        self.held.values().any(|&(_, deadline)| now >= deadline)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Code::{Button, Key};

    #[test]
    fn tracks_original_device_and_never_renews_a_duplicate_hold() {
        for code in [Button(272), Key(29)] {
            let mut state = State::default();
            assert_eq!(
                state.edge(code, true, 3, Duration::ZERO),
                Some(3),
                "{code:?}"
            );
            assert_eq!(state.edge(code, true, 7, HOLD / 2), None, "{code:?}");
            assert!(!state.expired(HOLD - FRAME_COST), "{code:?}");
            assert!(state.expired(HOLD), "{code:?}");
            assert_eq!(state.edge(code, false, 7, HOLD), Some(3), "{code:?}");
            assert_eq!(state.held().count(), 0, "{code:?}");
        }
    }

    #[test]
    fn bounds_burst_and_recovers_with_elapsed_time() {
        let mut state = State::default();
        for (millis, frames, accepted) in
            [(0, 32, true), (0, 1, false), (4, 1, true), (100, 24, true)]
        {
            assert_eq!(
                state.charge(Duration::from_millis(millis), frames),
                accepted,
                "{millis} ms, {frames} frames"
            );
        }
    }
}
