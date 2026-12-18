//! Text-only dictation history stored as a 0600 JSON file in `data_dir`.
//!
//! Zero audio is ever saved to disk, and protected/password-field dictations are never
//! recorded here. Auto-prunes expired entries on load, append, and retention change, and
//! caps total entries at [`HISTORY_MAX`] (500).

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};

use async_trait::async_trait;
use ghost_api::dictation::{
    DeliveryKind, DictationHistoryPort, HistoryEntry, HistoryRetention, HistoryView, StyleBucket,
    TidySource,
};
use ghost_api::error::ApiError;
use ghost_core::time::{Duration, OffsetDateTime};
use tracing::warn;

use super::desk::KeyDesk;
use super::{Reviewer, cleanup, review, snippets};
use crate::daemon::lock;

/// Maximum number of history entries retained on disk.
pub const HISTORY_MAX: usize = 500;
/// History filename inside `data_dir`.
pub const HISTORY_FILE: &str = "dictation-history.json";

/// Record input for a finished non-sensitive dictation.
#[derive(Debug, Clone)]
pub struct NewEntry {
    pub app_id: Option<String>,
    pub style_bucket: StyleBucket,
    pub raw_text: String,
    pub text: String,
    pub tidy_level: u8,
    pub tidy_source: TidySource,
    pub snippets_applied: Vec<String>,
    pub delivered_via: DeliveryKind,
}

/// Sink used by the dictation coordinator to record finished dictations.
pub trait HistorySink: Send + Sync {
    fn record(&self, entry: NewEntry);
}

/// No-op sink (default for unit tests that don't exercise history).
pub struct NoHistory;

impl HistorySink for NoHistory {
    fn record(&self, _entry: NewEntry) {}
}

/// Thread-safe, 0600-JSON-backed text-only dictation history store.
pub struct HistoryStore {
    path: Option<PathBuf>,
    entries: Mutex<Vec<HistoryEntry>>,
    retention: Mutex<HistoryRetention>,
}

impl HistoryStore {
    /// Load (and prune) history from `path` using initial `retention`.
    pub fn open(path: PathBuf, retention: HistoryRetention) -> Arc<Self> {
        let now = ghost_core::time::now();
        let mut entries = if retention == HistoryRetention::Off {
            Vec::new()
        } else {
            load_file(&path)
        };
        let before = entries.len();
        prune_entries(&mut entries, retention, now);
        let store = Arc::new(Self {
            path: Some(path),
            entries: Mutex::new(entries),
            retention: Mutex::new(retention),
        });
        if retention == HistoryRetention::Off {
            store.remove_file();
        } else if before != lock(&store.entries).len() {
            store.persist(&lock(&store.entries));
        }
        store
    }

    /// In-memory store with no disk path (for unit tests).
    #[cfg(test)]
    pub fn in_memory(retention: HistoryRetention) -> Arc<Self> {
        Arc::new(Self {
            path: None,
            entries: Mutex::new(Vec::new()),
            retention: Mutex::new(retention),
        })
    }

    pub fn retention(&self) -> HistoryRetention {
        *lock(&self.retention)
    }

    /// Update retention policy and immediately prune (or remove file when `Off`).
    pub fn set_retention(&self, retention: HistoryRetention) {
        self.set_retention_at(retention, ghost_core::time::now());
    }

    pub fn set_retention_at(&self, retention: HistoryRetention, now: OffsetDateTime) {
        *lock(&self.retention) = retention;
        let mut entries = lock(&self.entries);
        if retention == HistoryRetention::Off {
            entries.clear();
            drop(entries);
            self.remove_file();
            return;
        }
        prune_entries(&mut entries, retention, now);
        self.persist(&entries);
    }

    /// Append a new entry if retention is not `Off`.
    pub fn append(&self, entry: NewEntry) -> Option<HistoryEntry> {
        self.append_at(entry, ghost_core::time::now())
    }

    pub fn append_at(&self, entry: NewEntry, now: OffsetDateTime) -> Option<HistoryEntry> {
        let retention = self.retention();
        if retention == HistoryRetention::Off {
            return None;
        }
        if entry.text.trim().is_empty() && entry.raw_text.trim().is_empty() {
            return None;
        }
        let item = HistoryEntry {
            id: uuid::Uuid::new_v4().to_string(),
            created_at: now,
            app_id: entry.app_id,
            style_bucket: entry.style_bucket,
            raw_text: entry.raw_text,
            text: entry.text,
            tidy_level: entry.tidy_level.min(100),
            tidy_source: entry.tidy_source,
            snippets_applied: entry.snippets_applied,
            delivered_via: entry.delivered_via,
        };
        let mut entries = lock(&self.entries);
        entries.insert(0, item.clone());
        prune_entries(&mut entries, retention, now);
        self.persist(&entries);
        Some(item)
    }

