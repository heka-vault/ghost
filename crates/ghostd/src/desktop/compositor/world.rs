//! WORLD (31) and its notice: the live desktop with no export guard, for
//! Ghost's model (`desktop::world`). Information only: nothing here binds
//! or permits input. Window names are local data. Never log them.
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use super::operations::Window;
use super::{Client, Failure};
use crate::desktop::world::{DrawnAnswer, DrawnKind};

const HEAD: usize = 64;
const OUTPUT: usize = 128;
const WINDOW: usize = 320;
const OUTPUTS: usize = 4;
const WINDOWS: usize = 64;
const ANSWER: usize = 3064;
const ANSWERS: usize = 2;

/// A reply tail of this many bytes can be a WORLD answer.
pub(super) fn fits(len: usize) -> bool {
    (HEAD..=HEAD + OUTPUTS * OUTPUT + WINDOWS * (WINDOW + 8) + ANSWERS * ANSWER).contains(&len)
}

/// The compositor's world serial as the frame line last announced it.
#[derive(Clone, Default)]
pub struct Signal(Arc<(Mutex<u64>, Condvar)>);

impl Signal {
    pub(super) fn notice(&self, serial: u64) {
        let (lock, changed) = &*self.0;
        let mut seen = lock.lock().unwrap_or_else(|e| e.into_inner());
        if serial > *seen {
            *seen = serial;
            changed.notify_all();
        }
    }

    /// Wake whoever waits, with no new serial (the worker's own changes:
    /// the window it last acted on, the application list).
    pub fn poke(&self) {
        self.0.1.notify_all();
    }

