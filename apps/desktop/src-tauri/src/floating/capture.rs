//! Is the screen being shared or recorded? The operator's sharing preference
//! applies to the floating room and the speech bubble (ADR 0059).
//!
//! On GNOME every capture of the screen goes through mutter's screen-cast service: a share
//! through the desktop portal (a browser's meeting, OBS), GNOME's own recorder, and remote
//! desktop. Mutter makes one D-Bus object per session under
//! `/org/gnome/Mutter/ScreenCast/Session` (and `/org/gnome/Mutter/RemoteDesktop/Session`), and
//! those paths can be introspected by any client on the session bus: a child node is a
//! session. Poll every two seconds. Ignore only a proven match for the desktop
//! worker's own combined grant (ADR 0082).
//!
//! What it cannot see: a client that grabs XWayland's own pixels (`ffmpeg -f x11grab`), and
//! any other desktop's capture. There the operator turns the floating room off from the tray.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tokio::time::{Instant, timeout_at};
use zbus::fdo::DBusProxy;
use zbus::names::OwnedUniqueName;
use zbus::zvariant::{OwnedValue, Type};

pub const SCREEN_CAST: (&str, &str) = (
    "org.gnome.Mutter.ScreenCast",
    "/org/gnome/Mutter/ScreenCast/Session",
);
pub const REMOTE_DESKTOP: (&str, &str) = (
    "org.gnome.Mutter.RemoteDesktop",
    "/org/gnome/Mutter/RemoteDesktop/Session",
);

/// How often to look while the floating room is on.
pub const EVERY: Duration = Duration::from_secs(2);
const STREAMS: (&str, &str) = (SCREEN_CAST.0, "/org/gnome/Mutter/ScreenCast/Stream");

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Capture {
    /// A capture we cannot attribute exclusively to our own worker.
    Yes,
    No,
    /// This desktop doesn't say (not GNOME, or no session bus).
    Unknown,
}

/// The child nodes of an introspection document: one per live session.
pub fn sessions(xml: &str) -> usize {
    // `<node>` is the object itself; its children are `<node name="u3"/>`. Interfaces and
    // their members never use the element name `node`.
    xml.match_indices("<node")
        .filter(|(i, _)| {
            let rest = &xml[i + 5..];
            rest.trim_start().starts_with("name=")
        })
        .count()
}

/// Both services' answers together: any session is a capture; nothing answering is unknown.
pub fn combine(answers: &[Option<usize>]) -> Capture {
    if answers.iter().any(|a| matches!(a, Some(n) if *n > 0)) {
        Capture::Yes
    } else if answers.iter().any(Option::is_some) {
        Capture::No
    } else {
        Capture::Unknown
    }
}

// Only exempt the simple directory shape emitted by GDBus. An unfamiliar
// child or a truncated document must never silently drop a viewer.
fn children(xml: &str) -> Option<Vec<&str>> {
    let (header, body) = xml.split_once("<node>")?;
    if header.contains("<node") {
        return None;
    }
    let mut body = body.trim().strip_suffix("</node>")?.trim();
    let mut nodes = Vec::new();
    while !body.is_empty() {
        let (name, rest) = body.strip_prefix("<node name=\"")?.split_once("\"/>")?;
        let number = name.strip_prefix('u')?;
        if nodes.len() == 6
            || number.is_empty()
            || !number.bytes().all(|b| b.is_ascii_digit())
            || nodes.contains(&name)
        {
            return None;
        }
        nodes.push(name);
        body = rest.trim_start();
    }
    Some(nodes)
}

trait Bus {
    async fn introspect(&self, service: (&str, &str)) -> Option<String>;
    async fn parameters(&self, stream: &str) -> Option<OwnedValue>;
    async fn owner(&self, name: &str) -> Option<OwnedUniqueName>;
    async fn executable(&self, owner: &OwnedUniqueName) -> Option<PathBuf>;
}

impl Bus for zbus::Connection {
    async fn introspect(&self, (dest, path): (&str, &str)) -> Option<String> {
        let reply = self
            .call_method(
                Some(dest),
                path,
                Some("org.freedesktop.DBus.Introspectable"),
                "Introspect",
                &(),
            )
            .await
            .ok()?;
        reply.body().deserialize::<String>().ok()
    }

