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
    "VisibleDataChanged",
    "ActiveDescendantChanged",
    "SelectionChanged",
    "TextSelectionChanged",
    "TextCaretMoved",
];

fn invalidates(interface: &str, member: &str, sender: Option<&str>, app: Option<&str>) -> bool {
    matches!(interface, WINDOW | FOCUS)
        || (interface == OBJECT
            && OBJECT_EVENTS.contains(&member)
            && (sender.is_none() || app.is_none() || sender == app))
}

pub(super) struct Events {
    owner: String,
    objects: watch::Sender<Option<String>>,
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
        let (objects, scope) = watch::channel(None::<String>);
        let reader = tokio::spawn(async move {
            let mut generation = 0u64;
            while let Some(Ok(msg)) = stream.next().await {
                if msg.message_type() == Type::Signal {
                    let h = msg.header();
                    if let (Some(interface), Some(member)) = (h.interface(), h.member())
                        && invalidates(
                            interface.as_str(),
                            member.as_str(),
                            h.sender().map(|name| name.as_str()),
                            scope.borrow().as_deref(),
                        )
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
            objects,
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

    // Shell exposes the new labels as accessibility objects. Their creation
    // and destruction would retire the menu itself. Scope only object events
    // to the observed app. Focus and window events stay global.
    pub fn scope_objects(&self, app: &str) {
        self.objects.send_replace(Some(app.to_owned()));
    }

    /// A scan outside the scoped app cannot establish a stable observation.
    /// Restore all senders and require a fresh scan before using that tree.
    pub fn reset_if_other(&self, app: &str) -> bool {
        self.objects.send_if_modified(|scope| {
            if scope.as_deref().is_some_and(|owner| owner != app) {
                *scope = None;
                true
            } else {
                false
            }
        })
    }

    pub fn generation(&self) -> u64 {
        self.progress.borrow().1
    }

    /// Keep a displayed overlay tied to this observation even when the worker
    /// is idle. A closed stream (including backend teardown) also invalidates it.
    pub fn changed_since(&self, epoch: u64) -> impl Future<Output = ()> + Send + 'static + use<> {
        let mut progress = self.progress.clone();
        async move {
            let _ = progress
                .wait_for(|(_, generation)| *generation != epoch)
                .await;
        }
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

    #[tokio::test]
    async fn idle_overlay_retires_on_change_or_connection_loss() {
        let (tx, progress) = watch::channel((Sequence::default(), 7));
        let (objects, _scope) = watch::channel(None);
        let events = Events {
            owner: String::new(),
            objects,
            progress,
            reader: tokio::spawn(std::future::pending()),
        };
        events.scope_objects("editor");
        assert!(!events.reset_if_other("editor"));
        assert!(events.reset_if_other("other"));
        assert!(!events.reset_if_other("editor"));
        let mut changed = Box::pin(events.changed_since(7));
        assert!(futures::poll!(&mut changed).is_pending());
        tx.send_replace((Sequence::default(), 8));
        assert!(futures::poll!(&mut changed).is_ready());
        let mut disconnected = Box::pin(events.changed_since(8));
        assert!(futures::poll!(&mut disconnected).is_pending());
        drop(tx);
        assert!(futures::poll!(&mut disconnected).is_ready());
    }

    #[test]
    fn invalidation_uses_headers_only() {
        for member in [
            "StateChanged",
            "PropertyChange",
            "ChildrenChanged",
            "BoundsChanged",
            "VisibleDataChanged",
            "TextChanged",
        ] {
            assert!(
                invalidates(OBJECT, member, Some("editor"), Some("editor")),
                "{member}"
            );
            assert!(invalidates(OBJECT, member, Some("other"), None), "{member}");
            assert!(
                !invalidates(OBJECT, member, Some("shell"), Some("editor")),
                "{member}"
            );
        }
        assert!(invalidates(FOCUS, "Focus", Some("other"), Some("editor")));
        assert!(invalidates(
            WINDOW,
            "Deactivate",
            Some("other"),
            Some("editor")
        ));
        assert!(!invalidates(
            "org.freedesktop.DBus",
            "NameAcquired",
            None,
            None
        ));
    }
}
