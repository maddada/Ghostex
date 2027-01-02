//! What this computer keeps for settings sync, in one metadata row (`settingsSync`): every synced
//! entry, its clock, what the last sync left its own documents as, the recent notes and the
//! computers it has synced with.

use std::collections::{BTreeMap, BTreeSet};

use ghostex_gx_core::settings_sync::{SyncConflict, SyncEntry};
use rusqlite::{Connection, OptionalExtension};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::domain::DomainStateError;

const METADATA_KEY: &str = "settingsSync";
/// What [`FollowExtra`] is kept under.
const FOLLOW_KEY: &str = "settingsSyncFollow";
/// Notes kept for Settings > Sync, newest last.
const MAX_NOTES: usize = 50;
/// Moved-projects lines kept for Settings > Sync, newest last.
const MAX_MOVES: usize = 20;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct SyncStore {
    pub(crate) entries: BTreeMap<String, SyncEntry>,
    /// The newest stamp written or received here.
    pub(crate) clock: Option<String>,
    /// This computer's Spaces documents and shareable projects as the last sync left them.
    pub(crate) spaces_baseline: Option<SpacesBaseline>,
    pub(crate) notes: Vec<SyncNote>,
    /// This computer's Spaces were saved to `backups/` before sync first wrote them.
    pub(crate) spaces_backed_up: bool,
    /// Spaces sync keys projects by repository and folder here, and the Spaces an older sync
    /// folded together were put back from the backup (#488, `repair_folded_spaces`).
    pub(crate) spaces_keyed_by_folder: bool,
    /// The places this computer kept while versions before 13.9.0 ignored a null were written back
    /// (gx-core `places_kept_over_null`).
    pub(crate) ignored_places_settled: bool,
    /// The projects taken out of their Space here while another checkout of the repository stayed
    /// (gx-core `checkouts_kept_out`). Never sent to another computer.
    pub(crate) checkouts_kept_out: BTreeSet<String>,
    /// A coordinator playbook edited for one project syncs under `coordinator/playbook/folder/`,
    /// keyed by repository and folder, instead of the repository-only `…/project/` keys (#488).
    pub(crate) playbooks_keyed_by_folder: bool,
    /// Each value category's keys and values as the last sync left this computer (missing while
    /// the category is off, so turning it on seeds again).
    pub(crate) value_baselines: BTreeMap<String, BTreeMap<String, Value>>,
    /// Outside the coordinator baseline on disk. An older version would see the missing
    /// key after a downgrade as a deletion and send it to all the other computers.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) work_kinds_baseline: Option<Value>,
    /// Ghostex Flow's lanes as the last sync left them here (flow_bridge.rs); none before the first.
    pub(crate) flow_baseline: Option<BTreeMap<String, Value>>,
    pub(crate) peers: BTreeMap<String, PeerRecord>,
    /// The times one sync step moved several projects between Spaces here, or took one out,
    /// newest last.
    pub(crate) moves: Vec<MoveNote>,
    /// The stamp of the primary pick this computer last took over for as the primary
    /// (primary.rs `take_over_when_picked`).
    pub(crate) primary_taken: Option<String>,
    /// Whether this computer's starting Sync switches were decided (on the first step a gxserver
    /// with this field ran): new installs start with every switch on, existing ones keep theirs
    /// and get the one-time offer ([`Self::offer_all_on`]).
    pub(crate) defaults_decided: bool,
    /// A new install: every Sync switch it never set reads as on.
    pub(crate) all_on_by_default: bool,
    /// An existing install that has not yet answered the "Set things once" card.
    pub(crate) offer_all_on: bool,
    /// The user (or a new install) decided about Everything else, so it is no longer offered.
    #[serde(skip)]
    pub(crate) everything_else_decided: bool,
    /// The app was told once that Everything else can follow this main computer.
    #[serde(skip)]
    pub(crate) everything_else_told: bool,
    /// Everything else reads as on while its switch was never set here.
    #[serde(skip)]
    pub(crate) everything_else_by_default: bool,
    /// Settings-file values Go back put back that the app hasn't saved yet (follow_main.rs).
    #[serde(skip)]
    pub(crate) going_back: BTreeMap<String, GoingBack>,
    /// How many of this computer's own settings the main computer's replaced that the app hasn't
    /// said yet.
    #[serde(skip)]
    pub(crate) untold: usize,
    /// A switch turned on in the settings file went back off, and no app has shown that yet: the
    /// open apps that were told (not_seen.rs).
    #[serde(skip)]
    pub(crate) not_seen: Option<BTreeSet<String>>,
    /// This computer's own settings-file values from before it followed the main computer.
    pub(crate) follow_backup: Option<FollowBackup>,
    /// The Windows app the settings file last came from, on a WSL gxserver
    /// (settings_file_owner.rs).
    pub(crate) settings_file_from: Option<String>,
    /// How often that app is still handed what is synced, until its file says it.
    pub(crate) settings_file_greetings: u8,
}

