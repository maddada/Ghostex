//! The opt-in `slim` shapes of `/api/listSessions` and `/api/readPresentationSnapshot`.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use serde::ser::{SerializeMap, SerializeSeq};
use serde::{Serialize, Serializer};
use serde_json::{Map, Value};

/// `runtimeSettings` keys a slim `listSessions` row leaves out.
const SLIM_RUNTIME_KEYS: &[&str] = &[
    "firstUserMessage",
    "sessionLinks",
    "agentCommand",
    "accountCommand",
    "accountBaseCommand",
];

/// `launchSettings` keys a slim `listSessions` row leaves out.
const SLIM_LAUNCH_KEYS: &[&str] = &["agentLaunchPlan"];

/// Presentation session keys a slim snapshot leaves out.
const SLIM_SNAPSHOT_SESSION_KEYS: &[&str] = &["tooltip", "subtitle"];

/// Whether the request set the boolean `key` (`"slim": true`, `"iconRefs": true`).
pub(super) fn wants(params: &Map<String, Value>, key: &str) -> bool {
    params.get(key).and_then(Value::as_bool) == Some(true)
}

/**
CDXC:StateSync 2026-12-08 WHY:
`listSessions` was 4.4 MB for 1,180 rows on a working machine, and more than half of it was five `runtimeSettings` texts and the stored launch plan: the first prompt (1.0 MB), the launch plan (0.7 MB), the account and agent command lines (0.4 MB) and the session's link list (0.2 MB). No caller of the list reads them (the CLI inventory and selectors, the tray, voice, Live Activity, the coordinator's remote check, the desktop's terminal list, the phone's run-in-terminal); the session's own routes still return them. A caller that sends `"slim": true` gets rows without those keys; every other row field, and the rows themselves, are the same. Without `slim` the reply is unchanged, so phones from 11.2.1 and older CLIs see the old shape, and an older gxserver ignores the flag and sends full rows, which a slim caller reads the same way.
*/
pub(super) fn slim_listed_sessions(sessions: &mut [Value]) {
    for session in sessions {
        let Some(row) = session.as_object_mut() else {
            continue;
        };
        if let Some(runtime) = row
            .get_mut("runtimeSettings")
            .and_then(Value::as_object_mut)
        {
            for key in SLIM_RUNTIME_KEYS {
                runtime.remove(*key);
            }
        }
        if let Some(launch) = row.get_mut("launchSettings").and_then(Value::as_object_mut) {
            for key in SLIM_LAUNCH_KEYS {
                launch.remove(*key);
            }
        }
    }
}

/**
CDXC:StateSync 2026-12-08 WHY:
The `ghostex sessions` inventory (which the phone's session list runs through, over SSH and on the `sessionsList` stream) reads the presentation snapshot only for its session fields, project fields and side state, and the snapshot was 2.2 MB on a working machine, three quarters of it the projects' icons. Two opt-ins trim what it never uses. `slim` drops the top-level `groups` (the CLI orders by the session rows) and each session's `tooltip` and `subtitle` (hover text the CLI never reads). `iconRefs` sends each project's discovered icon as `discoveredIconRef`, the same content ref `ghostex sessions --icon-refs` already gives the phone (ghostex_cli/sessions/icon_refs.rs), so the icons' base64 no longer crosses gxserver's loopback on every poll just to be hashed away. Space logos stay data URLs: the phone summary rebuilds each Space row and hashes its logo itself. Without the flags the snapshot is unchanged; an older gxserver ignores them and sends the full snapshot, which the CLI swaps itself as before.
*/
pub(in crate::server) fn slim_presentation_snapshot(
    response: &mut Value,
    slim: bool,
    icon_refs: bool,
) {
    let Some(snapshot) = response.get_mut("snapshot").and_then(Value::as_object_mut) else {
        return;
    };
    if slim {
        snapshot.remove("groups");
        if let Some(sessions) = snapshot.get_mut("sessions").and_then(Value::as_array_mut) {
            for session in sessions.iter_mut().filter_map(Value::as_object_mut) {
                for key in SLIM_SNAPSHOT_SESSION_KEYS {
                    session.remove(*key);
                }
            }
        }
    }
    if icon_refs {
        if let Some(projects) = snapshot.get_mut("projects").and_then(Value::as_array_mut) {
            for project in projects.iter_mut().filter_map(Value::as_object_mut) {
                let Some(icon) = project.remove("discoveredIconDataUrl") else {
                    continue;
                };
                // An empty or non-text value is dropped, as the CLI's own swap does.
                if let Some(data_url) = icon.as_str().filter(|text| !text.is_empty()) {
                    project.insert(
                        "discoveredIconRef".to_string(),
                        Value::String(crate::project_icon::icon_content_ref(data_url)),
                    );
                }
            }
        }
    }
}

