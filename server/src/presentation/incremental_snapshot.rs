//! Incremental and pre-serialized presentation snapshot builder.
//!
//! CDXC:StateSync 2026-12-29 WHY:
//! Rebuilding a full presentation snapshot after a single session change used to re-project all
//! ~800 projects (re-statting folder mounts, cloning base64 icons, re-hashing SHA-256 icon refs)
//! and all ~400 open sessions (re-querying auxiliary tables and re-running 14 post-projection
//! passes), taking 230-350 ms of CPU per rebuild. This module separates immutable/cached project
//! and session parts from per-request envelopes so a single-session update reuses unchanged
//! `ProjectedProjectsBlock`, `ProjectedGroup`, `ProjectedSession`, and pre-serialized `RawValue`
//! JSON fragments, while maintaining exact parity with a fresh uncached `build_snapshot` across
//! all SQLite table mutations, in-memory caches/overlays, external DB writes, and wall-clock
//! dependent rows.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use chrono::{DateTime, Utc};
use rusqlite::Connection;
use serde::ser::{SerializeMap, SerializeSeq};
use serde::{Serialize, Serializer};
use serde_json::value::RawValue;
use serde_json::{json, Map, Value};

use crate::agents::lead_links::LeadLinksSnapshotData;
use crate::agents::subworker_links::SubworkerLinksSnapshotData;
use crate::chief::ChiefRecord;
use crate::coordinators::{CoordinatorSnapshotData, SessionKey};
use crate::delayed_sends::ArmedDelayedSends;
use crate::domain::repository::ProjectSet;
use crate::domain::{DomainRepository, DomainStateError};
use crate::project_icon::SharedProjectIcon;
use crate::server::AppState;

use super::{
    apply_attention_notification_id, apply_draft_to_session, auto_settle_window_value,
    default_group_id, insert_attention_alerts, now_iso, parse_iso_ms, presentation_capabilities,
    project_presentation_project_parts, project_presentation_session_for_snapshot,
    project_sort_key, read_attention_notification_ids, read_session_agent_notes,
    read_session_chat_queue_counts, read_session_fork_families,
    select_presentation_sessions_generic, session_sort_key, should_include_presentation_project,
    stored_attention_event_id, string_field, DbFileStamp, PresentationSnapshotOverlays,
    SessionChatQueuePresentationCounts, SessionForkFamilies, StashedPromptsIndex,
    PRESENTATION_SNAPSHOT_CACHE_TTL,
};

/// Upper bound before an incremental base re-anchors with a fresh full cold build.
pub(crate) const INCREMENTAL_BASE_IDLE_TTL: Duration = Duration::from_secs(30);
const INCREMENTAL_FULL_ANCHOR_TTL: Duration = Duration::from_secs(30);

/// Presentation session keys omitted when `"slim": true`.
const SLIM_SNAPSHOT_SESSION_KEYS: &[&str] = &["tooltip", "subtitle"];

/// Per-table write generations tracked via SQLite's `update_hook` on pooled connections.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PresentationTableGens {
    pub(crate) sessions: u64,
    pub(crate) projects: u64,
    pub(crate) other_metadata: u64,
    pub(crate) notification_feed: u64,
    pub(crate) delayed_sends: u64,
    pub(crate) coordinators: u64,
    pub(crate) links: u64,
    pub(crate) chat_sidecars: u64,
}

/// Snapshot of every in-memory cache and overlay generation that affects project projection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct ProjectCachesGen {
    project_git_remote: u64,
    glab_hosts: u64,
    project_icon: u64,
    multi_repo: u64,
    project_folder_problem: u64,
    bot_projects: u64,
    bot_feed: u64,
    work_mode: u64,
    gh_cli: u64,
    main_computer: u64,
    presented_bots: u64,
    gbots_shown: bool,
    autopilot: u64,
    mutes: u64,
    workspaces_enabled: bool,
}

impl ProjectCachesGen {
    pub(crate) fn read(overlays: &PresentationSnapshotOverlays, workspaces_enabled: bool) -> Self {
        Self {
            project_git_remote: crate::project_git_remote::cache_generation(),
            glab_hosts: crate::source_control::pull_request::glab_hosts_generation(),
            project_icon: crate::project_icon::cache_generation(),
            multi_repo: crate::multi_repo::cache_generation(),
            project_folder_problem: crate::project_folder_problem::published_generation(),
            bot_projects: crate::bot_projects::published_generation(),
            bot_feed: crate::bot_feed::published_generation(),
            work_mode: crate::work_mode::presentation_generation(),
            gh_cli: crate::session_git_status::gh_cli_generation(),
            main_computer: crate::settings_sync::main_computer_generation(),
            presented_bots: overlays.presented_bots_gen(),
            gbots_shown: overlays.gbots_shown(),
            autopilot: overlays.autopilot_gen(),
            mutes: overlays.mutes_gen(),
            workspaces_enabled,
        }
    }
}

/// Snapshot of every in-memory cache and overlay generation that affects session projection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct SessionCachesGen {
    session_git_status: u64,
    gh_cli: u64,
    work_mode: u64,
    session_links: u64,
    program_status: u64,
    handover_asks: u64,
    day_brief: u64,
    overlays: PresentationSnapshotOverlays,
    workspaces_enabled: bool,
}

impl SessionCachesGen {
    pub(crate) fn read(overlays: PresentationSnapshotOverlays, workspaces_enabled: bool) -> Self {
        Self {
            session_git_status: crate::session_git_status::cache_generation(),
            gh_cli: crate::session_git_status::gh_cli_generation(),
            work_mode: crate::work_mode::presentation_generation(),
            session_links: crate::session_links::presentation_generation(),
            program_status: crate::program_status::presentation_generation(),
            handover_asks: super::handover_asks::generation(),
            day_brief: crate::gbots::day_brief_generation(),
            overlays,
            workspaces_enabled,
        }
    }
}

/// How discovered project icons should be rendered in a snapshot view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum IconViewMode {
    /// Inline `"discoveredIconDataUrl"` on each project; no `"iconsByRef"`.
    Inline,
    /// `"discoveredIconRef"` on each project; no `"iconsByRef"` (HTTP `"iconRefs": true`).
    RefsOnly,
    /// `"discoveredIconRef"` on each project + top-level `"iconsByRef"` when non-empty (WS
    /// `iconRefs=1` and HTTP `"iconsByRef": true`).
    RefsWithMap,
}

pub(crate) struct ProjectedProject {
    pub(crate) project_id: String,
    pub(crate) sort_key: String,
    pub(crate) is_supervisor: bool,
    value_without_icon: Value,
    icon: Option<SharedProjectIcon>,
}

impl ProjectedProject {
    fn non_empty_icon(&self) -> Option<&SharedProjectIcon> {
        self.icon.as_ref().filter(|icon| !icon.data_url.is_empty())
    }

    fn to_value(&self, icon_mode: IconViewMode) -> Value {
        let mut value = self.value_without_icon.clone();
        if let (Some(obj), Some(icon)) = (value.as_object_mut(), self.non_empty_icon()) {
            match icon_mode {
                IconViewMode::Inline => {
                    obj.insert(
                        "discoveredIconDataUrl".to_string(),
                        Value::String(icon.data_url.to_string()),
                    );
                }
                IconViewMode::RefsOnly | IconViewMode::RefsWithMap => {
                    obj.insert(
                        "discoveredIconRef".to_string(),
                        Value::String(icon.content_ref.to_string()),
                    );
                }
            }
        }
        value
    }
}

/// Serializes a `ProjectedProject` object inserting its icon field at the exact alphabetical key
/// position of `serde_json::Map` without cloning the project map or icon base64 string.
struct ProjectWithIconRef<'a> {
    project: &'a ProjectedProject,
    icon_mode: IconViewMode,
}

