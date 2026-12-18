//! One dedicated session bus connection. Subscribe before checking state or
//! sending requests, and pin the service's unique owner through teardown.

use std::os::fd::OwnedFd;
use std::time::Duration;

use futures::StreamExt;
use tokio::time::timeout;
use zbus::message::Type;
use zbus::zvariant::{self, OwnedObjectPath, OwnedValue, Value};
use zbus::{Connection, MatchRule, MessageStream};

use super::{Failure, Options, Portal, RemoteDesktop, Results, Session, Step};

const DESKTOP: &str = "org.freedesktop.portal.Desktop";
const PATH: &str = "/org/freedesktop/portal/desktop";
const RD: &str = "org.freedesktop.portal.RemoteDesktop";
const SC: &str = "org.freedesktop.portal.ScreenCast";
const REQUEST: &str = "org.freedesktop.portal.Request";
const SESSION: &str = "org.freedesktop.portal.Session";
// GNOME 50 exports ScreenSaver on the shield itself. Monitor its owner
// directly, even when the separate ScreenSaver forwarding service is idle.
const SHIELD: &str = "org.gnome.Shell.ScreenShield";
const SAVER: &str = "org.gnome.ScreenSaver";
const SAVER_PATH: &str = "/org/gnome/ScreenSaver";
const DBUS: &str = "org.freedesktop.DBus";
const DBUS_PATH: &str = "/org/freedesktop/DBus";

struct Bus {
    desktop: RemoteDesktop,
    sender: String,
    session_token: String,
    available: (u32, u32),
    pending: Option<String>,
}

impl From<zbus::Error> for Failure {
    fn from(error: zbus::Error) -> Self {
        match error {
            zbus::Error::MethodError(name, _, _)
                if name.ends_with(".NotAllowed") || name.ends_with(".AccessDenied") =>
            {
                Self::Refused
            }
            zbus::Error::MethodError(name, _, _)
                if name.ends_with(".UnknownInterface") || name.ends_with(".UnknownMethod") =>
            {
                Self::Unsupported
            }
            zbus::Error::MethodError(name, _, _) if name.ends_with(".InvalidArgument") => {
                Self::InvalidReply
            }
            zbus::Error::InputOutput(_) => Self::ServiceLost,
            _ => Self::Unavailable,
        }
    }
}

async fn signal(
    conn: &Connection,
    sender: &str,
    path: &str,
    iface: &str,
    member: &str,
) -> zbus::Result<MessageStream> {
    let rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender(sender)?
        .path(path)?
        .interface(iface)?
        .member(member)?
        .build();
    MessageStream::for_match_rule(rule, conn, Some(4)).await
}

async fn monitor_owner(conn: &Connection, name: &str) -> zbus::Result<(String, MessageStream)> {
    let rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender(DBUS)?
        .path(DBUS_PATH)?
        .interface(DBUS)?
        .member("NameOwnerChanged")?
        .add_arg(name)?
        .build();
    let changes = MessageStream::for_match_rule(rule, conn, Some(4)).await?;
    let owner = conn
        .call_method(Some(DBUS), DBUS_PATH, Some(DBUS), "GetNameOwner", &(name,))
        .await?
        .body()
        .deserialize::<String>()?;
    Ok((owner, changes))
}

async fn property(conn: &Connection, owner: &str, iface: &str, key: &str) -> Result<u32, Failure> {
    let value: OwnedValue = conn
        .call_method(
            Some(owner),
            PATH,
            Some("org.freedesktop.DBus.Properties"),
            "Get",
            &(iface, key),
        )
        .await?
        .body()
        .deserialize()?;
    u32::try_from(value).map_err(|_| Failure::InvalidReply)
}

fn token() -> String {
    format!("ghost_{}", uuid::Uuid::new_v4().simple())
}

// One atomic claim for the complete set, in the same order as floating::capture.
// Six hyphenated UUIDs fit within a 255-byte bus name. Never publish arbitrary
// portal strings, source labels, node IDs or session handles.
fn capture_name<'a>(mappings: impl Iterator<Item = Option<&'a str>>) -> Option<String> {
    let mut ids = Vec::new();
    for mapping in mappings {
        let id = mapping?;
        let uuid = uuid::Uuid::try_parse(id).ok()?;
        if ids.len() == 6 || uuid.is_nil() || uuid.to_string() != id || ids.contains(&id) {
            return None;
        }
        ids.push(id);
    }
    ids.sort_unstable();
    (!ids.is_empty()).then(|| format!("dev.heka.Ghost.Capture.m{}", ids.join("_")))
}

