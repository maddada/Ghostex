//! Local overlays on top of the last daemon state.
//!
//! An overlay is a local-first edit the UI shows before the daemon confirms it. Overlays are
//! never written into the server rows and never renumber the revision: inventing `revision + 1`
//! for a local edit made the next real delta look stale and dropped it.

use crate::row_work::RowWork;
use std::collections::{BTreeMap, BTreeSet};

use ghostex_gx_protocol::{
    LifecycleState, PresentationProject, PresentationSession, SessionActivity, SessionKind,
    SidebarProjectCollectionsState, SidebarSpacesState,
};
use serde::{Deserialize, Serialize};

/// How long a renamed session shows its new name before the daemon has to have published it.
pub const RENAME_PATCH_TTL_MS: u64 = 8_000;

/// An optimistic patch of one session. Only the fields that are `Some` are overlaid.
///
/// A patch always expires: the request it anticipates can fail silently, and an overlay that
/// never ends would hide the daemon's state for good. Build one with [`SessionPatch::lifecycle`]
/// or [`SessionPatch::activity`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct SessionPatch {
    pub lifecycle_state: Option<LifecycleState>,
    pub activity: Option<SessionActivity>,
    pub is_pinned: Option<bool>,
    pub is_parked: Option<bool>,
    pub is_favorite: Option<bool>,
    /// Three states, not two. `None` is "this patch says nothing about the tag"; `Some(None)` is
    /// "the tag is cleared", which is what `/api/updateSession` is told with an explicit `null`
    /// and what a presentation row then models as an ABSENT field. Collapsing the two made a
    /// clear look like a no-op.
    pub session_tag: Option<Option<String>>,
    /// Until when the session is snoozed, three states as the tag has: `Some(None)` wakes it.
    pub snoozed_until: Option<Option<String>>,
    /// The place a drop gave the row (`sidebarOrder`). Several rows dropped at once are one call
    /// each, so without it a list read between two of them would put the later ones back.
    pub sidebar_order: Option<i64>,
    /// The name the user just gave the session, shown until the daemon publishes it (a gxserver
    /// that shows a pending rename does so within one round trip) or the patch expires.
    pub title: Option<String>,
    /// Host time after which the patch is dropped, checked on every tick against `now_ms`.
    pub expires_at_ms: u64,
}

impl SessionPatch {
    /// Shows `lifecycle_state` until the daemon reports it, reports something newer, or the patch
    /// expires.
    pub fn lifecycle(lifecycle_state: LifecycleState, expires_at_ms: u64) -> Self {
        Self {
            lifecycle_state: Some(lifecycle_state),
            ..Self::empty(expires_at_ms)
        }
    }

    /// A patch that says nothing yet. Build on it with the `with_` methods.
    pub fn empty(expires_at_ms: u64) -> Self {
        Self {
            lifecycle_state: None,
            activity: None,
            is_pinned: None,
            is_parked: None,
            is_favorite: None,
            session_tag: None,
            snoozed_until: None,
            sidebar_order: None,
            title: None,
            expires_at_ms,
        }
    }

    /// Shows `activity` until the daemon reports it, reports something newer, or the patch expires.
    pub fn activity(activity: SessionActivity, expires_at_ms: u64) -> Self {
        Self {
            activity: Some(activity),
            ..Self::empty(expires_at_ms)
        }
    }

    pub fn with_lifecycle(mut self, lifecycle_state: LifecycleState) -> Self {
        self.lifecycle_state = Some(lifecycle_state);
        self
    }

    pub fn with_activity(mut self, activity: SessionActivity) -> Self {
        self.activity = Some(activity);
        self
    }

    pub fn with_pinned(mut self, is_pinned: bool) -> Self {
        self.is_pinned = Some(is_pinned);
        self
    }

    pub fn with_parked(mut self, is_parked: bool) -> Self {
        self.is_parked = Some(is_parked);
        self
    }

    pub fn with_favorite(mut self, is_favorite: bool) -> Self {
        self.is_favorite = Some(is_favorite);
        self
    }