impl Serialize for ProjectWithIconRef<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let Some(fields) = self.project.value_without_icon.as_object() else {
            return self.project.value_without_icon.serialize(serializer);
        };
        let icon_entry: Option<(&'static str, &str)> =
            self.project
                .non_empty_icon()
                .map(|icon| match self.icon_mode {
                    IconViewMode::Inline => ("discoveredIconDataUrl", icon.data_url.as_ref()),
                    IconViewMode::RefsOnly | IconViewMode::RefsWithMap => {
                        ("discoveredIconRef", icon.content_ref.as_ref())
                    }
                });
        let extra = usize::from(icon_entry.is_some());
        let mut map = serializer.serialize_map(Some(fields.len() + extra))?;
        let mut pending_icon = icon_entry;
        for (key, value) in fields {
            if let Some((icon_key, icon_val)) = pending_icon {
                if icon_key < key.as_str() {
                    map.serialize_entry(icon_key, icon_val)?;
                    pending_icon = None;
                }
            }
            map.serialize_entry(key, value)?;
        }
        if let Some((icon_key, icon_val)) = pending_icon {
            map.serialize_entry(icon_key, icon_val)?;
        }
        map.end()
    }
}

struct ProjectsArrayRef<'a> {
    projects: &'a [ProjectedProject],
    icon_mode: IconViewMode,
}

impl Serialize for ProjectsArrayRef<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut seq = serializer.serialize_seq(Some(self.projects.len()))?;
        for project in self.projects {
            seq.serialize_element(&ProjectWithIconRef {
                project,
                icon_mode: self.icon_mode,
            })?;
        }
        seq.end()
    }
}

pub(crate) struct ProjectedProjectsBlock {
    project_set: Arc<ProjectSet>,
    projects_write_gen: u64,
    other_metadata_write_gen: u64,
    caches_gen: ProjectCachesGen,
    built_at: Instant,
    pub(crate) projects: Vec<ProjectedProject>,
    index_by_id: HashMap<String, usize>,
    full_projects_array_json: OnceLock<Arc<RawValue>>,
    icon_refs_projects_array_json: OnceLock<Arc<RawValue>>,
    icons_by_ref_json: OnceLock<Option<Arc<RawValue>>>,
}

impl ProjectedProjectsBlock {
    fn build(
        db: &Connection,
        project_set: Arc<ProjectSet>,
        projects_write_gen: u64,
        other_metadata_write_gen: u64,
        caches_gen: ProjectCachesGen,
    ) -> Arc<Self> {
        let mut visible: Vec<(String, &Value)> = project_set
            .projects
            .iter()
            .filter(|project| should_include_presentation_project(project))
            .map(|project| (project_sort_key(project), project))
            .collect();
        visible.sort_by(|left, right| left.0.cmp(&right.0));
        let mounts = (!visible.is_empty())
            .then(crate::project_folder_mounts::mounts)
            .flatten();
        let mut resolver = crate::project_folder_mounts::MountResolver::new(mounts.as_deref());
        let mut projects = Vec::with_capacity(visible.len());
        let mut index_by_id = HashMap::with_capacity(visible.len());
        for (sort_key, raw_project) in visible {
            let project_id = string_field(raw_project, "projectId").unwrap_or_default();
            let is_supervisor = crate::autopilot::is_supervisor_project(raw_project);
            let (mut value_without_icon, icon) =
                project_presentation_project_parts(raw_project, Some(&sort_key), &mut resolver);
            crate::settings_sync::insert_main_computer(&mut value_without_icon, db);
            let idx = projects.len();
            index_by_id.insert(project_id.clone(), idx);
            projects.push(ProjectedProject {
                project_id,
                sort_key,
                is_supervisor,
                value_without_icon,
                icon: icon.filter(|icon| !icon.data_url.is_empty()),
            });
        }
        Arc::new(Self {
            project_set,
            projects_write_gen,
            other_metadata_write_gen,
            caches_gen,
            built_at: Instant::now(),
            projects,
            index_by_id,
            full_projects_array_json: OnceLock::new(),
            icon_refs_projects_array_json: OnceLock::new(),
            icons_by_ref_json: OnceLock::new(),
        })
    }

    fn can_reuse(
        &self,
        project_set: &Arc<ProjectSet>,
        projects_write_gen: u64,
        other_metadata_write_gen: u64,
        caches_gen: ProjectCachesGen,
    ) -> bool {
        Arc::ptr_eq(&self.project_set, project_set)
            && self.projects_write_gen == projects_write_gen
            && self.other_metadata_write_gen == other_metadata_write_gen
            && self.caches_gen == caches_gen
            && self.built_at.elapsed() < PRESENTATION_SNAPSHOT_CACHE_TTL
    }

    fn raw_project(&self, project_id: &str) -> Option<&Value> {
        self.project_set.get(project_id)
    }

    fn full_projects_array_json(&self) -> &RawValue {
        self.full_projects_array_json
            .get_or_init(|| {
                let raw = serde_json::value::to_raw_value(&ProjectsArrayRef {
                    projects: &self.projects,
                    icon_mode: IconViewMode::Inline,
                })
                .expect("serialize inline presentation projects");
                Arc::from(raw)
            })
            .as_ref()
    }

    fn icon_refs_projects_array_json(&self) -> &RawValue {
        self.icon_refs_projects_array_json
            .get_or_init(|| {
                let raw = serde_json::value::to_raw_value(&ProjectsArrayRef {
                    projects: &self.projects,
                    icon_mode: IconViewMode::RefsOnly,
                })
                .expect("serialize iconRef presentation projects");
                Arc::from(raw)
            })
            .as_ref()
    }

    fn icons_by_ref_json(&self) -> Option<&RawValue> {
        self.icons_by_ref_json
            .get_or_init(|| {
                let mut icons_by_ref: BTreeMap<&str, &str> = BTreeMap::new();
                for project in &self.projects {
                    if let Some(icon) = project.non_empty_icon() {
                        icons_by_ref
                            .entry(icon.content_ref.as_ref())
                            .or_insert(icon.data_url.as_ref());
                    }
                }
                if icons_by_ref.is_empty() {
                    None
                } else {
                    let raw = serde_json::value::to_raw_value(&icons_by_ref)
                        .expect("serialize iconsByRef map");
                    Some(Arc::from(raw))
                }
            })
            .as_deref()
    }

    fn to_projects_value(&self, icon_mode: IconViewMode) -> Value {
        Value::Array(
            self.projects
                .iter()
                .map(|project| project.to_value(icon_mode))
                .collect(),
        )
    }

    fn to_icons_by_ref_value(&self) -> Option<Value> {
        let mut icons_by_ref = Map::new();
        for project in &self.projects {
            if let Some(icon) = project.non_empty_icon() {
                icons_by_ref
                    .entry(icon.content_ref.to_string())
                    .or_insert_with(|| Value::String(icon.data_url.to_string()));
            }
        }
        (!icons_by_ref.is_empty()).then_some(Value::Object(icons_by_ref))
    }
}

pub(crate) struct ProjectedGroup {
    pub(crate) project_id: String,
    pub(crate) group_id: String,
    pub(crate) sort_key: String,
    pub(crate) session_ids: Vec<String>,
    json: Arc<RawValue>,
}

impl ProjectedGroup {
    fn new(project_id: String, project_sort_key: &str, session_ids: Vec<String>) -> Arc<Self> {
        let group_id = default_group_id(&project_id);
        let sort_key = format!("{project_sort_key}:active");
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct GroupWire<'a> {
            group_id: &'a str,
            project_id: &'a str,
            session_ids: &'a [String],
            sort_key: &'a str,
            title: &'static str,
        }
        let raw = serde_json::value::to_raw_value(&GroupWire {
            group_id: &group_id,
            project_id: &project_id,
            session_ids: &session_ids,
            sort_key: &sort_key,
            title: "Active",
        })
        .expect("serialize presentation group");
        Arc::new(Self {
            project_id,
            group_id,
            sort_key,
            session_ids,
            json: Arc::from(raw),
        })
    }

    fn to_value(&self) -> Value {
        json!({
            "groupId": self.group_id,
            "projectId": self.project_id,
            "sessionIds": self.session_ids,
            "sortKey": self.sort_key,
            "title": "Active",
        })
    }
}