/// Builds a copy of a presentation snapshot with `discoveredIconDataUrl` replaced by
/// `discoveredIconRef` (dropping empty or non-text values) and WITHOUT an `iconsByRef` map.
///
/// Used by HTTP `/api/readPresentationSnapshot` when `"iconRefs": true`: HTTP callers fetch icons
/// separately by ref and never read `iconsByRef`, unlike WebSocket `subscribePresentation`
/// (`deduplicate_snapshot_icons`). Copies every project field except `discoveredIconDataUrl` so
/// inline base64 data URLs are neither cloned nor shipped on HTTP responses.
pub(crate) fn strip_snapshot_icons_to_refs(snapshot: &Value) -> Value {
    let Some(root) = snapshot.as_object() else {
        return snapshot.clone();
    };
    let mut out = Map::with_capacity(root.len());
    for (key, value) in root {
        if key == "iconsByRef" {
            continue;
        }
        if key == "projects" {
            if let Some(projects) = value.as_array() {
                let mut next_projects = Vec::with_capacity(projects.len());
                for project in projects {
                    if let Some(obj) = project.as_object() {
                        let mut next_obj = Map::with_capacity(obj.len());
                        let mut icon_ref: Option<String> = None;
                        for (pk, pv) in obj {
                            if pk == "discoveredIconDataUrl" {
                                if let Some(data_url) = pv.as_str().filter(|t| !t.is_empty()) {
                                    icon_ref =
                                        Some(crate::project_icon::icon_content_ref(data_url));
                                }
                                continue;
                            }
                            next_obj.insert(pk.clone(), pv.clone());
                        }
                        if let Some(icon_ref) = icon_ref {
                            next_obj
                                .insert("discoveredIconRef".to_string(), Value::String(icon_ref));
                        }
                        next_projects.push(Value::Object(next_obj));
                    } else {
                        next_projects.push(project.clone());
                    }
                }
                out.insert(key.clone(), Value::Array(next_projects));
                continue;
            }
        }
        out.insert(key.clone(), value.clone());
    }
    Value::Object(out)
}

/// Builds a copy of a presentation snapshot with `discoveredIconDataUrl` deduplicated into a
/// top-level `iconsByRef` map and replaced on each project by `discoveredIconRef`.
///
/// Strictly opt-in for WebSocket `subscribePresentation` clients (`iconRefs=1` or
/// `"iconRefs": true`) so legacy clients and older phones (`>= 11.2.1`) receive unchanged inline
/// data URLs.
pub(crate) fn deduplicate_snapshot_icons(snapshot: &Value) -> Value {
    let mut deduped = snapshot.clone();
    let Some(root) = deduped.as_object_mut() else {
        return deduped;
    };
    let mut icons_by_ref = Map::new();
    if let Some(projects) = root.get_mut("projects").and_then(Value::as_array_mut) {
        for project in projects.iter_mut().filter_map(Value::as_object_mut) {
            let Some(data_url) = project
                .get("discoveredIconDataUrl")
                .and_then(Value::as_str)
                .filter(|text| !text.is_empty())
                .map(str::to_string)
            else {
                continue;
            };
            project.remove("discoveredIconDataUrl");
            let icon_ref = crate::project_icon::icon_content_ref(&data_url);
            icons_by_ref
                .entry(icon_ref.clone())
                .or_insert_with(|| Value::String(data_url));
            project.insert("discoveredIconRef".to_string(), Value::String(icon_ref));
        }
    }
    if !icons_by_ref.is_empty() {
        root.insert("iconsByRef".to_string(), Value::Object(icons_by_ref));
    }
    deduped
}

