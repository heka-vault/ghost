//! One portal attempt per worker. This socket is separate from desktop
//! commands so that even a stalled chooser never occupies an action slot.
use std::sync::Arc;

use ghost_core::passwords::Passwords;
use serde::{Deserialize, Serialize};
use tokio::io::AsyncReadExt;
use tokio::net::UnixStream;
use tokio::sync::watch;
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;

use super::{
    CHOOSER, Capabilities, Failure, Mode, Portal, QUIET, RestoreToken, Start, VAULT_KEY, native,
    open,
};
use crate::desktop::capture::Capture;
use crate::desktop::hands::{Live, Published, Slot};
use crate::desktop::input::EisInput;
use crate::desktop::screen;
use crate::desktop::worker::wire::{receive, send};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Off,
    Opening,
    Active { granted: Capabilities, saved: bool },
    Ended(Failure),
}

// These frames, including both secrets, stay on the inherited socket.
#[derive(Serialize, Deserialize)]
enum Update {
    Ready,
    Active(Capabilities, Option<RestoreToken>),
    Ended(Failure),
}

async fn next(socket: &mut UnixStream) -> Result<Update, Failure> {
    match receive(socket).await.map_err(|_| Failure::ServiceLost)? {
        Update::Ended(reason) => Err(reason),
        other => Ok(other),
    }
}

pub(crate) async fn owner(
    mut socket: UnixStream,
    vault: Arc<Passwords>,
    mode: Mode,
    status: watch::Sender<Status>,
    stop: CancellationToken,
) {
    let exchange = async {
        let v = vault.clone();
        tokio::task::spawn_blocking(move || {
            if !v.is_open() {
                Err(Failure::Vault)
            } else if mode == Mode::Startup && !v.contains(VAULT_KEY) {
                Err(Failure::NeedsSetup)
            } else {
                Ok(())
            }
        })
        .await
        .map_err(|_| Failure::Vault)??;
        // Do not retire a saved grant until the worker checks the lock and
        // portal versions. Never reconnect in a loop after a failed attempt.
        let ready = tokio::select! {
            biased;
            _ = stop.cancelled() => return Err(Failure::Cancelled),
            r = timeout(QUIET * 2, async {
                send(&mut socket, &()).await.map_err(|_| Failure::ServiceLost)?;
                next(&mut socket).await
            }) => r.map_err(|_| Failure::TimedOut)??,
        };
        if !matches!(ready, Update::Ready) {
            return Err(Failure::InvalidReply);
        }
        let v = vault.clone();
        let start = tokio::task::spawn_blocking(move || Start::take(&v, mode))
            .await
            .map_err(|_| Failure::Vault)??;
        let update = tokio::select! {
            biased;
            _ = stop.cancelled() => return Err(Failure::Cancelled),
            r = async {
                timeout(QUIET, send(&mut socket, &start)).await.map_err(|_| Failure::TimedOut)?
                    .map_err(|_| Failure::ServiceLost)?;
                drop(start);
                timeout(CHOOSER + QUIET * 5, next(&mut socket)).await.map_err(|_| Failure::TimedOut)?
            } => r?,
        };
        let Update::Active(granted, token) = update else {
            return Err(Failure::InvalidReply);
        };
        Ok((granted, token))
    };
    let reason = match exchange.await {
        Err(reason) => reason,
        Ok((granted, token)) => {
            // Join the save before transferring ownership to a new generation.
            let saved = match token {
                None => false,
                Some(t) => matches!(
                    tokio::task::spawn_blocking(move || t.save(&vault)).await,
                    Ok(Ok(()))
                ),
            };
            if !stop.is_cancelled() {
                status.send_replace(Status::Active { granted, saved });
            }
            tokio::select! {
                biased;
                _ = stop.cancelled() => Failure::Cancelled,
                result = next(&mut socket) => result.err().unwrap_or(Failure::InvalidReply),
            }
        }
    };
    status.send_replace(Status::Ended(reason));
    if reason == Failure::Locked {
        stop.cancel();
    }
}