    async fn parameters(&self, stream: &str) -> Option<OwnedValue> {
        let path = format!("{}/{stream}", STREAMS.1);
        let reply = self
            .call_method(
                Some(STREAMS.0),
                path.as_str(),
                Some("org.freedesktop.DBus.Properties"),
                "Get",
                &("org.gnome.Mutter.ScreenCast.Stream", "Parameters"),
            )
            .await
            .ok()?;
        reply.body().deserialize().ok()
    }

    async fn owner(&self, name: &str) -> Option<OwnedUniqueName> {
        DBusProxy::new(self)
            .await
            .ok()?
            .get_name_owner(name.try_into().ok()?)
            .await
            .ok()
    }

    async fn executable(&self, owner: &OwnedUniqueName) -> Option<PathBuf> {
        let pid = DBusProxy::new(self)
            .await
            .ok()?
            .get_connection_unix_process_id(owner.into())
            .await
            .ok()?;
        std::fs::read_link(format!("/proc/{pid}/exe")).ok()
    }
}

fn mapping_id(value: OwnedValue) -> Option<String> {
    type Parameters = HashMap<String, OwnedValue>;
    if value.value_signature() != Parameters::SIGNATURE {
        return None;
    }
    let mut parameters = Parameters::try_from(value).ok()?;
    String::try_from(parameters.remove("mapping-id")?).ok()
}

// portal::native::announce owns one name for the entire sorted set of UUIDs.
// Fixed widths keep a single stream from masquerading as a set of streams.
async fn ours(bus: &impl Bus, cast: &str, remote: &str) -> Option<()> {
    if children(cast)?.len() != 1 || children(remote)?.len() != 1 {
        return None;
    }
    let streams = bus.introspect(STREAMS).await?;
    let mut ids = Vec::new();
    for stream in children(&streams)? {
        let id = mapping_id(bus.parameters(stream).await?)?;
        if id.len() != 36
            || !id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
            || ids.contains(&id)
        {
            return None;
        }
        ids.push(id);
    }
    if ids.is_empty() {
        return None;
    }
    ids.sort_unstable();
    let name = format!("dev.heka.Ghost.Capture.m{}", ids.join("_"));
    let owner = bus.owner(&name).await?;
    if bus.executable(&owner).await?.file_name()? != "ghostd" {
        return None;
    }
    // Reject churn during the lookup, including a new viewer, a stream
    // replacement, or loss of the worker connection. Never cache an exemption.
    let (c, r, s) = tokio::join!(
        bus.introspect(SCREEN_CAST),
        bus.introspect(REMOTE_DESKTOP),
        bus.introspect(STREAMS)
    );
    (c? == cast && r? == remote && s? == streams && bus.owner(&name).await? == owner).then_some(())
}

async fn detect(bus: &impl Bus) -> Capture {
    let (cast, remote) = tokio::join!(bus.introspect(SCREEN_CAST), bus.introspect(REMOTE_DESKTOP));
    if let (Some(c), Some(r)) = (&cast, &remote)
        && ours(bus, c, r).await.is_some()
    {
        return Capture::No;
    }
    combine(&[
        cast.as_deref().map(sessions),
        remote.as_deref().map(sessions),
    ])
}

/// Bound the entire poll, even if a service stalls during attribution.
pub async fn probe(conn: &zbus::Connection) -> Capture {
    bounded_probe(conn, Instant::now() + Duration::from_millis(400)).await
}