/// Zero-clone `Serialize` view over a cached full `Arc<Value>` presentation snapshot that drops
/// top-level `groups` and each session's `tooltip` / `subtitle`, matching
/// `slim_presentation_snapshot(..., true, false)` byte-for-byte without deep-cloning the snapshot.
pub(crate) struct SlimSnapshotView(Arc<Value>);

impl SlimSnapshotView {
    pub(crate) fn new(snapshot: Arc<Value>) -> Self {
        Self(snapshot)
    }
}

impl Serialize for SlimSnapshotView {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let Some(root) = self.0.as_object() else {
            return self.0.serialize(serializer);
        };
        let len = root.len() - usize::from(root.contains_key("groups"));
        let mut map = serializer.serialize_map(Some(len))?;
        for (key, value) in root {
            if key == "groups" {
                continue;
            }
            if key == "sessions" {
                if let Some(sessions) = value.as_array() {
                    map.serialize_entry(key, &SlimSessionsRef(sessions))?;
                    continue;
                }
            }
            map.serialize_entry(key, value)?;
        }
        map.end()
    }
}

/// Zero-clone `Serialize` view over a cached full `Arc<Value>` presentation snapshot narrowed to
/// `onlySessions` (`sessionsOnly: false`), optionally slimming (`groups`, `tooltip`, `subtitle`)
/// on the fly without deep-cloning projects, sessions, or side-state overlays.
///
/// Returns `None` from `try_new` if any requested `(projectId, sessionId)` key is absent from the
/// cached full snapshot so the caller falls back to the keyed SQLite read.
pub(crate) struct FilteredSnapshotView {
    base: Arc<Value>,
    kept_session_indices: Vec<usize>,
    slim: bool,
    kept_by_project: Option<HashMap<String, HashSet<String>>>,
}

impl FilteredSnapshotView {
    pub(crate) fn try_new(base: Arc<Value>, keys: &[(String, String)], slim: bool) -> Option<Self> {
        let root = base.as_object()?;
        let wanted: HashSet<(&str, &str)> = keys
            .iter()
            .map(|(project_id, session_id)| (project_id.as_str(), session_id.as_str()))
            .collect();
        let mut matched: HashSet<(&str, &str)> = HashSet::with_capacity(wanted.len());
        let mut kept_session_indices = Vec::with_capacity(keys.len());
        let mut kept_by_project: HashMap<String, HashSet<String>> = HashMap::new();
        if let Some(sessions) = root.get("sessions").and_then(Value::as_array) {
            for (index, session) in sessions.iter().enumerate() {
                let (Some(project_id), Some(session_id)) = (
                    session.get("projectId").and_then(Value::as_str),
                    session.get("sessionId").and_then(Value::as_str),
                ) else {
                    continue;
                };
                if wanted.contains(&(project_id, session_id)) {
                    matched.insert((project_id, session_id));
                    if !slim {
                        kept_by_project
                            .entry(project_id.to_string())
                            .or_default()
                            .insert(session_id.to_string());
                    }
                    kept_session_indices.push(index);
                }
            }
        }
        if matched.len() < wanted.len() {
            return None;
        }
        Some(Self {
            base,
            kept_session_indices,
            slim,
            kept_by_project: (!slim).then_some(kept_by_project),
        })
    }
}

