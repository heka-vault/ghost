//! The four private descriptors the session launcher hands its owner at
//! 80–83 (compositor/README.md). Adopt them first thing in `main`, before
//! anything else can open a descriptor or start a child, then hand one copy
//! to the desktop worker at the same numbers. Nothing else inherits them.
use std::io;
use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::sync::Mutex;

use rustix::io::{FdFlags, fcntl_getfd, fcntl_setfd};

/// Set by `compositor/session` for its owner only.
pub const ENV: &str = "GHOST_SEAT";
/// The descriptor contract `ghostd desktop-session-abi` advertises to the
/// packaged session supervisor: four descriptors at 80–83, in this order.
pub const ABI: u32 = 1;
const FIRST: RawFd = 80;

/// Control, frames, Stop and pixels, in the launcher's order.
pub struct Seat(pub [OwnedFd; 4]);

impl Seat {
    pub fn try_clone(&self) -> io::Result<Self> {
        let [a, b, c, d] = &self.0;
        Ok(Self([
            a.try_clone()?,
            b.try_clone()?,
            c.try_clone()?,
            d.try_clone()?,
        ]))
    }

    /// For `Command::pre_exec`: put these at 80–83 of the child, without
    /// close-on-exec. Only async-signal-safe calls (`dup2`).
    pub fn place_in_child(&self) -> io::Result<()> {
        for (i, fd) in self.0.iter().enumerate() {
            let target = FIRST + i as RawFd;
            if fd.as_raw_fd() == target {
                fcntl_setfd(fd, FdFlags::empty())?;
                continue;
            }
            // SAFETY: the child owns its copy of the descriptor table. The
            // target number is reserved for the seat; dup2 replaces it.
            let mut slot = std::mem::ManuallyDrop::new(unsafe { OwnedFd::from_raw_fd(target) });
            rustix::io::dup2(fd.as_fd(), &mut slot)?;
        }
        Ok(())
    }
}

static ADOPTED: Mutex<Option<Seat>> = Mutex::new(None);

/// Take 80–83 when the launcher marked this process as the seat owner,
/// mark them close-on-exec and clear the marker so no child sees it.
/// The checks refuse anything but two sockets, an eventfd and a regular
/// (memfd) file; a stray descriptor is never adopted.
pub fn inherited() -> Option<Seat> {
    // `compositor/session` marks a disposable owner; the packaged session's
    // supervisor (`compositor/install/launch.py`) starts `ghostd run` with
    // `GHOST_LAUNCHER=session`. Either way the descriptors are checked.
    let session = std::env::var("GHOST_LAUNCHER").is_ok_and(|v| v == "session");
    if std::env::var_os(ENV).is_none() && !session {
        return None;
    }
    // SAFETY: single-threaded process start (see `adopt`): nothing else
    // has observed or claimed these numbers.
    unsafe { std::env::remove_var(ENV) };
    let mut fds = Vec::with_capacity(4);
    for i in 0..4 {
        let raw = FIRST + i;
        fcntl_getfd(unsafe { rustix::fd::BorrowedFd::borrow_raw(raw) }).ok()?;
        // SAFETY: the descriptor is open (checked above) and was handed to
        // this process by the launcher for exclusive use.
        let fd = unsafe { OwnedFd::from_raw_fd(raw) };
        fcntl_setfd(&fd, FdFlags::CLOEXEC).ok()?;
        fds.push(fd);
    }
    let kind = |fd: &OwnedFd| rustix::fs::fstat(fd).ok().map(|s| s.st_mode & 0o170000);
    let [control, frames, stop, pixels]: [OwnedFd; 4] = fds.try_into().ok()?;
    let socket = 0o140000;
    let regular = 0o100000;
    if kind(&control)? != socket || kind(&frames)? != socket || kind(&pixels)? != regular {
        return None;
    }
    // An eventfd is an anonymous inode: neither a socket nor a regular file.
    if matches!(kind(&stop)?, s if s == socket || s == regular) {
        return None;
    }
    Some(Seat([control, frames, stop, pixels]))
}

/// Keep the owner's copy for the desktop worker. Call once, at the top of
/// `main`, before threads or children exist.
pub fn adopt() -> bool {
    let seat = inherited();
    let found = seat.is_some();
    *ADOPTED.lock().unwrap() = seat;
    found
}

/// A copy for one worker generation, or None outside Ghost's session.
pub fn adopted() -> Option<Seat> {
    ADOPTED.lock().unwrap().as_ref()?.try_clone().ok()
}

/// Adopt for a process that is not `main` (the end-to-end test owner).
pub fn install(seat: Seat) {
    *ADOPTED.lock().unwrap() = Some(seat);
}
