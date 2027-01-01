//! The Chats kind before anything is typed: the open and closed merge, the scope, tag and project
//! filters, paging, day grouping and rows of packages/core-ui/previous-sessions-modal.tsx (deleted
//! 2026-10-01). A search over the same chats is search_rows.rs.
//!
//! Ported from `apps/desktop/sidebar/native-quick-access/sessions.ts` (deleted; see git history).

use std::collections::{BTreeMap, BTreeSet};

use ghostex_gx_protocol::coordinator_icon::COORDINATOR_ICON;
use serde_json::Value;

use super::data::{QuickAccessData, QuickAccessSession, QuickAccessStoreGroup};
use super::names::machine_of;
use super::session_titles::is_default_session_search_title;
use super::text::{
    day_label, format_file_size, is_letter_or_number, locale_compare, parse_timestamp,
    relative_time, QuickAccessClock,
};
use super::wire::{
    QuickAccessGroup, QuickAccessIcon, QuickAccessOption, QuickAccessRow, QuickAccessSelect,
};
use crate::keys::{ProjectKey, SessionKey};
use crate::sidebar_menu::colored_agent_logo;
use crate::sidebar_view::tags::{
    effective_tag, enabled_visible_tag_filters, matches_tag_filters, normalize_tag_list_items,
    tag_label, tag_list_item_filter, tag_presentation, TagCatalog,
};
use crate::sidebar_view::text::js_trim;
use crate::sidebar_view::TagListItemKind;

pub(crate) const SESSIONS_PAGE_SIZE: u64 = 80;
pub(crate) const SESSIONS_VISIBLE_WINDOW_MS: i64 = 14 * 24 * 60 * 60 * 1_000;
pub(crate) const SESSION_TRANSCRIPT_SIZE_BATCH_SIZE: usize = 24;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum SessionScope {
    #[default]
    All,
    Closed,
    External,
}

impl SessionScope {
    pub(crate) fn wire(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Closed => "closed",
            Self::External => "external",
        }
    }

    /// `command.scope as SessionScope`: a value the window does not send reads as no match, which
    /// every comparison below treats like `all`.
    pub(crate) fn parse(value: &str) -> Self {
        match value {
            "closed" => Self::Closed,
            "external" => Self::External,
            _ => Self::All,
        }
    }
}

/// `{ projectId, name }` from a page answer or a live group.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct ProjectOption {
    pub(crate) project_id: String,
    pub(crate) name: String,
}

/// One copy of the project History opened on: a project the Project sidebar's one list merged
/// into the entry whose header opened it (gx-core `sidebar_view::ProjectCopy`).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct SessionProjectCopy {
    /// The workspace project id: the raw id on this computer, `remote:<machine>:project:<id>` on
    /// another.
    pub(crate) project_id: String,
    pub(crate) machine_id: String,
    /// Its computer's name as the sidebar spells it.
    pub(crate) computer: String,
    /// Its computer's icon, a bundled `titlebar/<name>.svg` name; empty when the host has none.
    pub(crate) icon: String,
    /// The letters on that icon (`computer_letters.rs`), empty when none.
    pub(crate) letters: String,
}

/// `SessionsTabState`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct SessionsTabState {
    pub(crate) scope: SessionScope,
    pub(crate) project_id: String,
    /// Every copy of the project History opened on, while the project filter is still that
    /// project: its rows come from all of them (`SessionsTabState::spans_copies`).
    pub(crate) project_copies: Vec<SessionProjectCopy>,
    /// The computers of `project_copies` the last answer could not reach.
    pub(crate) unreachable_machine_ids: BTreeSet<String>,
    pub(crate) tag_filters: Vec<String>,
    pub(crate) remote_sessions: Option<Vec<Value>>,
    pub(crate) cursor: Option<String>,
    pub(crate) project_options: Vec<ProjectOption>,
    pub(crate) resolved_query_key: Option<String>,
    pub(crate) history_window_count: i64,
    pub(crate) history_anchor_ms: i64,
    /// `fileSizesByKey`: absent while loading, `None` once the answer said "no size".
    pub(crate) file_sizes_by_key: BTreeMap<String, Option<i64>>,
    /// The closed rows restored since Quick Access opened, by their one-row-per-project-and-title
    /// key: they leave the list at once, before gxserver's next page stops listing them.
    pub(crate) restored_keys: BTreeSet<String>,
}

