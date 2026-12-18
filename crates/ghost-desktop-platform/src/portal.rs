//! Portal grant & session contract shared between the daemon's portal owner
//! and platform consumers (`input`, `pointer`).

use std::future::Future;

use serde::{Deserialize, Serialize};
use zbus::zvariant::OwnedObjectPath;

/// The app id the portals know Ghost by: the installed `.desktop` file's name.
pub const APP_ID: &str = "heka-ghost-desktop";
/// Typing's restore token in the vault.
pub const TYPING_TOKEN: &str = "GHOST_DICTATION_TYPING";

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

/// Minimal session interface required by [`crate::input::EisInput::connect`].
pub trait SessionHandle: Send + Sync + 'static {
    fn remote_desktop(&self) -> Option<RemoteDesktop>;
    fn capabilities(&self) -> Capabilities;
    fn sources(&self) -> Vec<Source>;
    fn wait_ended(&self) -> impl Future<Output = ()> + Send;
}
