//! The ids of lanes, projects and chats, the same on every computer without them talking.

use std::collections::{BTreeMap, BTreeSet};

use crate::unified_sidebar::{
    folder_in_repository, merge_repo_identities, project_repo_key, repo_identity,
    repository_of_project_key, RepoIdentity,
};

/// The kinds of facts the document holds, each `<kind>/<id>`.
pub(super) const MADE: &str = "made";
pub(super) const NAME: &str = "name";
pub(super) const SPACE: &str = "space";
pub(super) const PLACE: &str = "place";
pub(super) const INTO: &str = "into";
pub(super) const COORDINATOR: &str = "coordinator";
pub(super) const HIDDEN: &str = "hidden";
pub(super) const PROJECT: &str = "project";
/// A lane that is one chat's own, and where it stands (`own_lanes.rs`).
pub(super) const OWN: &str = "own";
pub(super) const BESIDE: &str = "beside";
pub(super) const CHAT: &str = "chat";
pub(super) const EDITS: &str = "edits";
pub(super) const ACCOUNTS: &str = "accounts";
pub(super) const CONNECTORS: &str = "connectors";
pub(super) const CONNECTED: &str = "connected";
pub(super) const BROWSER: &str = "browser";
/// What a Space holds (`holds.rs`).
pub(super) const HOLDS: [&str; 4] = [ACCOUNTS, CONNECTORS, CONNECTED, BROWSER];
pub(super) const SUGGESTED: &str = "suggested";
pub(super) const ASKED: &str = "asked";
pub(super) const SUGGESTER: &str = "suggester";
pub(super) const FLOW_CHAT: &str = "flowChat";

/// A chat's place outside every lane.
pub const FLOW_UNGROUPED: &str = "ungrouped";

/// A lane made from nothing. A project's own lane is `p:<project>`, or `p2:<project>` (and so on)
/// once the project was taken out of a lane named after it, whose id stays with the projects it
/// left behind.
const MADE_LANE: &str = "l:";

/// Longer ids than any project key, chat or lane has.
const MAX_ID_CHARS: usize = 1_000;

pub(super) fn key(kind: &str, id: &str) -> String {
    format!("{kind}/{id}")
}

pub(super) fn is_id(id: &str) -> bool {
    !id.trim().is_empty() && id.len() <= MAX_ID_CHARS && !id.chars().any(char::is_control)
}

/// The lane a project is until someone puts it elsewhere.
pub fn project_lane_id(project_key: &str) -> String {
    format!("p:{project_key}")
}

/// The ids a project's own lane can have, in the order they are taken.
pub(super) fn own_lane_ids(project_key: &str) -> impl Iterator<Item = String> + '_ {
    std::iter::once(project_lane_id(project_key))
        .chain((2_u32..).map(move |count| format!("p{count}:{project_key}")))
}

/// The project a lane that nobody made is named after.
pub(super) fn founder_of(lane: &str) -> Option<&str> {
    let (count, key) = lane.strip_prefix('p')?.split_once(':')?;
    (count.chars().all(|digit| digit.is_ascii_digit()) && !key.is_empty()).then_some(key)
}

/// The id of a lane made from nothing, from a token no other lane has.
pub fn made_lane_id(token: &str) -> String {
    format!("{MADE_LANE}{token}")
}

pub(super) fn is_made_lane_id(lane: &str) -> bool {
    lane.strip_prefix(MADE_LANE).is_some_and(|token| {
        (4..=64).contains(&token.len())
            && token
                .chars()
                .all(|character| character.is_ascii_alphanumeric() || character == '-')
    })
}

/// A chat on any computer: `<serverId>:<projectId>:<sessionId>`, as an @mention names it.
pub fn flow_chat_ref(server_id: &str, project_id: &str, session_id: &str) -> String {
    format!("{server_id}:{project_id}:{session_id}")
}

/// What a project's key is worked out from.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FlowProjectIdentity {
    pub server_id: String,
    pub project_id: String,
    pub path: String,
    pub title: String,
    pub origin_url: Option<String>,
    pub repository_root_path: Option<String>,
}

impl FlowProjectIdentity {
    fn repository(&self) -> RepoIdentity {
        repo_identity(self.origin_url.as_deref(), &self.path, None, &self.title)
    }

    /// Its key when it is only itself, as a folder with no git origin is.
    pub(super) fn key_of_its_own(&self) -> String {
        let folder = repo_identity(None, &self.path, None, &self.title).key;
        format!("{folder}@{}#{}", self.server_id, self.project_id)
    }
}

/// How each repository key is spelled in this list, for [`flow_project_key`]: one spelling per
/// repository across the computers, and the one `document` already uses when it names it.
pub fn flow_repo_keys<'a>(
    projects: impl IntoIterator<Item = &'a FlowProjectIdentity>,
    document: &super::FlowDocument,
) -> BTreeMap<String, String> {
    let saved: BTreeSet<String> = document
        .project_keys()
        .map(repository_of_project_key)
        .filter(|key| !is_plain_folder(key))
        .map(str::to_string)
        .collect();
    let known: Vec<RepoIdentity> = projects
        .into_iter()
        .map(FlowProjectIdentity::repository)
        .filter(|identity| !is_plain_folder(&identity.key))
        .chain(saved.iter().map(|key| RepoIdentity {
            key: key.clone(),
            label: String::new(),
        }))
        .collect();
    let merged = merge_repo_identities(known.iter());
    let mut spelled: BTreeMap<&str, &String> = BTreeMap::new();
    for key in &saved {
        if let Some(shared) = merged.get(key) {
            spelled.entry(shared.key.as_str()).or_insert(key);
        }
    }
    merged
        .iter()
        .map(|(key, shared)| {
            let spelling = spelled
                .get(shared.key.as_str())
                .map_or(&shared.key, |saved| *saved);
            (key.clone(), spelling.clone())
        })
        .collect()
}

fn is_plain_folder(key: &str) -> bool {
    key.starts_with("dir:")
}

/// The key a project has in the document, the one list's rule (`sidebar_view/merged.rs`
/// `key_of`): the repository plus the folder inside it, so the same repository on two computers is
/// one project, and a folder with no git origin is only itself (CDXC:RemoteMachines 2026-11-16
/// there). `repos` is [`flow_repo_keys`].
pub fn flow_project_key(project: &FlowProjectIdentity, repos: &BTreeMap<String, String>) -> String {
    let repository = project.repository().key;
    if is_plain_folder(&repository) {
        return project.key_of_its_own();
    }
    let folder = folder_in_repository(&project.path, project.repository_root_path.as_deref());
    project_repo_key(
        repos.get(&repository).unwrap_or(&repository),
        folder.as_deref(),
    )
}

/// A project's name read from its key, for a project no connected computer has right now.
pub(super) fn label_of_project_key(key: &str) -> String {
    let plain = key
        .strip_prefix("dir:")
        .map(|rest| rest.split('@').next().unwrap_or(rest));
    let named = plain.unwrap_or_else(|| {
        let folder = key.split_once('#').map(|(_, folder)| folder);
        folder.unwrap_or(key)
    });
    named.rsplit('/').next().unwrap_or(named).to_string()
}