impl SessionsTabState {
    /// `createSessionsTabState()`.
    pub(crate) fn new(now_ms: i64) -> Self {
        Self {
            scope: SessionScope::All,
            project_id: String::new(),
            project_copies: Vec::new(),
            unreachable_machine_ids: BTreeSet::new(),
            tag_filters: Vec::new(),
            remote_sessions: None,
            cursor: None,
            project_options: Vec::new(),
            resolved_query_key: None,
            history_window_count: 1,
            history_anchor_ms: now_ms,
            file_sizes_by_key: BTreeMap::new(),
            restored_keys: BTreeSet::new(),
        }
    }

    /// The closed chat `history_id` names, if the pages read so far have it.
    pub(crate) fn closed_row(&self, history_id: &str) -> Option<&Value> {
        self.remote_sessions
            .iter()
            .flatten()
            .find(|session| session["historyId"].as_str() == Some(history_id))
    }

    /// A closed row was restored: it and the older copies it stood for leave the list.
    pub(crate) fn mark_restored(&mut self, session: &Value) {
        self.restored_keys.insert(dedupe_key(session));
    }

    /// It is a closed one again.
    pub(crate) fn unmark_restored(&mut self, session: &Value) {
        self.restored_keys.remove(&dedupe_key(session));
    }

    /// CDXC:RemoteMachines 2026-11-21 DECISION:
    /// User: "when i click on a project's header and open history then please show me sessions for the project on all my machines when i have separate by machine off. right now i only saw my macbook last closed sessions didn't see the ones on my windows machine". With Separate by machine off, a project header's History lists the closed sessions of every copy the one list merged into that entry (each connected computer's, and a second clone here), newest first, each row naming its computer with its icon; a computer that can't be reached gets an "<computer> is offline" line. Picking another project in the filter drops back to that one project. With Separate by machine on, History lists the one computer's project, as before.
    pub(crate) fn spans_copies(&self) -> bool {
        !self.project_id.is_empty()
            && self.project_copies.len() > 1
            && self
                .project_copies
                .iter()
                .any(|copy| copy.project_id == self.project_id)
    }

    /// The copy `project_id` names, while the filter spans copies.
    pub(crate) fn copy_of(&self, project_id: Option<&str>) -> Option<&SessionProjectCopy> {
        let project_id = project_id?;
        if !self.spans_copies() {
            return None;
        }
        self.project_copies
            .iter()
            .find(|copy| copy.project_id == project_id)
    }

    /// Whether a row of `project_id` passes the project filter.
    pub(crate) fn matches_project(&self, project_id: Option<&str>) -> bool {
        self.project_id.is_empty()
            || project_id == Some(self.project_id.as_str())
            || self.copy_of(project_id).is_some()
    }

    /// The "<computer> is offline" lines for the copies the last answer could not reach.
    pub(crate) fn unreachable_notices(&self) -> Vec<String> {
        if !self.spans_copies() {
            return Vec::new();
        }
        let mut seen = BTreeSet::new();
        self.project_copies
            .iter()
            .filter(|copy| self.unreachable_machine_ids.contains(&copy.machine_id))
            .filter(|copy| seen.insert(copy.machine_id.clone()))
            .map(|copy| format!("{} is offline", copy.computer))
            .collect()
    }

    pub(crate) fn has_filters(&self) -> bool {
        !self.tag_filters.is_empty()
            || !self.project_id.is_empty()
            || self.scope == SessionScope::External
    }
}

/// The copies a History open names (`initialProjectCopies`, gx-core `sidebar_actions/open.rs`):
/// `[{ projectId, machineId, computer, icon, letters }]`. Rows without a project id are left out.
pub(crate) fn project_copies_from_value(value: &Value) -> Vec<SessionProjectCopy> {
    let text = |copy: &Value, key: &str| copy[key].as_str().unwrap_or("").trim().to_string();
    value
        .as_array()
        .into_iter()
        .flatten()
        .map(|copy| SessionProjectCopy {
            project_id: text(copy, "projectId"),
            machine_id: text(copy, "machineId"),
            computer: text(copy, "computer"),
            icon: text(copy, "icon"),
            letters: text(copy, "letters"),
        })
        .filter(|copy| !copy.project_id.is_empty())
        .collect()
}

