use super::super::{Direction, Rect, Region, parse};
use super::*;
use std::{cell::RefCell, rc::Rc};

#[derive(Default)]
struct Canvas {
    revision: u64,
    pointer: [f64; 2],
    move_to: Option<[f64; 2]>,
    button: bool,
    escape: bool,
    canceled: bool,
    clicks: Vec<[f64; 2]>,
    drops: Vec<[f64; 2]>,
    held_motion: bool,
    removed: bool,
    disconnected: bool,
    lose_reply: bool,
    clock: Duration,
    released_at: Option<Duration>,
    events: Vec<Input>,
}

#[derive(Clone)]
struct FakeSeat(Rc<RefCell<Canvas>>);

impl FakeSeat {
    fn apply(&self, target: Option<Target>, inputs: &[Input]) {
        let mut canvas = self.0.borrow_mut();
        for &event in inputs {
            canvas.events.push(event);
            match event {
                Input::Absolute { position, .. } => {
                    let target = target.unwrap();
                    assert_eq!(position, target.eis());
                    canvas.move_to = Some(target.stage);
                    canvas.held_motion |= canvas.button;
                }
                Input::Button(_, true) => {
                    assert!(!canvas.button);
                    canvas.button = true;
                    canvas.canceled = false;
                    canvas.held_motion = false;
                }
                Input::Button(_, false) if canvas.button => {
                    canvas.button = false;
                    let position = canvas.pointer;
                    if !canvas.canceled {
                        if canvas.held_motion {
                            canvas.drops.push(position);
                        } else {
                            canvas.clicks.push(position);
                        }
                    }
                    canvas.released_at = Some(canvas.clock);
                }
                Input::Key(1, down) => {
                    canvas.escape = down;
                    canvas.canceled |= down && canvas.button;
                }
                _ => {}
            }
        }
    }
}

impl Seat for FakeSeat {
    fn capabilities(&self, _: Target) -> Capabilities {
        Capabilities {
            absolute: true,
            button: true,
            scroll: true,
            keyboard: true,
            escape_cancels_drag: true,
        }
    }

    fn send(
        &mut self,
        target: Target,
        require_here: bool,
        inputs: &[Input],
    ) -> Result<(), Failure> {
        {
            let canvas = self.0.borrow();
            if canvas.disconnected || canvas.removed {
                return Err(Failure::Unavailable);
            }
            if canvas.revision != target.revision
                || (require_here && canvas.pointer != target.stage)
            {
                return Err(Failure::Changed);
            }
        }
        self.apply(Some(target), inputs);
        if self.0.borrow().lose_reply {
            return Err(Failure::Uncertain);
        }
        Ok(())
    }

    fn release(&mut self, inputs: &[Input]) -> Result<(), Failure> {
        if self.0.borrow().removed {
            return Err(Failure::Unavailable);
        }
        self.0.borrow_mut().clock += Duration::from_millis(1);
        self.apply(None, inputs);
        Ok(())
    }

    fn close(&mut self) {
        let mut canvas = self.0.borrow_mut();
        canvas.button = false;
        canvas.escape = false;
        canvas.disconnected = true;
        canvas.move_to = None;
    }
}

fn ms(value: u64) -> Duration {
    Duration::from_millis(value)
}

fn fixture() -> (FakeSeat, Owner<FakeSeat>, Scene) {
    let seat = FakeSeat(Rc::new(RefCell::new(Canvas {
        pointer: [-60., 15.],
        revision: 1,
        ..Canvas::default()
    })));
    let owner = Owner::new(seat.clone());
    let scene = Scene {
        revision: 1,
        canvas: Rect([-90, 0, 210, 90]),
        regions: vec![
            Region {
                node: 1,
                stage: Rect([-90, 0, 90, 90]),
                device: 11,
                eis_origin: [0, 0],
            },
            Region {
                node: 2,
                stage: Rect([0, 0, 120, 90]),
                device: 11,
                eis_origin: [90, 0],
            },
        ],
        pointer: Some([-60., 15.]),
    };
    (seat, owner, scene)
}

fn settle(seat: &FakeSeat, scene: &mut Scene) {
    let mut canvas = seat.0.borrow_mut();
    canvas.pointer = canvas.move_to.take().unwrap();
    scene.pointer = Some(canvas.pointer);
}

#[test]
fn parses_only_bounded_pointer_phrases() {
    let cases = [
        ("show grid", Some(Command::Grid)),
        (" Zoom here! ", Some(Command::ZoomHere)),
        ("grid 9", Some(Command::Cell(9))),
        ("cell one", Some(Command::Cell(1))),
        ("landmark nine", Some(Command::Landmark(9))),
        ("grid back", Some(Command::Back)),
        ("nudge left", Some(Command::Nudge(Direction::Left))),
        ("click", Some(Command::Click(Button::Left))),
        ("double click", Some(Command::DoubleClick)),
        ("right click", Some(Command::Click(Button::Right))),
        ("scroll down", Some(Command::Scroll(Direction::Down))),
        ("drag from here to there", Some(Command::DragFrom)),
        ("drag to there", Some(Command::DragTo)),
        ("where is the pointer", Some(Command::Where)),
        ("dwell here", Some(Command::Dwell)),
        ("cancel drag", Some(Command::Cancel)),
        ("stop", Some(Command::Cancel)),
        ("click seven", None),
        ("cell 0", None),
        ("landmark 10", None),
        ("the button says right click", None),
    ];
    for (spoken, expected) in cases {
        assert_eq!(parse(spoken), expected, "{spoken}");
    }
}

