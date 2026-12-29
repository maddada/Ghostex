use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, OnceLock};

use rusqlite::{Connection, OptionalExtension};
use serde_json::value::RawValue;
use serde_json::Value;

use crate::domain::{project_from_row, project_row_from_sql, DomainResult};

const MAX_DATABASES: usize = 4;

/// Project fields omitted when `/api/listProjects` is called with `"slim": true`.
const SLIM_PROJECT_KEYS: &[&str] = &["customAgents", "customAgentOrder", "previousSessionHistory"];

/// Every project, parsed, as `list_projects` returns them.
pub(crate) struct ProjectSet {
    pub(crate) projects: Vec<Value>,
    by_id: HashMap<String, usize>,
    list_result: OnceLock<Option<Box<RawValue>>>,
    slim_list_result: OnceLock<Option<Box<RawValue>>>,
    slim_chosen_icon_refs_list_result: OnceLock<Option<Box<RawValue>>>,
}

impl ProjectSet {
    pub(crate) fn from_projects(projects: Vec<Value>) -> Self {
        let by_id = projects
            .iter()
            .enumerate()
            .filter_map(|(index, project)| {
                project
                    .get("projectId")
                    .and_then(Value::as_str)
                    .map(|project_id| (project_id.to_string(), index))
            })
            .collect();
        crate::inbox_list::take_in_worktrees(&projects);
        Self {
            projects,
            by_id,
            list_result: OnceLock::new(),
            slim_list_result: OnceLock::new(),
            slim_chosen_icon_refs_list_result: OnceLock::new(),
        }
    }

    pub(crate) fn get(&self, project_id: &str) -> Option<&Value> {
        self.by_id
            .get(project_id)
            .map(|index| &self.projects[*index])
    }

    /// `/api/listProjects`' result, `{"projects":[...]}`, as text, written once per set.
    ///
    /// CDXC:StateSync 2026-11-10 WHY: every listProjects answer deep copied the whole set twice
    /// (the clone out of this cache, then `json!` copying it into the result) before writing the
    /// same text again: about 260 of 3,605 busy samples of gxserver while phones polled. The set
    /// lives under one `projectsRevision`, so its text does too; the endpoint sends it as written.
    pub(crate) fn list_result(&self) -> Option<&RawValue> {
        self.list_result
            .get_or_init(|| {
                #[derive(serde::Serialize)]
                struct ListResult<'a> {
                    projects: &'a [Value],
                }
                serde_json::value::to_raw_value(&ListResult {
                    projects: &self.projects,
                })
                .ok()
            })
            .as_deref()
    }

    /// `/api/listProjects` with `"slim": true`: drops `customAgents`, `customAgentOrder`, and
    /// `previousSessionHistory` once per `projectsRevision` and serves the cached JSON text.
    pub(crate) fn slim_list_result(&self) -> Option<&RawValue> {
        self.slim_list_result
            .get_or_init(|| {
                #[derive(serde::Serialize)]
                struct ListResult {
                    projects: Vec<Value>,
                }
                let projects = self.projects.iter().map(slim_project).collect();
                serde_json::value::to_raw_value(&ListResult { projects }).ok()
            })
            .as_deref()
    }

    /// `/api/listProjects` with `"slim": true` and `"chosenIconRefs": true`: also replaces
    /// `identityIcon.iconDataUrl` with `identityIcon.iconRef` once per `projectsRevision` so
    /// loopback `sessionsList` stream builds avoid shipping megabytes of chosen icons only to
    /// hash and discard them.
    pub(crate) fn slim_chosen_icon_refs_list_result(&self) -> Option<&RawValue> {
        self.slim_chosen_icon_refs_list_result
            .get_or_init(|| {
                #[derive(serde::Serialize)]
                struct ListResult {
                    projects: Vec<Value>,
                }
                let projects = self
                    .projects
                    .iter()
                    .map(slim_project_with_chosen_icon_ref)
                    .collect();
                serde_json::value::to_raw_value(&ListResult { projects }).ok()
            })
            .as_deref()
    }
}

struct CachedProjects {
    database: String,
    revision: String,
    full: Arc<OnceLock<Option<Arc<ProjectSet>>>>,
    metadata: Arc<OnceLock<Option<Arc<ProjectSet>>>>,
}

fn cache() -> &'static Mutex<VecDeque<CachedProjects>> {
    static CACHE: OnceLock<Mutex<VecDeque<CachedProjects>>> = OnceLock::new();
    CACHE.get_or_init(Mutex::default)
}