/// `sessionsQueryKey`: the answer a page must match to count as these filters'.
pub(crate) fn sessions_query_key(state: &SessionsTabState) -> String {
    let mut tags = state.tag_filters.clone();
    tags.sort_by(|left, right| left.encode_utf16().cmp(right.encode_utf16()));
    let mut key = serde_json::json!([
        tags,
        state.project_id,
        state.scope == SessionScope::External
    ]);
    if state.spans_copies() {
        if let Some(parts) = key.as_array_mut() {
            parts.push(Value::Bool(true));
        }
    }
    key.to_string()
}

/// A session either kind of row reads, open or closed.
pub(crate) trait SessionFields {
    fn field(&self, key: &str) -> Option<&str>;
    fn is_favorite(&self) -> bool;
    fn is_coordinator(&self) -> bool;
}

impl SessionFields for QuickAccessSession {
    fn field(&self, key: &str) -> Option<&str> {
        match key {
            "alias" => Some(self.alias.as_str()),
            "displayTitle" => self.display_title.as_deref(),
            "primaryTitle" => self.primary_title.as_deref(),
            "terminalTitle" => self.terminal_title.as_deref(),
            "detail" => self.detail.as_deref(),
            "sessionNumber" => self.session_number.as_deref(),
            "sessionTag" => self.session_tag.as_deref(),
            "faviconDataUrl" => self.favicon_data_url.as_deref(),
            "agentIcon" => self.agent_icon.as_deref(),
            "sessionKind" => self.session_kind.as_deref(),
            _ => None,
        }
    }
    fn is_favorite(&self) -> bool {
        self.is_favorite
    }
    fn is_coordinator(&self) -> bool {
        self.is_coordinator
    }
}

impl SessionFields for Value {
    fn field(&self, key: &str) -> Option<&str> {
        self[key].as_str()
    }
    fn is_favorite(&self) -> bool {
        self["isFavorite"] == Value::Bool(true)
    }
    fn is_coordinator(&self) -> bool {
        self["coordinatorRole"] == "coordinator"
    }
}

/// `getSessionHistoryCardTitle`.
pub(crate) fn card_title(session: &dyn SessionFields) -> String {
    for key in ["displayTitle", "primaryTitle", "terminalTitle"] {
        let value = js_trim(session.field(key).unwrap_or(""));
        if !value.is_empty() {
            return value.to_string();
        }
    }
    session.field("alias").unwrap_or("").to_string()
}

pub(crate) fn session_tag(session: &dyn SessionFields) -> Option<String> {
    effective_tag(session.field("sessionTag"), session.is_favorite())
}

/// `normalizeSessionSearchValue`: camelCase split, every run of non-letters one space, lowercase.
pub(crate) fn normalize_search_value(value: Option<&str>) -> String {
    let Some(value) = value else {
        return String::new();
    };
    let mut out = String::with_capacity(value.len());
    let mut previous: Option<char> = None;
    let mut pending_space = false;
    for character in value.chars() {
        let splits_camel = previous
            .is_some_and(|previous| previous.is_ascii_lowercase() || previous.is_ascii_digit())
            && character.is_ascii_uppercase();
        if is_letter_or_number(character) {
            if (pending_space || splits_camel) && !out.is_empty() {
                out.push(' ');
            }
            pending_space = false;
            out.push(character);
        } else {
            pending_space = true;
        }
        previous = Some(character);
    }
    out.to_lowercase()
}

/// `filterPreviousSessionsModalItems`: no web pages.
fn is_web_page(session: &Value) -> bool {
    session["sessionKind"] == "browser"
        || session["sessionRecord"]["kind"] == "browser"
        || session["agentIcon"] == "browser"
}

fn timestamp_of(value: &Value) -> i64 {
    parse_timestamp(value.as_str()).unwrap_or(0)
}

