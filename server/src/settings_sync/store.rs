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
    pub(crate) everything_else_decided: bool,
    /// The app was told once that Everything else can follow this main computer.
    pub(crate) everything_else_told: bool,
    /// Everything else reads as on while its switch was never set here.
    pub(crate) everything_else_by_default: bool,
    /// Settings-file values Go back put back that the app hasn't saved yet (follow_main.rs).
    pub(crate) going_back: BTreeMap<String, GoingBack>,
    /// This computer's own settings-file values from before it followed the main computer.
    pub(crate) follow_backup: Option<FollowBackup>,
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
    pub(crate) items: BTreeMap<String, Value>,
    pub(crate) restored_at_ms: Option<u64>,
    /// Categories that just started following, until the main computer's first values arrive.
    pub(crate) starting: BTreeSet<String>,
    /// This computer became the main one since: the next time it follows, the copy starts over.
    pub(crate) closed: bool,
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
        let stored = db
            .query_row(
                "SELECT value FROM metadata WHERE key = ?1",
                [METADATA_KEY],
                |row| row.get::<_, String>(0),
            )
            .optional()
            .map_err(sql_error)?;
        Ok(stored
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default())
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
        let text = serde_json::to_string(self).map_err(|error| DomainStateError {
            code: "internalError",
            message: format!("Settings sync serialization error: {error}"),
        })?;
        db.execute(
            r#"
            INSERT INTO metadata (key, value, updatedAt)
            VALUES (?1, ?2, ?3)
            ON CONFLICT(key) DO UPDATE SET value = excluded.value, updatedAt = excluded.updatedAt
            "#,
            rusqlite::params![METADATA_KEY, text, chrono::Utc::now().to_rfc3339()],
        )
        .map_err(sql_error)?;
        Ok(())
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