    /// CDXC:SessionTitles 2026-10-12 DECISION:
    /// User: "when i rename a session please apply the name optimistically for 8 seconds while the cli itself updates the name". The row shows the new name the moment Rename is confirmed; a gxserver with the pending-rename rule publishes it within one round trip and takes over (it owns the 8-second deadline, the revert and the failed attempt), and on an older daemon the patch itself ends after the same 8 seconds.
    /// SEE-ALSO: server/src/presentation/session_attributes.rs `pending_session_rename_title`.
    pub fn rename(title: String, now_ms: u64) -> Self {
        Self::empty(now_ms.saturating_add(RENAME_PATCH_TTL_MS)).with_title(title)
    }

    pub fn with_title(mut self, title: String) -> Self {
        self.title = Some(title);
        self
    }

    /// `None` clears the tag, which is the `null` `/api/updateSession` takes.
    pub fn with_session_tag(mut self, session_tag: Option<String>) -> Self {
        self.session_tag = Some(session_tag);
        self
    }

    pub fn with_snoozed_until(mut self, snoozed_until: Option<String>) -> Self {
        self.snoozed_until = Some(snoozed_until);
        self
    }

    pub fn with_sidebar_order(mut self, sidebar_order: i64) -> Self {
        self.sidebar_order = Some(sidebar_order);
        self
    }

    /// This patch on top of `earlier`, whose own answer is still on its way: a chat pinned and then
    /// parked right after shows both. The title and the activity are left out, because they end
    /// sooner than this patch does.
    pub(crate) fn over(mut self, earlier: &SessionPatch) -> Self {
        self.lifecycle_state = self
            .lifecycle_state
            .or_else(|| earlier.lifecycle_state.clone());
        self.is_pinned = self.is_pinned.or(earlier.is_pinned);
        self.is_parked = self.is_parked.or(earlier.is_parked);
        self.is_favorite = self.is_favorite.or(earlier.is_favorite);
        self.session_tag = self.session_tag.or_else(|| earlier.session_tag.clone());
        self.snoozed_until = self.snoozed_until.or_else(|| earlier.snoozed_until.clone());
        self.sidebar_order = self.sidebar_order.or(earlier.sidebar_order);
        self
    }

    /// What is left of this patch once the request that showed `refused` failed. A value the user
    /// changed again since stays.
    pub(crate) fn without(mut self, refused: &SessionPatch) -> Self {
        fn take<T: PartialEq>(shown: &mut Option<T>, refused: &Option<T>) {
            if refused.is_some() && shown == refused {
                *shown = None;
            }
        }
        take(&mut self.lifecycle_state, &refused.lifecycle_state);
        take(&mut self.activity, &refused.activity);
        take(&mut self.is_pinned, &refused.is_pinned);
        take(&mut self.is_parked, &refused.is_parked);
        take(&mut self.is_favorite, &refused.is_favorite);
        take(&mut self.session_tag, &refused.session_tag);
        take(&mut self.snoozed_until, &refused.snoozed_until);
        take(&mut self.sidebar_order, &refused.sidebar_order);
        take(&mut self.title, &refused.title);
        self
    }

    pub fn is_empty(&self) -> bool {
        self.lifecycle_state.is_none()
            && self.activity.is_none()
            && self.is_pinned.is_none()
            && self.is_parked.is_none()
            && self.is_favorite.is_none()
            && self.session_tag.is_none()
            && self.snoozed_until.is_none()
            && self.sidebar_order.is_none()
            && self.title.is_none()
    }