/// Best effort. The private portal connection drops the claim on session loss.
pub(super) async fn announce(session: &Session) {
    if !session.capabilities().screen {
        return;
    }
    let Some(desktop) = session.remote_desktop() else {
        return;
    };
    let sources = session.sources();
    let Some(name) = capture_name(sources.iter().map(|s| s.mapping_id.as_deref())) else {
        return;
    };
    let _ = timeout(Duration::from_millis(200), async {
        let bus = zbus::fdo::DBusProxy::new(&desktop.connection).await.ok()?;
        bus.request_name(
            name.try_into().ok()?,
            zbus::fdo::RequestNameFlags::DoNotQueue.into(),
        )
        .await
        .ok()
    })
    .await;
}

pub(super) async fn connect()
-> Result<(impl Portal, impl Future<Output = Failure> + Send + 'static), Failure> {
    // Only the Response signal can take the long chooser budget.
    let conn = zbus::connection::Builder::session()?
        .method_timeout(super::QUIET)
        .build()
        .await?;
    let (saver, mut saver_lost) = monitor_owner(&conn, SHIELD).await?;
    let mut lock = signal(&conn, &saver, SAVER_PATH, SAVER, "ActiveChanged").await?;
    let locked: bool = conn
        .call_method(
            Some(saver.as_str()),
            SAVER_PATH,
            Some(SAVER),
            "GetActive",
            &(),
        )
        .await?
        .body()
        .deserialize()?;
    if locked {
        return Err(Failure::Locked);
    }

    // Register before any other portal call so persistence belongs to Ghost.
    // Like the F9 connection, tolerate a host without the registry.
    let registration = conn
        .call_method(
            Some(DESKTOP),
            PATH,
            Some("org.freedesktop.host.portal.Registry"),
            "Register",
            &(ghost_desktop_platform::portal::APP_ID, Options::new()),
        )
        .await;
    let (destination, mut portal_lost) = monitor_owner(&conn, DESKTOP).await?;
    if let Ok(reply) = registration
        && reply.header().sender().map(|s| s.as_str()) != Some(destination.as_str())
    {
        return Err(Failure::ServiceLost);
    }
    if property(&conn, &destination, RD, "version").await? < 2
        || property(&conn, &destination, SC, "version").await? < 5
    {
        return Err(Failure::Unsupported);
    }
    let available = (
        property(&conn, &destination, RD, "AvailableDeviceTypes").await?,
        property(&conn, &destination, SC, "AvailableSourceTypes").await?,
    );
    let sender = conn
        .unique_name()
        .ok_or(Failure::Unavailable)?
        .as_str()
        .trim_start_matches(':')
        .replace('.', "_");
    let session_token = token();
    let path = format!("{PATH}/session/{sender}/{session_token}");
    let mut closed = signal(&conn, &destination, &path, SESSION, "Closed").await?;
    let handle = OwnedObjectPath::try_from(path).map_err(|_| Failure::InvalidReply)?;
    let bus = Bus {
        desktop: RemoteDesktop {
            connection: conn,
            destination,
            handle,
        },
        sender,
        session_token,
        available,
        pending: None,
    };
    let lost = async move {
        loop {
            tokio::select! {
                _ = portal_lost.next() => return Failure::ServiceLost,
                _ = saver_lost.next() => return Failure::ServiceLost,
                event = closed.next() => return match event {
                    Some(Ok(_)) => Failure::Closed,
                    _ => Failure::ServiceLost,
                },
                event = lock.next() => match event {
                    Some(Ok(msg)) => match msg.body().deserialize::<bool>() {
                        Ok(false) => continue,
                        Ok(true) => return Failure::Locked,
                        Err(_) => return Failure::InvalidReply,
                    },
                    _ => return Failure::ServiceLost,
                }
            }
        }
    };
    Ok((bus, lost))
}

impl Portal for Bus {
    fn available(&self) -> (u32, u32) {
        self.available
    }

