//! The four private descriptors the session launcher hands its owner at
//! 80–83 (compositor/README.md). Adopt them first thing in `main`, before
//! anything else can open a descriptor or start a child, then hand one copy
//! to the desktop worker at the same numbers. Nothing else inherits them.
//!
//! A fifth, at 84, is the owner's line to the session supervisor
//! (`GHOST_SEAT_RENEWAL=84`): [renew] retires the current connection and
//! receives four new endpoints over it, so a replacement worker never gets
//! a copy of a connection that is closed or still owes a reply.
use std::io;
use std::os::fd::{AsFd, AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use rustix::io::{FdFlags, fcntl_getfd, fcntl_setfd};

/// Set by `compositor/session` for its owner only.
pub const ENV: &str = "GHOST_SEAT";
/// `ENV`'s value in a worker whose descriptors came from [renew]: the
/// compositor withdrew its grant on that reconnect, so the worker asks for
/// it again on a committed export before any input (`Client::reauthorize`).
/// A worker starts only for the operator's own spoken request.
pub const RENEWED: &str = "renewed";
/// Names the renewal descriptor in the owner's environment.
const RENEWAL_ENV: &str = "GHOST_SEAT_RENEWAL";
/// The descriptor contract `ghostd desktop-session-abi` advertises to the
/// packaged session supervisor: four descriptors at 80–83, in this order,
/// and the renewal line at 84 (ABI 2).
pub const ABI: u32 = 2;
const FIRST: RawFd = 80;
const RENEWAL: RawFd = 84;
/// How long the supervisor may take to hand over new endpoints. It waits
/// up to 3 s for the compositor's revocation and answers within that.
const RENEW_WAIT: Duration = Duration::from_secs(6);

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
/// The owner's end of its line to the session supervisor, when it has one.
static LINE: Mutex<Option<OwnedFd>> = Mutex::new(None);
/// How many times this owner's endpoints were renewed.
static RENEWALS: AtomicU64 = AtomicU64::new(0);

/// Take an inherited seqpacket socket at `raw`, close-on-exec.
fn take_socket(raw: RawFd) -> Option<OwnedFd> {
    fcntl_getfd(unsafe { rustix::fd::BorrowedFd::borrow_raw(raw) }).ok()?;
    // SAFETY: open (checked above) and handed to this process by the
    // launcher, which named it in the environment.
    let fd = unsafe { OwnedFd::from_raw_fd(raw) };
    fcntl_setfd(&fd, FdFlags::CLOEXEC).ok()?;
    let kind = rustix::fs::fstat(&fd).ok()?.st_mode & 0o170000;
    (kind == 0o140000).then_some(fd)
}

/// Two sockets, an eventfd and a regular (memfd) file, in that order.
fn checked(fds: [OwnedFd; 4]) -> Option<Seat> {
    let kind = |fd: &OwnedFd| rustix::fs::fstat(fd).ok().map(|s| s.st_mode & 0o170000);
    let [control, frames, stop, pixels] = fds;
    let socket = 0o140000;
    let regular = 0o100000;
    if kind(&control)? != socket || kind(&frames)? != socket || kind(&pixels)? != regular {
        return None;
    }
    if matches!(kind(&stop)?, s if s == socket || s == regular) {
        return None;
    }
    Some(Seat([control, frames, stop, pixels]))
}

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
    let renewal = std::env::var(RENEWAL_ENV).is_ok_and(|v| v == RENEWAL.to_string());
    // SAFETY: single-threaded process start (see `adopt`): nothing else
    // has observed or claimed these numbers.
    unsafe {
        std::env::remove_var(ENV);
        std::env::remove_var(RENEWAL_ENV);
    }
    if renewal {
        *LINE.lock().unwrap() = take_socket(RENEWAL);
    }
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
    checked(fds.try_into().ok()?)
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

/// How many times this owner's endpoints were renewed. A worker started
/// after any renewal runs on a connection the compositor has not yet
/// granted input to.
pub fn renewed() -> u64 {
    RENEWALS.load(Ordering::Relaxed)
}

/// Retire the current connection and adopt four new endpoints from the
/// session supervisor. The Stop eventfd goes with the request and comes
/// back as the new connection's Stop, so every `Stop` already handed out
/// still reaches the compositor. Blocking; call off the async loop.
///
/// The compositor sees the old control socket shut down, revokes the seat
/// (every held input released, the generation and epoch moved) and asks
/// the supervisor for new endpoints. Nothing in flight on the old
/// connection can reach the new one.
pub fn renew() -> io::Result<()> {
    use nix::sys::socket::{
        ControlMessage, ControlMessageOwned, MsgFlags, Shutdown, UnixAddr, recvmsg, sendmsg,
        setsockopt, shutdown, sockopt,
    };
    use std::io::{IoSlice, IoSliceMut};
    let line = LINE.lock().unwrap();
    let line = line.as_ref().ok_or(io::ErrorKind::Unsupported)?;
    let stop = {
        let adopted = ADOPTED.lock().unwrap();
        let seat = adopted.as_ref().ok_or(io::ErrorKind::NotFound)?;
        let _ = shutdown(seat.0[0].as_raw_fd(), Shutdown::Both);
        seat.0[2].try_clone()?
    };
    // One exchange at a time on this line; an answer left from an earlier
    // renewal that gave up waiting is read and dropped first.
    let receive = |flags: MsgFlags| -> io::Result<Option<(u8, Vec<OwnedFd>)>> {
        let mut tag = [0u8; 1];
        let mut iov = [IoSliceMut::new(&mut tag)];
        let mut space = nix::cmsg_space!([RawFd; 4]);
        let msg = match recvmsg::<UnixAddr>(
            line.as_raw_fd(),
            &mut iov,
            Some(&mut space),
            flags | MsgFlags::MSG_CMSG_CLOEXEC,
        ) {
            Ok(m) => m,
            Err(nix::errno::Errno::EAGAIN) => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        let mut fds = Vec::new();
        for c in msg.cmsgs().map_err(io::Error::from)? {
            if let ControlMessageOwned::ScmRights(raw) = c {
                // SAFETY: received with SCM_RIGHTS: this process owns them.
                fds.extend(raw.into_iter().map(|r| unsafe { OwnedFd::from_raw_fd(r) }));
            }
        }
        if msg.bytes != 1
            || msg
                .flags
                .intersects(MsgFlags::MSG_TRUNC | MsgFlags::MSG_CTRUNC)
        {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(Some((tag[0], fds)))
    };
    while receive(MsgFlags::MSG_DONTWAIT)?.is_some() {}
    sendmsg::<UnixAddr>(
        line.as_raw_fd(),
        &[IoSlice::new(b"N")],
        &[ControlMessage::ScmRights(&[stop.as_raw_fd()])],
        MsgFlags::MSG_NOSIGNAL,
        None,
    )?;
    drop(stop);
    let wait = nix::sys::time::TimeVal::new(RENEW_WAIT.as_secs() as _, 0);
    setsockopt(line, sockopt::ReceiveTimeout, &wait)?;
    let (tag, fds) = receive(MsgFlags::empty())?.ok_or(io::ErrorKind::TimedOut)?;
    if tag != b'R' {
        return Err(io::Error::other(
            "the session supervisor refused new endpoints",
        ));
    }
    let fds: [OwnedFd; 4] = fds.try_into().map_err(|_| io::ErrorKind::InvalidData)?;
    let seat = checked(fds).ok_or(io::ErrorKind::InvalidData)?;
    *ADOPTED.lock().unwrap() = Some(seat);
    RENEWALS.fetch_add(1, Ordering::Relaxed);
    Ok(())
}

/// Give this owner a line to a supervisor (the end-to-end test owner,
/// and the tests below).
pub fn install_line(line: OwnedFd) {
    *LINE.lock().unwrap() = Some(line);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::compositor::wire::{
        Bind, Channel, Lost,
        tests::{seqpacket, slow_peer},
    };
    use nix::sys::socket::{
        ControlMessage, ControlMessageOwned, MsgFlags, UnixAddr, recvmsg, sendmsg,
    };
    use std::fs::File;
    use std::io::{IoSlice, IoSliceMut, Read, Write};
    use std::os::unix::net::UnixDatagram;
    use std::time::Duration;

    /// The adopted seat and the line are process-wide: one test at a time.
    static ONE: Mutex<()> = Mutex::new(());

    /// A seat whose Stop is a pipe's write end (neither socket nor file).
    fn seat(control: UnixDatagram) -> (Seat, File) {
        let (frames, _) = seqpacket();
        let (read, write) = std::io::pipe().unwrap();
        let pixels = tempfile::tempfile().unwrap();
        let seat = Seat([
            control.into(),
            frames.into(),
            OwnedFd::from(write),
            pixels.into(),
        ]);
        (seat, File::from(OwnedFd::from(read)))
    }

    /// The session supervisor's side of one renewal: takes "N" with the
    /// Stop, answers "R" with a new control end, that Stop, and the rest.
    fn supervise(
        line: UnixDatagram,
        refuse: bool,
    ) -> std::thread::JoinHandle<Option<UnixDatagram>> {
        std::thread::spawn(move || {
            let mut tag = [0u8; 1];
            let mut iov = [IoSliceMut::new(&mut tag)];
            let mut space = nix::cmsg_space!([RawFd; 4]);
            let msg = recvmsg::<UnixAddr>(
                line.as_raw_fd(),
                &mut iov,
                Some(&mut space),
                MsgFlags::empty(),
            )
            .unwrap();
            let mut stop = None;
            for c in msg.cmsgs().unwrap() {
                if let ControlMessageOwned::ScmRights(fds) = c {
                    stop = Some(unsafe { OwnedFd::from_raw_fd(fds[0]) });
                }
            }
            assert_eq!(tag, *b"N");
            let stop = stop.expect("the owner's Stop comes with the request");
            if refuse {
                line.send(b"F").unwrap();
                return None;
            }
            let (owner, compositor) = seqpacket();
            let (frames, _) = seqpacket();
            let pixels = tempfile::tempfile().unwrap();
            let fds = [
                owner.as_raw_fd(),
                frames.as_raw_fd(),
                stop.as_raw_fd(),
                pixels.as_raw_fd(),
            ];
            sendmsg::<UnixAddr>(
                line.as_raw_fd(),
                &[IoSlice::new(b"R")],
                &[ControlMessage::ScmRights(&fds)],
                MsgFlags::empty(),
                None,
            )
            .unwrap();
            Some(compositor)
        })
    }

    /// The VM round's bug 1, second half: a worker killed with a request in
    /// flight, and a replacement handed a copy of the same socket, which
    /// read the dead worker's late reply as its own. Renewal gives it new
    /// endpoints instead; the Stop every holder has still reaches Sway.
    #[test]
    fn a_replacement_worker_gets_new_endpoints_not_a_copy() {
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let before = renewed();
        let (control, old_compositor) = seqpacket();
        let (old, mut stop_read) = seat(control);
        install(old);
        let (line, supervisor) = seqpacket();
        install_line(line.into());
        let null = || File::open("/dev/null").unwrap();
        let budget = Duration::from_millis(100);

        // Before: the dead worker's request is answered after it is gone.
        let peer = slow_peer(old_compositor, |m| {
            Duration::from_millis(if m == 1 { 150 } else { 0 })
        });
        let copy = |s: Seat| UnixDatagram::from(s.0.into_iter().next().unwrap());
        let mut dead = Channel::with_budget(copy(adopted().unwrap()), null(), budget).unwrap();
        assert_eq!(
            dead.call(14, None, [1, 0], Bind::default(), b"").err(),
            Some(Lost::Late)
        );
        std::mem::forget(dead); // killed: no Drop, no shutdown
        let mut clone = Channel::with_budget(copy(adopted().unwrap()), null(), budget).unwrap();
        std::thread::sleep(Duration::from_millis(200));
        let misread = clone.call(14, None, [2, 0], Bind::default(), b"").unwrap();
        assert_eq!(
            misread.serial, 1,
            "a copy reads the dead worker's reply as its own"
        );
        std::mem::forget(clone);

        // After: renewal. The old connection is shut down for the compositor.
        let supervisor = supervise(supervisor, false);
        renew().expect("renewed");
        let fresh = supervisor.join().unwrap().unwrap();
        assert_eq!(renewed(), before + 1);
        drop(peer); // the old compositor side saw the shutdown and ended
        let peer = slow_peer(fresh, |_| Duration::ZERO);
        let new = adopted().unwrap();
        let [control, _, stop, _] = new.0;
        let mut channel = Channel::with_budget(control.into(), null(), budget).unwrap();
        assert_eq!(
            channel
                .call(14, None, [3, 0], Bind::default(), b"")
                .unwrap()
                .serial,
            3
        );
        // The Stop came back: a write to it is read where the old one was.
        File::from(stop).write_all(&1u64.to_ne_bytes()).unwrap();
        let mut word = [0u8; 8];
        stop_read.read_exact(&mut word).unwrap();
        assert_eq!(u64::from_ne_bytes(word), 1);
        drop(channel);
        assert_eq!(peer.join().unwrap(), vec![3]);
    }

    #[test]
    fn a_refused_renewal_keeps_nothing_and_says_so() {
        let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
        let before = renewed();
        let (control, _compositor) = seqpacket();
        let (old, _stop) = seat(control);
        install(old);
        let (line, supervisor) = seqpacket();
        install_line(line.into());
        let supervisor = supervise(supervisor, true);
        assert!(renew().is_err(), "an F is an error");
        assert!(supervisor.join().unwrap().is_none());
        assert_eq!(renewed(), before);
    }
}