struct SlimSessionObjectRef<'a>(&'a Value);

impl Serialize for SlimSessionObjectRef<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let Some(obj) = self.0.as_object() else {
            return self.0.serialize(serializer);
        };
        let skipped = SLIM_SNAPSHOT_SESSION_KEYS
            .iter()
            .filter(|key| obj.contains_key(**key))
            .count();
        let mut map = serializer.serialize_map(Some(obj.len() - skipped))?;
        for (key, value) in obj {
            if SLIM_SNAPSHOT_SESSION_KEYS.contains(&key.as_str()) {
                continue;
            }
            map.serialize_entry(key, value)?;
        }
        map.end()
    }
}

pub(crate) struct ProjectedSession {
    pub(crate) key: SessionKey,
    pub(crate) agent_session_id: Option<String>,
    pub(crate) clock_dependent: bool,
    pub(crate) value: Value,
    full_json: OnceLock<Arc<RawValue>>,
    slim_json: OnceLock<Arc<RawValue>>,
}

impl ProjectedSession {
    fn full_json(&self) -> &RawValue {
        self.full_json
            .get_or_init(|| {
                let raw = serde_json::value::to_raw_value(&self.value)
                    .expect("serialize presentation session");
                Arc::from(raw)
            })
            .as_ref()
    }

    fn slim_json(&self) -> &RawValue {
        self.slim_json
            .get_or_init(|| {
                let raw = serde_json::value::to_raw_value(&SlimSessionObjectRef(&self.value))
                    .expect("serialize slim presentation session");
                Arc::from(raw)
            })
            .as_ref()
    }
}

pub(crate) struct TopLevelDocs {
    workspace_groups: Value,
    sidebar_project_collections: Value,
    sidebar_spaces: Value,
    sidebar_workspaces: Option<Value>,
    manual_order_ready: bool,
    custom_session_tags: Value,
}

impl TopLevelDocs {
    fn load(db: &Connection, workspaces_enabled: bool) -> Result<Arc<Self>, DomainStateError> {
        let workspace_groups = crate::workspace_groups::read_workspace_session_groups(db)?;
        let sidebar_project_collections =
            crate::sidebar_project_collections::read_sidebar_project_collections(db)?;
        let sidebar_spaces = crate::sidebar_spaces::read_sidebar_spaces(db)?;
        let sidebar_workspaces = if workspaces_enabled {
            Some(crate::workspaces::read_sidebar_workspaces(db)?)
        } else {
            None
        };
        let manual_order_ready = crate::session_order_start::manual_order_ready(db)?;
        let custom_session_tags = crate::custom_session_tags::read_custom_session_tags(db)?;
        Ok(Arc::new(Self {
            workspace_groups,
            sidebar_project_collections,
            sidebar_spaces,
            sidebar_workspaces,
            manual_order_ready,
            custom_session_tags,
        }))
    }
}

pub(crate) struct CachedEnrichmentState {
    notification_ids: HashMap<(String, String, String), String>,
    delayed_sends: ArmedDelayedSends,
    close_after_done: BTreeSet<SessionKey>,
    coordinators: Option<CoordinatorSnapshotData>,
    lead_links: LeadLinksSnapshotData,
    subworker_links: SubworkerLinksSnapshotData,
    chief_record: Option<ChiefRecord>,
    queue_counts: HashMap<SessionKey, SessionChatQueuePresentationCounts>,
    drafts: HashMap<SessionKey, String>,
    agent_notes: HashMap<String, String>,
    stashed_prompts: StashedPromptsIndex,
    top_level_docs: Arc<TopLevelDocs>,
}

impl CachedEnrichmentState {
    fn load(
        db: &Connection,
        repository: &DomainRepository<'_>,
        raw_by_key: &HashMap<SessionKey, Arc<Value>>,
        workspaces_enabled: bool,
    ) -> Result<Self, DomainStateError> {
        let notification_ids = read_attention_notification_ids(db)?;
        let delayed_sends = ArmedDelayedSends::load(db)?;
        let close_after_done = crate::close_after_done::read_armed(db).unwrap_or_default();
        let coordinators = CoordinatorSnapshotData::load(db, repository, Some(raw_by_key));
        let lead_links = LeadLinksSnapshotData::load(db);
        let subworker_links = SubworkerLinksSnapshotData::load(db, repository);
        let chief_record = crate::chief::read_record(db);
        let queue_counts = read_session_chat_queue_counts(db);
        let drafts = crate::session_chat_queue::read_non_blank_session_chat_draft_contents(db);
        let agent_notes = read_session_agent_notes(db);
        let stashed_prompts = StashedPromptsIndex::load(db);
        let top_level_docs = TopLevelDocs::load(db, workspaces_enabled)?;
        Ok(Self {
            notification_ids,
            delayed_sends,
            close_after_done,
            coordinators,
            lead_links,
            subworker_links,
            chief_record,
            queue_counts,
            drafts,
            agent_notes,
            stashed_prompts,
            top_level_docs,
        })
    }
}

/// Composable, pre-serialized presentation snapshot parts shared across HTTP and WebSocket views.
pub(crate) struct SnapshotParts {
    pub(crate) revision: i64,
    pub(crate) generated_at: String,
    pub(crate) auto_settle_after_days: Value,
    pub(crate) capabilities: Value,
    pub(crate) sidebar_spaces_enabled: bool,
    pub(crate) extension_panels: Option<Value>,
    pub(crate) chat_extensions: Option<Value>,
    pub(crate) top_level_docs: Arc<TopLevelDocs>,
    pub(crate) projects_block: Arc<ProjectedProjectsBlock>,
    pub(crate) groups: Vec<Arc<ProjectedGroup>>,
    pub(crate) sessions: Vec<Arc<ProjectedSession>>,
}

impl SnapshotParts {
    /// Materializes a `serde_json::Value` tree matching `build_snapshot` (+ optional icon
    /// transformation) identically. Called lazily only by consumers that inspect `Value` directly
    /// (e.g. `sessionsList` stream or tests), never by HTTP `/api/readPresentationSnapshot` or
    /// WebSocket `subscribePresentation`.
    pub(crate) fn to_value(&self, icon_mode: IconViewMode) -> Value {
        let mut root = Map::new();
        root.insert(
            "autoSettleAfterDays".to_string(),
            self.auto_settle_after_days.clone(),
        );
        root.insert("capabilities".to_string(), self.capabilities.clone());
        if let Some(chat_extensions) = &self.chat_extensions {
            root.insert("chatExtensions".to_string(), chat_extensions.clone());
        }
        root.insert(
            "customSessionTags".to_string(),
            self.top_level_docs.custom_session_tags.clone(),
        );
        if let Some(extension_panels) = &self.extension_panels {
            root.insert("extensionPanels".to_string(), extension_panels.clone());
        }
        root.insert(
            "generatedAt".to_string(),
            Value::String(self.generated_at.clone()),
        );
        root.insert(
            "groups".to_string(),
            Value::Array(self.groups.iter().map(|group| group.to_value()).collect()),
        );
        if icon_mode == IconViewMode::RefsWithMap {
            if let Some(icons_by_ref) = self.projects_block.to_icons_by_ref_value() {
                root.insert("iconsByRef".to_string(), icons_by_ref);
            }
        }
        root.insert(
            "projects".to_string(),
            self.projects_block.to_projects_value(icon_mode),
        );
        root.insert("revision".to_string(), json!(self.revision));
        root.insert(
            "sessions".to_string(),
            Value::Array(self.sessions.iter().map(|s| s.value.clone()).collect()),
        );
        root.insert(
            "sidebarProjectCollections".to_string(),
            self.top_level_docs.sidebar_project_collections.clone(),
        );
        root.insert(
            "sidebarSpaces".to_string(),
            self.top_level_docs.sidebar_spaces.clone(),
        );
        root.insert(
            "sidebarSpacesEnabled".to_string(),
            Value::Bool(self.sidebar_spaces_enabled),
        );
        if let Some(sidebar_workspaces) = &self.top_level_docs.sidebar_workspaces {
            root.insert("sidebarWorkspaces".to_string(), sidebar_workspaces.clone());
        }
        root.insert(
            "workspaceGroups".to_string(),
            self.top_level_docs.workspace_groups.clone(),
        );
        Value::Object(root)
    }