/// `dedupePreviousSessionsByProjectAndTitle`: one row per project and title, the newest closed.
fn dedupe_previous(sessions: Vec<&Value>) -> Vec<&Value> {
    let mut kept: Vec<(String, usize, i64)> = Vec::new();
    for (index, session) in sessions.iter().enumerate() {
        let key = dedupe_key(session);
        let closed = timestamp_of(&session["closedAt"]);
        let stamp = if closed != 0 {
            closed
        } else {
            timestamp_of(&session["lastInteractionAt"])
        };
        match kept.iter_mut().find(|(existing, _, _)| *existing == key) {
            Some(entry) if entry.2 >= stamp => {}
            Some(entry) => {
                entry.1 = index;
                entry.2 = stamp;
            }
            None => kept.push((key, index, stamp)),
        }
    }
    let mut indices: Vec<usize> = kept.into_iter().map(|(_, index, _)| index).collect();
    indices.sort_unstable();
    indices.into_iter().map(|index| sessions[index]).collect()
}

fn dedupe_key(session: &Value) -> String {
    let history_id = session["historyId"].as_str().unwrap_or("");
    if session["externalSession"].as_bool().unwrap_or(false) {
        return history_id.to_string();
    }
    let project = ["projectPath", "projectId", "projectName"]
        .iter()
        .find_map(|key| session[*key].as_str().filter(|value| !value.is_empty()))
        .unwrap_or("");
    let project_key = normalize_search_value(Some(project));
    let scoped = if project_key.is_empty() {
        format!("history:{history_id}")
    } else {
        project_key
    };
    let title_key = normalize_search_value(Some(&card_title(session)));
    let branch_count = session["forkBranchCount"].as_f64().unwrap_or(0.0);
    let branch = if branch_count != 0.0 {
        let id = session["sessionId"]
            .as_str()
            .filter(|value| !value.is_empty())
            .unwrap_or(history_id);
        format!("\u{0}branch:{id}")
    } else {
        String::new()
    };
    format!("{scoped}\u{0}{title_key}{branch}")
}

/// The query string to pass to the chat's Find when opening a chat-text search result: quotes are
/// stripped so Find matches the transcript text directly; when multiple separate words matched
/// non-adjacently in the message, picks the most specific matching term so Find lands on the
/// matching message instead of searching for a contiguous string that is not there.
pub(crate) fn chat_find_query(query: &str, chat_match: &Value) -> Option<String> {
    let words = crate::text_search::terms(query);
    if words.is_empty() {
        return None;
    }
    let snippet = chat_match["snippet"].as_str().unwrap_or("");
    let snippet_lower = snippet
        .to_lowercase()
        .replace(['\u{2018}', '\u{2019}'], "'");
    let highlight_slice = || -> Option<String> {
        chat_match["highlights"]
            .as_array()?
            .iter()
            .find_map(|range| {
                let start = range.get(0)?.as_u64()? as usize;
                let end = range.get(1)?.as_u64()? as usize;
                (start < end
                    && end <= snippet.len()
                    && snippet.is_char_boundary(start)
                    && snippet.is_char_boundary(end))
                .then(|| snippet[start..end].to_string())
            })
    };
    let joined = words.join(" ");
    if words.len() == 1 {
        if snippet.is_empty() || snippet_lower.contains(&joined) {
            return Some(joined);
        }
        return highlight_slice().or(Some(joined));
    }
    if !snippet.is_empty() && snippet_lower.contains(&joined) {
        return Some(joined);
    }
    let longest_in_snippet = words
        .iter()
        .rev()
        .filter(|word| snippet_lower.contains(word.as_str()))
        .max_by_key(|word| word.chars().count());
    if let Some(word) = longest_in_snippet {
        return Some(word.clone());
    }
    highlight_slice().or_else(|| {
        words
            .iter()
            .rev()
            .max_by_key(|word| word.chars().count())
            .cloned()
    })
}

/// One row of the tab before it is drawn.
pub(crate) enum SessionItem<'a> {
    Open {
        key: String,
        project_label: Option<String>,
        session: &'a QuickAccessSession,
        timestamp: i64,
        /// Its project's copy, while History spans a project's copies.
        copy: Option<&'a SessionProjectCopy>,
    },
    Closed {
        key: String,
        session: &'a Value,
        timestamp: i64,
        copy: Option<&'a SessionProjectCopy>,
    },
}