/// This computer's own values that following the main computer replaced, so Settings > Sync can
/// put them back (CDXC:SettingsSync 2026-12-19 in engine.rs).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct FollowBackup {
    /// The stamp of the main-computer pick the values were replaced under.
    pub(crate) pick: String,
    pub(crate) main_name: String,
    pub(crate) at_ms: u64,
    /// Setting → its value here before (`null`: it was never set here).
    pub(crate) values: BTreeMap<String, Value>,
    /// Synced key → what this computer had there before (`null`: nothing), for what lives outside
    /// the settings file: agents, skills, playbooks, remembered models, Autopilot's answers.
    #[serde(skip)]
    pub(crate) items: BTreeMap<String, Value>,
    /// Setting or synced key → fingerprints of what sync put there lately, newest last, so a copy
    /// kept while a switch was off and on again is dropped only for what the user changed. More
    /// than one: a closed app still has an earlier one in its file.
    #[serde(skip)]
    pub(crate) applied: BTreeMap<String, Vec<String>>,
    pub(crate) restored_at_ms: Option<u64>,
    /// Categories that just started following, until the main computer's first values arrive.
    #[serde(skip)]
    pub(crate) starting: BTreeSet<String>,
    /// This computer became the main one since: when it follows again, what the user changed in
    /// between is its own now (follow_main.rs `reopen_copy`).
    #[serde(skip)]
    pub(crate) closed: bool,
}

/// The part of the above that came with Everything else and Go back, in a row of its own: an older
/// Ghostex the user goes back to saves the other row without what it doesn't know, and this
/// computer's own agents and playbooks would be gone from the copy after the next update.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct FollowExtra {
    everything_else_decided: bool,
    everything_else_told: bool,
    everything_else_by_default: bool,
    going_back: BTreeMap<String, GoingBack>,
    untold: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    not_seen: Option<BTreeSet<String>>,
    items: BTreeMap<String, Value>,
    applied: BTreeMap<String, Vec<String>>,
    starting: BTreeSet<String>,
    closed: bool,
    /// The copy they belong to was put back.
    restored: bool,
}

/// A settings-file value Go back wants (`to`), and what the file said then (`was`): done once the
/// file says anything else, which is this value or a newer choice of the user.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GoingBack {
    pub(crate) to: Value,
    pub(crate) was: Value,
}

/// A line for Settings > Sync saying which projects one sync step moved, and when.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct MoveNote {
    pub(crate) text: String,
    pub(crate) at_ms: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SpacesBaseline {
    pub(crate) spaces: Value,
    pub(crate) collections: Value,
    pub(crate) repos: Vec<(String, String)>,
}

/// A conflict worth telling the user about, with its sentence.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SyncNote {
    pub(crate) conflict: SyncConflict,
    pub(crate) text: String,
    pub(crate) at_ms: u64,
    #[serde(default)]
    pub(crate) undone: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct PeerRecord {
    pub(crate) name: String,
    pub(crate) last_sync_ms: u64,
    /// The first sync with it happened (Spaces with the same name were merged then).
    pub(crate) met: bool,
    /// It refused this computer: the user removed this computer from the group there.
    pub(crate) refused: Option<String>,
    /// Its gxserver has no settings sync (an older version), until when it is not asked again.
    pub(crate) unsupported_until_ms: u64,
    /// The categories it synced at the last exchange, for the fingerprint a round asks with first.
    pub(crate) categories: Vec<String>,
}

impl SyncStore {
    pub(crate) fn load(db: &Connection) -> Result<Self, DomainStateError> {
        let row = |key: &str| {
            db.query_row("SELECT value FROM metadata WHERE key = ?1", [key], |row| {
                row.get::<_, String>(0)
            })
            .optional()
            .map_err(sql_error)
        };
        let mut store: SyncStore = row(METADATA_KEY)?
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        let extra: FollowExtra = row(FOLLOW_KEY)?
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        store.everything_else_decided = extra.everything_else_decided;
        store.everything_else_told = extra.everything_else_told;
        store.everything_else_by_default = extra.everything_else_by_default;
        store.going_back = extra.going_back;
        store.untold = extra.untold;
        store.not_seen = extra.not_seen;
        if let Some(copy) = &mut store.follow_backup {
            // An older Ghostex's Restore puts back settings only: the agents and the rest in the
            // copy can still go back.
            if copy.restored_at_ms.is_some() && !extra.restored && !extra.items.is_empty() {
                copy.values.clear();
                copy.restored_at_ms = None;
            }
            // Otherwise it started a new copy after this one was put back.
            if !extra.restored || copy.restored_at_ms.is_some() {
                copy.items = extra.items;
                copy.applied = extra.applied;
                copy.starting = extra.starting;
                copy.closed = extra.closed;
            }
        }
        Ok(store)
    }