    /// The session as the UI should show it.
    pub fn apply_to(&self, server: &PresentationSession) -> PresentationSession {
        let mut session = server.clone();
        if let Some(lifecycle) = &self.lifecycle_state {
            session.lifecycle_state = lifecycle.clone();
        }
        if let Some(activity) = &self.activity {
            session.activity = activity.clone();
            // `attention` is present only while the activity is attention; a stale payload would
            // keep drawing the attention state after a local acknowledgement.
            if *activity != SessionActivity::Attention {
                session.attention = None;
            }
        }
        if let Some(is_pinned) = self.is_pinned {
            session.is_pinned = is_pinned;
        }
        if let Some(is_parked) = self.is_parked {
            session.is_parked = is_parked;
        }
        if let Some(is_favorite) = self.is_favorite {
            session.is_favorite = is_favorite;
        }
        if let Some(session_tag) = &self.session_tag {
            session.session_tag = session_tag.clone();
        }
        if let Some(snoozed_until) = &self.snoozed_until {
            session.snoozed_until = snoozed_until.clone();
        }
        if let Some(sidebar_order) = self.sidebar_order {
            session.sidebar_order = Some(sidebar_order as f64);
        }
        if let Some(title) = &self.title {
            session.title = title.clone();
            session.display_title = Some(title.clone());
            session.display_title_tooltip = Some(title.clone());
            session.primary_title = Some(title.clone());
            session.terminal_title = None;
        }
        session
    }
}

/// What the daemon row says now, compared with a stored patch.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum PatchVerdict {
    /// The daemon still says what it said when the patch was made: keep overlaying.
    Pending,
    /// The daemon row says what the patch says: the patch has nothing left to do.
    CaughtUp,
    /// The daemon row changed to something else: it is newer than the patch, and the patch must
    /// not hide it.
    ServerMovedOn,
}

/// A patch plus the daemon values it was made against.
///
/// CDXC:StateSync 2026-09-19 WHY:
/// A patch must never hide daemon state that is newer than it. Example: the user acknowledges attention (patch activity to idle), the agent starts working again and raises a second attention event before the acknowledgement lands; comparing only "does the row equal the patch" would keep showing idle until the patch expired. Recording the base and dropping the patch as soon as the row leaves that base keeps the overlay strictly about the one transition it anticipated. The attention event id is part of the base because a new attention event has the same activity value as the old one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct StoredPatch {
    pub(crate) patch: SessionPatch,
    base_lifecycle_state: LifecycleState,
    base_activity: SessionActivity,
    base_attention_event_id: Option<String>,
    base_is_pinned: bool,
    base_is_parked: bool,
    base_is_favorite: bool,
    base_session_tag: Option<String>,
    base_snoozed_until: Option<String>,
    base_sidebar_order: Option<i64>,
    base_title: String,
}

fn sidebar_order_of(session: &PresentationSession) -> Option<i64> {
    session.sidebar_order.map(|order| order as i64)
}

fn attention_event_id(session: &PresentationSession) -> Option<&str> {
    session
        .attention
        .as_ref()
        .and_then(|attention| attention.event_id.as_deref())
}

impl StoredPatch {
    pub(crate) fn new(patch: SessionPatch, server: &PresentationSession) -> Self {
        Self {
            patch,
            base_lifecycle_state: server.lifecycle_state.clone(),
            base_activity: server.activity.clone(),
            base_attention_event_id: attention_event_id(server).map(str::to_string),
            base_is_pinned: server.is_pinned,
            base_is_parked: server.is_parked,
            base_is_favorite: server.is_favorite,
            base_session_tag: server.session_tag.clone(),
            base_snoozed_until: server.snoozed_until.clone(),
            base_sidebar_order: sidebar_order_of(server),
            base_title: server.title.clone(),
        }
    }