async fn bounded_probe(bus: &impl Bus, deadline: Instant) -> Capture {
    match timeout_at(deadline, detect(bus)).await {
        Ok(result) if Instant::now() < deadline => result,
        _ => Capture::Yes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // What mutter answers on GNOME Shell 50 with no session (read on the workstation,
    // 2026-11-12) and with two (the same document with the children mutter adds).
    const NONE: &str = r#"<!DOCTYPE node PUBLIC "-//freedesktop//DTD D-BUS Object Introspection 1.0//EN"
                      "http://www.freedesktop.org/standards/dbus/1.0/introspect.dtd">
<!-- GDBus 2.88.0 -->
<node>
</node>
"#;
    const TWO: &str = r#"<!DOCTYPE node PUBLIC "-//freedesktop//DTD D-BUS Object Introspection 1.0//EN"
                      "http://www.freedesktop.org/standards/dbus/1.0/introspect.dtd">
<!-- GDBus 2.88.0 -->
<node>
  <node name="u1"/>
  <node name="u2"/>
</node>
"#;
    const SESSION_ITSELF: &str = r#"<node>
  <interface name="org.gnome.Mutter.ScreenCast.Session">
    <method name="Start"/>
  </interface>
  <interface name="org.freedesktop.DBus.Introspectable">
    <method name="Introspect"><arg type="s" name="xml_data" direction="out"/></method>
  </interface>
</node>"#;

    #[test]
    fn a_child_node_is_a_session_any_session_is_a_capture_and_silence_is_unknown() {
        assert_eq!(sessions(NONE), 0);
        assert_eq!(sessions(TWO), 2);
        assert_eq!(sessions(SESSION_ITSELF), 0);
        assert_eq!(combine(&[Some(0), Some(0)]), Capture::No);
        assert_eq!(combine(&[Some(0), Some(1)]), Capture::Yes);
        assert_eq!(combine(&[None, Some(2)]), Capture::Yes);
        assert_eq!(combine(&[Some(0), None]), Capture::No);
        assert_eq!(combine(&[None, None]), Capture::Unknown);
    }

    const ONE: &str = r#"<node><node name="u1"/></node>"#;
    const A: &str = "12345678-1234-4234-8234-123456789abc";
    const B: &str = "87654321-1234-4234-8234-123456789abc";

    struct Fixture {
        cast: &'static str,
        remote: Option<&'static str>,
        streams: &'static str,
        second: Option<&'static str>,
        worker: Option<&'static str>,
        after: Option<&'static str>,
        joined: bool,
        checked: std::cell::Cell<bool>,
    }

    fn live() -> Fixture {
        Fixture {
            cast: ONE,
            remote: Some(ONE),
            streams: TWO,
            second: Some(A),
            worker: Some("/fixture/ghostd"),
            after: Some(":1.42"),
            joined: false,
            checked: std::cell::Cell::new(false),
        }
    }

    impl Bus for Fixture {
        async fn introspect(&self, service: (&str, &str)) -> Option<String> {
            match service {
                SCREEN_CAST if self.checked.get() && self.joined => Some(TWO.into()),
                SCREEN_CAST => Some(self.cast.into()),
                REMOTE_DESKTOP => self.remote.map(String::from),
                STREAMS => Some(self.streams.into()),
                _ => unreachable!(),
            }
        }

        async fn parameters(&self, stream: &str) -> Option<OwnedValue> {
            let mut fields = HashMap::<String, OwnedValue>::new();
            let id = if stream == "u1" { Some(B) } else { self.second };
            if let Some(id) = id {
                fields.insert("mapping-id".into(), zbus::zvariant::Str::from(id).into());
            }
            Some(fields.into())
        }

        async fn owner(&self, name: &str) -> Option<OwnedUniqueName> {
            if name != format!("dev.heka.Ghost.Capture.m{A}_{B}") {
                return None;
            }
            let owner = if self.checked.get() {
                self.after?
            } else {
                ":1.42"
            };
            Some(owner.try_into().unwrap())
        }

        async fn executable(&self, owner: &OwnedUniqueName) -> Option<PathBuf> {
            assert_eq!(owner.as_str(), ":1.42");
            self.checked.set(true);
            self.worker.map(PathBuf::from)
        }
    }

    #[tokio::test]
    async fn only_the_complete_live_worker_grant_is_exempt() {
        assert_eq!(detect(&live()).await, Capture::No);
        assert_eq!(bounded_probe(&live(), Instant::now()).await, Capture::Yes);
        type Change = fn(&mut Fixture);
        let cases: &[(&str, Change)] = &[
            ("another cast", |f| f.cast = TWO),
            ("another remote", |f| f.remote = Some(TWO)),
            ("missing service", |f| f.remote = None),
            ("no remote", |f| f.remote = Some(NONE)),
            ("no streams", |f| f.streams = NONE),
            ("partial set", |f| f.streams = ONE),
            ("unrecognized stream", |f| {
                f.streams = r#"<node><node name="unknown"/></node>"#
            }),
            ("missing mapping", |f| f.second = None),
            ("duplicate mapping", |f| f.second = Some(B)),
            ("unclaimed mapping", |f| {
                f.second = Some("aaaaaaaa-1234-4234-8234-123456789abc")
            }),
            ("other executable", |f| {
                f.worker = Some("/fixture/ghostd-other")
            }),
            ("missing executable", |f| f.worker = None),
            ("worker lost", |f| f.after = None),
            ("owner changed", |f| f.after = Some(":1.43")),
            ("viewer joined", |f| f.joined = true),
        ];
        for (case, change) in cases {
            let mut bus = live();
            change(&mut bus);
            assert_eq!(detect(&bus).await, Capture::Yes, "{case}");
        }
    }
}
