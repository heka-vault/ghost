//! Persistent link store for the single explicitly linked T3 Code thread.
//!
//! Stores **only** schema version, stable identifiers (`environment_id`, `project_id`,
//! `thread_id`), and `linked_at` in a private `0600` JSON file written atomically via
//! temp-file + `sync_all` + `rename`.
//!
//! No private content (no thread titles, prompts, messages, replies, or auth tokens) is ever
//! written to this file.

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tracing::info;
use uuid::Uuid;

use super::types::{T3Error, ThreadLink};

/// Current on-disk schema version for the persistent T3 thread link file.
pub const LINK_SCHEMA_VERSION: u32 = 1;

/// Default filename under Ghost's data directory for the linked T3 thread.
pub const DEFAULT_LINK_FILENAME: &str = "t3-link.json";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct PersistedLinkV1 {
    version: u32,
    environment_id: String,
    project_id: String,
    thread_id: String,
    linked_at: DateTime<Utc>,
}

/// File-backed store for Ghost's single explicitly linked T3 Code thread.
///
/// The link persists across restarts until the operator explicitly switches or clears it.
/// Corrupt or tampered link files return [`T3Error::InvalidLinkState`] rather than silently
/// resetting or falling back to another thread.
#[derive(Debug, Clone)]
pub struct LinkStore {
    path: PathBuf,
}

impl LinkStore {
    /// Creates a store backed by the given file path.
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }

    /// Creates a store at `<data_dir>/t3-link.json`.
    pub fn in_dir(data_dir: &Path) -> Self {
        Self::new(data_dir.join(DEFAULT_LINK_FILENAME))
    }

    /// Returns the file path backing this link store.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Loads and validates the persisted link.
    ///
    /// - Returns `Ok(None)` when no link file exists yet.
    /// - Refuses symlinks, unknown schema versions, unexpected fields, or invalid identifiers
    ///   with [`T3Error::InvalidLinkState`].
    pub fn load(&self) -> Result<Option<ThreadLink>, T3Error> {
        let meta = match fs::symlink_metadata(&self.path) {
            Ok(meta) => meta,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(T3Error::LinkStoreIo(e)),
        };

        if meta.file_type().is_symlink() {
            return Err(T3Error::InvalidLinkState {
                reason: "link file must not be a symlink".to_string(),
            });
        }
        if !meta.file_type().is_file() {
            return Err(T3Error::InvalidLinkState {
                reason: "link path is not a regular file".to_string(),
            });
        }

        let raw = fs::read_to_string(&self.path).map_err(T3Error::LinkStoreIo)?;
        let stored: PersistedLinkV1 =
            serde_json::from_str(&raw).map_err(|_| T3Error::InvalidLinkState {
                reason: "link file is not valid schema JSON".to_string(),
            })?;

        if stored.version != LINK_SCHEMA_VERSION {
            return Err(T3Error::InvalidLinkState {
                reason: format!("unsupported link schema version {}", stored.version),
            });
        }

        let link = ThreadLink {
            environment_id: stored.environment_id,
            project_id: stored.project_id,
            thread_id: stored.thread_id,
            linked_at: stored.linked_at,
        };
        link.validate()?;
        Ok(Some(link))
    }

    /// Validates and atomically persists `link` with mode `0600`.
    pub fn save(&self, link: &ThreadLink) -> Result<(), T3Error> {
        link.validate()?;

        if let Some(parent) = self.path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(parent)
                .map_err(T3Error::LinkStoreIo)?;
        }

        // Refuse overwriting a symlink at the destination path.
        match fs::symlink_metadata(&self.path) {
            Ok(meta) if meta.file_type().is_symlink() => {
                return Err(T3Error::InvalidLinkState {
                    reason: "refusing to write link file through a symlink".to_string(),
                });
            }
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(T3Error::LinkStoreIo(e)),
        }

        let payload = PersistedLinkV1 {
            version: LINK_SCHEMA_VERSION,
            environment_id: link.environment_id.clone(),
            project_id: link.project_id.clone(),
            thread_id: link.thread_id.clone(),
            linked_at: link.linked_at,
        };
        let mut encoded =
            serde_json::to_vec_pretty(&payload).map_err(|_| T3Error::InvalidLinkState {
                reason: "failed to serialize link state".to_string(),
            })?;
        encoded.push(b'\n');

        let tmp_name = format!(
            ".{}.tmp.{}",
            self.path
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or("t3-link"),
            Uuid::new_v4()
        );
        let tmp_path = self.path.with_file_name(tmp_name);

        let write_result = (|| -> std::io::Result<()> {
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&tmp_path)?;
            file.write_all(&encoded)?;
            file.sync_all()?;
            drop(file);
            fs::rename(&tmp_path, &self.path)?;
            Ok(())
        })();

        if let Err(err) = write_result {
            let _ = fs::remove_file(&tmp_path);
            return Err(T3Error::LinkStoreIo(err));
        }

        info!(
            environment_id = %link.environment_id,
            project_id = %link.project_id,
            thread_id = %link.thread_id,
            "t3: saved explicit thread link"
        );
        Ok(())
    }

    /// Removes the persisted link if present. Returns `true` if a link existed and was removed.
    pub fn clear(&self) -> Result<bool, T3Error> {
        match fs::symlink_metadata(&self.path) {
            Ok(meta) if meta.file_type().is_symlink() => {
                return Err(T3Error::InvalidLinkState {
                    reason: "refusing to remove symlink at link path".to_string(),
                });
            }
            Ok(_) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
            Err(e) => return Err(T3Error::LinkStoreIo(e)),
        }

        match fs::remove_file(&self.path) {
            Ok(()) => {
                info!("t3: cleared thread link");
                Ok(true)
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
            Err(e) => Err(T3Error::LinkStoreIo(e)),
        }
    }
}