    pub(crate) fn verdict(&self, server: &PresentationSession) -> PatchVerdict {
        let mut pending = false;
        if let Some(lifecycle) = &self.patch.lifecycle_state {
            if *lifecycle != server.lifecycle_state {
                if server.lifecycle_state != self.base_lifecycle_state {
                    return PatchVerdict::ServerMovedOn;
                }
                pending = true;
            }
        }
        if let Some(activity) = &self.patch.activity {
            if *activity != server.activity {
                let same_base = server.activity == self.base_activity
                    && attention_event_id(server) == self.base_attention_event_id.as_deref();
                if !same_base {
                    return PatchVerdict::ServerMovedOn;
                }
                pending = true;
            }
        }
        // Every field the patch names asks the same two questions, in the same order: does the
        // row already say it, and if not, has the row left the value this patch predicted FROM.
        // A field added here without its base is a field whose overlay can never be dropped by a
        // daemon that moved on, so the bases are recorded together with the patch and read
        // together here.
        for (named, server_value, base) in [
            (self.patch.is_pinned, server.is_pinned, self.base_is_pinned),
            (self.patch.is_parked, server.is_parked, self.base_is_parked),
            (
                self.patch.is_favorite,
                server.is_favorite,
                self.base_is_favorite,
            ),
        ] {
            if let Some(value) = named {
                if value != server_value {
                    if server_value != base {
                        return PatchVerdict::ServerMovedOn;
                    }
                    pending = true;
                }
            }
        }
        if let Some(session_tag) = &self.patch.session_tag {
            if *session_tag != server.session_tag {
                if server.session_tag != self.base_session_tag {
                    return PatchVerdict::ServerMovedOn;
                }
                pending = true;
            }
        }
        if let Some(snoozed_until) = &self.patch.snoozed_until {
            if *snoozed_until != server.snoozed_until {
                if server.snoozed_until != self.base_snoozed_until {
                    return PatchVerdict::ServerMovedOn;
                }
                pending = true;
            }
        }
        let sidebar_order = sidebar_order_of(server);
        if self.patch.sidebar_order.is_some() && self.patch.sidebar_order != sidebar_order {
            if sidebar_order != self.base_sidebar_order {
                return PatchVerdict::ServerMovedOn;
            }
            pending = true;
        }
        if let Some(title) = &self.patch.title {
            if *title != server.title {
                if server.title != self.base_title {
                    return PatchVerdict::ServerMovedOn;
                }
                pending = true;
            }
        }
        if pending {
            PatchVerdict::Pending
        } else {
            PatchVerdict::CaughtUp
        }
    }
}

/// A set or map keyed by `(project_id, session_id)` that can be probed with `&str` parts, so the
/// hot lookups allocate nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ProjectSessionMap<T> {
    by_project: BTreeMap<String, BTreeMap<String, T>>,
}

impl<T> Default for ProjectSessionMap<T> {
    fn default() -> Self {
        Self {
            by_project: BTreeMap::new(),
        }
    }
}

impl<T> ProjectSessionMap<T> {
    pub(crate) fn get(&self, project_id: &str, session_id: &str) -> Option<&T> {
        self.by_project.get(project_id)?.get(session_id)
    }

    pub(crate) fn get_mut(&mut self, project_id: &str, session_id: &str) -> Option<&mut T> {
        self.by_project.get_mut(project_id)?.get_mut(session_id)
    }

    pub(crate) fn contains(&self, project_id: &str, session_id: &str) -> bool {
        self.get(project_id, session_id).is_some()
    }

    pub(crate) fn insert(&mut self, project_id: &str, session_id: &str, value: T) -> Option<T> {
        self.by_project
            .entry(project_id.to_string())
            .or_default()
            .insert(session_id.to_string(), value)
    }

    pub(crate) fn remove(&mut self, project_id: &str, session_id: &str) -> Option<T> {
        let sessions = self.by_project.get_mut(project_id)?;
        let removed = sessions.remove(session_id);
        if sessions.is_empty() {
            self.by_project.remove(project_id);
        }
        removed
    }

    pub(crate) fn remove_project(&mut self, project_id: &str) -> BTreeMap<String, T> {
        self.by_project.remove(project_id).unwrap_or_default()
    }

    pub(crate) fn project(&self, project_id: &str) -> Option<&BTreeMap<String, T>> {
        self.by_project.get(project_id)
    }

    pub(crate) fn iter(&self) -> impl Iterator<Item = (&str, &str, &T)> {
        self.by_project.iter().flat_map(|(project_id, sessions)| {
            sessions
                .iter()
                .map(move |(session_id, value)| (project_id.as_str(), session_id.as_str(), value))
        })
    }