    /// List entries (pruned at `now`), optionally filtered by case-insensitive substring `q`
    /// and capped at `limit`.
    pub fn list(&self, q: Option<&str>, limit: Option<usize>) -> HistoryView {
        self.list_at(q, limit, ghost_core::time::now())
    }

    pub fn list_at(
        &self,
        q: Option<&str>,
        limit: Option<usize>,
        now: OffsetDateTime,
    ) -> HistoryView {
        let retention = self.retention();
        let mut entries = lock(&self.entries);
        let before = entries.len();
        prune_entries(&mut entries, retention, now);
        if entries.len() != before {
            self.persist(&entries);
        }
        let needle = q
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_lowercase);
        let mut filtered: Vec<HistoryEntry> = entries
            .iter()
            .filter(|e| match &needle {
                None => true,
                Some(n) => {
                    e.text.to_lowercase().contains(n)
                        || e.raw_text.to_lowercase().contains(n)
                        || e.app_id
                            .as_deref()
                            .is_some_and(|a| a.to_lowercase().contains(n))
                }
            })
            .cloned()
            .collect();
        if let Some(lim) = limit {
            filtered.truncate(lim);
        }
        HistoryView {
            retention,
            entries: filtered,
        }
    }

    /// Delete one entry by `id`. Returns `true` if found and removed.
    pub fn delete(&self, id: &str) -> bool {
        let mut entries = lock(&self.entries);
        let before = entries.len();
        entries.retain(|e| e.id != id);
        if entries.len() != before {
            self.persist(&entries);
            true
        } else {
            false
        }
    }

    /// Clear all entries.
    pub fn clear(&self) {
        let mut entries = lock(&self.entries);
        entries.clear();
        self.persist(&entries);
    }

    /// Get a clone of one entry by `id`.
    pub fn get(&self, id: &str) -> Option<HistoryEntry> {
        lock(&self.entries).iter().find(|e| e.id == id).cloned()
    }

    /// Replace an existing entry in place and persist.
    pub fn update(&self, updated: HistoryEntry) -> Option<HistoryEntry> {
        let mut entries = lock(&self.entries);
        let slot = entries.iter_mut().find(|e| e.id == updated.id)?;
        *slot = updated.clone();
        self.persist(&entries);
        Some(updated)
    }

    fn remove_file(&self) {
        if let Some(path) = &self.path
            && path.exists()
            && let Err(e) = std::fs::remove_file(path)
        {
            warn!("dictation history: could not remove file ({e})");
        }
    }

    fn persist(&self, entries: &[HistoryEntry]) {
        let Some(path) = &self.path else {
            return;
        };
        if let Err(e) = write_0600_json(path, entries) {
            warn!("dictation history: could not persist ({e})");
        }
    }
}

impl HistorySink for HistoryStore {
    fn record(&self, entry: NewEntry) {
        self.append(entry);
    }
}

fn load_file(path: &Path) -> Vec<HistoryEntry> {
    let Ok(raw) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    serde_json::from_str::<Vec<HistoryEntry>>(&raw).unwrap_or_default()
}

fn prune_entries(
    entries: &mut Vec<HistoryEntry>,
    retention: HistoryRetention,
    now: OffsetDateTime,
) {
    match retention {
        HistoryRetention::Off => {
            entries.clear();
            return;
        }
        HistoryRetention::Days7 => {
            let cutoff = now - Duration::days(7);
            entries.retain(|e| e.created_at >= cutoff);
        }
        HistoryRetention::Days30 => {
            let cutoff = now - Duration::days(30);
            entries.retain(|e| e.created_at >= cutoff);
        }
        HistoryRetention::Forever => {}
    }
    // Keep newest first, capped at HISTORY_MAX.
    entries.sort_by_key(|a| std::cmp::Reverse(a.created_at));
    entries.truncate(HISTORY_MAX);
}

/// Write JSON atomically with strict `0o600` file permissions.
pub fn write_0600_json<T: serde::Serialize + ?Sized>(
    path: &Path,
    value: &T,
) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let json =
        serde_json::to_string_pretty(value).map_err(|e| std::io::Error::other(e.to_string()))?;
    let tmp = path.with_extension("json.tmp");
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(&tmp)?;
    f.write_all(json.as_bytes())?;
    f.sync_all()?;
    drop(f);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o600));
    }
    std::fs::rename(&tmp, path)
}

