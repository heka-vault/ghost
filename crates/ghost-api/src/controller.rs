//! What the daemon lets the API mutate. Every method is safe to call at any time;
//! [`Unavailable`] is the default double when no daemon backs the router (schema export,
//! tests).

use std::collections::BTreeMap;

use async_trait::async_trait;

#[async_trait]
pub trait Controller: Send + Sync {
    /// Apply settings that can take effect without a restart; returns the keys applied live.
    fn apply_settings(&self, values: &BTreeMap<String, Option<String>>) -> Vec<String>;

    /// Notify the daemon that the password vault was unlocked or updated.
    async fn passwords_opened(&self);
}

/// A controller with nothing behind it (for schema export and unit tests).
#[derive(Debug, Default, Clone, Copy)]
pub struct Unavailable;

#[async_trait]
impl Controller for Unavailable {
    fn apply_settings(&self, _values: &BTreeMap<String, Option<String>>) -> Vec<String> {
        Vec::new()
    }

    async fn passwords_opened(&self) {}
}