    async fn request(
        &mut self,
        step: Step,
        mut options: Options<'_>,
    ) -> Result<(u32, Results), Failure> {
        let d = &self.desktop;
        let conn = &d.connection;
        let dest = Some(d.destination.as_str());
        let token = token();
        let path = format!("{PATH}/request/{}/{token}", self.sender);
        let mut responses = signal(conn, &d.destination, &path, REQUEST, "Response").await?;
        self.pending = Some(path.clone());
        options.insert("handle_token", Value::from(token));
        let reply = match step {
            Step::CreateSession => {
                options.insert(
                    "session_handle_token",
                    Value::from(self.session_token.clone()),
                );
                conn.call_method(dest, PATH, Some(RD), "CreateSession", &(options,))
                    .await?
            }
            Step::SelectDevices => {
                conn.call_method(dest, PATH, Some(RD), "SelectDevices", &(&d.handle, options))
                    .await?
            }
            Step::SelectSources => {
                conn.call_method(dest, PATH, Some(SC), "SelectSources", &(&d.handle, options))
                    .await?
            }
            Step::Start => {
                conn.call_method(dest, PATH, Some(RD), "Start", &(&d.handle, "", options))
                    .await?
            }
        };
        let request: OwnedObjectPath = reply.body().deserialize()?;
        if request.as_str() != path {
            return Err(Failure::InvalidReply);
        }
        let msg = responses.next().await.ok_or(Failure::ServiceLost)??;
        self.pending = None;
        let (code, results): (u32, Results) = msg.body().deserialize()?;
        if step == Step::CreateSession && code == 0 {
            // The portal specifies a string here for historical reasons.
            let value = results.get("session_handle").ok_or(Failure::InvalidReply)?;
            if <&str>::try_from(value).ok() != Some(d.handle.as_str())
                && <&zvariant::ObjectPath<'_>>::try_from(value)
                    .ok()
                    .map(|p| p.as_str())
                    != Some(d.handle.as_str())
            {
                return Err(Failure::InvalidReply);
            }
        }
        Ok((code, results))
    }

    async fn pipewire(&mut self) -> Result<OwnedFd, Failure> {
        let d = &self.desktop;
        let reply = d
            .connection
            .call_method(
                Some(d.destination.as_str()),
                PATH,
                Some(SC),
                "OpenPipeWireRemote",
                &(&d.handle, Options::new()),
            )
            .await
            .map_err(|e| match e {
                zbus::Error::MethodError(name, _, _)
                    if name.ends_with(".NameHasNoOwner") || name.ends_with(".ServiceUnknown") =>
                {
                    Failure::ServiceLost
                }
                zbus::Error::MethodError(..) => Failure::PipeWire,
                _ => Failure::ServiceLost,
            })?;
        reply
            .body()
            .deserialize::<zvariant::OwnedFd>()
            .map(Into::into)
            .map_err(|_| Failure::PipeWire)
    }

    fn input(&self) -> Option<RemoteDesktop> {
        Some(self.desktop.clone())
    }

    async fn close(self) {
        // Each Close gets its own budget. A hung Request must not prevent
        // Session.Close or disconnecting the private connection.
        let d = self.desktop;
        let budget = Duration::from_millis(200);
        if let Some(path) = self.pending {
            let _ = timeout(
                budget,
                d.connection.call_method(
                    Some(d.destination.as_str()),
                    path.as_str(),
                    Some(REQUEST),
                    "Close",
                    &(),
                ),
            )
            .await;
        }
        let _ = timeout(
            budget,
            d.connection.call_method(
                Some(d.destination.as_str()),
                d.handle.as_str(),
                Some(SESSION),
                "Close",
                &(),
            ),
        )
        .await;
        let _ = timeout(budget, d.connection.close()).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_complete_distinct_uuid_sets_become_bus_names() {
        let a = "12345678-1234-4234-8234-123456789abc";
        let b = "87654321-1234-4234-8234-123456789abc";
        assert_eq!(
            capture_name([Some(a)].into_iter()),
            Some(format!("dev.heka.Ghost.Capture.m{a}"))
        );
        assert_eq!(
            capture_name([Some(b), Some(a)].into_iter()),
            Some(format!("dev.heka.Ghost.Capture.m{a}_{b}"))
        );
        for mappings in [
            vec![],
            vec![Some(a), None],
            vec![Some(a), Some(a)],
            vec![Some("00000000-0000-0000-0000-000000000000")],
            vec![Some("private text")],
        ] {
            assert_eq!(capture_name(mappings.iter().copied()), None, "{mappings:?}");
        }
        let ids: Vec<_> = (1..=7)
            .map(|n| uuid::Uuid::from_u128(n).to_string())
            .collect();
        let mappings = ids.iter().map(|s| Some(s.as_str()));
        let max = capture_name(mappings.clone().take(6)).unwrap();
        assert!(zbus::names::WellKnownName::try_from(max).is_ok());
        assert!(capture_name(mappings).is_none());
    }
}