/// Control API port for dictation history (wires `HistoryStore` + `Reviewer` + `KeyDesk`).
pub struct HistoryPort {
    pub store: Arc<HistoryStore>,
    pub reviewer: Arc<dyn Reviewer>,
    pub desk: Weak<KeyDesk>,
}

impl HistoryPort {
    /// Run retidy on `id` at `level` using `reviewer` and current snippets/tidy source.
    pub async fn retidy_with(
        store: &HistoryStore,
        reviewer: &dyn Reviewer,
        snippets_list: &[ghost_api::dictation::DictationSnippet],
        tidy_source: TidySource,
        id: &str,
        level: u8,
    ) -> Result<HistoryEntry, ApiError> {
        let mut entry = store
            .get(id)
            .ok_or_else(|| ApiError::not_found("history entry not found"))?;
        let level = level.min(100);
        let base = if review::system(level).is_none()
            || entry.raw_text.trim().is_empty()
            || !review::fits(entry.raw_text.chars().count())
        {
            entry.raw_text.clone()
        } else {
            let asked = tokio::time::timeout(
                review::wait(entry.raw_text.chars().count()),
                reviewer.review(&entry.raw_text, level, None),
            )
            .await;
            match asked {
                Ok(Some(tidied)) if review::accept(&entry.raw_text, &tidied, level) => {
                    cleanup::sanitize(&tidied).to_string()
                }
                _ => entry.raw_text.clone(),
            }
        };
        let (expanded, applied) = snippets::apply_snippets(&base, snippets_list);
        entry.text = expanded;
        entry.tidy_level = level;
        entry.tidy_source = if level == 0 {
            TidySource::Off
        } else {
            tidy_source
        };
        entry.snippets_applied = applied;
        store
            .update(entry)
            .ok_or_else(|| ApiError::not_found("history entry not found"))
    }
}

#[async_trait]
impl DictationHistoryPort for HistoryPort {
    fn list(&self, q: Option<&str>, limit: Option<usize>) -> HistoryView {
        self.store.list(q, limit)
    }

    fn delete(&self, id: &str) -> bool {
        self.store.delete(id)
    }

    fn clear(&self) {
        self.store.clear();
    }

    async fn retidy(&self, id: &str, level: u8) -> Result<HistoryEntry, ApiError> {
        let (snippets_list, tidy_source) = self
            .desk
            .upgrade()
            .map(|k| {
                let v = k.view();
                (v.snippets, v.tidy_source)
            })
            .unwrap_or_else(|| (Vec::new(), TidySource::Off));
        Self::retidy_with(
            &self.store,
            self.reviewer.as_ref(),
            &snippets_list,
            tidy_source,
            id,
            level,
        )
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zeroize::Zeroizing;

    fn sample(raw: &str, text: &str, app_id: Option<&str>) -> NewEntry {
        NewEntry {
            app_id: app_id.map(String::from),
            style_bucket: StyleBucket::Writing,
            raw_text: raw.into(),
            text: text.into(),
            tidy_level: 75,
            tidy_source: TidySource::Subscription,
            snippets_applied: Vec::new(),
            delivered_via: DeliveryKind::InputMethod,
        }
    }

    /// A History file written before #180 (chrono's `Z` form, 0 to 9 fractional digits)
    /// loads, and is written back with every timestamp unchanged.
    #[test]
    fn chrono_written_history_file_loads_and_persists_unchanged() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join(HISTORY_FILE);
        let stamps = [
            "2026-10-28T20:40:26.120Z",
            "2026-10-28T20:40:26.093494123Z",
            "2026-10-28T20:40:26.093494Z",
            "2026-10-28T20:40:26Z",
        ];
        let rows: Vec<String> = stamps
            .iter()
            .enumerate()
            .map(|(i, at)| {
                format!(
                    r#"{{"id":"h{i}","created_at":"{at}","app_id":null,"style_bucket":"code","raw_text":"r","text":"t","tidy_level":0,"tidy_source":"subscription","snippets_applied":[],"delivered_via":"typed"}}"#
                )
            })
            .collect();
        std::fs::write(&path, format!("[{}]", rows.join(","))).unwrap();

        let store = HistoryStore::open(path.clone(), HistoryRetention::Forever);
        let listed = store.list(None, None).entries;
        let ids: Vec<&str> = listed.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, ["h0", "h1", "h2", "h3"], "newest first");