impl SessionItem<'_> {
    pub(crate) fn key(&self) -> &str {
        match self {
            Self::Open { key, .. } | Self::Closed { key, .. } => key,
        }
    }
    fn timestamp(&self) -> i64 {
        match self {
            Self::Open { timestamp, .. } | Self::Closed { timestamp, .. } => *timestamp,
        }
    }
    fn copy(&self) -> Option<&SessionProjectCopy> {
        match self {
            Self::Open { copy, .. } | Self::Closed { copy, .. } => *copy,
        }
    }
    /// The connected computer the chat is on; empty for this one.
    fn machine_id(&self) -> String {
        match self {
            Self::Open { session, .. } => SessionKey::parse_sidebar_session_id(&session.session_id)
                .map(|key| machine_of(&key))
                .unwrap_or_default(),
            Self::Closed { session, .. } => {
                project_machine_id(session["projectId"].as_str().unwrap_or(""))
            }
        }
    }
}

/// The connected computer a workspace project id names; empty for a project on this one.
fn project_machine_id(project_id: &str) -> String {
    ProjectKey::parse_workspace_project_id(project_id)
        .and_then(|key| key.machine.remote_id().map(str::to_string))
        .unwrap_or_default()
}

/// "project · computer", or whichever of the two there is.
fn with_computer(project: &str, computer: &str) -> String {
    [project, computer]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

/// `getQuickAccessSessionProjectId`.
pub(crate) fn group_project_id(group: &QuickAccessStoreGroup) -> Option<String> {
    match (&group.remote_machine_id, &group.remote_project_id) {
        (Some(machine), Some(project)) if !project.is_empty() => {
            Some(format!("remote:{machine}:project:{project}"))
        }
        _ => group.editor_project_id.clone(),
    }
}

/// The merged catalog every label and tag icon resolves against (`getSessionTagCatalogs`).
pub(crate) fn merged_catalog(data: &QuickAccessData) -> TagCatalog {
    TagCatalog::merged(
        std::iter::once(data.local_custom_tags.as_ref())
            .chain(data.remote_custom_tags.iter().map(Some)),
    )
}

/// `visibleSessionItems`: open and closed rows, newest first.
pub(crate) fn visible_items<'a>(
    state: &'a SessionsTabState,
    data: &'a QuickAccessData,
) -> Vec<SessionItem<'a>> {
    let external_only = state.scope == SessionScope::External;
    let closed_only = state.scope == SessionScope::Closed;
    let mut items: Vec<SessionItem<'a>> = Vec::new();
    if !closed_only && !external_only {
        for group in &data.groups {
            let project_id = group_project_id(group);
            if !state.matches_project(project_id.as_deref()) {
                continue;
            }
            for session in &group.sessions {
                if !matches_tag_filters(session_tag(session).as_deref(), &state.tag_filters)
                    || is_default_session_search_title(&card_title(session))
                {
                    continue;
                }
                let title = js_trim(&group.title);
                items.push(SessionItem::Open {
                    key: format!("open:{}", session.session_id),
                    project_label: (!title.is_empty()).then(|| title.to_string()),
                    session,
                    timestamp: parse_timestamp(session.last_interaction_at.as_deref()).unwrap_or(0),
                    copy: state.copy_of(project_id.as_deref()),
                });
            }
        }
    }
    let previous: Vec<&Value> = state
        .remote_sessions
        .as_deref()
        .unwrap_or(&[])
        .iter()
        .filter(|session| !is_web_page(session))
        .filter(|session| !state.restored_keys.contains(&dedupe_key(session)))
        .filter(|session| {
            state.matches_project(session["projectId"].as_str())
                && (!external_only || session["externalSession"].as_bool().unwrap_or(false))
                && matches_tag_filters(session_tag(*session).as_deref(), &state.tag_filters)
        })
        .collect();
    let cutoff = state.history_anchor_ms - state.history_window_count * SESSIONS_VISIBLE_WINDOW_MS;
    for session in dedupe_previous(previous) {
        let closed_at = timestamp_of(&session["closedAt"]);
        if !state.has_filters() && closed_at < cutoff {
            continue;
        }
        items.push(SessionItem::Closed {
            key: format!("closed:{}", session["historyId"].as_str().unwrap_or("")),
            session,
            timestamp: closed_at,
            copy: state.copy_of(session["projectId"].as_str()),
        });
    }
    items.sort_by(|left, right| {
        right
            .timestamp()
            .cmp(&left.timestamp())
            .then_with(|| locale_compare(left.key(), right.key()))
    });
    items
}

