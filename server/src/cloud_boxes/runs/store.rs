//! What Ghostex remembers about run boxes (migration 0112): the projects the user allowed, the boxes,
//! the commands run on them and the daily limit. Each row is its JSON plus the columns looked up by.
//! Every function blocks.

use std::collections::BTreeMap;
use std::path::PathBuf;

use ghostex_gx_cloud::agentbox;
use ghostex_gx_cloud::run_box::{RunSize, Span};
use ghostex_gx_protocol::cloud_box::CloudProviderId;
use rusqlite::{params, OptionalExtension};
use serde::{de::DeserializeOwned, Deserialize, Serialize};

use crate::paths::GxserverPaths;
use crate::storage::{open_gxserver_database, GxserverDatabase};

pub(super) type Answer<T> = Result<T, String>;

/// A project whose agents may use boxes.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct AllowedProject {
    pub(super) key: String,
    pub(super) name: String,
    pub(super) allowed_at_ms: i64,
    /// The saved starting point of its boxes, per provider.
    pub(super) images: BTreeMap<String, Image>,
}

/// A box saved with `--save`, which new boxes of the project start from.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct Image {
    pub(super) id: String,
    pub(super) root: String,
    pub(super) have: Have,
    pub(super) saved_at_ms: i64,
}

/// The commits a box already holds, per repository folder.
pub(super) type Have = BTreeMap<String, Vec<String>>;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) struct RunBox {
    pub(super) id: String,
    pub(super) project_key: String,
    pub(super) project_name: String,
    /// The folder on this computer whose files it holds.
    pub(super) worktree: String,
    /// `main`, or the name given with `--box`.
    pub(super) name: String,
    pub(super) provider: CloudProviderId,
    pub(super) provider_box_id: String,
    pub(super) size: RunSize,
    /// The folder on the box everything of Ghostex's is in.
    #[serde(default)]
    pub(super) root: String,
    #[serde(default)]
    pub(super) have: Have,
    pub(super) created_ms: i64,
    #[serde(default)]
    pub(super) deleted_ms: Option<i64>,
    /// When commands ran on it, for what it cost.
    #[serde(default)]
    pub(super) uses: Vec<Span>,
    /// When it last woke; 0: when it was made.
    #[serde(default)]
    pub(super) awake_since_ms: i64,
    /// The service keeps it awake until then; 0: it sleeps soon after its last use.
    #[serde(default)]
    pub(super) awake_until_ms: i64,
}

impl RunBox {
    pub(super) fn last_used_ms(&self) -> i64 {
        self.uses
            .last()
            .map_or(self.created_ms, |(from, until)| until.unwrap_or(*from))
    }

