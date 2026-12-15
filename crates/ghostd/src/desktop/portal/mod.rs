//! One GNOME RemoteDesktop + ScreenCast session per desktop worker (ADR 0082).
//! Only the daemon touches the vault. Start and RestoreToken are secrets on the
//! inherited worker socket. Only Capabilities and Failure are status messages.
//! Each attempt is terminal. Reconnect with a new Start and a new generation.

pub(crate) mod channel;
pub use channel::Status;
mod native;
#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::os::fd::OwnedFd;
use std::sync::Mutex;
use std::time::Duration;

use ghost_core::passwords::Passwords;
use serde::{Deserialize, Serialize};
use tokio::sync::{oneshot, watch};
use tokio::time::timeout;
use tokio_util::sync::CancellationToken;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Type, Value};
use zeroize::Zeroize;

const VAULT_KEY: &str = "GHOST_DESKTOP_PORTAL";
const KEYBOARD: u32 = 1;
const POINTER: u32 = 2;
const MONITOR: u32 = 1;
const WINDOW: u32 = 2;
const QUIET: Duration = Duration::from_secs(10);
const CHOOSER: Duration = Duration::from_secs(15 * 60);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Failure {
    NeedsSetup,
    Vault,
    Unsupported,
    Unavailable,
    InvalidReply,
    Refused,
    Closed,
    Locked,
    Cancelled,
    TimedOut,
    ServiceLost,
    NoGrant,
    PipeWire,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Never request a fresh chooser. GNOME itself may prompt on a stale token.
    Startup,
    /// Explicit setup or repair. Discard any stale grant and ask once.
    Setup,
}

#[derive(Serialize, Deserialize)]
pub struct RestoreToken(String);

impl Drop for RestoreToken {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

impl RestoreToken {
    /// Save only the replacement from this generation's successful Start.
    pub fn save(self, vault: &Passwords) -> Result<(), Failure> {
        vault.set(VAULT_KEY, &self.0).map_err(|_| Failure::Vault)
    }
}

#[derive(Serialize, Deserialize)]
pub struct Start(Option<RestoreToken>);

impl Start {
    /// The owner serializes take/save off the audio thread. Retire the old
    /// token durably *before* IPC so even a killed worker cannot replay it.
    pub fn take(vault: &Passwords, mode: Mode) -> Result<Self, Failure> {
        if !vault.is_open() {
            return Err(Failure::Vault);
        }
        let restore = match mode {
            Mode::Startup => Some(RestoreToken(
                vault
                    .value(VAULT_KEY)
                    .ok_or(Failure::NeedsSetup)?
                    .to_string(),
            )),
            Mode::Setup => None,
        };
        let removed = vault.delete(&[VAULT_KEY]).map_err(|_| Failure::Vault)?;
        if restore.is_some() && removed.is_empty() {
            return Err(Failure::NeedsSetup);
        }
        Ok(Self(restore))
    }
}

/// Grants from Start. Screen additionally requires a usable PipeWire remote.
/// A pointer grant alone does not establish an absolute coordinate mapping.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Capabilities {
    pub keyboard: bool,
    pub pointer: bool,
    pub screen: bool,
    pub sources: usize,
}

/// Worker-local v5 stream metadata. Positions and sizes are logical, not
/// pixels. Neither node IDs nor mappings are valid across sessions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    pub node: u32,
    pub source_type: Option<u32>,
    pub id: Option<String>,
    pub mapping_id: Option<String>,
    pub position: Option<(i32, i32)>,
    pub size: Option<(i32, i32)>,
}

/// Use this same connection and unique destination for ConnectToEIS. Never
/// mix EIS and Notify on a session. Discard on loss of the owning Session.
#[derive(Clone)]
pub struct RemoteDesktop {
    pub connection: zbus::Connection,
    pub destination: String,
    pub handle: OwnedObjectPath,
}

struct Grant {
    capabilities: Capabilities,
    sources: Vec<Source>,
    pipewire: Mutex<Option<OwnedFd>>,
    input: Option<RemoteDesktop>,
}

/// Dropping the owner, even while open is pending, tears down the session.
pub struct Session {
    state: watch::Receiver<Result<Grant, Failure>>,
    stop: CancellationToken,
}

impl Session {
    fn active<T>(&self, read: impl FnOnce(&Grant) -> T) -> Option<T> {
        if self.stop.is_cancelled() || self.state.has_changed().is_err() {
            return None;
        }
        self.state.borrow().as_ref().ok().map(read)
    }

    pub fn capabilities(&self) -> Capabilities {
        self.active(|grant| grant.capabilities).unwrap_or_default()
    }

    pub fn sources(&self) -> Vec<Source> {
        self.active(|grant| grant.sources.clone())
            .unwrap_or_default()
    }

    /// Transfer once to the worker's capture task. Stop that task on ended().
    pub fn take_pipewire(&self) -> Option<OwnedFd> {
        self.active(|grant| grant.pipewire.lock().unwrap().take())
            .flatten()
    }

    pub fn remote_desktop(&self) -> Option<RemoteDesktop> {
        self.active(|grant| grant.input.clone()).flatten()
    }

    /// Safe to select against other work. Loss invalidates the grant even
    /// when nobody is currently awaiting this notification.
    pub async fn ended(&self) -> Failure {
        let mut state = self.state.clone();
        loop {
            if let Err(reason) = *state.borrow_and_update() {
                return reason;
            }
            if state.changed().await.is_err() {
                return Failure::ServiceLost;
            }
        }
    }
}

type Results = HashMap<String, OwnedValue>;
type Options<'a> = HashMap<&'static str, Value<'a>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    CreateSession,
    SelectDevices,
    SelectSources,
    Start,
}