pub(in crate::desktop) async fn worker(
    mut socket: UnixStream,
    pictures: screen::Publisher,
    seat: Slot,
) {
    if receive::<()>(&mut socket).await.is_err() {
        return;
    }
    let reason = match timeout(QUIET, native::connect()).await {
        Ok(Ok((bus, lost))) => return serve(&mut socket, bus, lost, pictures, seat).await,
        Ok(Err(reason)) => reason,
        Err(_) => Failure::TimedOut,
    };
    let _ = send(&mut socket, &Update::Ended(reason)).await;
}

pub(super) async fn serve(
    socket: &mut UnixStream,
    bus: impl Portal,
    lost: impl Future<Output = Failure> + Send + 'static,
    pictures: screen::Publisher,
    seat: Slot,
) {
    if send(socket, &Update::Ready).await.is_err() {
        return;
    }
    let Ok(Ok(start)) = timeout(QUIET, receive::<Start>(socket)).await else {
        return;
    };
    let stop = CancellationToken::new();
    let _cancel = stop.clone().drop_guard();
    let result = tokio::select! {
        biased;
        _ = socket.read_u8() => return, // No further owner writes. EOF ends the chooser.
        result = open(bus, lost, start, stop.clone()) => result,
    };
    let reason = match result {
        Err(reason) => reason,
        Ok((session, token)) => {
            let active = Update::Active(session.capabilities(), token);
            if send(socket, &active).await.is_err() {
                return;
            }
            drop(active);
            let generation = generation(session, pictures, &seat, stop.clone());
            tokio::select! {
                biased;
                _ = socket.read_u8() => return,
                reason = generation => reason,
            }
        }
    };
    let _ = send(socket, &Update::Ended(reason)).await;
}

/// One granted generation: PipeWire taken once for reading and for the
/// input owner, then EIS when the grant includes input. Ends with the
/// session or the EIS connection, and withdraws the seat on every exit.
async fn generation(
    session: super::Session,
    pictures: screen::Publisher,
    seat: &Slot,
    stop: CancellationToken,
) -> Failure {
    native::announce(&session).await;
    let sources = session.sources();
    let capture = Capture::start(&session).map(Arc::new);
    let (watched, shown) = (capture.clone(), sources.clone());
    let reading = async move {
        match watched {
            Some(capture) => screen::track_capture(capture, shown, pictures).await,
            None => drop(pictures),
        }
        // A grant without a monitor still supports input.
        std::future::pending::<()>().await
    };
    let granted = session.capabilities();
    if !(granted.pointer || granted.keyboard) || session.remote_desktop().is_none() {
        return tokio::select! {
            biased;
            reason = session.ended() => reason,
            () = reading => unreachable!(),
        };
    }
    // EIS consumes the session and watches its end from here on.
    let input = match EisInput::connect(session, stop.child_token()).await {
        Ok(input) => input,
        Err(_) => return Failure::Unavailable,
    };
    let live = Arc::new(Live {
        input,
        capture,
        sources,
    });
    seat.send_replace(Some(live.clone()));
    let _withdraw = Published(seat);
    tokio::select! {
        biased;
        () = live.input.ended() => Failure::ServiceLost,
        () = reading => unreachable!(),
    }
}

impl Status {
    pub(crate) fn spoken(self) -> String {
        match self {
            Self::Opening => "Checking desktop access. If GNOME asks, choose what to share. Say check desktop access for the result.".into(),
            Self::Active { granted, saved } => {
                let mut devices = Vec::new();
                if granted.screen { devices.push("screen"); }
                if granted.keyboard { devices.push("keyboard"); }
                if granted.pointer { devices.push("pointer"); }
                let mut line = format!("GNOME granted {} access.", devices.join(", "));
                if !saved { line.push_str(" You may need to set it up again next time."); }
                line
            }
            Self::Off | Self::Ended(Failure::Vault) => "Unlock the keyring and try desktop access again.".into(),
            Self::Ended(Failure::Locked) => "Unlock the desktop first.".into(),
            Self::Ended(Failure::Unsupported) => "This desktop doesn't support screen control. You can still say show choices.".into(),
            Self::Ended(_) => "Screen control isn't connected. Say set up desktop access, or show choices for accessible controls.".into(),
        }
    }
}