    pub(crate) fn session_keys(&self) -> impl Iterator<Item = (&str, &str)> + '_ {
        self.sessions
            .iter()
            .map(|session| (session.key.0.as_str(), session.key.1.as_str()))
    }
}

/// Zero-clone `Serialize` view over `Arc<SnapshotParts>` streaming pre-serialized `RawValue`
/// fragments for `projects`, `groups`, `sessions`, and `iconsByRef`.
pub(crate) struct SnapshotPartsView {
    parts: Arc<SnapshotParts>,
    slim: bool,
    icon_mode: IconViewMode,
}

impl SnapshotPartsView {
    pub(crate) fn new(parts: Arc<SnapshotParts>, slim: bool, icon_mode: IconViewMode) -> Self {
        Self {
            parts,
            slim,
            icon_mode,
        }
    }
}

impl Serialize for SnapshotPartsView {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let p = &self.parts;
        let icons_by_ref = (self.icon_mode == IconViewMode::RefsWithMap)
            .then(|| p.projects_block.icons_by_ref_json())
            .flatten();
        let entry_count = 11
            + usize::from(p.chat_extensions.is_some())
            + usize::from(p.extension_panels.is_some())
            + usize::from(!self.slim)
            + usize::from(icons_by_ref.is_some())
            + usize::from(p.top_level_docs.sidebar_workspaces.is_some());
        let mut map = serializer.serialize_map(Some(entry_count))?;
        map.serialize_entry("autoSettleAfterDays", &p.auto_settle_after_days)?;
        map.serialize_entry("capabilities", &p.capabilities)?;
        if let Some(chat_extensions) = &p.chat_extensions {
            map.serialize_entry("chatExtensions", chat_extensions)?;
        }
        map.serialize_entry("customSessionTags", &p.top_level_docs.custom_session_tags)?;
        if let Some(extension_panels) = &p.extension_panels {
            map.serialize_entry("extensionPanels", extension_panels)?;
        }
        map.serialize_entry("generatedAt", &p.generated_at)?;
        if !self.slim {
            map.serialize_entry("groups", &GroupsRawSeq(&p.groups))?;
        }
        if let Some(icons_by_ref) = icons_by_ref {
            map.serialize_entry("iconsByRef", icons_by_ref)?;
        }
        let projects_raw = match self.icon_mode {
            IconViewMode::Inline => p.projects_block.full_projects_array_json(),
            IconViewMode::RefsOnly | IconViewMode::RefsWithMap => {
                p.projects_block.icon_refs_projects_array_json()
            }
        };
        map.serialize_entry("projects", projects_raw)?;
        map.serialize_entry("revision", &p.revision)?;
        map.serialize_entry(
            "sessions",
            &SessionsRawSeq {
                sessions: &p.sessions,
                slim: self.slim,
            },
        )?;
        map.serialize_entry(
            "sidebarProjectCollections",
            &p.top_level_docs.sidebar_project_collections,
        )?;
        map.serialize_entry("sidebarSpaces", &p.top_level_docs.sidebar_spaces)?;
        map.serialize_entry("sidebarSpacesEnabled", &p.sidebar_spaces_enabled)?;
        if let Some(sidebar_workspaces) = &p.top_level_docs.sidebar_workspaces {
            map.serialize_entry("sidebarWorkspaces", sidebar_workspaces)?;
        }
        map.serialize_entry("workspaceGroups", &p.top_level_docs.workspace_groups)?;
        map.end()
    }
}

struct GroupsRawSeq<'a>(&'a [Arc<ProjectedGroup>]);

impl Serialize for GroupsRawSeq<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut seq = serializer.serialize_seq(Some(self.0.len()))?;
        for group in self.0 {
            seq.serialize_element(group.json.as_ref())?;
        }
        seq.end()
    }
}

struct SessionsRawSeq<'a> {
    sessions: &'a [Arc<ProjectedSession>],
    slim: bool,
}

impl Serialize for SessionsRawSeq<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut seq = serializer.serialize_seq(Some(self.sessions.len()))?;
        for session in self.sessions {
            if self.slim {
                seq.serialize_element(session.slim_json())?;
            } else {
                seq.serialize_element(session.full_json())?;
            }
        }
        seq.end()
    }
}

/// Zero-clone `Serialize` view over `Arc<SnapshotParts>` narrowed to `onlySessions`
/// (`sessionsOnly: false`), matching `FilteredSnapshotView` byte-for-byte.
pub(crate) struct FilteredSnapshotPartsView {
    parts: Arc<SnapshotParts>,
    kept_session_indices: Vec<usize>,
    slim: bool,
    icon_mode: IconViewMode,
    kept_by_project: Option<HashMap<String, HashSet<String>>>,
}

impl FilteredSnapshotPartsView {
    pub(crate) fn try_new(
        parts: Arc<SnapshotParts>,
        keys: &[(String, String)],
        slim: bool,
        icon_mode: IconViewMode,
    ) -> Option<Self> {
        let wanted: HashSet<(&str, &str)> = keys
            .iter()
            .map(|(project_id, session_id)| (project_id.as_str(), session_id.as_str()))
            .collect();
        let mut matched: HashSet<(&str, &str)> = HashSet::with_capacity(wanted.len());
        let mut kept_session_indices = Vec::with_capacity(keys.len());
        let mut kept_by_project: HashMap<String, HashSet<String>> = HashMap::new();
        for (index, session) in parts.sessions.iter().enumerate() {
            let pair = (session.key.0.as_str(), session.key.1.as_str());
            if wanted.contains(&pair) {
                matched.insert(pair);
                if !slim {
                    kept_by_project
                        .entry(session.key.0.clone())
                        .or_default()
                        .insert(session.key.1.clone());
                }
                kept_session_indices.push(index);
            }
        }
        if matched.len() < wanted.len() {
            return None;
        }
        Some(Self {
            parts,
            kept_session_indices,
            slim,
            icon_mode,
            kept_by_project: (!slim).then_some(kept_by_project),
        })
    }
}

impl Serialize for FilteredSnapshotPartsView {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let p = &self.parts;
        let icons_by_ref = (self.icon_mode == IconViewMode::RefsWithMap)
            .then(|| p.projects_block.icons_by_ref_json())
            .flatten();
        let entry_count = 11
            + usize::from(p.chat_extensions.is_some())
            + usize::from(p.extension_panels.is_some())
            + usize::from(!self.slim)
            + usize::from(icons_by_ref.is_some())
            + usize::from(p.top_level_docs.sidebar_workspaces.is_some());
        let mut map = serializer.serialize_map(Some(entry_count))?;
        map.serialize_entry("autoSettleAfterDays", &p.auto_settle_after_days)?;
        map.serialize_entry("capabilities", &p.capabilities)?;
        if let Some(chat_extensions) = &p.chat_extensions {
            map.serialize_entry("chatExtensions", chat_extensions)?;
        }
        map.serialize_entry("customSessionTags", &p.top_level_docs.custom_session_tags)?;
        if let Some(extension_panels) = &p.extension_panels {
            map.serialize_entry("extensionPanels", extension_panels)?;
        }
        map.serialize_entry("generatedAt", &p.generated_at)?;
        if !self.slim {
            if let Some(kept_by_project) = &self.kept_by_project {
                map.serialize_entry(
                    "groups",
                    &FilteredGroupsPartsRef {
                        groups: &p.groups,
                        kept_by_project,
                    },
                )?;
            }
        }
        if let Some(icons_by_ref) = icons_by_ref {
            map.serialize_entry("iconsByRef", icons_by_ref)?;
        }
        let projects_raw = match self.icon_mode {
            IconViewMode::Inline => p.projects_block.full_projects_array_json(),
            IconViewMode::RefsOnly | IconViewMode::RefsWithMap => {
                p.projects_block.icon_refs_projects_array_json()
            }
        };
        map.serialize_entry("projects", projects_raw)?;
        map.serialize_entry("revision", &p.revision)?;
        map.serialize_entry(
            "sessions",
            &FilteredSessionsPartsRef {
                sessions: &p.sessions,
                indices: &self.kept_session_indices,
                slim: self.slim,
            },
        )?;
        map.serialize_entry(
            "sidebarProjectCollections",
            &p.top_level_docs.sidebar_project_collections,
        )?;
        map.serialize_entry("sidebarSpaces", &p.top_level_docs.sidebar_spaces)?;
        map.serialize_entry("sidebarSpacesEnabled", &p.sidebar_spaces_enabled)?;
        if let Some(sidebar_workspaces) = &p.top_level_docs.sidebar_workspaces {
            map.serialize_entry("sidebarWorkspaces", sidebar_workspaces)?;
        }
        map.serialize_entry("workspaceGroups", &p.top_level_docs.workspace_groups)?;
        map.end()
    }
}

