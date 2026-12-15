//! One continuously drained stream on the worker's private connection. Coalesce
//! signals into a generation. Never decode text-change payloads or queue trees.

use futures::StreamExt;
use tokio::{sync::watch, task::JoinHandle};
use zbus::{
    Connection, MatchRule, MessageStream,
    fdo::DBusProxy,
    message::{Sequence, Type},
};

use super::{Failure, REGISTRY};

const OBJECT: &str = "org.a11y.atspi.Event.Object";
const WINDOW: &str = "org.a11y.atspi.Event.Window";
const FOCUS: &str = "org.a11y.atspi.Event.Focus";

const OBJECT_EVENTS: &[&str] = &[
    "StateChanged",
    "PropertyChange",
    "TextChanged",
    "ChildrenChanged",
    "BoundsChanged",
    "ActiveDescendantChanged",
    "SelectionChanged",
    "TextSelectionChanged",
    "TextCaretMoved",
];

fn invalidates(interface: &str, member: &str) -> bool {
    matches!(interface, WINDOW | FOCUS) || (interface == OBJECT && OBJECT_EVENTS.contains(&member))
}

pub(super) struct Events {
    owner: String,
    progress: watch::Receiver<(Sequence, u64)>,
    reader: JoinHandle<()>,
}

impl Drop for Events {
    fn drop(&mut self) {
        // Closing the dedicated connection also retires the registry listeners.
        self.reader.abort();
    }
}

impl Events {
    pub async fn listen(conn: &Connection) -> Result<Self, Failure> {
        let dbus = DBusProxy::new(conn)
            .await
            .map_err(|_| Failure::Unavailable)?;
        for interface in [OBJECT, WINDOW, FOCUS] {
            let rule = MatchRule::builder()
                .msg_type(Type::Signal)
                .interface(interface)
                .map_err(|_| Failure::Unavailable)?
                .build();
            dbus.add_match_rule(rule)
                .await
                .map_err(|_| Failure::Unavailable)?;
        }

        let mut stream = MessageStream::from(conn);
        let (tx, progress) = watch::channel((Sequence::default(), 0));
        let reader = tokio::spawn(async move {
            let mut generation = 0u64;
            while let Some(Ok(msg)) = stream.next().await {
                if msg.message_type() == Type::Signal {
                    let h = msg.header();
                    if let (Some(interface), Some(member)) = (h.interface(), h.member())
                        && invalidates(interface.as_str(), member.as_str())
                    {
                        generation += 1;
                    }
                }
                if tx.send((msg.recv_position(), generation)).is_err() {
                    break;
                }
            }
        });
        // Construct before awaiting registration so cancellation drops the reader.
        let mut events = Self {
            owner: String::new(),
            progress,
            reader,
        };
        let objects = OBJECT_EVENTS
            .iter()
            .map(|member| format!("Object:{member}"));
        for event in [String::from("Window"), String::from("Focus")]
            .into_iter()
            .chain(objects)
        {
            let reply = conn
                .call_method(
                    Some(REGISTRY),
                    "/org/a11y/atspi/registry",
                    Some(REGISTRY),
                    "RegisterEvent",
                    &(event, Vec::<&str>::new(), ""),
                )
                .await
                .map_err(|_| Failure::Unavailable)?;
            let header = reply.header();
            let sender = header.sender().ok_or(Failure::Unavailable)?.as_str();
            if events.owner.is_empty() {
                events.owner = sender.to_owned();
            } else if events.owner != sender {
                return Err(Failure::Unavailable);
            }
        }
        Ok(events)
    }

    pub fn generation(&self) -> u64 {
        self.progress.borrow().1
    }

    /// A method reply can wake its caller before the event reader has run.
    /// Wait through a round trip on the same socket before trusting the scan.
    pub async fn check(&mut self, conn: &Connection, expected: u64) -> Result<(), Failure> {
        let reply = conn
            .call_method(
                Some("org.freedesktop.DBus"),
                "/org/freedesktop/DBus",
                Some("org.freedesktop.DBus"),
                "GetNameOwner",
                &(REGISTRY,),
            )
            .await
            .map_err(|_| Failure::Unavailable)?;
        let owner: String = reply
            .body()
            .deserialize()
            .map_err(|_| Failure::Unavailable)?;
        if owner != self.owner {
            return Err(Failure::Unavailable);
        }
        let latest = self
            .progress
            .wait_for(|(seq, _)| *seq >= reply.recv_position())
            .await
            .map_err(|_| Failure::Unavailable)?;
        if latest.1 != expected {
            return Err(Failure::Changed);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalidation_uses_headers_only() {
        for member in [
            "StateChanged",
            "PropertyChange",
            "ChildrenChanged",
            "BoundsChanged",
            "TextChanged",
        ] {
            assert!(invalidates(OBJECT, member), "{member}");
        }
        assert!(invalidates(FOCUS, "Focus"));
        assert!(invalidates(WINDOW, "Deactivate"));
        assert!(!invalidates("org.freedesktop.DBus", "NameAcquired"));
    }
}
