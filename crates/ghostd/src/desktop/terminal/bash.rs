//! Bash and Linux backend. The shell reports prompt and acceptance events
//! over an inherited socket. OSC printed to the PTY is never input evidence.

use super::{Delivery, Mutation, OUTPUT_LIMIT, Prompt, Shell, State, valid_line};

use std::{
    fs::{self, File},
    io::{self, Read, Write},
    os::unix::net::UnixStream,
    thread,
    time::{Duration, Instant},
};

/// The worker supplies this at launch to the enrolled Bash only.
pub const BASH_RC: &str = include_str!("../../../../../tools/desktop-access/terminal/bashrc");

const WAIT: Duration = Duration::from_millis(250);
const EDIT_KEY: &[u8] = b"\x18\x07";
const RUN_KEY: &[u8] = b"\x18\x12";

#[derive(PartialEq, Eq)]
struct Process {
    start: u64,
    tty: i32,
    session: u32,
    group: u32,
    foreground: u32,
}

impl Process {
    fn read(pid: u32) -> Option<Self> {
        let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        let (_, fields) = stat.rsplit_once(") ")?;
        let fields: Vec<_> = fields.split_ascii_whitespace().collect();
        // stat columns after comm begin with state (column 3).
        let state = *fields.first()?;
        if matches!(state, "Z" | "X" | "T" | "t") {
            return None;
        }
        Some(Self {
            group: fields.get(2)?.parse().ok()?,
            session: fields.get(3)?.parse().ok()?,
            tty: fields.get(4)?.parse().ok()?,
            foreground: fields.get(5)?.parse().ok()?,
            start: fields.get(19)?.parse().ok()?,
        })
    }
}

/// One owned, interactive Bash with the supplied bashrc, private full duplex
/// control socket and exclusive nonblocking PTY master. The host drains the
/// master continuously and confirms the enrolled terminal still owns input
/// before each call. Never enroll an arbitrary PTY or a shell with user bindings.
pub struct Bash {
    enrollment: u64,
    pid: u32,
    identity: Process,
    pty: File,
    control: UnixStream,
    pending: Vec<u8>,
    prompt: Option<u64>,
    newest: u64,
    failed: bool,
    output: Option<String>,
    interrupt: fn(u32) -> bool,
}

impl Bash {
    pub fn new(
        enrollment: u64,
        pid: u32,
        pty: File,
        control: UnixStream,
        interrupt: fn(u32) -> bool,
    ) -> io::Result<Self> {
        let identity = Process::read(pid)
            .filter(|p| p.tty != 0 && p.session == pid && p.group == pid)
            .ok_or_else(|| io::Error::other("Bash does not own its controlling terminal"))?;
        control.set_nonblocking(true)?;
        Ok(Self {
            enrollment,
            pid,
            identity,
            pty,
            control,
            pending: Vec::new(),
            prompt: None,
            newest: 0,
            failed: false,
            output: None,
            interrupt,
        })
    }

    /// The terminal host can supply bounded text from its last output region.
    /// This value is descriptive and cannot authorize input.
    pub fn record_output(&mut self, output: &str) {
        let mut end = output.len().min(OUTPUT_LIMIT);
        while !output.is_char_boundary(end) {
            end -= 1;
        }
        self.output = Some(output[..end].to_owned());
    }

    fn foreground(&self) -> Option<u32> {
        let now = Process::read(self.pid)?;
        (now.start == self.identity.start
            && now.tty == self.identity.tty
            && now.session == self.identity.session
            && now.group == self.identity.group
            && now.foreground > 0)
            .then_some(now.foreground)
    }

    fn events(&mut self) -> Option<Vec<Event>> {
        if self.failed {
            return None;
        }
        let events = self.read_events();
        if events.is_none() {
            self.failed = true;
            self.prompt = None;
        }
        events
    }