/// `sessionProjectOptions`: the page answer's projects plus the live groups', by name. A project
/// on a connected computer also says which one, as its chats' rows do; the host sends plain names.
pub(crate) fn project_options(
    state: &SessionsTabState,
    data: &QuickAccessData,
) -> Vec<ProjectOption> {
    let mut options: Vec<ProjectOption> = Vec::new();
    for option in &state.project_options {
        match options
            .iter_mut()
            .find(|seen| seen.project_id == option.project_id)
        {
            Some(seen) => *seen = option.clone(),
            None => options.push(option.clone()),
        }
    }
    for group in &data.groups {
        if let Some(project_id) = group_project_id(group).filter(|id| !id.is_empty()) {
            if !options.iter().any(|seen| seen.project_id == project_id) {
                options.push(ProjectOption {
                    project_id,
                    name: group.title.clone(),
                });
            }
        }
    }
    for option in &mut options {
        let computer = data.machine_name(&project_machine_id(&option.project_id));
        if !computer.is_empty() {
            option.name = with_computer(js_trim(&option.name), computer);
        }
    }
    options.sort_by(|left, right| {
        locale_compare(&left.name, &right.name)
            .then_with(|| locale_compare(&left.project_id, &right.project_id))
    });
    options
}

/// Says under two projects of one name which folder each is, where the sidebar knows it.
pub(crate) fn note_same_named_projects(options: &mut [QuickAccessOption], data: &QuickAccessData) {
    let path = |value: &str| {
        let id = value.strip_prefix("project:").unwrap_or(value);
        (data.groups.iter())
            .find(|group| {
                !id.is_empty()
                    && (group.editor_project_id.as_deref() == Some(id)
                        || group_project_id(group).as_deref() == Some(id))
            })
            .and_then(|group| group.project_path.as_deref())
            .unwrap_or_default()
    };
    let places: Vec<(&str, &str)> = (options.iter())
        .map(|option| (option.label.as_str(), path(&option.value)))
        .collect();
    let notes = crate::sidebar_menu::same_name_notes(&places);
    for (option, note) in options.iter_mut().zip(notes) {
        if let Some(note) = note {
            option.detail = note;
        }
    }
}

fn closed_project_label(session: &Value) -> String {
    let name = js_trim(session["projectName"].as_str().unwrap_or(""));
    if !name.is_empty() {
        return name.to_string();
    }
    let path = js_trim(session["projectPath"].as_str().unwrap_or(""));
    if path.is_empty() {
        return String::new();
    }
    path.split(['/', '\\'])
        .rfind(|part| !part.is_empty())
        .unwrap_or(path)
        .to_string()
}

/// The leading identity glyph, in `SessionFloatingAgentIcon`'s order: the session tag at rest,
/// then the browser favicon, the coordinator icon or the colored agent logo, and the terminal glyph for an agentless
/// terminal row.
pub(crate) fn session_icon(
    session: &dyn SessionFields,
    catalog: &TagCatalog,
    tags_enabled: bool,
) -> QuickAccessIcon {
    if let Some(tag) = session_tag(session)
        .filter(|tag| !tag.is_empty())
        .filter(|tag| tags_enabled || tag == "favorite")
    {
        return match tag_presentation(Some(&tag), catalog) {
            Some(presentation) => {
                QuickAccessIcon::asset(&presentation.icon, Some(&presentation.icon_color))
            }
            None => QuickAccessIcon::asset("tag", None),
        };
    }
    if let Some(favicon) = QuickAccessIcon::image(session.field("faviconDataUrl")) {
        return favicon;
    }
    if session.is_coordinator() {
        return QuickAccessIcon::asset(COORDINATOR_ICON, None);
    }
    if let Some(agent_icon) = session.field("agentIcon").filter(|icon| !icon.is_empty()) {
        if let Some(logo) = QuickAccessIcon::image(colored_agent_logo(agent_icon)) {
            return logo;
        }
    }
    // `shouldShowTerminalSessionIcon`.
    let agentless = session.field("agentIcon").is_none_or(str::is_empty);
    let terminal_kind = session
        .field("sessionKind")
        .is_none_or(|kind| kind == "terminal");
    if agentless && terminal_kind {
        return QuickAccessIcon::asset("terminal-2", None);
    }
    // CDXC:QuickAccess 2026-11-20 DECISION: User: "where some rows have icons, all do". A browser
    // page without a favicon and an agent whose logo is not in the table drew an empty slot among
    // rows that have one; they take the world and robot glyphs the app uses for those.
    if session.field("sessionKind") == Some("browser") {
        return QuickAccessIcon::asset("world", None);
    }
    QuickAccessIcon::asset("robot", None)
}

