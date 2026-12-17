//! COMPOSE (35, compositor/protocol.h): live text as an input method
//! composes it. The text is never logged; failures carry no words.
use super::{Bind, Client, Failure, Stamp};

const COMPOSE: u64 = 35;
const OPEN: i64 = 1;
const SHOW: i64 = 2;
const CANCEL: i64 = 3;
const CHECK: i64 = 4;
/// The literal holds at most 4,000 bytes: the head, the commit, the pre-edit.
pub const MOST: usize = 4000 - 8;

/// A passage's binding to the focused editor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Opened {
    pub token: u64,
    /// The editor reports surrounding text: committed text can be replaced.
    pub surrounding: bool,
    /// The editor's text-input commit serial when the passage opened.
    pub serial: u64,
}

/// No export, no epoch: the generation of a WORLD answer and the keyboard
/// destination's identity; the compositor binds the rest by its token.
fn modelled(generation: u64) -> Stamp {
    Stamp {
        output: 0,
        sequence: 0,
        epoch: 0,
        generation,
        sample_ns: 0,
        commit: 0,
        origin: [0, 0],
        size: [0, 0],
        scale_milli: 0,
        transform: 0,
        pointer: [0., 0.],
    }
}

impl Client {
    /// OPEN: a new passage in the keyboard destination `surface`. Refused
    /// (Changed) when focus is elsewhere, Unavailable for a protected field,
    /// an X client or no enabled editor.
    pub fn compose_open(&mut self, generation: u64, surface: u64) -> Result<Opened, Failure> {
        if surface == 0 {
            return Err(Failure::Unavailable);
        }
        let r = self.bound(
            COMPOSE,
            Some(modelled(generation)),
            [OPEN, 0],
            Bind::surface(surface),
            b"",
        )?;
        Ok(Opened {
            token: r.hit,
            surrounding: r.pointer_focus & 1 != 0,
            serial: r.text_serial,
        })
    }

    /// SHOW: remove `replace` bytes before the cursor (surrounding text
    /// only), commit `commit`, then show `provisional` (empty clears it),
    /// in one `done`. Changed when the token's field is gone. Answers the
    /// editor's text-input serial as the compositor saw it.
    pub fn compose_show(
        &mut self,
        generation: u64,
        surface: u64,
        token: u64,
        replace: u32,
        commit: &str,
        provisional: &str,
    ) -> Result<u64, Failure> {
        if surface == 0
            || token == 0
            || commit.len() + provisional.len() > MOST
            || commit.contains('\0')
            || provisional.contains('\0')
        {
            return Err(Failure::Unavailable);
        }
        let mut data =
            zeroize::Zeroizing::new(Vec::with_capacity(8 + commit.len() + provisional.len()));
        data.extend_from_slice(&replace.to_le_bytes());
        data.extend_from_slice(&(commit.len() as u32).to_le_bytes());
        data.extend_from_slice(commit.as_bytes());
        data.extend_from_slice(provisional.as_bytes());
        self.bound(
            COMPOSE,
            Some(modelled(generation)),
            [SHOW, token as i64],
            Bind::surface(surface),
            &data,
        )
        .map(|r| r.text_serial)
    }

    /// CANCEL: the pre-edit cleared, committed text kept, the token ended.
    /// Answers the editor's text-input serial.
    pub fn compose_cancel(
        &mut self,
        generation: u64,
        surface: u64,
        token: u64,
    ) -> Result<u64, Failure> {
        self.bound(
            COMPOSE,
            Some(modelled(generation)),
            [CANCEL, token as i64],
            Bind::surface(surface),
            b"",
        )
        .map(|r| r.text_serial)
    }

    /// CHECK: whether the text before the editor's cursor, as it last
    /// reported it, ends with `expected` (compared in the compositor; the
    /// editor's text never leaves it), and the editor's commit count.
    pub fn compose_check(
        &mut self,
        generation: u64,
        surface: u64,
        token: u64,
        expected: &str,
    ) -> Result<(crate::desktop::seat::correct::Seen, u64), Failure> {
        use crate::desktop::seat::correct::Seen;
        if surface == 0 || token == 0 || expected.len() > 4000 || expected.contains('\0') {
            return Err(Failure::Unavailable);
        }
        let r = self.bound(
            COMPOSE,
            Some(modelled(generation)),
            [CHECK, token as i64],
            Bind::surface(surface),
            expected.as_bytes(),
        )?;
        let seen = match r.hit {
            1 => Seen::Matches,
            2 => Seen::Differs,
            _ => Seen::Unknown,
        };
        Ok((seen, r.text_serial))
    }
}