    pub(crate) fn len(&self) -> usize {
        self.by_project.values().map(BTreeMap::len).sum()
    }
}

/// Prefix for synthetic session ids staged optimistically before gxserver assigns a real id.
pub const PENDING_SESSION_ID_PREFIX: &str = "__gx_pending_session_";

/// Whether `session_id` is a locally staged optimistic session id that gxserver has not confirmed yet.
pub fn is_pending_session_id(session_id: &str) -> bool {
    session_id.starts_with(PENDING_SESSION_ID_PREFIX)
}

/// An optimistically created session kept in the sidebar until gxserver confirms it or the create fails.
#[derive(Clone, Debug, PartialEq)]
pub struct PendingSession {
    pub session: PresentationSession,
    pub expires_at_ms: u64,
}

/// The `expires_at_ms` of a pending row that stands until it is removed: one that could not be
/// started, and says so.
pub const PENDING_SESSION_KEPT: u64 = u64::MAX;

impl PendingSession {
    pub(crate) fn is_kept(&self) -> bool {
        self.expires_at_ms == PENDING_SESSION_KEPT
    }
}

fn format_utc_iso_ms(ms: u64) -> String {
    let total_secs = ms / 1000;
    let millis = ms % 1000;
    let days = (total_secs / 86_400) as i64;
    let secs_of_day = total_secs % 86_400;
    let hour = secs_of_day / 3600;
    let minute = (secs_of_day % 3600) / 60;
    let second = secs_of_day % 60;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{millis:03}Z")
}

/// Builds a minimal [`PresentationSession`] for an optimistic sidebar row before gxserver answers.
#[allow(clippy::too_many_arguments)]
pub fn build_pending_presentation_session(
    project_id: &str,
    session_id: &str,
    kind: SessionKind,
    title: &str,
    is_draft: bool,
    agent_id: Option<&str>,
    agent_icon: Option<&str>,
    agent_name: Option<&str>,
    created_at_ms: u64,
) -> PresentationSession {
    let created_at_iso = format_utc_iso_ms(created_at_ms);
    let kind_str = match kind {
        SessionKind::Agent => "agent",
        SessionKind::Terminal => "terminal",
        SessionKind::Other(ref other) => other.as_str(),
    };
    let sort_key = format!("000000000000:0:2:{created_at_iso}:{session_id}");
    let mut row = serde_json::json!({
        "projectId": project_id,
        "sessionId": session_id,
        "groupId": format!("{project_id}:active"),
        "kind": kind_str,
        "surface": "workspace",
        "sortKey": sort_key,
        "visibleInSidebarByDefault": true,
        "createdAt": created_at_iso,
        "updatedAt": created_at_iso,
        "lastActiveAt": created_at_iso,
        "meaningfulActivityAt": created_at_iso,
        "lifecycleState": "running",
        "activity": "idle",
        "title": title,
        "primaryTitle": title,
        "displayTitle": title,
        "titleSource": "placeholder",
        "isTemporaryTitle": true,
    });
    if is_draft {
        row["isDraft"] = serde_json::Value::Bool(true);
    }
    if let Some(agent_id) = agent_id.filter(|v| !v.trim().is_empty()) {
        row["agentId"] = serde_json::Value::String(agent_id.to_string());
    }
    if let Some(agent_icon) = agent_icon.filter(|v| !v.trim().is_empty()) {
        row["agentIcon"] = serde_json::Value::String(agent_icon.to_string());
    }
    if let Some(agent_name) = agent_name.filter(|v| !v.trim().is_empty()) {
        row["agentName"] = serde_json::Value::String(agent_name.to_string());
    }
    serde_json::from_value(row).expect("pending presentation session JSON is valid")
}