struct FilteredGroupsPartsRef<'a> {
    groups: &'a [Arc<ProjectedGroup>],
    kept_by_project: &'a HashMap<String, HashSet<String>>,
}

impl Serialize for FilteredGroupsPartsRef<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut seq = serializer.serialize_seq(Some(self.groups.len()))?;
        for group in self.groups {
            if group.session_ids.is_empty() {
                // Fast path: empty group stays identical regardless of filter.
                seq.serialize_element(group.json.as_ref())?;
            } else {
                let kept_ids = self.kept_by_project.get(&group.project_id);
                seq.serialize_element(&FilteredGroupPartRef { group, kept_ids })?;
            }
        }
        seq.end()
    }
}

struct FilteredGroupPartRef<'a> {
    group: &'a ProjectedGroup,
    kept_ids: Option<&'a HashSet<String>>,
}

impl Serialize for FilteredGroupPartRef<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut map = serializer.serialize_map(Some(5))?;
        map.serialize_entry("groupId", &self.group.group_id)?;
        map.serialize_entry("projectId", &self.group.project_id)?;
        map.serialize_entry(
            "sessionIds",
            &FilteredIdsSeq {
                ids: &self.group.session_ids,
                kept: self.kept_ids,
            },
        )?;
        map.serialize_entry("sortKey", &self.group.sort_key)?;
        map.serialize_entry("title", "Active")?;
        map.end()
    }
}

struct FilteredIdsSeq<'a> {
    ids: &'a [String],
    kept: Option<&'a HashSet<String>>,
}

impl Serialize for FilteredIdsSeq<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut seq = serializer.serialize_seq(None)?;
        if let Some(kept) = self.kept {
            for id in self.ids {
                if kept.contains(id) {
                    seq.serialize_element(id)?;
                }
            }
        }
        seq.end()
    }
}

struct FilteredSessionsPartsRef<'a> {
    sessions: &'a [Arc<ProjectedSession>],
    indices: &'a [usize],
    slim: bool,
}

impl Serialize for FilteredSessionsPartsRef<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut seq = serializer.serialize_seq(Some(self.indices.len()))?;
        for &index in self.indices {
            if let Some(session) = self.sessions.get(index) {
                if self.slim {
                    seq.serialize_element(session.slim_json())?;
                } else {
                    seq.serialize_element(session.full_json())?;
                }
            }
        }
        seq.end()
    }
}

/// Persistent incremental snapshot state retained per database (bounded by TTL and DB count) so
/// single-session changes patch only the affected session(s) and group(s).
pub(crate) struct IncrementalSnapshotBase {
    pub(crate) db_path: String,
    pub(crate) server_id: String,
    pub(crate) table_gens: PresentationTableGens,
    pub(crate) any_pooled_write_gen: u64,
    pub(crate) db_stamp: DbFileStamp,
    pub(crate) session_caches_gen: SessionCachesGen,
    pub(crate) workspaces_enabled: bool,
    pub(crate) full_anchor_at: Instant,
    pub(crate) last_used_at: Instant,
    pub(crate) projects_block: Arc<ProjectedProjectsBlock>,
    pub(crate) families: Arc<SessionForkFamilies>,
    pub(crate) raw_sessions_by_key: HashMap<SessionKey, Arc<Value>>,
    /// Per visible project (indexed identically to `projects_block.projects`), its group and
    /// ordered projected sessions.
    pub(crate) project_groups: Vec<Arc<ProjectedGroup>>,
    pub(crate) project_sessions: Vec<Vec<Arc<ProjectedSession>>>,
    pub(crate) clock_dependent_keys: Vec<SessionKey>,
    pub(crate) enrichment: CachedEnrichmentState,
}

pub(crate) struct BuildSnapshotPartsInputs<'a> {
    pub(crate) state: &'a AppState,
    pub(crate) db: &'a Connection,
    pub(crate) server_id: &'a str,
    pub(crate) revision: i64,
    pub(crate) auto_settle_after_days: Option<f64>,
    pub(crate) sidebar_v2_selected: bool,
    pub(crate) sidebar_spaces_enabled: bool,
    pub(crate) workspaces_enabled: bool,
    pub(crate) overlays: PresentationSnapshotOverlays,
    pub(crate) table_gens: PresentationTableGens,
    pub(crate) any_pooled_write_gen: u64,
    pub(crate) db_path: Option<&'a str>,
    pub(crate) db_stamp: Option<DbFileStamp>,
    pub(crate) sessions: Vec<Arc<Value>>,
}

pub(crate) struct BuildSnapshotPartsOutput {
    pub(crate) parts: Arc<SnapshotParts>,
    pub(crate) next_base: Option<IncrementalSnapshotBase>,
    pub(crate) used_incremental: bool,
}

#[allow(clippy::too_many_arguments)]
fn project_one_session(
    db: &Connection,
    repository: &DomainRepository<'_>,
    raw_project: &Value,
    is_supervisor_project: bool,
    group_id: &str,
    raw_session: &Arc<Value>,
    sort_key: Option<&str>,
    families: &SessionForkFamilies,
    enrichment: &CachedEnrichmentState,
    generated_at: &str,
    generated_at_ms: i64,
    now_utc: DateTime<Utc>,
) -> Arc<ProjectedSession> {
    let project_id = string_field(raw_session, "projectId").unwrap_or_default();
    let session_id = string_field(raw_session, "sessionId").unwrap_or_default();
    let key = (project_id.clone(), session_id.clone());

    let (mut val, mut clock_dependent) = project_presentation_session_for_snapshot(
        raw_project,
        group_id,
        raw_session,
        generated_at,
        generated_at_ms,
        sort_key,
        true,
    );
    if let Some(output) = val.as_object_mut() {
        families.insert_fork_fields(&session_id, output);
    }
    apply_attention_notification_id(
        &mut val,
        stored_attention_event_id(raw_session).as_deref(),
        &enrichment.notification_ids,
    );
    if enrichment.delayed_sends.apply_to_session(&mut val, now_utc) {
        clock_dependent = true;
    }
    crate::close_after_done::apply_close_after_done_to_session(
        &mut val,
        &enrichment.close_after_done,
    );
    if let Some(coordinators) = enrichment.coordinators.as_ref() {
        let (_is_coord, coord_clock) = coordinators.apply_to_session(
            db,
            repository,
            &mut val,
            Some(raw_session.as_ref()),
            generated_at,
            now_utc,
        );
        clock_dependent |= coord_clock;
    }
    enrichment.lead_links.apply_to_session(&mut val);
    enrichment.subworker_links.apply_to_session(&mut val);
    if let Some(chief) = enrichment.chief_record.as_ref() {
        crate::chief::apply_chief_earlier(&mut val, chief);
    }
    let is_background = is_supervisor_project
        || crate::worker_alerts::is_background_session_in_project(
            is_supervisor_project,
            raw_session,
        );
    insert_attention_alerts(&mut val, is_background);
    if let Some(counts) = enrichment.queue_counts.get(&key) {
        if let Some(obj) = val.as_object_mut() {
            counts.insert(obj);
        }
    }
    if let Some(content) = enrichment.drafts.get(&key) {
        apply_draft_to_session(&mut val, content);
    }
    let agent_session_id = val
        .get("agentSessionId")
        .and_then(Value::as_str)
        .map(str::to_string);
    if let Some(aid) = agent_session_id.as_deref() {
        if let Some(note) = enrichment.agent_notes.get(aid) {
            if let Some(obj) = val.as_object_mut() {
                obj.insert("sessionNote".to_string(), Value::String(note.clone()));
            }
        }
    }
    enrichment.stashed_prompts.apply_to_session(&mut val);

    Arc::new(ProjectedSession {
        key,
        agent_session_id,
        clock_dependent,
        value: val,
        full_json: OnceLock::new(),
        slim_json: OnceLock::new(),
    })
}