trait Portal: Send + 'static {
    fn available(&self) -> (u32, u32);
    fn request(
        &mut self,
        step: Step,
        options: Options<'_>,
    ) -> impl Future<Output = Result<(u32, Results), Failure>> + Send;
    fn pipewire(&mut self) -> impl Future<Output = Result<OwnedFd, Failure>> + Send;
    fn input(&self) -> Option<RemoteDesktop>;
    fn close(self) -> impl Future<Output = ()> + Send;
}

// One task owns cleanup through the transition from opening to active. The
// owner can disappear at any await point, including an unanswered chooser.
async fn open(
    mut bus: impl Portal,
    lost: impl Future<Output = Failure> + Send + 'static,
    start: Start,
    stop: CancellationToken,
) -> Result<(Session, Option<RestoreToken>), Failure> {
    let (mut ready, reply) = oneshot::channel();
    tokio::spawn(async move {
        tokio::pin!(lost);
        let result = tokio::select! {
            biased;
            _ = stop.cancelled() => Err(Failure::Cancelled),
            _ = ready.closed() => Err(Failure::Cancelled),
            reason = &mut lost => Err(reason),
            result = negotiate(&mut bus, start) => result,
        };
        match result {
            Err(reason) => {
                let _ = ready.send(Err(reason));
            }
            Ok((grant, next)) => {
                let (status, state) = watch::channel(Ok(grant));
                let session = Session {
                    state,
                    stop: stop.clone(),
                };
                if ready.send(Ok((session, next))).is_ok() {
                    let reason = tokio::select! {
                        biased;
                        _ = stop.cancelled() => Failure::Cancelled,
                        _ = status.closed() => Failure::Cancelled,
                        reason = &mut lost => reason,
                    };
                    let _ = status.send_replace(Err(reason));
                }
            }
        }
        bus.close().await;
    });
    reply.await.map_err(|_| Failure::ServiceLost)?
}

async fn request(
    bus: &mut impl Portal,
    step: Step,
    options: Options<'_>,
) -> Result<Results, Failure> {
    let budget = if step == Step::Start { CHOOSER } else { QUIET };
    let (code, results) = timeout(budget, bus.request(step, options))
        .await
        .map_err(|_| Failure::TimedOut)??;
    match code {
        0 => Ok(results),
        1 => Err(Failure::Refused),
        2 => Err(Failure::Closed),
        _ => Err(Failure::InvalidReply),
    }
}

async fn negotiate(
    bus: &mut impl Portal,
    start: Start,
) -> Result<(Grant, Option<RestoreToken>), Failure> {
    let (devices, sources) = bus.available();
    let devices = devices & (KEYBOARD | POINTER);
    let sources = sources & (MONITOR | WINDOW);
    if devices == 0 && sources == 0 {
        return Err(Failure::Unsupported);
    }
    request(bus, Step::CreateSession, Options::new()).await?;
    let mut options = Options::from([
        ("types", Value::from(devices)),
        ("persist_mode", Value::from(2u32)),
    ]);
    if let Some(token) = &start.0 {
        options.insert("restore_token", Value::from(token.0.as_str()));
    }
    request(bus, Step::SelectDevices, options).await?;
    drop(start);
    if sources != 0 {
        let options = Options::from([
            ("types", Value::from(sources)),
            ("multiple", Value::from(true)),
        ]);
        request(bus, Step::SelectSources, options).await?;
    }
    let mut response = request(bus, Step::Start, Options::new()).await?;
    let granted = response
        .remove("devices")
        .and_then(|v| u32::try_from(v).ok())
        .unwrap_or_default()
        & devices;
    let streams = if sources == 0 {
        Vec::new()
    } else {
        parse_streams(response.remove("streams"))
    };
    let pipewire = if streams.is_empty() {
        None
    } else {
        match timeout(QUIET, bus.pipewire()).await {
            Ok(Ok(fd)) => Some(fd),
            Ok(Err(Failure::PipeWire)) | Err(_) if granted != 0 => None,
            Ok(Err(reason)) => return Err(reason),
            Err(_) => return Err(Failure::TimedOut),
        }
    };
    if pipewire.is_none() && granted == 0 {
        return Err(Failure::NoGrant);
    }
    let next = response
        .remove("restore_token")
        .and_then(|v| String::try_from(v).ok())
        .filter(|s| !s.is_empty())
        .map(RestoreToken);
    let grant = Grant {
        capabilities: Capabilities {
            keyboard: granted & KEYBOARD != 0,
            pointer: granted & POINTER != 0,
            screen: pipewire.is_some(),
            sources: streams.len(),
        },
        sources: streams,
        pipewire: Mutex::new(pipewire),
        input: if granted != 0 { bus.input() } else { None },
    };
    Ok((grant, next))
}

// Check the exact tuple shape before unpacking arbitrary variant contents.
fn field<T: Type + TryFrom<OwnedValue>>(value: Option<OwnedValue>) -> Option<T> {
    value
        .filter(|v| v.value_signature() == T::SIGNATURE)
        .and_then(|v| v.try_into().ok())
}

fn parse_streams(value: Option<OwnedValue>) -> Vec<Source> {
    let Some(streams) = field::<Vec<(u32, Results)>>(value) else {
        return Vec::new();
    };
    streams
        .into_iter()
        .map(|(node, mut p)| Source {
            node,
            source_type: field(p.remove("source_type")),
            id: field(p.remove("id")),
            mapping_id: field(p.remove("mapping_id")),
            position: field(p.remove("position")),
            size: field(p.remove("size")).filter(|&(w, h)| w > 0 && h > 0),
        })
        .collect()
}