    pub fn serial(&self) -> u64 {
        *self.0.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Until the announced serial passes `seen`, a poke, or `limit`.
    pub fn wait(&self, seen: u64, limit: Duration) -> u64 {
        let (lock, changed) = &*self.0;
        let guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        if *guard > seen {
            return *guard;
        }
        let (guard, _) = changed
            .wait_timeout(guard, limit)
            .unwrap_or_else(|e| e.into_inner());
        *guard
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WorldOutput {
    pub id: u64,
    /// Global logical left, top, width, height.
    pub bounds: [i32; 4],
    pub scale_milli: u32,
    pub transform: u32,
    pub work_area: [i32; 4],
    /// The surface in this output's full-screen layer, zero if none.
    pub fullscreen: u64,
    pub name: String,
}

pub type WorldWindow = Window;

/// The desktop as the compositor answered WORLD. No Debug: it holds
/// window names and titles, which are never logged.
#[derive(Clone)]
pub struct World {
    pub serial: u64,
    pub generation: u64,
    pub epoch: u64,
    /// The keyboard destination surface, zero if none.
    pub keyboard: u64,
    /// That surface when it has a text input, zero otherwise.
    pub field: u64,
    /// The field's FIELDS flags (`Field::TEXT_ENABLED`, protection, …).
    pub field_flags: u64,
    pub focused_output: u64,
    /// Find highlights on screen.
    pub marks: u32,
    /// The application list as drawn: rows, page, pages (rows zero when
    /// hidden).
    pub list: [u32; 3],
    pub drawn_answers: Vec<DrawnAnswer>,
    pub(crate) answer_tokens: Vec<u64>,
    pub outputs: Vec<WorldOutput>,
    /// WINDOWS' records: per output an output record (id zero) and its
    /// windows bottom to top, then minimized windows with output zero.
    pub windows: Vec<WorldWindow>,
    /// The process of each window record, zero when unknown.
    pub pids: Vec<u32>,
    /// More windows than fit (64 records).
    pub truncated: bool,
}

fn word(bytes: &[u8], i: usize) -> u64 {
    u64::from_le_bytes(bytes[i * 8..i * 8 + 8].try_into().unwrap())
}

pub(super) fn decode(generation: u64, epoch: u64, bytes: &[u8]) -> Result<World, Failure> {
    if !fits(bytes.len()) {
        return Err(Failure::Unavailable);
    }
    let head = &bytes[..HEAD];
    let outputs = word(head, 4) as usize;
    let listed = word(head, 5) as usize;
    let truncated = listed > WINDOWS;
    let windows = listed.min(WINDOWS);
    // The windows' process ids follow the records (an older compositor
    // sends none).
    if outputs > OUTPUTS {
        return Err(Failure::Unavailable);
    }
    let base = HEAD + outputs * OUTPUT + windows * WINDOW;
    let extended = base + windows * 8;
    let mut drawn_answers = Vec::new();
    let mut answer_tokens = Vec::new();
    let with_pids = if bytes.len() == base {
        false
    } else if let Some(tail) = bytes.get(extended..) {
        let (answers, rest) = tail.as_chunks::<ANSWER>();
        if !rest.is_empty() || answers.len() > ANSWERS {
            return Err(Failure::Unavailable);
        }
        for r in answers {
            let text = &r[48..ANSWER - 8];
            answer_tokens.push(word(r, ANSWER / 8 - 1));
            let end = text
                .iter()
                .position(|b| *b == 0)
                .ok_or(Failure::Unavailable)?;
            drawn_answers.push(DrawnAnswer {
                kind: DrawnKind::from_wire(word(r, 0)).ok_or(Failure::Unavailable)?,
                anchor: word(r, 1),
                output: word(r, 2),
                showing: word(r, 3) == 1,
                ink: std::array::from_fn(|i| {
                    let at = 32 + i * 4;
                    u32::from_le_bytes(r[at..at + 4].try_into().unwrap())
                }),
                text: std::str::from_utf8(&text[..end])
                    .map_err(|_| Failure::Unavailable)?
                    .to_owned(),
            });
        }
        true
    } else {
        return Err(Failure::Unavailable);
    };
    let mut at = HEAD;
    let mut out = Vec::with_capacity(outputs);
    for _ in 0..outputs {
        let r = &bytes[at..at + OUTPUT];
        at += OUTPUT;
        let name = &r[96..128];
        let end = name
            .iter()
            .position(|&b| b == 0)
            .ok_or(Failure::Unavailable)?;
        out.push(WorldOutput {
            id: word(r, 0),
            bounds: std::array::from_fn(|i| word(r, 1 + i) as i64 as i32),
            scale_milli: word(r, 5) as u32,
            transform: word(r, 6) as u32,
            work_area: std::array::from_fn(|i| word(r, 7 + i) as i64 as i32),
            fullscreen: word(r, 11),
            name: String::from_utf8(name[..end].to_vec()).map_err(|_| Failure::Unavailable)?,
        });
    }
    let records = &bytes[at..at + windows * WINDOW];
    let pids: Vec<u32> = if with_pids {
        bytes[base..extended]
            .as_chunks::<8>()
            .0
            .iter()
            .map(|p| u32::try_from(u64::from_le_bytes(*p)).unwrap_or(0))
            .collect()
    } else {
        vec![0; windows]
    };
    let windows = records
        .as_chunks::<WINDOW>()
        .0
        .iter()
        .map(|w| Window::decode(w))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(World {
        serial: word(head, 0),
        generation,
        epoch,
        keyboard: word(head, 1),
        field: word(head, 2),
        field_flags: word(head, 3),
        focused_output: word(head, 6),
        marks: (word(head, 7) & 0xffff) as u32,
        list: [16, 32, 48].map(|shift| ((word(head, 7) >> shift) & 0xffff) as u32),
        drawn_answers,
        answer_tokens,
        outputs: out,
        windows,
        pids,
        truncated,
    })
}

impl Client {
    /// WORLD: the live desktop, with no export, permit or epoch check.
    /// Information only; every action still binds to a checked export.
    pub fn world(&mut self) -> Result<World, Failure> {
        let receipt = self.call(31, None, [0, 0], "")?;
        decode(receipt.generation, receipt.epoch, &receipt.payload)
    }
}

/// LAUNCHER's literal: names in number order, one per line, a leading
/// 0x01 marking a running one. Control characters are dropped and each
/// name is cut to 48 characters; the whole stays under 4000 bytes.
pub(super) fn launcher_lines(names: &[&str], running: &[String]) -> Vec<u8> {
    let mut out = Vec::new();
    for name in names.iter().take(60) {
        let clean: String = name.chars().filter(|c| !c.is_control()).take(48).collect();
        let clean = if clean.trim().is_empty() {
            "?".to_owned()
        } else {
            clean
        };
        let mut line = Vec::new();
        if running.iter().any(|r| r == name) {
            line.push(1);
        }
        line.extend_from_slice(clean.as_bytes());
        line.push(b'\n');
        if out.len() + line.len() > 4000 {
            break;
        }
        out.extend(line);
    }
    out
}

impl Client {
    /// Show the application list (page of pages) on the focused output, or
    /// hide it with no names. No input, no permit, never in the plain view.
    pub fn show_launcher(
        &mut self,
        names: &[&str],
        page: u32,
        pages: u32,
        running: &[String],
    ) -> Result<(), Failure> {
        let lines = launcher_lines(names, running);
        self.request(32, None, [i64::from(page), i64::from(pages)], &lines)
            .map(drop)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(bytes: &mut Vec<u8>, words: &[u64]) {
        for w in words {
            bytes.extend_from_slice(&w.to_le_bytes());
        }
    }

    fn window(id: u64, output: u64, app: &str) -> Vec<u8> {
        let mut r = vec![0u8; WINDOW];
        r[..8].copy_from_slice(&id.to_le_bytes());
        r[8..16].copy_from_slice(&output.to_le_bytes());
        r[32..40].copy_from_slice(&(-800_i64).to_le_bytes());
        r[128..128 + app.len()].copy_from_slice(app.as_bytes());
        r
    }

    fn answer(outputs: u64, windows: u64, records: usize) -> Vec<u8> {
        let mut b = Vec::new();
        put(
            &mut b,
            &[7, 21, 21, 3, outputs, windows, 5, 3 | 16 << 16 | 1 << 48],
        );
        for i in 0..outputs {
            let mut r = Vec::new();
            put(
                &mut r,
                &[
                    5 + i,
                    (-1920_i64) as u64,
                    0,
                    1920,
                    1080,
                    1000,
                    0,
                    0,
                    28,
                    1920,
                    1052,
                    0,
                ],
            );
            r.resize(OUTPUT, 0);
            r[96..106].copy_from_slice(b"HEADLESS-1");
            b.extend(r);
        }
        for i in 0..records {
            b.extend(window(if i == 0 { 0 } else { 20 + i as u64 }, 5, "foot"));
        }
        b
    }

    #[test]
    fn a_world_answer_decodes_outputs_windows_and_the_field() {
        let w = decode(2, 9, &answer(1, 3, 3)).unwrap();
        assert_eq!(
            (w.serial, w.keyboard, w.field, w.field_flags),
            (7, 21, 21, 3)
        );
        assert_eq!((w.generation, w.epoch, w.focused_output), (2, 9, 5));
        assert_eq!((w.marks, w.list), (3, [16, 0, 1]));
        assert_eq!(w.outputs[0].bounds, [-1920, 0, 1920, 1080]);
        assert_eq!(w.outputs[0].work_area, [0, 28, 1920, 1052]);
        assert_eq!(w.outputs[0].name, "HEADLESS-1");
        assert_eq!(w.windows.len(), 3);
        assert_eq!(w.windows[1].bounds[0], -800);
        assert_eq!(w.windows[1].app_id, "foot");
        assert!(!w.truncated);
    }

    #[test]
    fn process_ids_follow_the_windows() {
        let mut b = answer(1, 2, 2);
        put(&mut b, &[0, 4242]);
        let w = decode(1, 1, &b).unwrap();
        assert_eq!(w.pids, vec![0, 4242]);
        assert_eq!(decode(1, 1, &answer(1, 2, 2)).unwrap().pids, vec![0, 0]);
    }

    #[test]
    fn answers_follow_pids_and_attest_to_painted_ink() {
        let mut b = answer(1, 2, 2);
        put(&mut b, &[0, 4242]);
        let mut fact = Vec::new();
        put(&mut fact, &[DrawnKind::Question as u64, 21, 5, 1]);
        for n in [12_u32, 30, 200, 50] {
            fact.extend(n.to_le_bytes());
        }
        fact.extend(b"Which draft?");
        fact.resize(ANSWER - 8, 0);
        put(&mut fact, &[42]);
        b.extend(fact);
        let w = decode(1, 1, &b).unwrap();
        assert_eq!(w.pids, [0, 4242]);
        assert_eq!(w.answer_tokens, [42]);
        let [answer] = &w.drawn_answers[..] else {
            panic!("one answer expected")
        };
        assert_eq!(answer.kind, DrawnKind::Question);
        assert_eq!(answer.text, "Which draft?");
        assert_eq!(
            (answer.anchor, answer.output, answer.showing),
            (21, 5, true)
        );
        assert_eq!(answer.ink, [12, 30, 200, 50]);
        assert!(decode(1, 1, &b[..b.len() - 1]).is_err());
    }

    #[test]
    fn a_malformed_world_answer_is_refused() {
        for (case, bytes) in [
            ("short", vec![0u8; 63]),
            ("five outputs", answer(5, 0, 0)),
            ("records missing", answer(1, 3, 2)),
            ("extra records", answer(1, 2, 3)),
        ] {
            assert!(decode(1, 1, &bytes).is_err(), "{case}");
        }
        // 65 listed: the first 64 came, and the model says so.
        let w = decode(1, 1, &answer(1, 65, 64)).unwrap();
        assert!(w.truncated);
    }

    #[test]
    fn the_list_is_plain_names_with_running_marked() {
        let lines = launcher_lines(
            &["Calculator", "Files\u{7}\n", "", "Text Editor"],
            &["Files\u{7}\n".to_owned()],
        );
        assert_eq!(lines, b"Calculator\n\x01Files\n?\nText Editor\n");
        let many: Vec<String> = (0..80).map(|i| format!("{i:0>47}x")).collect();
        let names: Vec<&str> = many.iter().map(String::as_str).collect();
        let lines = launcher_lines(&names, &[]);
        assert!(lines.len() <= 4000 && lines.ends_with(b"\n"));
    }

    #[test]
    fn a_waiter_wakes_on_a_newer_serial_only() {
        let signal = Signal::default();
        signal.notice(3);
        assert_eq!(signal.wait(2, Duration::from_millis(1)), 3);
        signal.notice(2);
        assert_eq!(signal.serial(), 3);
        let other = signal.clone();
        let t = std::thread::spawn(move || other.wait(3, Duration::from_secs(5)));
        std::thread::sleep(Duration::from_millis(20));
        signal.notice(4);
        assert_eq!(t.join().unwrap(), 4);
    }
}

/// FIELD_MATCHES' answer: whether the keyboard field holds exactly a text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum FieldMatch {
    /// Not the keyboard destination, protected, or the client reports no
    /// surrounding text: no proof either way.
    Unknown,
    Equal,
    Different,
}

impl FieldMatch {
    fn from_word(word: u64) -> Self {
        match word {
            1 => Self::Equal,
            2 => Self::Different,
            _ => Self::Unknown,
        }
    }
}

impl Client {
    /// FIELD_MATCHES (34): whether `surface`, the keyboard field, holds
    /// exactly `text`. Only its SHA-256 is sent; the field's text never
    /// leaves the compositor. Bounded by text-input-v3's 4000 bytes of
    /// surrounding text: a longer document is never Equal.
    pub fn field_matches(&mut self, surface: u64, text: &str) -> Result<FieldMatch, Failure> {
        use sha2::Digest;
        if surface == 0 {
            return Ok(FieldMatch::Unknown);
        }
        let digest = sha2::Sha256::digest(text.as_bytes());
        let receipt = self.bound(
            34,
            None,
            [0, 0],
            super::Bind::surface(surface),
            digest.as_slice(),
        )?;
        Ok(FieldMatch::from_word(receipt.hit))
    }
}

#[cfg(test)]
mod field_match_tests {
    use super::FieldMatch;

    #[test]
    fn only_the_compositors_equal_is_proof() {
        for (word, want) in [
            (0, FieldMatch::Unknown),
            (1, FieldMatch::Equal),
            (2, FieldMatch::Different),
            (7, FieldMatch::Unknown),
        ] {
            assert_eq!(FieldMatch::from_word(word), want, "{word}");
        }
    }
}