/// The parsed projects of `db` while no project row changed since they were read.
///
/// CDXC:StateSync 2026-11-08 WHY:
/// The projects table changes a few times a day, but the coordinator tick, settings sync, the
/// session links and git passes and the lifecycle sweeps each parsed all of it (318 projects,
/// about 830 KB of JSON columns on the profiled Mac, mostly their custom agents), or one project
/// per session: about 2.5% of a core with nothing happening. `projectsRevision` moves with every
/// project write (migration 0063's triggers), so the parsed set is kept under it, read in the same
/// SQLite snapshot as the revision. A caller inside a transaction may see its own uncommitted
/// writes, so it reads as before and never fills the cache.
///
/// With `build` false a stale or missing set is not rebuilt: a single-project read is one row,
/// and a loop that writes projects and reads each back must not parse every project each time.
/// `None` means read the rows directly (no file-backed database, a transaction, a registry
/// without the revision, or a row that does not parse, whose error the direct read reports).
pub(crate) fn cached_projects(db: &Connection, build: bool) -> Option<Arc<ProjectSet>> {
    cached_set(db, build, false)
}

pub(super) fn existing_metadata(db: &Connection) -> Option<Arc<ProjectSet>> {
    cached_set(db, false, true)
}

pub(super) fn cached_metadata(db: &Connection) -> Option<Arc<ProjectSet>> {
    cached_set(db, true, true)
}

// Install an empty cell before parsing. Concurrent misses share the work, and
// an older build completing late cannot replace a newer revision. No global
// mutex is held while accessing SQLite or waiting for a build.
fn cached_set(db: &Connection, build: bool, metadata: bool) -> Option<Arc<ProjectSet>> {
    let database = db.path().filter(|path| !path.is_empty())?;
    if !db.is_autocommit() {
        return None;
    }
    let tx = db.unchecked_transaction().ok()?;
    let revision: String = tx
        .query_row(
            "SELECT value FROM metadata WHERE key = 'projectsRevision'",
            [],
            |r| r.get(0),
        )
        .optional()
        .ok()??;
    let mut retired = None;
    let cell = {
        let mut cache = cache().lock().ok()?;
        let entry = if let Some(entry) = cache
            .iter()
            .find(|entry| entry.database == database && entry.revision == revision)
        {
            entry
        } else {
            if !build {
                return None;
            }
            // A full set can contain every old transcript. Keep one revision per
            // database. In-flight callers keep their own cell alive via Arc.
            if let Some(i) = cache.iter().position(|entry| entry.database == database) {
                retired = cache.remove(i);
            } else if cache.len() >= MAX_DATABASES {
                retired = cache.pop_front();
            }
            cache.push_back(CachedProjects {
                database: database.to_owned(),
                revision,
                full: Default::default(),
                metadata: Default::default(),
            });
            cache.back()?
        };
        if metadata {
            entry.metadata.clone()
        } else {
            entry.full.clone()
        }
    };
    // Dropping a large parsed tree must not block unrelated cache lookups.
    drop(retired);
    if !build {
        return cell.get().cloned().flatten();
    }
    cell.get_or_init(|| {
        let rows = if metadata {
            let mut statement = tx
                .prepare_cached(&format!(
                    "SELECT {} FROM projects ORDER BY updatedAt DESC, projectId ASC",
                    super::project::PROJECT_COLUMNS_WITHOUT_SESSION_HISTORY
                ))
                .ok()?;
            let rows = statement
                .query_map(
                    [],
                    crate::domain::project_row_without_session_history_from_sql,
                )
                .ok()?
                .collect::<Result<Vec<_>, _>>()
                .ok()?;
            rows
        } else {
            let mut statement = tx
                .prepare_cached("SELECT * FROM projects ORDER BY updatedAt DESC, projectId ASC")
                .ok()?;
            let rows = statement
                .query_map([], project_row_from_sql)
                .ok()?
                .collect::<Result<Vec<_>, _>>()
                .ok()?;
            rows
        };
        tx.commit().ok()?;
        let projects = rows
            .into_iter()
            .map(project_from_row)
            .collect::<DomainResult<Vec<_>>>()
            .ok()?;
        let by_id = projects
            .iter()
            .enumerate()
            .filter_map(|(index, project)| {
                project
                    .get("projectId")
                    .and_then(Value::as_str)
                    .map(|project_id| (project_id.to_string(), index))
            })
            .collect();
        crate::inbox_list::take_in_worktrees(&projects);
        let set = Arc::new(ProjectSet {
            projects,
            by_id,
            list_result: OnceLock::new(),
            slim_list_result: OnceLock::new(),
            slim_chosen_icon_refs_list_result: OnceLock::new(),
        });
        Some(set)
    })
    .clone()
}

