//! The subworker fields clients read.

use std::collections::{HashMap, HashSet};

use rusqlite::Connection;
use serde_json::{json, Value};

use super::{list_subworker_links, remote_opener_of, under_coordinator, SubworkerLink};
use crate::coordinators::SessionKey;
use crate::domain::DomainRepository;

/// O(L)-indexed subworker link lookup for full and incremental presentation snapshots.
pub(crate) struct SubworkerLinksSnapshotData {
    local_by_subworker: HashMap<SessionKey, (SessionKey, String)>,
    active_openers: HashSet<SessionKey>,
    remote_by_opener: HashMap<SessionKey, Vec<(String, String, String, String)>>,
    subworkers_by_opener: HashMap<SessionKey, Vec<SessionKey>>,
    opener_coordinated: HashMap<SessionKey, bool>,
}

impl SubworkerLinksSnapshotData {
    pub(crate) fn load(db: &Connection, repository: &DomainRepository<'_>) -> Self {
        let links = list_subworker_links(db);
        if links.is_empty() {
            return Self {
                local_by_subworker: HashMap::new(),
                active_openers: HashSet::new(),
                remote_by_opener: HashMap::new(),
                subworkers_by_opener: HashMap::new(),
                opener_coordinated: HashMap::new(),
            };
        }
        let mut local_by_subworker: HashMap<SessionKey, (SessionKey, String)> = HashMap::new();
        let mut active_openers: HashSet<SessionKey> = HashSet::new();
        let mut remote_by_opener: HashMap<SessionKey, Vec<(String, String, String, String)>> =
            HashMap::new();
        let mut subworkers_by_opener: HashMap<SessionKey, Vec<SessionKey>> = HashMap::new();
        let mut openers_needing_coord: HashSet<SessionKey> = HashSet::new();
        for link in links {
            let opener = link.opener_key();
            if !link.is_remote() {
                let key = link.key();
                if !local_by_subworker.contains_key(&key) {
                    subworkers_by_opener
                        .entry(opener.clone())
                        .or_default()
                        .push(key.clone());
                    openers_needing_coord.insert(opener.clone());
                    local_by_subworker.insert(key, (opener.clone(), link.state.clone()));
                }
            }
            if link.state != "closed" {
                active_openers.insert(opener.clone());
                if link.is_remote() {
                    openers_needing_coord.insert(opener.clone());
                    remote_by_opener.entry(opener).or_default().push((
                        link.server_id,
                        link.project_id,
                        link.session_id,
                        link.state,
                    ));
                }
            }
        }
        let opener_coordinated: HashMap<SessionKey, bool> = openers_needing_coord
            .into_iter()
            .map(|opener| {
                let coord = under_coordinator(db, repository, &opener);
                (opener, coord)
            })
            .collect();
        Self {
            local_by_subworker,
            active_openers,
            remote_by_opener,
            subworkers_by_opener,
            opener_coordinated,
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.local_by_subworker.is_empty() && self.active_openers.is_empty()
    }

    pub(crate) fn involved_keys(&self) -> HashSet<SessionKey> {
        let mut keys: HashSet<SessionKey> = self.local_by_subworker.keys().cloned().collect();
        keys.extend(self.active_openers.iter().cloned());
        keys.extend(self.subworkers_by_opener.keys().cloned());
        keys
    }

    pub(crate) fn is_opener(&self, key: &SessionKey) -> bool {
        self.subworkers_by_opener.contains_key(key) || self.remote_by_opener.contains_key(key)
    }

    pub(crate) fn subworkers_of(&self, opener: &SessionKey) -> &[SessionKey] {
        self.subworkers_by_opener
            .get(opener)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    pub(crate) fn refresh_opener(
        &mut self,
        db: &Connection,
        repository: &DomainRepository<'_>,
        opener: &SessionKey,
    ) {
        if self.opener_coordinated.contains_key(opener) {
            self.opener_coordinated
                .insert(opener.clone(), under_coordinator(db, repository, opener));
        }
    }

    /// Applies subworker fields onto `session`. Returns whether `session` is an opener of
    /// subworkers (for cross-session invalidation when an opener changes).
    pub(crate) fn apply_to_session(&self, session: &mut Value) -> bool {
        if self.is_empty() {
            return false;
        }
        let Some(object) = session.as_object_mut() else {
            return false;
        };
        let text = |key: &str| {
            object
                .get(key)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        let key = (text("projectId"), text("sessionId"));
        // A thread's or a linked session's own parent wins.
        let linked =
            object.contains_key("coordinatorSessionId") || object.contains_key("leadSessionId");
        if !linked {
            if let Some((opener, state)) = self.local_by_subworker.get(&key) {
                let coordinated = self
                    .opener_coordinated
                    .get(opener)
                    .copied()
                    .unwrap_or(false);
                object.insert("isSubworker".into(), json!(true));
                object.insert("leadProjectId".into(), json!(opener.0));
                object.insert("leadSessionId".into(), json!(opener.1));
                object.insert("coordinatorThreadState".into(), json!(state));
                if coordinated {
                    object.insert("startedByCoordinator".into(), json!(true));
                }
            }
        }
        if self.active_openers.contains(&key) {
            object.insert("isLead".into(), json!(true));
        }
        if let Some(remotes) = self.remote_by_opener.get(&key) {
            let coordinated_here = self.opener_coordinated.get(&key).copied().unwrap_or(false);
            let remote: Vec<Value> = remotes
                .iter()
                .map(|(server_id, project_id, session_id, state)| {
                    json!({
                        "serverId": server_id,
                        "projectId": project_id,
                        "sessionId": session_id,
                        "threadState": state,
                        "isSubworker": true,
                        "startedByCoordinator": coordinated_here,
                    })
                })
                .collect();
            if let Some(threads) = object
                .entry("coordinatorRemoteThreads")
                .or_insert_with(|| json!([]))
                .as_array_mut()
            {
                threads.extend(remote);
            }
        }
        self.is_opener(&key)
    }
}

/// CDXC:SubworkerSessions 2026-12-24 WHY:
/// A subworker carries the lead fields (`leadProjectId`, `leadSessionId`, and `isLead` on its opener) beside `isSubworker`, and its opener names subworkers on other computers in `coordinatorRemoteThreads`: phones and desktops from before subworkers already nest rows by those, so they fold subworkers too. `leadLinkCount` stays out, which keeps their Stop Leading row off.
fn insert(
    session: &mut Value,
    links: &[SubworkerLink],
    db: &Connection,
    repository: &DomainRepository<'_>,
    coordinated: &mut HashMap<SessionKey, bool>,
) {
    let Some(object) = session.as_object_mut() else {
        return;
    };
    let text = |key: &str| {
        object
            .get(key)
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    let key = (text("projectId"), text("sessionId"));
    // A thread's or a linked session's own parent wins.
    let linked =
        object.contains_key("coordinatorSessionId") || object.contains_key("leadSessionId");
    if let Some(link) = links
        .iter()
        .find(|link| !linked && !link.is_remote() && link.key() == key)
    {
        let opener = link.opener_key();
        let coordinated = *coordinated
            .entry(opener.clone())
            .or_insert_with(|| under_coordinator(db, repository, &opener));
        object.insert("isSubworker".into(), json!(true));
        object.insert("leadProjectId".into(), json!(opener.0));
        object.insert("leadSessionId".into(), json!(opener.1));
        object.insert("coordinatorThreadState".into(), json!(link.state));
        if coordinated {
            object.insert("startedByCoordinator".into(), json!(true));
        }
    }
    let mut opened = false;
    let mut coordinated_here = || {
        *coordinated
            .entry(key.clone())
            .or_insert_with(|| under_coordinator(db, repository, &key))
    };
    let mut remote = Vec::new();
    for link in links
        .iter()
        .filter(|link| link.opener_key() == key && link.state != "closed")
    {
        opened = true;
        if link.is_remote() {
            remote.push(json!({
                "serverId": link.server_id,
                "projectId": link.project_id,
                "sessionId": link.session_id,
                "threadState": link.state,
                "isSubworker": true,
                "startedByCoordinator": coordinated_here(),
            }));
        }
    }
    if opened {
        object.insert("isLead".into(), json!(true));
    }
    if !remote.is_empty() {
        if let Some(threads) = object
            .entry("coordinatorRemoteThreads")
            .or_insert_with(|| json!([]))
            .as_array_mut()
        {
            threads.extend(remote);
        }
    }
}

/// Adds the subworker fields to every session of a presentation snapshot, after the coordinator and
/// lead fields.
pub(crate) fn insert_subworker_presentation_payload(
    snapshot: &mut Value,
    db: &Connection,
    repository: &DomainRepository<'_>,
) {
    let Some(sessions) = snapshot.get_mut("sessions").and_then(Value::as_array_mut) else {
        return;
    };
    if sessions.len() <= 16 {
        insert_subworker_session_projections(sessions, db, repository);
        return;
    }
    let data = SubworkerLinksSnapshotData::load(db, repository);
    if data.is_empty() {
        return;
    }
    for session in sessions {
        data.apply_to_session(session);
    }
}

/// The same fields on the given presentation sessions (one, for a delta).
pub(crate) fn insert_subworker_session_projections(
    sessions: &mut [Value],
    db: &Connection,
    repository: &DomainRepository<'_>,
) {
    let links = list_subworker_links(db);
    if links.is_empty() {
        return;
    }
    let mut coordinated = HashMap::new();
    for session in sessions {
        insert(session, &links, db, repository, &mut coordinated);
    }
}

/// On the computer a subworker runs on for an opener elsewhere: marked, and out of the list, as
/// clients draw it under its opener from `coordinatorRemoteThreads`.
pub(crate) fn insert_remote_subworker_fields(
    output: &mut serde_json::Map<String, Value>,
    session: &Value,
) {
    let Some(opener) = remote_opener_of(session) else {
        return;
    };
    output.insert("isSubworker".into(), json!(true));
    output.insert("subworkerOf".into(), json!(opener.reference));
    output.insert("visibleInSidebarByDefault".into(), json!(false));
    if opener.under_coordinator {
        output.insert("startedByCoordinator".into(), json!(true));
    }
}