#[test]
fn mixed_scale_grid_partitions_logical_regions() {
    let (_, _, mut scene) = fixture();
    // Synthetic crop sizes at 1x and 1.5x. Capture::project has already
    // converted these crop-local pixels to logical stage coordinates.
    for (node, width, pixel, stage, expected) in [
        (1, 90, 45, [-45., 15.], [45., 15.]),
        (2, 180, 90, [60., 15.], [150., 15.]),
    ] {
        let target = scene.target_on(node, stage).unwrap();
        assert_eq!(target.eis(), expected, "{node} {width} {pixel}");
        let mut grid = Grid::new(&scene, target).unwrap();
        let marks = grid.marks();
        assert_eq!(marks.len(), 9, "{node}");
        assert_eq!(
            marks
                .iter()
                .map(|mark| mark.rect.0[2] * mark.rect.0[3])
                .sum::<i32>(),
            scene.regions[(node - 1) as usize].stage.0[2] * 90,
            "{node}"
        );
        let refined = grid.refine(&scene, 9).unwrap();
        assert!(marks[8].rect.contains(refined.stage), "{node}");
        assert_eq!(grid.refine(&scene, 1).unwrap().region.node, node);
        assert_eq!(grid.back(&scene).unwrap().stage, refined.stage);
    }
    scene.regions[1].stage = Rect([-5, 0, 120, 90]);
    assert!(scene.target([-1., 15.]).is_none());
}

#[test]
fn window_move_and_live_guard_refuse_a_click() {
    for update_scene in [true, false] {
        let (seat, mut owner, mut scene) = fixture();
        owner.command(1, Command::Grid, &scene, ms(0)).unwrap();
        owner.command(2, Command::Cell(6), &scene, ms(5)).unwrap();
        settle(&seat, &mut scene);
        assert_eq!(owner.tick(Some(&scene), ms(10)), Ok(Some(Outcome::Ready)));
        seat.0.borrow_mut().revision += 1;
        if update_scene {
            scene.revision += 1;
            scene.canvas = Rect([0, 0, 90, 90]);
        }
        assert!(
            matches!(
                owner.command(3, Command::Click(Button::Right), &scene, ms(15)),
                Err(Failure::Changed)
            ),
            "updated snapshot {update_scene}"
        );
        assert!(
            seat.0.borrow().clicks.is_empty(),
            "updated snapshot {update_scene}"
        );
    }
}

fn start_drag(seat: &FakeSeat, owner: &mut Owner<FakeSeat>, scene: &mut Scene) {
    owner.command(1, Command::DragFrom, scene, ms(0)).unwrap();
    assert!(!seat.0.borrow().button);
    // Select a destination on the second monitor.
    owner.landmarks(vec![scene.target([30., 30.]).unwrap()]);
    owner
        .command(2, Command::Landmark(1), scene, ms(1))
        .unwrap();
    settle(seat, scene);
    owner.tick(Some(scene), ms(2)).unwrap();
    owner.command(3, Command::DragTo, scene, ms(3)).unwrap();
    assert!(!seat.0.borrow().button);
    settle(seat, scene);
    assert_eq!(owner.tick(Some(scene), ms(4)), Ok(Some(Outcome::Moving)));
    assert!(seat.0.borrow().button);
}

#[test]
fn two_step_drag_releases_only_at_verified_destination() {
    let (seat, mut owner, mut scene) = fixture();
    start_drag(&seat, &mut owner, &mut scene);
    assert_eq!(owner.tick(Some(&scene), ms(5)), Ok(None));
    settle(&seat, &mut scene);
    assert_eq!(owner.tick(Some(&scene), ms(6)), Ok(Some(Outcome::Sent)));
    let canvas = seat.0.borrow();
    assert!(!canvas.button);
    assert!(canvas.clicks.is_empty());
    assert_eq!(canvas.drops, [[30., 30.]]);
}

