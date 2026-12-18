use super::{Button, Command, Grid, Mark, Scene, Target};
use serde::{Deserialize, Serialize};
use std::time::Duration;

const MOTION_TIMEOUT: Duration = Duration::from_millis(250);
const DWELL: Duration = Duration::from_millis(700);
const DOUBLE_CLICK_GAP: Duration = Duration::from_millis(80);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Capabilities {
    pub absolute: bool,
    pub button: bool,
    pub scroll: bool,
    pub keyboard: bool,
    /// Set only for a target with a known Escape-to-cancel drag behavior.
    pub escape_cancels_drag: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Input {
    Absolute { device: u64, position: [f64; 2] },
    Button(Button, bool),
    Scroll([i32; 2]),
    Key(u32, bool),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub enum Failure {
    Changed,
    Unavailable,
    Busy,
    Duplicate,
    Uncertain,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Interrupt {
    Stop,
    WorkerLost,
    DeviceRemoved,
    Timeout,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub enum Outcome {
    Ready,
    Moving,
    Pending,
    Sent,
    DragArmed,
    Released,
    DragOutcomeUnknown,
}

#[derive(Debug, PartialEq, Deserialize, Serialize)]
pub enum Event {
    Outcome(Outcome),
    Grid(Vec<Mark>),
    Position {
        stage: [f64; 2],
        cell: Option<u8>,
        landmark: Option<u8>,
    },
}

/// Lives with the input connection in the input supervisor, outside the
/// request worker. Calls must be bounded and nonblocking. A send error of
/// Changed/Unavailable guarantees zero queued events. Any partial delivery
/// returns Uncertain. Success means submitted, not that the app acted.
pub trait Seat {
    fn capabilities(&self, target: Target) -> Capabilities;

    /// Check live revision, device and target immediately before submission.
    /// Check observed pointer when required. Submit in order without yielding
    /// to another producer. Do not queue an unbounded socket backlog.
    fn send(&mut self, target: Target, require_here: bool, inputs: &[Input])
    -> Result<(), Failure>;

    /// Emergency path without a target guard. Use original device ownership.
    /// If any up event cannot be sent, disconnect to release the virtual seat.
    fn release(&mut self, inputs: &[Input]) -> Result<(), Failure>;

    /// Close the emulation connection and retire its portal session.
    fn close(&mut self);
}

#[derive(Clone, Copy)]
enum Pending {
    Move(Target),
    DragOrigin(Target),
    Drag(Target),
    Dwell(Target),
    SecondClick(Target),
}

/// Single owner of dispatch and held input. The supervisor drives `tick`
/// from its own clock and calls `interrupt` on cancellation, even if no
/// command or scene update arrives from the worker.
pub struct Owner<S: Seat> {
    seat: S,
    grid: Option<Grid>,
    landmarks: Vec<Target>,
    selected: Option<Target>,
    drag_from: Option<Target>,
    pending: Option<(Pending, Duration)>,
    button: Option<Button>,
    escape: bool,
    dragging: bool,
    cancel_drag_with_escape: bool,
    last_id: u64,
    closed: bool,
}

fn at(scene: &Scene, target: Target) -> bool {
    scene.pointer == Some(target.stage)
}

impl<S: Seat> Owner<S> {
    pub fn new(seat: S) -> Self {
        Self {
            seat,
            grid: None,
            landmarks: Vec::new(),
            selected: None,
            drag_from: None,
            pending: None,
            button: None,
            escape: false,
            dragging: false,
            cancel_drag_with_escape: false,
            last_id: 0,
            closed: false,
        }
    }

    /// Install up to nine freshly projected targets in spoken order.
    pub fn landmarks(&mut self, targets: Vec<Target>) {
        self.landmarks = targets.into_iter().take(9).collect();
    }

    pub fn marks(&self, scene: &Scene) -> Vec<Mark> {
        self.grid
            .as_ref()
            .filter(|grid| grid.current(scene))
            .map_or_else(Vec::new, Grid::marks)
    }

    pub fn deadline(&self) -> Option<Duration> {
        self.pending.map(|(_, deadline)| deadline)
    }

    fn here(&self, scene: &Scene) -> Result<Target, Failure> {
        let target = self
            .selected
            .or_else(|| scene.target(scene.pointer?))
            .ok_or(Failure::Unavailable)?;
        if !scene.current(target) || !at(scene, target) {
            return Err(Failure::Changed);
        }
        Ok(target)
    }

    fn send(
        &mut self,
        target: Target,
        require_here: bool,
        inputs: &[Input],
    ) -> Result<(), Failure> {
        let result = self.seat.send(target, require_here, inputs);
        if result == Err(Failure::Uncertain) {
            self.interrupt(Interrupt::WorkerLost);
        }
        result
    }

    fn move_to(
        &mut self,
        target: Target,
        now: Duration,
        dragging: bool,
    ) -> Result<Outcome, Failure> {
        if !self.seat.capabilities(target).absolute {
            return Err(Failure::Unavailable);
        }
        self.send(
            target,
            false,
            &[Input::Absolute {
                device: target.region.device,
                position: target.eis(),
            }],
        )?;
        self.selected = Some(target);
        let pending = if dragging {
            Pending::Drag(target)
        } else {
            Pending::Move(target)
        };
        self.pending = Some((pending, now.saturating_add(MOTION_TIMEOUT)));
        Ok(Outcome::Moving)
    }

    fn click(&mut self, target: Target, button: Button) -> Result<Outcome, Failure> {
        if !self.seat.capabilities(target).button {
            return Err(Failure::Unavailable);
        }
        self.button = Some(button);
        let result = self.send(
            target,
            true,
            &[Input::Button(button, true), Input::Button(button, false)],
        );
        self.button = None;
        result.map(|()| Outcome::Sent)
    }

    /// IDs are strictly increasing for one input owner. A consumed ID stays
    /// consumed across Stop, timeout, and every delivery outcome.
    pub fn command(
        &mut self,
        id: u64,
        command: Command,
        scene: &Scene,
        now: Duration,
    ) -> Result<Event, Failure> {
        use Command::*;
        if command == Cancel {
            self.last_id = self.last_id.max(id);
            return Ok(Event::Outcome(self.interrupt(Interrupt::Stop)));
        }
        if self.closed {
            return Err(Failure::Unavailable);
        }
        if id <= self.last_id {
            return Err(Failure::Duplicate);
        }
        self.last_id = id;
        if command == Where {
            let stage = scene.pointer.ok_or(Failure::Unavailable)?;
            let cell = self
                .marks(scene)
                .iter()
                .find(|mark| mark.rect.contains(stage))
                .map(|mark| mark.number);
            let landmark = self
                .landmarks
                .iter()
                .position(|&point| scene.current(point) && at(scene, point))
                .map(|index| (index + 1) as u8);
            return Ok(Event::Position {
                stage,
                cell,
                landmark,
            });
        }
        if self.pending.is_some() {
            return Err(Failure::Busy);
        }

        let outcome = match command {
            Grid => {
                let target = scene
                    .target(scene.pointer.ok_or(Failure::Unavailable)?)
                    .ok_or(Failure::Unavailable)?;
                self.grid = super::Grid::new(scene, target);
                self.selected = Some(target);
                return Ok(Event::Grid(self.marks(scene)));
            }
            ZoomHere | Cell(_) | Back => {
                // Commit the view only after the move was submitted.
                let mut grid = self
                    .grid
                    .clone()
                    .or_else(|| {
                        (command == ZoomHere)
                            .then(|| super::Grid::new(scene, self.here(scene).ok()?))
                            .flatten()
                    })
                    .ok_or(Failure::Unavailable)?;
                let target = match command {
                    ZoomHere => grid.zoom(scene, self.here(scene)?),
                    Cell(number) => grid.refine(scene, number),
                    Back => grid.back(scene),
                    _ => unreachable!(),
                }
                .ok_or(Failure::Changed)?;
                self.move_to(target, now, false)?;
                self.grid = Some(grid);
                return Ok(Event::Grid(self.marks(scene)));
            }
            Landmark(number) => {
                let index = usize::from(number.checked_sub(1).ok_or(Failure::Unavailable)?);
                let target = *self.landmarks.get(index).ok_or(Failure::Unavailable)?;
                if !scene.current(target) {
                    return Err(Failure::Changed);
                }
                self.move_to(target, now, false)?
            }
            Nudge(direction) => {
                let [x, y] = self.here(scene)?.stage;
                let [dx, dy] = direction.vector();
                let target = scene
                    .target([x + f64::from(dx * 8), y + f64::from(dy * 8)])
                    .ok_or(Failure::Changed)?;
                self.move_to(target, now, false)?
            }
            Click(button) => self.click(self.here(scene)?, button)?,
            DoubleClick => {
                let target = self.here(scene)?;
                self.click(target, Button::Left)?;
                self.pending = Some((
                    Pending::SecondClick(target),
                    now.saturating_add(DOUBLE_CLICK_GAP),
                ));
                Outcome::Pending
            }
            Dwell => {
                let target = self.here(scene)?;
                self.pending = Some((Pending::Dwell(target), now.saturating_add(DWELL)));
                Outcome::Pending
            }
            Scroll(direction) => {
                let target = self.here(scene)?;
                if !self.seat.capabilities(target).scroll {
                    return Err(Failure::Unavailable);
                }
                self.send(target, true, &[Input::Scroll(direction.vector())])?;
                Outcome::Sent
            }
            DragFrom => {
                self.drag_from = Some(self.here(scene)?);
                Outcome::DragArmed
            }
            DragTo => {
                let from = self.drag_from.take().ok_or(Failure::Unavailable)?;
                let to = self.here(scene)?;
                let caps = self.seat.capabilities(from);
                if from == to || !scene.current(from) || from.region.device != to.region.device {
                    return Err(Failure::Changed);
                }
                if !caps.button || !caps.absolute || !self.seat.capabilities(to).absolute {
                    return Err(Failure::Unavailable);
                }
                // Move back to the origin first. Wait for observed arrival
                // before pressing and issuing the drag motion.
                self.move_to(from, now, false)?;
                self.drag_from = Some(to);
                self.pending = Some((
                    Pending::DragOrigin(from),
                    now.saturating_add(MOTION_TIMEOUT),
                ));
                Outcome::Moving
            }
            Where | Cancel => unreachable!(),
        };
        Ok(Event::Outcome(outcome))
    }

    pub fn tick(
        &mut self,
        scene: Option<&Scene>,
        now: Duration,
    ) -> Result<Option<Outcome>, Failure> {
        let Some((pending, deadline)) = self.pending else {
            return Ok(None);
        };
        let target = match pending {
            Pending::Move(t)
            | Pending::DragOrigin(t)
            | Pending::Drag(t)
            | Pending::Dwell(t)
            | Pending::SecondClick(t) => t,
        };
        let is_motion = matches!(
            pending,
            Pending::Move(_) | Pending::DragOrigin(_) | Pending::Drag(_)
        );
        if is_motion && now >= deadline {
            let outcome = self.interrupt(Interrupt::Timeout);
            self.selected = Some(target);
            return Ok(Some(outcome));
        }
        if !is_motion && now >= deadline.saturating_add(MOTION_TIMEOUT) {
            self.pending = None;
            return Err(Failure::Changed);
        }
        let Some(scene) = scene else {
            if now >= deadline {
                return Ok(Some(self.interrupt(Interrupt::Timeout)));
            }
            return Ok(None);
        };
        if !scene.current(target) || (!is_motion && !at(scene, target)) {
            if self.button.is_some() {
                return Ok(Some(self.interrupt(Interrupt::Stop)));
            }
            self.pending = None;
            self.drag_from = None;
            return Err(Failure::Changed);
        }
        if (is_motion && !at(scene, target)) || (!is_motion && now < deadline) {
            return Ok(None);
        }
        self.pending = None;
        let outcome = match pending {
            Pending::Move(_) => Outcome::Ready,
            Pending::Dwell(_) | Pending::SecondClick(_) => self.click(target, Button::Left)?,
            Pending::DragOrigin(_) => {
                let to = self.drag_from.take().ok_or(Failure::Changed)?;
                let caps = self.seat.capabilities(target);
                if !scene.current(to) || !caps.button || !caps.absolute {
                    return Err(Failure::Changed);
                }
                self.dragging = true;
                self.cancel_drag_with_escape = caps.keyboard && caps.escape_cancels_drag;
                self.button = Some(Button::Left);
                if let Err(error) = self.send(target, true, &[Input::Button(Button::Left, true)]) {
                    self.button = None;
                    self.dragging = false;
                    self.cancel_drag_with_escape = false;
                    return Err(error);
                }
                if let Err(error) = self.move_to(to, now, true) {
                    self.interrupt(Interrupt::Stop);
                    return Err(error);
                }
                Outcome::Moving
            }
            Pending::Drag(_) => {
                if let Err(error) = self.send(target, true, &[Input::Button(Button::Left, false)]) {
                    self.interrupt(Interrupt::Stop);
                    return Err(error);
                }
                self.button = None;
                self.dragging = false;
                self.cancel_drag_with_escape = false;
                Outcome::Sent
            }
        };
        Ok(Some(outcome))
    }

    /// Run before awaiting any worker or overlay cleanup.
    pub fn interrupt(&mut self, reason: Interrupt) -> Outcome {
        self.pending = None;
        self.drag_from = None;
        self.grid = None;
        self.landmarks.clear();
        self.selected = None;
        let drag = std::mem::take(&mut self.dragging);
        let mut failed = false;
        if self.button.is_some() && self.cancel_drag_with_escape {
            // Linux evdev KEY_ESC. Keep tracking it through partial delivery.
            self.escape = true;
            failed |= self.seat.release(&[Input::Key(1, true)]).is_err();
        }
        if self.escape {
            failed |= self.seat.release(&[Input::Key(1, false)]).is_err();
            self.escape = false;
        }
        if let Some(button) = self.button.take() {
            failed |= self.seat.release(&[Input::Button(button, false)]).is_err();
        }
        self.cancel_drag_with_escape = false;
        if !self.closed
            && (failed || matches!(reason, Interrupt::DeviceRemoved | Interrupt::WorkerLost))
        {
            self.closed = true;
            self.seat.close();
        }
        if drag || failed {
            Outcome::DragOutcomeUnknown
        } else {
            Outcome::Released
        }
    }
}

impl<S: Seat> Drop for Owner<S> {
    fn drop(&mut self) {
        self.interrupt(Interrupt::WorkerLost);
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