impl Serialize for FilteredSnapshotView {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let Some(root) = self.base.as_object() else {
            return self.base.serialize(serializer);
        };
        let skip_groups = self.slim && root.contains_key("groups");
        let len = root.len() - usize::from(skip_groups);
        let mut map = serializer.serialize_map(Some(len))?;
        for (key, value) in root {
            if key == "sessions" {
                let all_sessions = value.as_array().map(Vec::as_slice).unwrap_or(&[]);
                map.serialize_entry(
                    key,
                    &FilteredSessionsRef {
                        sessions: all_sessions,
                        indices: &self.kept_session_indices,
                        slim: self.slim,
                    },
                )?;
                continue;
            }
            if key == "groups" {
                if self.slim {
                    continue;
                }
                if let (Some(groups), Some(kept_by_project)) =
                    (value.as_array(), self.kept_by_project.as_ref())
                {
                    map.serialize_entry(
                        key,
                        &FilteredGroupsRef {
                            groups,
                            kept_by_project,
                        },
                    )?;
                    continue;
                }
            }
            map.serialize_entry(key, value)?;
        }
        map.end()
    }
}

struct SlimSessionsRef<'a>(&'a [Value]);

impl Serialize for SlimSessionsRef<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut seq = serializer.serialize_seq(Some(self.0.len()))?;
        for session in self.0 {
            seq.serialize_element(&SlimSessionRef(session))?;
        }
        seq.end()
    }
}

struct FilteredSessionsRef<'a> {
    sessions: &'a [Value],
    indices: &'a [usize],
    slim: bool,
}

impl Serialize for FilteredSessionsRef<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut seq = serializer.serialize_seq(Some(self.indices.len()))?;
        for &index in self.indices {
            if let Some(session) = self.sessions.get(index) {
                if self.slim {
                    seq.serialize_element(&SlimSessionRef(session))?;
                } else {
                    seq.serialize_element(session)?;
                }
            }
        }
        seq.end()
    }
}

struct SlimSessionRef<'a>(&'a Value);

impl Serialize for SlimSessionRef<'_> {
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

struct FilteredGroupsRef<'a> {
    groups: &'a [Value],
    kept_by_project: &'a HashMap<String, HashSet<String>>,
}

impl Serialize for FilteredGroupsRef<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut seq = serializer.serialize_seq(Some(self.groups.len()))?;
        for group in self.groups {
            seq.serialize_element(&FilteredGroupRef {
                group,
                kept_by_project: self.kept_by_project,
            })?;
        }
        seq.end()
    }
}

struct FilteredGroupRef<'a> {
    group: &'a Value,
    kept_by_project: &'a HashMap<String, HashSet<String>>,
}

impl Serialize for FilteredGroupRef<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let Some(obj) = self.group.as_object() else {
            return self.group.serialize(serializer);
        };
        let project_id = obj
            .get("projectId")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let kept_ids = self.kept_by_project.get(project_id);
        let mut map = serializer.serialize_map(Some(obj.len()))?;
        for (key, value) in obj {
            if key == "sessionIds" {
                if let Some(session_ids) = value.as_array() {
                    map.serialize_entry(
                        key,
                        &FilteredSessionIdsRef {
                            session_ids,
                            kept_ids,
                        },
                    )?;
                    continue;
                }
            }
            map.serialize_entry(key, value)?;
        }
        map.end()
    }
}

struct FilteredSessionIdsRef<'a> {
    session_ids: &'a [Value],
    kept_ids: Option<&'a HashSet<String>>,
}

impl Serialize for FilteredSessionIdsRef<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut seq = serializer.serialize_seq(None)?;
        for id in self.session_ids {
            if id
                .as_str()
                .is_some_and(|id| self.kept_ids.is_some_and(|set| set.contains(id)))
            {
                seq.serialize_element(id)?;
            }
        }
        seq.end()
    }
}