    fn read_events(&mut self) -> Option<Vec<Event>> {
        let mut chunk = [0; 256];
        // Cap each observation, including partial records, even with a noisy
        // peer. A broken protocol disarms input for this enrollment.
        let mut drained = false;
        for _ in 0..8 {
            match self.control.read(&mut chunk) {
                Ok(0) => return None,
                Ok(n) => self.pending.extend_from_slice(&chunk[..n]),
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                    drained = true;
                    break;
                }
                Err(_) => return None,
            }
        }
        if !drained {
            return None;
        }
        let mut events = Vec::new();
        while let Some(end) = self.pending.iter().position(|b| *b == b'\n') {
            let record: Vec<_> = self.pending.drain(..=end).collect();
            let (kind, generation) = std::str::from_utf8(&record[..end])
                .ok()?
                .trim_end_matches('\r')
                .split_once(' ')?;
            let generation = generation.parse::<u64>().ok().filter(|n| *n > 0)?;
            let event = match kind {
                "P" if generation > self.newest => {
                    self.newest = generation;
                    self.prompt = Some(generation);
                    continue;
                }
                "S" if generation == self.newest => {
                    self.prompt = None;
                    Event::Started(generation)
                }
                "C" if generation == self.newest => {
                    self.prompt = None;
                    Event::Continuation(generation)
                }
                "E" if generation == self.newest => Event::Edited(generation),
                "N" if generation == self.newest => Event::Refused(generation),
                _ => return None,
            };
            events.push(event);
        }
        (self.pending.len() <= 32).then_some(events)
    }

    fn send(
        &mut self,
        prompt: Prompt,
        action: Mutation<'_>,
        cancelled: &dyn Fn() -> bool,
    ) -> Delivery {
        let (kind, old, line, key) = match action {
            Mutation::Stage { old, line } if valid_line(line) => ("edit", old, line, EDIT_KEY),
            Mutation::Clear(old) => ("edit", old, "", EDIT_KEY),
            Mutation::Run(line) if valid_line(line) => ("run", line, "", RUN_KEY),
            _ => return Delivery::Refused,
        };
        if !old.is_empty() && !valid_line(old) {
            return Delivery::Refused;
        }
        let request = format!("{kind} {}\n{old}\n{line}\n", prompt.generation);
        if cancelled() || self.state() != State::Prompt(prompt) || cancelled() {
            return Delivery::Refused;
        }
        if !matches!(self.control.write(request.as_bytes()), Ok(n) if n == request.len())
            || cancelled()
            || self.state() != State::Prompt(prompt)
            || cancelled()
            || !matches!(self.pty.write(key), Ok(n) if n == key.len())
        {
            // A partial request or an unconsumed one is never reused.
            self.failed = true;
            return Delivery::Uncertain;
        }
        let until = Instant::now() + WAIT;
        let mut accepted = false;
        while !cancelled() && Instant::now() < until {
            let Some(events) = self.events() else {
                break;
            };
            for event in events {
                match event {
                    Event::Started(n) if kind == "run" && prompt.generation == n => {
                        accepted = true;
                    }
                    Event::Edited(n) if kind == "edit" && prompt.generation == n => {
                        return if self.prompt == Some(n) {
                            Delivery::Observed
                        } else {
                            Delivery::Refused
                        };
                    }
                    Event::Refused(n) if prompt.generation == n => return Delivery::Refused,
                    Event::Continuation(n) if prompt.generation == n => return Delivery::Uncertain,
                    _ => {}
                }
            }
            if accepted
                && (self.newest > prompt.generation
                    || self
                        .foreground()
                        .is_some_and(|group| group != self.identity.group))
            {
                return Delivery::Observed;
            }
            thread::sleep(Duration::from_millis(1));
        }
        self.failed = true;
        Delivery::Uncertain
    }
}

enum Event {
    Started(u64),
    Edited(u64),
    Refused(u64),
    Continuation(u64),
}

impl Shell for Bash {
    fn state(&mut self) -> State {
        let events = self.events();
        match self.foreground() {
            Some(group) if group != self.identity.group => State::Foreground {
                enrollment: self.enrollment,
                group,
            },
            Some(_) if events.is_some() => self.prompt.map_or(State::Unknown, |generation| {
                State::Prompt(Prompt {
                    enrollment: self.enrollment,
                    generation,
                })
            }),
            _ => State::Unknown,
        }
    }

    fn apply(
        &mut self,
        expected: State,
        action: Mutation<'_>,
        cancelled: &dyn Fn() -> bool,
    ) -> Delivery {
        if cancelled() {
            return Delivery::Refused;
        }
        match (expected, action) {
            (State::Foreground { group, .. }, Mutation::Interrupt)
                if self.state() == expected && !cancelled() =>
            {
                if (self.interrupt)(group) {
                    Delivery::Observed
                } else {
                    Delivery::Uncertain
                }
            }
            (State::Prompt(prompt), Mutation::Interrupt)
                if self.enrollment == prompt.enrollment =>
            {
                Delivery::Refused
            }
            (State::Prompt(prompt), action) => self.send(prompt, action, cancelled),
            _ => Delivery::Refused,
        }
    }

    fn last_output(&mut self) -> Option<String> {
        self.output.clone()
    }
}