/// Every local overlay of one machine.
///
/// CDXC:StateSync 2026-09-19 WHY:
/// Overlays are kept beside the daemon rows instead of being written into them, and they never renumber the revision. The TypeScript runtime patched the snapshot in place, so any unrelated upsert of the same session wiped an optimistic value before the daemon had caught up; and an invented `revision + 1` once made the next real delta look stale.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Overlays {
    /// Sessions closed locally. Keeps a later hydrate from putting the row back while the daemon's
    /// transition catches up.
    pub(crate) hidden_sessions: ProjectSessionMap<()>,
    /// Projects removed locally (close to recent) before the daemon's removal arrives.
    pub(crate) hidden_projects: BTreeSet<String>,
    /// Names the user just gave projects, until their computer publishes them.
    pub(crate) project_renames: BTreeMap<String, ProjectRename>,
    /// The project groups and the Spaces the user just changed on another computer.
    pub(crate) project_collections: Option<DocumentEdit<SidebarProjectCollectionsState>>,
    pub(crate) spaces: Option<DocumentEdit<SidebarSpacesState>>,
    pub(crate) session_patches: ProjectSessionMap<StoredPatch>,
    /// What is being done to a session, said on its row.
    pub(crate) row_work: ProjectSessionMap<RowWork>,
    /// Sessions created locally before the daemon's response and delta arrive.
    pub(crate) pending_sessions: ProjectSessionMap<PendingSession>,
}

/// A whole document as the user just changed it, until the computer it belongs to publishes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DocumentEdit<T> {
    shown: T,
    /// What that computer published last.
    published: Option<T>,
    /// Earlier changes that may still be published before `shown`.
    earlier: Vec<T>,
}

impl<T: Clone + PartialEq> DocumentEdit<T> {
    /// `document` is shown from now on, over what `held` is now.
    pub(crate) fn show(edit: &mut Option<Self>, held: &mut Option<T>, document: T) {
        let before = held.replace(document.clone());
        *edit = Some(match edit.take() {
            Some(mut edit) => {
                edit.earlier
                    .push(std::mem::replace(&mut edit.shown, document));
                edit
            }
            None => Self {
                shown: document,
                published: before,
                earlier: Vec::new(),
            },
        });
    }

    /// `document` failed, or had its time to be published: what the computer says counts again,
    /// unless the user has changed it once more since.
    pub(crate) fn end(edit: &mut Option<Self>, held: &mut Option<T>, document: &T) {
        if let Some(ended) = edit.take_if(|edit| edit.shown == *document) {
            *held = ended.published;
        }
    }

    /// What to show now that the computer published `document`. One it had before the change is on
    /// its way out; any other is the change itself or something newer, and ends it.
    pub(crate) fn arriving(edit: &mut Option<Self>, document: T) -> T {
        match edit {
            Some(known)
                if known.published.as_ref() == Some(&document)
                    || known.earlier.contains(&document) =>
            {
                known.published = Some(document);
                known.shown.clone()
            }
            _ => {
                *edit = None;
                document
            }
        }
    }
}

/// A project's new name, and the one its computer still sends.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ProjectRename {
    pub(crate) title: String,
    pub(crate) base_title: String,
}

impl Overlays {
    /// Puts a name on its way onto the row a computer just sent. A row that already says it, or says
    /// something newer than the rename, ends it.
    pub(crate) fn rename_arriving_project(&mut self, project: &mut PresentationProject) {
        let Some(rename) = self.project_renames.get(&project.project_id) else {
            return;
        };
        if project.title == rename.base_title {
            project.title = rename.title.clone();
        } else {
            self.project_renames.remove(&project.project_id);
        }
    }

    pub(crate) fn is_session_hidden(&self, project_id: &str, session_id: &str) -> bool {
        self.hidden_projects.contains(project_id)
            || self.hidden_sessions.contains(project_id, session_id)
    }

    pub(crate) fn clear_project(&mut self, project_id: &str) {
        self.hidden_projects.remove(project_id);
        self.project_renames.remove(project_id);
        self.hidden_sessions.remove_project(project_id);
        self.session_patches.remove_project(project_id);
        self.row_work.remove_project(project_id);
        self.pending_sessions.remove_project(project_id);
    }
}
