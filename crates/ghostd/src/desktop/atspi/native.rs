//! The Action index is local to a single enumeration. GetActions can return
//! localized names and omit disabled entries, so use the indexed identifiers.

use std::collections::BTreeSet;

use tokio::time::timeout;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Type};

use super::{Bus, Candidate, Failure, Node, Tree, id, state::*, tree::Entry};
use crate::dictation::focus::{ACCESSIBLE, CALL_WAIT};

const ACTION: &str = "org.a11y.atspi.Action";
const LABEL_FOR: u32 = 1;
type Relations = Vec<(u32, Vec<(String, OwnedObjectPath)>)>;

pub(in crate::desktop) async fn request<R: serde::de::DeserializeOwned + Type>(
    bus: &Bus,
    node: &Node,
    interface: &str,
    method: &str,
    body: &(impl serde::Serialize + Type),
) -> Result<R, Failure> {
    let reply = timeout(
        CALL_WAIT,
        bus.0.call_method(
            Some(node.bus.as_str()),
            node.path.as_str(),
            Some(interface),
            method,
            body,
        ),
    )
    .await
    .map_err(|_| Failure::Limit)?
    .map_err(|_| Failure::Changed)?;
    if reply.body().len() > 128 * 1024 {
        return Err(Failure::Limit);
    }
    reply.body().deserialize().map_err(|_| Failure::Changed)
}

/// Window-relative logical pixels. Screen coordinates can be (0, 0) for
/// every control on Wayland. An unsupported Component has no visual anchor.
pub(in crate::desktop) async fn bounds(bus: &Bus, node: &Node) -> Option<[i32; 4]> {
    let (x, y, width, height): (i32, i32, i32, i32) = request(
        bus,
        node,
        "org.a11y.atspi.Component",
        "GetExtents",
        &(1u32,),
    )
    .await
    .ok()?;
    Some([x, y, width, height])
}

pub(in crate::desktop) async fn property(
    bus: &Bus,
    node: &Node,
    interface: &str,
    name: &str,
) -> Result<OwnedValue, Failure> {
    request(
        bus,
        node,
        "org.freedesktop.DBus.Properties",
        "Get",
        &(interface, name),
    )
    .await
}

async fn actions(bus: &Bus, node: &Node) -> Result<Vec<String>, Failure> {
    let count = i32::try_from(property(bus, node, ACTION, "NActions").await?)
        .map_err(|_| Failure::Changed)?;
    if !(0..=32).contains(&count) {
        return Err(Failure::Limit);
    }
    let mut names = Vec::new();
    for index in 0..count {
        let name: String = request(bus, node, ACTION, "GetName", &(index,)).await?;
        if name.len() > 128 {
            return Err(Failure::Limit);
        }
        names.push(name);
    }
    Ok(names)
}

fn index(names: &[String], verb: &str) -> Option<i32> {
    let mut matches = names.iter().enumerate().filter(|(_, n)| *n == verb);
    let (i, _) = matches.next()?;
    (!verb.trim().is_empty() && matches.next().is_none()).then_some(i as i32)
}

pub(super) async fn resolve(bus: &Bus, node: &Node, verb: &str) -> Result<i32, Failure> {
    index(&actions(bus, node).await?, verb).ok_or(Failure::Changed)
}

pub(super) async fn invoke(bus: &Bus, node: &Node, index: i32) -> Result<bool, Failure> {
    request(bus, node, ACTION, "DoAction", &(index,)).await
}

fn label_for(relations: Relations, app: &str) -> Option<String> {
    let mut targets = relations
        .into_iter()
        .filter(|(kind, _)| *kind == LABEL_FOR)
        .flat_map(|(_, refs)| refs);
    let (bus, path) = targets.next()?;
    (bus == app && targets.next().is_none()).then(|| format!("{bus}{path}"))
}

pub(super) async fn describe(
    bus: &Bus,
    e: &Entry,
    modal: Option<String>,
) -> Result<Candidate, Failure> {
    let node = &e.node;
    let mut role: String = bus
        .call(node, "GetRoleName")
        .await
        .ok_or(Failure::Changed)?;
    if role == "push button" {
        role = "button".into();
    }
    let name = String::try_from(property(bus, node, ACCESSIBLE, "Name").await?)
        .map_err(|_| Failure::Changed)?;
    if name.len() > 4096 || role.len() > 128 || role.is_empty() {
        return Err(Failure::Limit);
    }
    let label_for = if role == "label" {
        let relations = request(bus, node, ACCESSIBLE, "GetRelationSet", &()).await?;
        label_for(relations, &node.bus)
    } else {
        None
    };
    // SENSITIVE is the AT-SPI state for user interaction. GTK 4 does
    // not also set ENABLED. Busy controls are temporarily unavailable.
    let enabled = e.states.has(SENSITIVE) && !e.states.has(BUSY);
    let mut verbs = BTreeSet::new();
    if enabled
        && bus
            .interfaces(node)
            .await
            .ok_or(Failure::Changed)?
            .iter()
            .any(|i| i == ACTION)
    {
        let names = actions(bus, node).await?;
        for name in &names {
            if index(&names, name).is_some() {
                verbs.insert(name.clone());
            }
        }
    }
    Ok(Candidate {
        object: id(node),
        modal,
        name,
        role,
        verbs,
        visible: true,
        enabled,
        label_for,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn action_requires_one_exact_nonempty_name_at_its_current_index() {
        let verbs = ["copy", "click", "copy", ""].map(String::from);
        for (verb, expected) in [
            ("click", Some(1)),
            ("copy", None),
            ("", None),
            ("Click", None),
            ("open", None),
        ] {
            assert_eq!(index(&verbs, verb), expected, "{verb:?}");
        }
    }

    #[test]
    fn relation_must_name_a_single_control_in_this_application() {
        let target = (
            ":1.2".to_owned(),
            OwnedObjectPath::try_from("/field").unwrap(),
        );
        for (kind, count, app, expected) in [
            (1, 1, ":1.2", Some(":1.2/field")),
            (2, 1, ":1.2", None),
            (1, 2, ":1.2", None),
            (1, 1, ":1.3", None),
        ] {
            assert_eq!(
                label_for(vec![(kind, vec![target.clone(); count])], app).as_deref(),
                expected,
                "{kind} {count} {app}"
            );
        }
    }
}