/// `buildSessionGroups`.
pub(crate) fn session_groups(
    state: &SessionsTabState,
    data: &QuickAccessData,
    clock: &dyn QuickAccessClock,
) -> Vec<QuickAccessGroup> {
    let catalog = merged_catalog(data);
    let now_ms = clock.now_ms();
    let mut groups: Vec<(String, Vec<QuickAccessRow>)> = Vec::new();
    for item in visible_items(state, data) {
        let heading = if item.timestamp() == 0 {
            "Unknown day".to_string()
        } else {
            day_label(item.timestamp(), clock)
        };
        let size = state.file_sizes_by_key.get(item.key());
        let (session, stamp, in_sidebar, project_label, sleeping, can_activate): (
            &dyn SessionFields,
            Option<&str>,
            bool,
            String,
            bool,
            bool,
        ) = match &item {
            SessionItem::Open {
                session,
                project_label,
                ..
            } => (
                *session,
                session.last_interaction_at.as_deref(),
                true,
                project_label.clone().unwrap_or_default(),
                session.lifecycle_state.as_deref() == Some("sleeping"),
                true,
            ),
            SessionItem::Closed { session, .. } => (
                *session,
                session["closedAt"].as_str(),
                false,
                closed_project_label(session),
                false,
                session["isRestorable"] == Value::Bool(true),
            ),
        };
        // While History spans a project's copies every row is that project, so the label names
        // the row's computer instead, after its icon. Any other row names its computer after its
        // project when that is another one, as a found chat does (`FoundChat::detail`).
        let copy = item.copy();
        let project_label = copy.map_or_else(
            || with_computer(&project_label, data.machine_name(&item.machine_id())),
            |copy| copy.computer.clone(),
        );
        let computer_icon = copy
            .filter(|copy| !copy.icon.is_empty())
            .map_or(QuickAccessIcon::None, |copy| {
                QuickAccessIcon::asset(&copy.icon, None)
            });
        let title = card_title(session);
        let row = QuickAccessRow::Session {
            key: item.key().to_string(),
            title,
            icon: session_icon(session, &catalog, session_tags_enabled(data)),
            project_label,
            computer_icon,
            computer_letters: copy.map_or_else(String::new, |copy| copy.letters.clone()),
            file_size: match size {
                None => "…".to_string(),
                Some(None) => "-".to_string(),
                Some(Some(bytes)) => format_file_size(*bytes),
            },
            file_size_loading: size.is_none(),
            time: match stamp.filter(|stamp| !stamp.is_empty()) {
                Some(stamp) => relative_time(stamp, false, now_ms).0,
                None => String::new(),
            },
            in_sidebar,
            sleeping,
            can_activate,
        };
        match groups.iter_mut().find(|(existing, _)| *existing == heading) {
            Some((_, rows)) => rows.push(row),
            None => groups.push((heading, vec![row])),
        }
    }
    groups
        .into_iter()
        .map(|(heading, rows)| QuickAccessGroup {
            key: heading.clone(),
            heading,
            separated: false,
            more: 0,
            more_tab: "",
            rows,
        })
        .collect()
}

/// Whether the Session Tags extension is on: while it is off History has no All tags filter, sends
/// no tag filter and shows no tag other than Favorite on a row.
pub(crate) fn session_tags_enabled(data: &QuickAccessData) -> bool {
    ghostex_settings_catalog::built_in_extensions::enabled_in_value(
        Some(data.settings()),
        ghostex_settings_catalog::built_in_extensions::SESSION_TAGS,
    )
}