#[test]
fn independent_interrupt_releases_drag_and_keys() {
    for reason in [
        Interrupt::Stop,
        Interrupt::WorkerLost,
        Interrupt::DeviceRemoved,
        Interrupt::Timeout,
    ] {
        let (seat, mut owner, mut scene) = fixture();
        start_drag(&seat, &mut owner, &mut scene);
        seat.0.borrow_mut().clock = ms(254);
        if reason == Interrupt::DeviceRemoved {
            seat.0.borrow_mut().removed = true;
        }
        let outcome = if reason == Interrupt::Timeout {
            owner.tick(None, ms(254)).unwrap().unwrap()
        } else {
            owner.interrupt(reason)
        };
        assert_eq!(outcome, Outcome::DragOutcomeUnknown, "{reason:?}");
        let canvas = seat.0.borrow();
        assert!(!canvas.button && !canvas.escape, "{reason:?}");
        assert!(
            canvas.drops.is_empty() && canvas.clicks.is_empty(),
            "{reason:?}"
        );
        if reason == Interrupt::DeviceRemoved {
            assert!(canvas.disconnected);
        } else {
            assert_eq!(
                &canvas.events[canvas.events.len() - 3..],
                [
                    Input::Key(1, true),
                    Input::Key(1, false),
                    Input::Button(Button::Left, false),
                ],
                "{reason:?}"
            );
        }
        if reason == Interrupt::Stop {
            let latency = canvas.released_at.unwrap() - ms(254);
            assert_eq!(latency, ms(3));
            eprintln!(
                "Fake Stop-to-button-up: {} ms (simulated)",
                latency.as_millis()
            );
        }
    }
}

#[test]
fn owner_drop_releases_even_without_a_worker_message() {
    let (seat, mut owner, mut scene) = fixture();
    start_drag(&seat, &mut owner, &mut scene);
    drop(owner);
    let canvas = seat.0.borrow();
    assert!(canvas.disconnected && !canvas.button && !canvas.escape);
    assert!(canvas.drops.is_empty());
}

#[test]
fn uncertain_click_is_never_retried() {
    for command in [Command::Click(Button::Left), Command::DoubleClick] {
        let (seat, mut owner, scene) = fixture();
        seat.0.borrow_mut().lose_reply = true;
        assert!(
            matches!(
                owner.command(1, command, &scene, ms(0)),
                Err(Failure::Uncertain)
            ),
            "{command:?}"
        );
        assert!(
            owner.command(1, command, &scene, ms(100)).is_err(),
            "{command:?}"
        );
        assert_eq!(owner.tick(Some(&scene), ms(100)), Ok(None), "{command:?}");
        let canvas = seat.0.borrow();
        assert_eq!(canvas.clicks, [[-60., 15.]], "{command:?}");
        assert!(!canvas.button && canvas.disconnected, "{command:?}");
    }
}

#[test]
fn dwell_and_double_click_require_current_pointer() {
    for (command, deadline, clicks) in [(Command::Dwell, 700, 0), (Command::DoubleClick, 80, 1)] {
        let (seat, mut owner, mut scene) = fixture();
        owner.command(1, command, &scene, ms(0)).unwrap();
        assert_eq!(owner.deadline(), Some(ms(deadline)));
        assert_eq!(owner.tick(Some(&scene), ms(deadline - 1)), Ok(None));
        scene.pointer = Some([-50., 15.]);
        assert_eq!(
            owner.tick(Some(&scene), ms(deadline)),
            Err(Failure::Changed),
            "{command:?}"
        );
        assert_eq!(seat.0.borrow().clicks.len(), clicks, "{command:?}");
    }
}

#[test]
fn motion_timeout_refuses_click_at_unreached_target() {
    let (seat, mut owner, scene) = fixture();
    owner
        .command(1, Command::Nudge(Direction::Right), &scene, ms(0))
        .unwrap();
    assert_eq!(owner.tick(None, ms(249)), Ok(None));
    assert_eq!(owner.tick(None, ms(250)), Ok(Some(Outcome::Released)));
    assert!(matches!(
        owner.command(2, Command::Click(Button::Left), &scene, ms(251)),
        Err(Failure::Changed)
    ));
    assert!(seat.0.borrow().clicks.is_empty());
}

#[test]
fn stable_dwell_double_click_and_scroll_dispatch_once() {
    for (command, delay, clicks) in [
        (Command::Dwell, Some(700), 1),
        (Command::DoubleClick, Some(80), 2),
        (Command::Scroll(Direction::Down), None, 0),
    ] {
        let (seat, mut owner, scene) = fixture();
        owner.command(1, command, &scene, ms(0)).unwrap();
        if let Some(delay) = delay {
            assert_eq!(
                owner.tick(Some(&scene), ms(delay)),
                Ok(Some(Outcome::Sent)),
                "{command:?}"
            );
        }
        assert_eq!(owner.tick(Some(&scene), ms(1000)), Ok(None), "{command:?}");
        assert!(
            matches!(
                owner.command(1, command, &scene, ms(1001)),
                Err(Failure::Duplicate)
            ),
            "{command:?}"
        );
        let canvas = seat.0.borrow();
        assert_eq!(canvas.clicks.len(), clicks, "{command:?}");
        assert!(!canvas.button);
        if delay.is_none() {
            assert_eq!(canvas.events, [Input::Scroll([0, 1])]);
        }
    }
}
