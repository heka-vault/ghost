//! One outstanding request per private socket. Discard the connection on
//! any framing error, wrong reply or interrupted exchange.
use std::io;
use zeroize::Zeroizing;

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream;

use super::super::{browser, edit, hands, overlay, pointer, reader, seat, shell, windows};
use super::{Observation, ObservationError, ObservationId, Outcome};

// 2: browser navigation and the read-only icon explanation.
// 3: real pointer input and a click by name from the screen.
// 4: applications, workspaces and screenshots (issue #255).
// 5: Ghost's own session by pixels (`desktop::seat`), with two bounded crops.
const VERSION: u16 = 5;
const LIMIT: usize = 2 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) enum Request {
    Screen {
        changes: bool,
    },
    Read,
    /// "What does that icon do": read-only, never changes a menu.
    Explain,
    Edit(edit::Command),
    Browser(browser::Command),
    Windows,
    Navigate {
        id: ObservationId,
        command: windows::Command,
    },
    Present {
        id: ObservationId,
        command: overlay::Command,
    },
    Observe(Option<String>),
    Perform {
        id: ObservationId,
        number: u64,
        verb: String,
    },
    /// One spoken pointer command. `id` is the coordinator's, strictly
    /// increasing for this worker and consumed whatever the outcome.
    Pointer {
        id: u64,
        command: pointer::Command,
    },
    /// "Click <label>" with no accessible match: find it on screen.
    Point {
        id: u64,
        label: String,
    },
    /// The focused application's desktop id, for memory. Read-only.
    Focused,
    /// Open an application, switch or move between workspaces, screenshot.
    Shell(shell::Command),
    /// A number from the application menu the worker announced as `id`.
    ChooseApp {
        id: ObservationId,
        number: u64,
    },
    /// Ghost's own session: see, act and verify through the compositor.
    Seat(seat::Request),
}

#[derive(Serialize, Deserialize)]
pub(super) enum Reply {
    Ready(u128),
    Screen(Option<String>),
    Read(Result<Box<reader::Document>, ObservationError>),
    Explained(Option<String>),
    Edited(edit::Outcome),
    Browsed(browser::Outcome),
    Unavailable(ObservationError),
    Windows(Result<(ObservationId, windows::Menu), windows::Failure>),
    Navigated(Result<(), windows::Failure>),
    Presented(Result<overlay::Page, overlay::Failure>),
    Observed(Observation),
    Performed(Outcome),
    Pointer(Result<pointer::Event, pointer::Failure>),
    Pointed(hands::Seen),
    Focused(Option<String>),
    Shelled(shell::Outcome, ObservationId),
    Seat(seat::Reply),
}

/// What the seat worker pushes on its own line (its stdout socket),
/// unasked, whenever the desktop changes: the coordinator keeps the last
/// of each and reads them with no request (`Worker::world`).
#[derive(Debug, Serialize, Deserialize)]
pub enum Push {
    /// The desktop model; `apps` is left empty and filled from the last
    /// `Apps` push, so a window change does not resend the catalog.
    Desktop(Box<crate::desktop::world::Desktop>),
    /// The installed applications, after a scan that found a change.
    Apps(Box<crate::desktop::world::Apps>),
}

/// The same framing as `send`, from a plain thread (the model's reader).
pub(crate) fn send_blocking(
    socket: &mut std::os::unix::net::UnixStream,
    value: &impl Serialize,
) -> io::Result<()> {
    use std::io::Write;
    let bytes = Zeroizing::new(serde_json::to_vec(value)?);
    if bytes.len() > LIMIT {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut frame = Vec::with_capacity(6 + bytes.len());
    frame.extend_from_slice(&VERSION.to_be_bytes());
    frame.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
    frame.extend_from_slice(&bytes);
    socket.write_all(&frame)
}

pub(crate) async fn send(socket: &mut UnixStream, value: &impl Serialize) -> io::Result<()> {
    // Bound the encoder too, even if a backend returns a huge tree.
    let mut bytes = Zeroizing::new(vec![0; LIMIT]);
    let mut writer = &mut bytes[..];
    serde_json::to_writer(&mut writer, value)?;
    let size = LIMIT - writer.len();
    socket.write_u16(VERSION).await?;
    socket.write_u32(size as u32).await?;
    socket.write_all(&bytes[..size]).await
}

pub(crate) async fn receive<T: DeserializeOwned>(socket: &mut UnixStream) -> io::Result<T> {
    if socket.read_u16().await? != VERSION {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let size = socket.read_u32().await? as usize;
    if size > LIMIT {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut bytes = Zeroizing::new(vec![0; size]);
    socket.read_exact(&mut bytes).await?;
    serde_json::from_slice(&bytes).map_err(|_| io::ErrorKind::InvalidData.into())
}