/// The tag filter menu, built from the Settings-managed sidebar tag row set; no options while
/// Session Tags is off (the desktop then leaves the filter out).
pub(crate) fn tag_select(state: &SessionsTabState, data: &QuickAccessData) -> QuickAccessSelect {
    if !session_tags_enabled(data) {
        return QuickAccessSelect {
            label: "All tags".to_string(),
            count: None,
            detail: String::new(),
            color: String::new(),
            options: Vec::new(),
            searchable: true,
            search_placeholder: "Filter tags...".to_string(),
        };
    }
    let local = TagCatalog::from_state(data.local_custom_tags.as_ref());
    let settings_items = &data.settings()["sidebarSessionTagListItems"];
    let items = normalize_tag_list_items(settings_items, Some(&local));
    let enabled = enabled_visible_tag_filters(settings_items, &local);
    let catalog = merged_catalog(data);
    let mut options: Vec<QuickAccessOption> = Vec::new();
    let mut pending_separator = false;
    for item in &items {
        if !item.visible {
            continue;
        }
        if item.kind == TagListItemKind::Separator {
            pending_separator = item.enabled && !options.is_empty();
            continue;
        }
        let Some(filter) = tag_list_item_filter(item) else {
            continue;
        };
        let separated = pending_separator;
        pending_separator = false;
        options.push(QuickAccessOption {
            value: filter.to_string(),
            label: tag_label(Some(filter), &catalog).unwrap_or_else(|| filter.to_string()),
            count: None,
            detail: String::new(),
            color: String::new(),
            icon: QuickAccessIcon::asset(
                if filter == "favorite" {
                    "star-filled"
                } else {
                    "tag"
                },
                None,
            ),
            disabled: !item.enabled || !enabled.iter().any(|tag| tag == filter),
            selected: state.tag_filters.iter().any(|tag| tag == filter),
            separated,
        });
    }
    QuickAccessSelect {
        label: if state.tag_filters.is_empty() {
            "All tags".to_string()
        } else {
            ghostex_gx_protocol::plural(state.tag_filters.len(), "tag", "tags")
        },
        count: None,
        detail: String::new(),
        color: String::new(),
        options,
        searchable: true,
        search_placeholder: "Filter tags...".to_string(),
    }
}

/// CDXC:Sessions 2026-09-08 DECISION:
/// User: Quick Access Sessions gets a project dropdown with a search filter at the top of the dropdown, rounded like the tags dropdown and wider. It sits at the right of the filters on the search line (the 2026-09-21 Raycast layout).
pub(crate) fn project_select(
    state: &SessionsTabState,
    data: &QuickAccessData,
) -> QuickAccessSelect {
    let projects = project_options(state, data);
    let label = projects
        .iter()
        .find(|project| project.project_id == state.project_id)
        .map(|project| project.name.clone())
        .unwrap_or_else(|| "All projects".to_string());
    let mut options = vec![QuickAccessOption::plain(
        "",
        "All projects",
        state.project_id.is_empty(),
    )];
    options.extend(projects.iter().map(|project| {
        QuickAccessOption::plain(
            &project.project_id,
            &project.name,
            project.project_id == state.project_id,
        )
    }));
    note_same_named_projects(&mut options, data);
    QuickAccessSelect {
        label,
        count: None,
        detail: String::new(),
        color: String::new(),
        options,
        searchable: true,
        search_placeholder: "Filter projects...".to_string(),
    }
}

/// The empty copy for the active scope and filters.
pub(crate) fn empty_copy(state: &SessionsTabState) -> String {
    let has_tags = !state.tag_filters.is_empty();
    if state.scope == SessionScope::External && !has_tags && state.project_id.is_empty() {
        return "No Claude or Codex conversations found outside Ghostex.".to_string();
    }
    let prefix = if state.scope == SessionScope::Closed {
        "closed "
    } else {
        ""
    };
    if has_tags {
        format!("No {prefix}chats have those tags.")
    } else {
        format!("No {prefix}chats yet.")
    }
}

pub(crate) fn loading_copy(state: &SessionsTabState) -> &'static str {
    match state.scope {
        SessionScope::External => "Loading chats from outside Ghostex...",
        SessionScope::Closed => "Loading closed chats...",
        SessionScope::All => "Loading chats...",
    }
}