/// `/api/listProjects`' result: the cached set's text when the cache holds the set, else the
/// projects just read. Both serialize to the same `{"projects":[...]}`.
pub(crate) enum ListProjectsResult {
    Cached(Arc<ProjectSet>),
    CachedSlim(Arc<ProjectSet>),
    CachedSlimChosenIconRefs(Arc<ProjectSet>),
    Read(Vec<Value>),
    Current(String),
    Versioned(Arc<ProjectSet>, String),
    /// The same list with `mutedProjectIds`, for another computer that asks with `mutes`: a mute
    /// changes no project row, so the kept text knows nothing of it.
    WithMutes(Box<ListProjectsResult>),
}

impl serde::Serialize for ListProjectsResult {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(serde::Serialize)]
        struct ListResult<'a> {
            projects: &'a [Value],
        }
        match self {
            Self::WithMutes(list) => {
                let muted = match list.as_ref() {
                    Self::Cached(set)
                    | Self::CachedSlim(set)
                    | Self::CachedSlimChosenIconRefs(set)
                    | Self::Versioned(set, _) => crate::inbox_list::muted_ids(&set.projects),
                    Self::Read(projects) => crate::inbox_list::muted_ids(projects),
                    Self::Current(_) | Self::WithMutes(_) => Vec::new(),
                };
                if muted.is_empty() {
                    return list.serialize(serializer);
                }
                let failed = <S::Error as serde::ser::Error>::custom::<serde_json::Error>;
                let list = serde_json::to_string(list).map_err(failed)?;
                let muted = serde_json::to_string(&muted).map_err(failed)?;
                let open = list.strip_suffix('}').unwrap_or(&list);
                RawValue::from_string(format!("{open},\"mutedProjectIds\":{muted}}}"))
                    .map_err(failed)?
                    .serialize(serializer)
            }
            Self::Current(revision) => {
                serde_json::json!({"projectsCurrent":true,"projectsRevision":revision})
                    .serialize(serializer)
            }
            Self::Versioned(set, revision) => {
                #[derive(serde::Serialize)]
                struct Rows<'a> {
                    projects: &'a [Value],
                    #[serde(rename = "projectsRevision")]
                    revision: &'a str,
                }
                Rows {
                    projects: &set.projects,
                    revision,
                }
                .serialize(serializer)
            }
            Self::Cached(set) => match set.list_result() {
                Some(text) => text.serialize(serializer),
                None => ListResult {
                    projects: &set.projects,
                }
                .serialize(serializer),
            },
            Self::CachedSlim(set) => match set.slim_list_result() {
                Some(text) => text.serialize(serializer),
                None => {
                    let projects: Vec<Value> = set.projects.iter().map(slim_project).collect();
                    ListResult {
                        projects: &projects,
                    }
                    .serialize(serializer)
                }
            },
            Self::CachedSlimChosenIconRefs(set) => match set.slim_chosen_icon_refs_list_result() {
                Some(text) => text.serialize(serializer),
                None => {
                    let projects: Vec<Value> = set
                        .projects
                        .iter()
                        .map(slim_project_with_chosen_icon_ref)
                        .collect();
                    ListResult {
                        projects: &projects,
                    }
                    .serialize(serializer)
                }
            },
            Self::Read(projects) => ListResult { projects }.serialize(serializer),
        }
    }
}

/// A project object without the bulky keys opt-in `slim: true` callers never read.
pub(crate) fn slim_project(project: &Value) -> Value {
    match project {
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .filter(|(key, _)| !SLIM_PROJECT_KEYS.contains(&key.as_str()))
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect(),
        ),
        other => other.clone(),
    }
}

/// [`slim_project`] with `identityIcon.iconDataUrl` replaced by its content ref
/// `identityIcon.iconRef`, matching `swap_chosen_icons_for_refs`.
pub(crate) fn slim_project_with_chosen_icon_ref(project: &Value) -> Value {
    let mut slim = slim_project(project);
    if let Some(identity_icon) = slim
        .as_object_mut()
        .and_then(|map| map.get_mut("identityIcon"))
        .and_then(Value::as_object_mut)
    {
        if let Some(icon) = identity_icon.remove("iconDataUrl") {
            if let Some(data_url) = icon.as_str().filter(|text| !text.is_empty()) {
                identity_icon.insert(
                    "iconRef".to_string(),
                    Value::String(crate::project_icon::icon_content_ref(data_url)),
                );
            }
        }
    }
    slim
}

/// A cached project as the `*_without_session_history` readers return it.
pub(crate) fn without_session_history(project: &Value) -> Value {
    match project {
        Value::Object(fields) => Value::Object(
            fields
                .iter()
                .filter(|(key, _)| key.as_str() != "previousSessionHistory")
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect(),
        ),
        other => other.clone(),
    }
}