        store.set_retention(HistoryRetention::Forever); // persists
        let written = std::fs::read_to_string(&path).unwrap();
        let back: Vec<serde_json::Value> = serde_json::from_str(&written).unwrap();
        let back: Vec<&str> = back
            .iter()
            .map(|e| e["created_at"].as_str().unwrap())
            .collect();
        assert_eq!(back, stamps);
    }

    #[test]
    fn crud_search_permissions_and_retention_pruning() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join(HISTORY_FILE);
        let now = ghost_core::time::now();

        let store = HistoryStore::open(path.clone(), HistoryRetention::Days7);
        let old = store
            .append_at(
                sample("old raw", "Old entry from ten days ago", Some("firefox")),
                now - Duration::days(10),
            )
            .unwrap();
        // Pruned once queried at `now` because > 7 days old.
        assert!(store.list_at(None, None, now).entries.is_empty());
        assert!(store.get(&old.id).is_none());

        let e1 = store
            .append_at(
                sample("um deploy prod", "Deploy prod.", Some("alacritty")),
                now - Duration::days(2),
            )
            .unwrap();
        let e2 = store
            .append_at(
                sample("hey dana", "Hey Dana!", Some("slack")),
                now - Duration::hours(1),
            )
            .unwrap();

        // Check 0600 permissions on disk.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "history file must be 0600");
        }

        // Newest first.
        let all = store.list_at(None, None, now);
        assert_eq!(all.entries.len(), 2);
        assert_eq!(all.entries[0].id, e2.id);
        assert_eq!(all.entries[1].id, e1.id);

        // Case-insensitive search across text, raw_text, and app_id.
        assert_eq!(store.list_at(Some("DANA"), None, now).entries.len(), 1);
        assert_eq!(store.list_at(Some("ALACRITTY"), None, now).entries.len(), 1);
        assert_eq!(store.list_at(Some("um deploy"), None, now).entries.len(), 1);
        assert_eq!(store.list_at(None, Some(1), now).entries.len(), 1);

        // Reload from disk preserves entries.
        let reloaded = HistoryStore::open(path.clone(), HistoryRetention::Days7);
        assert_eq!(reloaded.list_at(None, None, now).entries.len(), 2);

        // Delete one, then clear.
        assert!(reloaded.delete(&e1.id));
        assert!(!reloaded.delete("missing-id"));
        assert_eq!(reloaded.list_at(None, None, now).entries.len(), 1);
        reloaded.clear();
        assert!(reloaded.list_at(None, None, now).entries.is_empty());

        // Retention Off prevents recording and removes file.
        reloaded.set_retention_at(HistoryRetention::Off, now);
        assert!(reloaded.append_at(sample("a", "a", None), now).is_none());
        assert!(!path.exists());
    }

    #[tokio::test]
    async fn retidy_updates_entry_text_level_and_persists() {
        struct MockReviewer;
        #[async_trait]
        impl Reviewer for MockReviewer {
            async fn review(
                &self,
                _text: &str,
                level: u8,
                _warm: Option<review::Warmed>,
            ) -> Option<Zeroizing<String>> {
                Some(Zeroizing::new(format!(
                    "Ship the fix on Friday level {level}."
                )))
            }
        }

        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join(HISTORY_FILE);
        let store = HistoryStore::open(path.clone(), HistoryRetention::Days30);
        let created = store
            .append(sample(
                "um ship the fix on friday",
                "Ship the fix on friday",
                Some("code"),
            ))
            .unwrap();

        let updated = HistoryPort::retidy_with(
            &store,
            &MockReviewer,
            &[],
            TidySource::Subscription,
            &created.id,
            85,
        )
        .await
        .unwrap();
        assert_eq!(updated.text, "Ship the fix on Friday level 85.");
        assert_eq!(updated.tidy_level, 85);
        assert_eq!(updated.raw_text, "um ship the fix on friday");

        // Re-tidying at level 0 restores raw_text with TidySource::Off.
        let pure = HistoryPort::retidy_with(
            &store,
            &MockReviewer,
            &[],
            TidySource::Subscription,
            &created.id,
            0,
        )
        .await
        .unwrap();
        assert_eq!(pure.text, "um ship the fix on friday");
        assert_eq!(pure.tidy_level, 0);
        assert_eq!(pure.tidy_source, TidySource::Off);

        // Persisted across reload.
        let reloaded = HistoryStore::open(path, HistoryRetention::Days30);
        assert_eq!(
            reloaded.get(&created.id).unwrap().text,
            "um ship the fix on friday"
        );
    }
}