    fn follow_extra(&self) -> FollowExtra {
        let copy = self.follow_backup.clone().unwrap_or_default();
        FollowExtra {
            everything_else_decided: self.everything_else_decided,
            everything_else_told: self.everything_else_told,
            everything_else_by_default: self.everything_else_by_default,
            going_back: self.going_back.clone(),
            untold: self.untold,
            not_seen: self.not_seen.clone(),
            items: copy.items,
            applied: copy.applied,
            starting: copy.starting,
            closed: copy.closed,
            restored: copy.restored_at_ms.is_some(),
        }
    }

    /// Both rows as they are saved.
    pub(crate) fn saved_text(&self) -> Result<(String, String), DomainStateError> {
        let text = |value: serde_json::Result<String>| {
            value.map_err(|error| DomainStateError {
                code: "internalError",
                message: format!("Settings sync serialization error: {error}"),
            })
        };
        Ok((
            text(serde_json::to_string(self))?,
            text(serde_json::to_string(&self.follow_extra()))?,
        ))
    }

    /// Whether this computer ever synced with another one.
    pub(crate) fn met_a_computer(&self) -> bool {
        !self.peers.is_empty()
    }

    /// Whether this computer has ever saved settings sync state (an install older than this one).
    pub(crate) fn exists(db: &Connection) -> Result<bool, DomainStateError> {
        db.query_row(
            "SELECT 1 FROM metadata WHERE key = ?1",
            [METADATA_KEY],
            |_| Ok(()),
        )
        .optional()
        .map(|row| row.is_some())
        .map_err(sql_error)
    }

    pub(crate) fn save(&self, db: &Connection) -> Result<(), DomainStateError> {
        // Follow-main can save a backup in the middle of a sync, before the engine
        // puts the work kinds back outside the legacy baseline. Keep that save safe too.
        let (entries, follow) = if self
            .value_baselines
            .get("coordinator")
            .is_some_and(|row| row.contains_key(super::categories::WORK_KINDS))
        {
            let mut saved = self.clone();
            saved.work_kinds_baseline = saved
                .value_baselines
                .get_mut("coordinator")
                .and_then(|row| row.remove(super::categories::WORK_KINDS));
            saved.saved_text()?
        } else {
            self.saved_text()?
        };
        let now = chrono::Utc::now().to_rfc3339();
        // Both or neither: a Go back with only one of them saved would look like edits made here.
        db.execute_batch("SAVEPOINT settings_sync_save")
            .map_err(sql_error)?;
        let saved = [(FOLLOW_KEY, follow), (METADATA_KEY, entries)]
            .iter()
            .try_for_each(|(key, text)| {
                db.execute(
                    r#"
                    INSERT INTO metadata (key, value, updatedAt)
                    VALUES (?1, ?2, ?3)
                    ON CONFLICT(key) DO UPDATE SET value = excluded.value, updatedAt = excluded.updatedAt
                    "#,
                    rusqlite::params![key, text, now],
                )
                .map(|_| ())
            })
            .and_then(|()| db.execute_batch("RELEASE settings_sync_save"));
        if saved.is_err() {
            let _ = db.execute_batch("ROLLBACK TO settings_sync_save; RELEASE settings_sync_save");
        }
        saved.map_err(sql_error)
    }

    /// Adds a moved-projects line, keeping the newest.
    pub(crate) fn add_move(&mut self, text: String, at_ms: u64) {
        self.moves.push(MoveNote { text, at_ms });
        let overflow = self.moves.len().saturating_sub(MAX_MOVES);
        self.moves.drain(..overflow);
    }

    /// Adds notes not seen before (the same conflict reaches a computer from several others).
    pub(crate) fn add_notes(&mut self, notes: Vec<SyncNote>) -> Vec<SyncNote> {
        let mut added = Vec::new();
        for note in notes {
            if self
                .notes
                .iter()
                .any(|known| known.conflict.id == note.conflict.id)
            {
                continue;
            }
            added.push(note.clone());
            self.notes.push(note);
        }
        let overflow = self.notes.len().saturating_sub(MAX_NOTES);
        self.notes.drain(..overflow);
        added
    }
}

fn sql_error(error: rusqlite::Error) -> DomainStateError {
    DomainStateError {
        code: "internalError",
        message: format!("SQLite settings sync error: {error}"),
    }
}