    pub(super) fn label(&self) -> String {
        match agentbox::place(&self.provider) {
            Some(place) => format!("{} ({})", place.label(), self.size.label()),
            None => format!("{} {}", self.provider.label(), self.size.label()),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum RunState {
    /// The box starts or files go up.
    #[default]
    Preparing,
    Running,
    /// The command ended; its files come back.
    Fetching,
    Ended,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct Run {
    pub(super) id: String,
    pub(super) state: RunState,
    pub(super) project_key: String,
    pub(super) project_name: String,
    pub(super) worktree: String,
    /// The folder inside the worktree the command runs in.
    pub(super) folder: String,
    pub(super) box_name: String,
    pub(super) box_id: Option<String>,
    pub(super) provider: Option<CloudProviderId>,
    /// The shell text, as the caller gave it.
    pub(super) command: String,
    /// `ghostex cloud look`: what to open and do on the box's screen.
    pub(super) look: Option<Look>,
    pub(super) get: Vec<String>,
    pub(super) save: bool,
    pub(super) max_minutes: u64,
    /// The caller said how long it may take, so the box stays awake for all of it.
    pub(super) planned: bool,
    /// Its command was handed to the box, which may have begun it.
    pub(super) launched: bool,
    /// What Ghostex did, one line each.
    pub(super) steps: Vec<String>,
    pub(super) started_ms: i64,
    pub(super) ended_ms: Option<i64>,
    /// How much of the box's log was read.
    pub(super) seen: u64,
    /// Not all of it is in the log here.
    pub(super) log_cut: bool,
    pub(super) exit_code: Option<i64>,
    /// Why it ended early: `memory`, `disk`, `late`, `stopped`, `limit`, or why it never ran.
    pub(super) why: Option<String>,
    /// Files that came back, below [`run_dir`]`/files`.
    pub(super) files: Vec<String>,
    /// No command: the box is made ready for the first one (`job::begin_early`).
    pub(super) early: bool,
    /// Caller passed `--include-dirty` (SAF-1).
    pub(super) include_dirty: bool,
    /// User (never an agent) passed `--confirm-public` to override the security-word check (SAF-1).
    pub(super) confirm_public: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(super) struct Look {
    pub(super) url: Option<String>,
    pub(super) size: Option<String>,
    pub(super) wait_seconds: Option<u64>,
    pub(super) steps: Vec<String>,
}

impl Run {
    /// How long its box has to be there for sure.
    pub(super) fn sure_minutes(&self) -> u64 {
        if self.planned {
            self.max_minutes + 10
        } else {
            60
        }
    }
}

/// Where a run's log and files are on this computer.
pub(super) fn run_dir(paths: &GxserverPaths, run_id: &str) -> PathBuf {
    root_dir(paths).join("runs").join(run_id)
}

pub(super) fn root_dir(paths: &GxserverPaths) -> PathBuf {
    paths.app_state_dir.join("cloud-runs")
}

pub(super) fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

fn open(paths: &GxserverPaths) -> Answer<GxserverDatabase> {
    open_gxserver_database(paths).map_err(|error| format!("SQLite gxserver state error: {error}"))
}

fn sql(error: rusqlite::Error) -> String {
    format!("Cloud run registry error: {error}")
}

fn rows<T: DeserializeOwned>(
    paths: &GxserverPaths,
    query: &str,
    values: &[&dyn rusqlite::ToSql],
) -> Answer<Vec<T>> {
    let db = open(paths)?;
    let mut statement = db.prepare_cached(query).map_err(sql)?;
    let found = statement
        .query_map(values, |row| row.get::<_, String>(0))
        .map_err(sql)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(sql)?;
    Ok(found
        .iter()
        .filter_map(|text| serde_json::from_str(text).ok())
        .collect())
}

fn json<T: Serialize>(value: &T) -> Answer<String> {
    serde_json::to_string(value).map_err(|error| error.to_string())
}

// ---- Projects ------------------------------------------------------------------------------

pub(super) fn projects(paths: &GxserverPaths) -> Answer<Vec<AllowedProject>> {
    rows(
        paths,
        "SELECT rowJson FROM cloud_run_projects ORDER BY projectKey",
        &[],
    )
}

pub(super) fn project(paths: &GxserverPaths, key: &str) -> Answer<Option<AllowedProject>> {
    Ok(rows(
        paths,
        "SELECT rowJson FROM cloud_run_projects WHERE projectKey = ?1",
        &[&key],
    )?
    .pop())
}

pub(super) fn save_project(paths: &GxserverPaths, project: &AllowedProject) -> Answer<()> {
    open(paths)?
        .execute(
            "INSERT INTO cloud_run_projects (projectKey, rowJson) VALUES (?1, ?2)
             ON CONFLICT(projectKey) DO UPDATE SET rowJson = excluded.rowJson",
            params![project.key, json(project)?],
        )
        .map_err(sql)?;
    Ok(())
}

/// Lets the project's agents use the boxes, unless they may already.
pub(super) fn allow_project(paths: &GxserverPaths, key: &str, name: &str) -> Answer<()> {
    if project(paths, key)?.is_some() {
        return Ok(());
    }
    save_project(
        paths,
        &AllowedProject {
            key: key.to_string(),
            name: name.to_string(),
            allowed_at_ms: now_ms(),
            ..Default::default()
        },
    )
}

pub(super) fn forget_project(paths: &GxserverPaths, key: &str) -> Answer<()> {
    open(paths)?
        .execute(
            // And its own rows for AgentBox (`Project::with`): `agentbox:<key>`, `agentbox:<server>:<key>`.
            "DELETE FROM cloud_run_projects WHERE projectKey = ?1
             OR (projectKey LIKE 'agentbox:%' AND substr(projectKey, -length(?1) - 1) = ':' || ?1)",
            [key],
        )
        .map_err(sql)?;
    Ok(())
}

// ---- Boxes ---------------------------------------------------------------------------------

/// Boxes that exist, and those deleted since `since_ms` (they still count for the day's cost).
pub(super) fn boxes(paths: &GxserverPaths, since_ms: i64) -> Answer<Vec<RunBox>> {
    rows(
        paths,
        "SELECT rowJson FROM cloud_run_boxes WHERE deletedMs IS NULL OR deletedMs >= ?1 ORDER BY boxId",
        &[&since_ms],
    )
}

pub(super) fn live_boxes(paths: &GxserverPaths) -> Answer<Vec<RunBox>> {
    boxes(paths, i64::MAX)
}

pub(super) fn save_box(paths: &GxserverPaths, row: &RunBox) -> Answer<()> {
    open(paths)?
        .execute(
            "INSERT INTO cloud_run_boxes (boxId, deletedMs, rowJson) VALUES (?1, ?2, ?3)
             ON CONFLICT(boxId) DO UPDATE SET deletedMs = excluded.deletedMs, rowJson = excluded.rowJson",
            params![row.id, row.deleted_ms, json(row)?],
        )
        .map_err(sql)?;
    Ok(())
}

/// Reads the box again and saves `change` to it, so a slower caller never brings back old values.
pub(super) fn change_box(
    paths: &GxserverPaths,
    box_id: &str,
    change: impl FnOnce(&mut RunBox),
) -> Answer<RunBox> {
    let _one = BOX_CHANGES
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let mut row = rows::<RunBox>(
        paths,
        "SELECT rowJson FROM cloud_run_boxes WHERE boxId = ?1",
        &[&box_id],
    )?
    .pop()
    .ok_or("This box is gone.")?;
    change(&mut row);
    save_box(paths, &row)?;
    Ok(row)
}

static BOX_CHANGES: std::sync::Mutex<()> = std::sync::Mutex::new(());

// ---- Runs ----------------------------------------------------------------------------------

pub(super) fn run(paths: &GxserverPaths, run_id: &str) -> Answer<Option<Run>> {
    Ok(rows(
        paths,
        "SELECT rowJson FROM cloud_run_runs WHERE runId = ?1",
        &[&run_id],
    )?
    .pop())
}

/// The newest runs first.
pub(super) fn runs(paths: &GxserverPaths, limit: i64) -> Answer<Vec<Run>> {
    rows(
        paths,
        "SELECT rowJson FROM cloud_run_runs ORDER BY startedMs DESC LIMIT ?1",
        &[&limit],
    )
}

pub(super) fn open_runs(paths: &GxserverPaths) -> Answer<Vec<Run>> {
    rows(
        paths,
        "SELECT rowJson FROM cloud_run_runs WHERE ended = 0 ORDER BY startedMs",
        &[],
    )
}

/// Minimal snapshot of an in-flight cloud run used by coordinator work-item ownership and active
/// pipeline wake checks (WK-2).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct OpenCloudRun {
    pub(crate) id: String,
    pub(crate) worktree: String,
    pub(crate) command: String,
    pub(crate) box_name: String,
}

/// Snapshot of a specific run ID (open or ended) for `--on cloud:<runId>` work-item waits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct CloudRunOutcome {
    pub(crate) id: String,
    pub(crate) ended: bool,
    pub(crate) exit_code: Option<i64>,
    pub(crate) why: Option<String>,
}

fn to_open_cloud_run(run: Run) -> OpenCloudRun {
    OpenCloudRun {
        id: run.id,
        worktree: run.worktree,
        command: run.command,
        box_name: run.box_name,
    }
}

/// Lists in-flight cloud runs directly from an open SQLite connection (returns empty when the
/// table is absent in lightweight test fixtures).
pub(crate) fn open_cloud_runs_for_db(db: &rusqlite::Connection) -> Vec<OpenCloudRun> {
    let Ok(mut statement) =
        db.prepare_cached("SELECT rowJson FROM cloud_run_runs WHERE ended = 0 ORDER BY startedMs")
    else {
        return Vec::new();
    };
    let Ok(found) = statement.query_map([], |row| row.get::<_, String>(0)) else {
        return Vec::new();
    };
    found
        .flatten()
        .filter_map(|text| serde_json::from_str::<Run>(&text).ok())
        .filter(|run| !run.early && run.state != RunState::Ended)
        .map(to_open_cloud_run)
        .collect()
}

/// Lists in-flight cloud runs by opening the database under `paths`.
pub(crate) fn open_cloud_runs_from_paths(paths: &GxserverPaths) -> Vec<OpenCloudRun> {
    let Ok(db) = open(paths) else {
        return Vec::new();
    };
    open_cloud_runs_for_db(&db)
}

/// Looks up one cloud run by ID for `--on cloud:<runId>` wait evaluation.
pub(crate) fn cloud_run_outcome_from_paths(
    paths: &GxserverPaths,
    run_id: &str,
) -> Option<CloudRunOutcome> {
    let run = run(paths, run_id).ok().flatten()?;
    Some(CloudRunOutcome {
        id: run.id,
        ended: run.state == RunState::Ended,
        exit_code: run.exit_code,
        why: run.why,
    })
}

pub(super) fn save_run(paths: &GxserverPaths, run: &Run) -> Answer<()> {
    open(paths)?
        .execute(
            "INSERT INTO cloud_run_runs (runId, startedMs, ended, rowJson) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(runId) DO UPDATE SET ended = excluded.ended, rowJson = excluded.rowJson",
            params![
                run.id,
                run.started_ms,
                run.state == RunState::Ended,
                json(run)?
            ],
        )
        .map_err(sql)?;
    Ok(())
}

/// Forgets the runs that began before `before_ms` and the boxes deleted before `boxes_before_ms`.
pub(super) fn delete_runs_before(
    paths: &GxserverPaths,
    before_ms: i64,
    boxes_before_ms: i64,
) -> Answer<Vec<String>> {
    let old: Vec<Run> = rows(
        paths,
        "SELECT rowJson FROM cloud_run_runs WHERE ended = 1 AND startedMs < ?1",
        &[&before_ms],
    )?;
    let db = open(paths)?;
    for run in &old {
        db.execute("DELETE FROM cloud_run_runs WHERE runId = ?1", [&run.id])
            .map_err(sql)?;
    }
    db.execute(
        "DELETE FROM cloud_run_boxes WHERE deletedMs < ?1",
        [boxes_before_ms],
    )
    .map_err(sql)?;
    Ok(old.into_iter().map(|run| run.id).collect())
}

// ---- The daily limit -----------------------------------------------------------------------

pub(super) fn setting(paths: &GxserverPaths, key: &str) -> Answer<Option<String>> {
    open(paths)?
        .query_row(
            "SELECT value FROM cloud_run_settings WHERE key = ?1",
            [key],
            |row| row.get(0),
        )
        .optional()
        .map_err(sql)
}

pub(super) fn save_setting(paths: &GxserverPaths, key: &str, value: &str) -> Answer<()> {
    open(paths)?
        .execute(
            "INSERT INTO cloud_run_settings (key, value) VALUES (?1, ?2)
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )
        .map_err(sql)?;
    Ok(())
}