fn assemble_capabilities(sidebar_v2_selected: bool, manual_order_ready: bool) -> Value {
    let mut caps = presentation_capabilities(sidebar_v2_selected);
    if manual_order_ready {
        if let Some(obj) = caps.as_object_mut() {
            obj.insert("manualSessionOrder".to_string(), Value::Bool(true));
        }
    }
    caps
}

fn auto_settle_value(auto_settle_after_days: Option<f64>) -> Value {
    match auto_settle_after_days {
        Some(days) => auto_settle_window_value(days),
        None => Value::Null,
    }
}

fn diff_map_keys<K, V>(old: &HashMap<K, V>, new: &HashMap<K, V>) -> Vec<K>
where
    K: Eq + std::hash::Hash + Clone,
    V: PartialEq,
{
    let mut changed = Vec::new();
    for (k, v) in new {
        if old.get(k) != Some(v) {
            changed.push(k.clone());
        }
    }
    for k in old.keys() {
        if !new.contains_key(k) {
            changed.push(k.clone());
        }
    }
    changed
}

/// Builds `SnapshotParts`, reusing `prev_base` incrementally whenever safe and exact, or
/// performing a fast cold build otherwise.
pub(crate) fn build_presentation_snapshot_parts(
    inputs: BuildSnapshotPartsInputs<'_>,
    prev_base: Option<IncrementalSnapshotBase>,
) -> Result<BuildSnapshotPartsOutput, DomainStateError> {
    let BuildSnapshotPartsInputs {
        state,
        db,
        server_id,
        revision,
        auto_settle_after_days,
        sidebar_v2_selected,
        sidebar_spaces_enabled,
        workspaces_enabled,
        overlays,
        table_gens,
        any_pooled_write_gen,
        db_path,
        db_stamp,
        sessions,
    } = inputs;

    let repository = DomainRepository::new(db, server_id);
    let families = read_session_fork_families(db, server_id)?;
    let (project_set, project_set_cached) = match repository.cached_project_metadata() {
        Some(set) => (set, true),
        None => (
            Arc::new(ProjectSet::from_projects(
                repository.list_projects_without_session_history()?,
            )),
            false,
        ),
    };
    let project_caches_gen = ProjectCachesGen::read(&overlays, workspaces_enabled);
    let session_caches_gen = SessionCachesGen::read(overlays, workspaces_enabled);
    let now_utc = Utc::now();
    let generated_at = now_iso();
    let generated_at_ms = parse_iso_ms(&generated_at).unwrap_or_else(|| now_utc.timestamp_millis());
    let now_instant = Instant::now();

    let mut raw_sessions_by_key: HashMap<SessionKey, Arc<Value>> =
        HashMap::with_capacity(sessions.len());
    for session in &sessions {
        if let (Some(pid), Some(sid)) = (
            session.get("projectId").and_then(Value::as_str),
            session.get("sessionId").and_then(Value::as_str),
        ) {
            raw_sessions_by_key.insert((pid.to_string(), sid.to_string()), Arc::clone(session));
        }
    }

    // Decide whether `prev_base` can safely serve as an incremental base.
    let reusable_base = prev_base.filter(|base| {
        let Some(path) = db_path else {
            return false;
        };
        let Some(curr_stamp) = db_stamp.as_ref() else {
            return false;
        };
        if !project_set_cached
            || base.db_path != path
            || base.server_id != server_id
            || base.full_anchor_at.elapsed() >= INCREMENTAL_FULL_ANCHOR_TTL
        {
            return false;
        }
        // Reject immediately if an external/unpooled SQLite writer modified state.db while no
        // pooled write ran.
        if base.any_pooled_write_gen == any_pooled_write_gen && base.db_stamp != *curr_stamp {
            return false;
        }
        // Any change to the projects table or ProjectSet falls back to the fast cold path so
        // project visibility, customAgents, worktree/gitConfig, and group ordering rebuild cleanly.
        Arc::ptr_eq(&base.projects_block.project_set, &project_set)
            && base.table_gens.projects == table_gens.projects
    });

    if let Some(mut base) = reusable_base {
        // --- Incremental path ---
        let projects_block = if base.projects_block.can_reuse(
            &project_set,
            table_gens.projects,
            table_gens.other_metadata,
            project_caches_gen,
        ) {
            Arc::clone(&base.projects_block)
        } else {
            ProjectedProjectsBlock::build(
                db,
                Arc::clone(&project_set),
                table_gens.projects,
                table_gens.other_metadata,
                project_caches_gen,
            )
        };

        let mut all_sessions_dirty = base.session_caches_gen != session_caches_gen;
        let mut dirty_sessions: HashSet<SessionKey> = HashSet::new();
        let mut dirty_projects: HashSet<String> = HashSet::new();

        if base.table_gens.other_metadata != table_gens.other_metadata {
            if let Some(path) = db_path {
                super::snapshot::presentation_db_write_track(path)
                    .remember_known_metadata_rowids(db);
            }
            base.enrichment.top_level_docs = TopLevelDocs::load(db, workspaces_enabled)?;
            base.enrichment.close_after_done =
                crate::close_after_done::read_armed(db).unwrap_or_default();
            base.enrichment.chief_record = crate::chief::read_record(db);
            base.enrichment.coordinators =
                CoordinatorSnapshotData::load(db, &repository, Some(&raw_sessions_by_key));
            base.enrichment.lead_links = LeadLinksSnapshotData::load(db);
            base.enrichment.subworker_links = SubworkerLinksSnapshotData::load(db, &repository);
            all_sessions_dirty = true;
        } else if base.workspaces_enabled != workspaces_enabled {
            base.enrichment.top_level_docs = TopLevelDocs::load(db, workspaces_enabled)?;
            all_sessions_dirty = true;
        }

        if base.table_gens.notification_feed != table_gens.notification_feed {
            let next_ids = read_attention_notification_ids(db)?;
            if !all_sessions_dirty {
                for (pid, sid, _) in diff_map_keys(&base.enrichment.notification_ids, &next_ids) {
                    dirty_sessions.insert((pid, sid));
                }
            }
            base.enrichment.notification_ids = next_ids;
        }

        if base.table_gens.delayed_sends != table_gens.delayed_sends {
            let next_ds = ArmedDelayedSends::load(db)?;
            if !all_sessions_dirty {
                for key in base.enrichment.delayed_sends.keys().chain(next_ds.keys()) {
                    dirty_sessions.insert(key.clone());
                }
            }
            base.enrichment.delayed_sends = next_ds;
        }

        if base.table_gens.other_metadata == table_gens.other_metadata
            && base.table_gens.coordinators != table_gens.coordinators
        {
            let next_coord =
                CoordinatorSnapshotData::load(db, &repository, Some(&raw_sessions_by_key));
            let next_subs = SubworkerLinksSnapshotData::load(db, &repository);
            if !all_sessions_dirty {
                if let Some(old) = base.enrichment.coordinators.as_ref() {
                    dirty_sessions.extend(old.involved_keys());
                }
                if let Some(new) = next_coord.as_ref() {
                    dirty_sessions.extend(new.involved_keys());
                }
                dirty_sessions.extend(base.enrichment.subworker_links.involved_keys());
                dirty_sessions.extend(next_subs.involved_keys());
            }
            base.enrichment.coordinators = next_coord;
            base.enrichment.subworker_links = next_subs;
        }

        if base.table_gens.other_metadata == table_gens.other_metadata
            && base.table_gens.links != table_gens.links
        {
            let next_leads = LeadLinksSnapshotData::load(db);
            let next_subs = SubworkerLinksSnapshotData::load(db, &repository);
            if !all_sessions_dirty {
                dirty_sessions.extend(base.enrichment.lead_links.involved_keys());
                dirty_sessions.extend(next_leads.involved_keys());
                dirty_sessions.extend(base.enrichment.subworker_links.involved_keys());
                dirty_sessions.extend(next_subs.involved_keys());
            }
            base.enrichment.lead_links = next_leads;
            base.enrichment.subworker_links = next_subs;
        }

        if base.table_gens.chat_sidecars != table_gens.chat_sidecars {
            let next_queue = read_session_chat_queue_counts(db);
            let next_drafts =
                crate::session_chat_queue::read_non_blank_session_chat_draft_contents(db);
            let next_notes = read_session_agent_notes(db);
            let next_stashed = StashedPromptsIndex::load(db);
            if !all_sessions_dirty {
                dirty_sessions.extend(diff_map_keys(&base.enrichment.queue_counts, &next_queue));
                dirty_sessions.extend(diff_map_keys(&base.enrichment.drafts, &next_drafts));
                let mut dirty_agent_ids: HashSet<String> =
                    diff_map_keys(&base.enrichment.agent_notes, &next_notes)
                        .into_iter()
                        .collect();
                if !(base.enrichment.stashed_prompts.is_empty() && next_stashed.is_empty()) {
                    for key in base
                        .enrichment
                        .stashed_prompts
                        .session_keys()
                        .chain(next_stashed.session_keys())
                    {
                        dirty_sessions.insert(key.clone());
                    }
                    for aid in base
                        .enrichment
                        .stashed_prompts
                        .agent_session_ids()
                        .chain(next_stashed.agent_session_ids())
                    {
                        dirty_agent_ids.insert(aid.clone());
                    }
                }
                if !dirty_agent_ids.is_empty() {
                    for project_list in &base.project_sessions {
                        for projected in project_list {
                            if projected
                                .agent_session_id
                                .as_deref()
                                .is_some_and(|aid| dirty_agent_ids.contains(aid))
                            {
                                dirty_sessions.insert(projected.key.clone());
                            }
                        }
                    }
                }
            }
            base.enrichment.queue_counts = next_queue;
            base.enrichment.drafts = next_drafts;
            base.enrichment.agent_notes = next_notes;
            base.enrichment.stashed_prompts = next_stashed;
        }

        // Diff raw session rows by Arc::ptr_eq (~12 µs for 400 rows).
        let mut changed_or_added_or_removed: Vec<SessionKey> = Vec::new();
        for (key, curr_raw) in &raw_sessions_by_key {
            let changed = base
                .raw_sessions_by_key
                .get(key)
                .is_none_or(|prev_raw| !Arc::ptr_eq(prev_raw, curr_raw));
            if changed {
                dirty_sessions.insert(key.clone());
                dirty_projects.insert(key.0.clone());
                changed_or_added_or_removed.push(key.clone());
            }
        }
        for key in base.raw_sessions_by_key.keys() {
            if !raw_sessions_by_key.contains_key(key) {
                dirty_sessions.insert(key.clone());
                dirty_projects.insert(key.0.clone());
                changed_or_added_or_removed.push(key.clone());
            }
        }

        // Re-evaluate clock-dependent sessions (working stints, delayed sends, pending renames,
        // snoozed waits, GBot chats, Gx Air coordinators, uncached handovers).
        if !all_sessions_dirty {
            for key in &base.clock_dependent_keys {
                dirty_sessions.insert(key.clone());
            }
        }

        // Re-evaluate any session whose fork-family fields changed.
        if !all_sessions_dirty && !Arc::ptr_eq(&base.families, &families) {
            for key in raw_sessions_by_key.keys() {
                if !base.families.same_fork_fields(&families, &key.1) {
                    dirty_sessions.insert(key.clone());
                }
            }
        }

        // Cross-session coordinator main-selection and subworker opener invalidation.
        if !changed_or_added_or_removed.is_empty() {
            let mut affected_coord_projects: HashSet<String> = HashSet::new();
            if let Some(coordinators) = base.enrichment.coordinators.as_ref() {
                for key in &changed_or_added_or_removed {
                    if coordinators.is_coordinator(key) {
                        affected_coord_projects.insert(key.0.clone());
                    }
                }
            }
            if !affected_coord_projects.is_empty() {
                if let Some(coordinators) = base.enrichment.coordinators.as_mut() {
                    coordinators.refresh_mains(db, &repository, Some(&raw_sessions_by_key));
                    if !all_sessions_dirty {
                        for pid in &affected_coord_projects {
                            for key in coordinators.coordinator_keys_in_project(pid) {
                                dirty_sessions.insert(key.clone());
                            }
                        }
                    }
                }
            }
            for key in &changed_or_added_or_removed {
                if base.enrichment.subworker_links.is_opener(key) {
                    base.enrichment
                        .subworker_links
                        .refresh_opener(db, &repository, key);
                    if !all_sessions_dirty {
                        dirty_sessions.insert(key.clone());
                        for sub in base.enrichment.subworker_links.subworkers_of(key) {
                            dirty_sessions.insert(sub.clone());
                        }
                    }
                }
            }
        }

        // Group incoming raw sessions ONLY for projects whose membership/sort order changed.
        let mut raw_for_dirty_projects: HashMap<&str, Vec<Arc<Value>>> = HashMap::new();
        if !dirty_projects.is_empty() {
            for session in &sessions {
                if let Some(pid) = session.get("projectId").and_then(Value::as_str) {
                    if dirty_projects.contains(pid) {
                        raw_for_dirty_projects
                            .entry(pid)
                            .or_default()
                            .push(Arc::clone(session));
                    }
                }
            }
        }

        // Patch affected projects/sessions in place on `base.project_groups` and
        // `base.project_sessions`.
        let mut dirty_session_projects: HashSet<usize> = HashSet::new();
        if !all_sessions_dirty {
            for key in &dirty_sessions {
                if let Some(&idx) = projects_block.index_by_id.get(&key.0) {
                    dirty_session_projects.insert(idx);
                }
            }
        }

        let mut next_clock_dependent_keys: Vec<SessionKey> = Vec::new();
        let mut flat_sessions: Vec<Arc<ProjectedSession>> = Vec::with_capacity(sessions.len());

        for (proj_idx, projected_project) in projects_block.projects.iter().enumerate() {
            let pid = projected_project.project_id.as_str();
            let raw_project = projects_block.raw_project(pid);

            if dirty_projects.contains(pid) {
                // Membership or sort order for this project may have changed: re-select, sort,
                // reuse unchanged ProjectedSessions, and rebuild this one ProjectedGroup.
                let mut prev_by_key: HashMap<SessionKey, Arc<ProjectedSession>> =
                    std::mem::take(&mut base.project_sessions[proj_idx])
                        .into_iter()
                        .map(|s| (s.key.clone(), s))
                        .collect();
                let mut project_raw = raw_for_dirty_projects.remove(pid).unwrap_or_default();
                project_raw = select_presentation_sessions_generic(project_raw);
                let mut keyed: Vec<(String, Arc<Value>)> = project_raw
                    .into_iter()
                    .map(|s| (session_sort_key(&s), s))
                    .collect();
                keyed.sort_by(|left, right| left.0.cmp(&right.0));
                let group_id = default_group_id(pid);
                let mut next_list = Vec::with_capacity(keyed.len());
                let mut session_ids = Vec::with_capacity(keyed.len());
                for (sort_key, raw_session) in keyed {
                    let sid = string_field(&raw_session, "sessionId").unwrap_or_default();
                    let key = (pid.to_string(), sid.clone());
                    let projected = if !all_sessions_dirty && !dirty_sessions.contains(&key) {
                        if let Some(existing) = prev_by_key.remove(&key) {
                            existing
                        } else if let Some(raw_project) = raw_project {
                            project_one_session(
                                db,
                                &repository,
                                raw_project,
                                projected_project.is_supervisor,
                                &group_id,
                                &raw_session,
                                Some(&sort_key),
                                &families,
                                &base.enrichment,
                                &generated_at,
                                generated_at_ms,
                                now_utc,
                            )
                        } else {
                            continue;
                        }
                    } else if let Some(raw_project) = raw_project {
                        project_one_session(
                            db,
                            &repository,
                            raw_project,
                            projected_project.is_supervisor,
                            &group_id,
                            &raw_session,
                            Some(&sort_key),
                            &families,
                            &base.enrichment,
                            &generated_at,
                            generated_at_ms,
                            now_utc,
                        )
                    } else {
                        continue;
                    };
                    if !sid.is_empty() {
                        session_ids.push(sid);
                    }
                    next_list.push(projected);
                }
                base.project_groups[proj_idx] =
                    ProjectedGroup::new(pid.to_string(), &projected_project.sort_key, session_ids);
                base.project_sessions[proj_idx] = next_list;
            } else if all_sessions_dirty || dirty_session_projects.contains(&proj_idx) {
                // Project membership & sort order unchanged; replace only dirty sessions in place.
                if let Some(raw_project) = raw_project {
                    let group_id = default_group_id(pid);
                    for slot in &mut base.project_sessions[proj_idx] {
                        if all_sessions_dirty || dirty_sessions.contains(&slot.key) {
                            if let Some(raw_session) = raw_sessions_by_key.get(&slot.key) {
                                *slot = project_one_session(
                                    db,
                                    &repository,
                                    raw_project,
                                    projected_project.is_supervisor,
                                    &group_id,
                                    raw_session,
                                    None,
                                    &families,
                                    &base.enrichment,
                                    &generated_at,
                                    generated_at_ms,
                                    now_utc,
                                );
                            }
                        }
                    }
                }
            }

            for projected in &base.project_sessions[proj_idx] {
                if projected.clock_dependent {
                    next_clock_dependent_keys.push(projected.key.clone());
                }
                flat_sessions.push(Arc::clone(projected));
            }
        }

        let top_level_docs = Arc::clone(&base.enrichment.top_level_docs);
        let capabilities =
            assemble_capabilities(sidebar_v2_selected, top_level_docs.manual_order_ready);
        let parts = Arc::new(SnapshotParts {
            revision,
            generated_at,
            auto_settle_after_days: auto_settle_value(auto_settle_after_days),
            capabilities,
            sidebar_spaces_enabled,
            extension_panels: crate::extensions::ext_api::extension_panels_presentation_value(
                state,
            ),
            chat_extensions: crate::extensions::script::service::chat_extensions_presentation_value(
                state,
            ),
            top_level_docs,
            projects_block: Arc::clone(&projects_block),
            groups: base.project_groups.clone(),
            sessions: flat_sessions,
        });

        base.table_gens = table_gens;
        base.any_pooled_write_gen = any_pooled_write_gen;
        if let Some(stamp) = db_stamp {
            base.db_stamp = stamp;
        }
        base.session_caches_gen = session_caches_gen;
        base.workspaces_enabled = workspaces_enabled;
        base.last_used_at = now_instant;
        base.projects_block = projects_block;
        base.families = families;
        base.raw_sessions_by_key = raw_sessions_by_key;
        base.clock_dependent_keys = next_clock_dependent_keys;

        return Ok(BuildSnapshotPartsOutput {
            parts,
            next_base: Some(base),
            used_incremental: true,
        });
    }

    // --- Fast cold rebuild path ---
    if let Some(path) = db_path {
        super::snapshot::presentation_db_write_track(path).remember_known_metadata_rowids(db);
    }
    let projects_block = ProjectedProjectsBlock::build(
        db,
        Arc::clone(&project_set),
        table_gens.projects,
        table_gens.other_metadata,
        project_caches_gen,
    );
    let enrichment =
        CachedEnrichmentState::load(db, &repository, &raw_sessions_by_key, workspaces_enabled)?;

    let mut sessions_by_project: HashMap<&str, Vec<Arc<Value>>> = HashMap::new();
    for session in &sessions {
        if let Some(pid) = session.get("projectId").and_then(Value::as_str) {
            sessions_by_project
                .entry(pid)
                .or_default()
                .push(Arc::clone(session));
        }
    }

    let mut project_groups = Vec::with_capacity(projects_block.projects.len());
    let mut project_sessions = Vec::with_capacity(projects_block.projects.len());
    let mut flat_sessions = Vec::with_capacity(sessions.len());
    let mut clock_dependent_keys = Vec::new();

    for projected_project in &projects_block.projects {
        let pid = projected_project.project_id.as_str();
        let group_id = default_group_id(pid);
        let raw_project = projects_block.raw_project(pid);
        let mut proj_raw = sessions_by_project.remove(pid).unwrap_or_default();
        proj_raw = select_presentation_sessions_generic(proj_raw);
        let mut keyed: Vec<(String, Arc<Value>)> = proj_raw
            .into_iter()
            .map(|s| (session_sort_key(&s), s))
            .collect();
        keyed.sort_by(|left, right| left.0.cmp(&right.0));
        let mut proj_projected = Vec::with_capacity(keyed.len());
        let mut session_ids = Vec::with_capacity(keyed.len());
        if let Some(raw_project) = raw_project {
            for (sort_key, raw_session) in keyed {
                let sid = string_field(&raw_session, "sessionId").unwrap_or_default();
                let projected = project_one_session(
                    db,
                    &repository,
                    raw_project,
                    projected_project.is_supervisor,
                    &group_id,
                    &raw_session,
                    Some(&sort_key),
                    &families,
                    &enrichment,
                    &generated_at,
                    generated_at_ms,
                    now_utc,
                );
                if projected.clock_dependent {
                    clock_dependent_keys.push(projected.key.clone());
                }
                if !sid.is_empty() {
                    session_ids.push(sid);
                }
                flat_sessions.push(Arc::clone(&projected));
                proj_projected.push(projected);
            }
        }
        project_groups.push(ProjectedGroup::new(
            pid.to_string(),
            &projected_project.sort_key,
            session_ids,
        ));
        project_sessions.push(proj_projected);
    }

    let top_level_docs = Arc::clone(&enrichment.top_level_docs);
    let capabilities =
        assemble_capabilities(sidebar_v2_selected, top_level_docs.manual_order_ready);
    let parts = Arc::new(SnapshotParts {
        revision,
        generated_at,
        auto_settle_after_days: auto_settle_value(auto_settle_after_days),
        capabilities,
        sidebar_spaces_enabled,
        extension_panels: crate::extensions::ext_api::extension_panels_presentation_value(state),
        chat_extensions: crate::extensions::script::service::chat_extensions_presentation_value(
            state,
        ),
        top_level_docs,
        projects_block: Arc::clone(&projects_block),
        groups: project_groups.clone(),
        sessions: flat_sessions,
    });

    let next_base = match (db_path, db_stamp) {
        (Some(path), Some(stamp)) if project_set_cached => Some(IncrementalSnapshotBase {
            db_path: path.to_string(),
            server_id: server_id.to_string(),
            table_gens,
            any_pooled_write_gen,
            db_stamp: stamp,
            session_caches_gen,
            workspaces_enabled,
            full_anchor_at: now_instant,
            last_used_at: now_instant,
            projects_block,
            families,
            raw_sessions_by_key,
            project_groups,
            project_sessions,
            clock_dependent_keys,
            enrichment,
        }),
        _ => None,
    };

    Ok(BuildSnapshotPartsOutput {
        parts,
        next_base,
        used_incremental: false,
    })
}
