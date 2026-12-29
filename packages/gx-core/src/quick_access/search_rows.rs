//! The search's rows: every kind of thing matched against the typed words, grouped under a heading
//! each, best match first within its group.
//!
//! CDXC:QuickAccess 2026-12-25 DECISION:
//! User picked "groups" for the results: one list with a heading per kind, names first and messages in a group of their own, so late results from a slower computer never push a row away. The order: a best match when it is no chat, Chats, In messages, Projects, Inbox and Live pages, Commands, Settings, Files, GBots and automations, Saved prompts; four chats, five messages and three of the rest, each heading saying how many more there are. For a search this replaces the 2026-11-27 choice of one list, best match first, on the Sessions tab.
//!
//! CDXC:QuickAccess 2026-12-29 DECISION:
//! User's picks on "Search for 15.1: find your Live pages": the Live pages leave the Inbox's group for one of their own right after Chats (pages.rs), and the search also finds snoozed and answered Inbox items, the coordinators' work items by number and title (a click opens the chat that did the work), and Spaces by name (a click goes there).

use serde_json::Value;

use super::commands::found_commands;
use super::controller::{QuickAccessContext, QuickAccessController, QuickAccessTab};
use super::data::{QuickAccessData, QuickAccessSession, QuickAccessStoreGroup};
use super::files::{file_icon, search_projects};
use super::icons::recent_project_icon;
use super::names::{machine_of, session_key, ChatName, ComputerNames, Name};
use super::projects::project_row_key;
use super::prompts::prompt_row_key;
use super::sessions::{
    card_title, group_project_id, merged_catalog, session_icon, session_tag, session_tags_enabled,
    SessionScope,
};
use super::settings_names::shown_settings;
use super::text::parse_timestamp;
use super::wire::{QuickAccessChatMatch, QuickAccessGroup, QuickAccessIcon, QuickAccessRow};
use crate::keys::{MachineId, ProjectKey, SessionKey};
use crate::sidebar_actions::session_history_id;
use crate::sidebar_menu::colored_agent_logo;
use crate::sidebar_view::agents::agent_name_by_icon;
use crate::sidebar_view::tags::{matches_tag_filters, TagCatalog};
use crate::sidebar_view::text::js_trim;
use crate::text_search::{fold_into, folded_terms, highlights, raw_terms, Folded, Scorer};

/// Starts the key of every row made here; the rest says what it is (`row_home` in found.rs).
pub(crate) const FOUND: &str = "found:";
/// Rows a group keeps ready: more than any list shows at once, so a key press never builds
/// thousands of rows for a single letter.
pub(crate) const ROWS_READY: usize = 200;
/// A name that only differs by a letter from what was typed.
pub(crate) const NEARLY: f64 = 0.4;
/// The score of a name in which every typed word starts a word.
const NAMED: f64 = 1.8;

pub(crate) struct Matcher<'a> {
    terms: &'a [String],
    scorer: Scorer<'a>,
}

impl<'a> Matcher<'a> {
    pub(crate) fn new(terms: &'a [String]) -> Self {
        Self {
            terms,
            scorer: Scorer::new(terms),
        }
    }

    /// How well a folded name, or the name with the words beside it, holds the typed words: over 1
    /// when the name alone does. Any name passes when nothing is typed.
    pub(crate) fn score(&self, name: &str, beside: &str) -> Option<f64> {
        let Some(first) = self.terms.first() else {
            return Some(1.0);
        };
        if let Some((quality, _)) = self.scorer.score(name) {
            let starts = if name.starts_with(first.as_str()) {
                0.1
            } else {
                0.0
            };
            return Some(1.0 + quality + starts);
        }
        if !self.terms.iter().any(|term| beside.contains(term.as_str())) {
            return None;
        }
        self.scorer
            .score(&format!("{name}\n{beside}"))
            .map(|(quality, _)| 0.5 * quality)
    }

    /// [`Self::score`] for text that is not folded yet.
    pub(crate) fn score_text(&self, name: &str, beside: &str) -> Option<f64> {
        let (mut folded_name, mut folded_beside) = (String::new(), String::new());
        fold_into(name, &mut folded_name);
        fold_into(beside, &mut folded_beside);
        self.score(&folded_name, &folded_beside)
    }

    /// Whether each typed word is in the folded name, or one letter off a word of it.
    pub(crate) fn nearly(&self, name: &str) -> bool {
        use ghostex_settings_catalog::search::within_one_edit;
        let mut words: Option<Vec<Vec<char>>> = None;
        self.terms.iter().all(|term| {
            if name.contains(term.as_str()) {
                return true;
            }
            let term: Vec<char> = term.chars().collect();
            term.len() >= 4
                && words
                    .get_or_insert_with(|| {
                        name.split(|c: char| !c.is_alphanumeric())
                            .filter(|word| word.len() >= 3)
                            .map(|word| word.chars().collect())
                            .collect()
                    })
                    .iter()
                    .any(|word| within_one_edit(word, &term))
        })
    }

    pub(crate) fn mark(&self, text: &str) -> Vec<[usize; 2]> {
        highlights(text, self.terms)
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.terms.is_empty()
    }
}

/// One thing that matched, before its row is made.
pub(crate) struct Ranked<T> {
    pub(crate) score: f64,
    pub(crate) at: i64,
    pub(crate) item: T,
}

fn rank<T>(found: &mut Vec<Ranked<T>>) {
    // Best first; the newest of equals, and otherwise the order they came in.
    found.sort_by(|a, b| b.score.total_cmp(&a.score).then(b.at.cmp(&a.at)));
}

/// A group before its rows are cut to what it shows.
pub(crate) struct Block {
    key: &'static str,
    heading: &'static str,
    /// The kind that lists all of them.
    tab: QuickAccessTab,
    cap: usize,
    pub(crate) total: usize,
    pub(crate) best: f64,
    pub(crate) rows: Vec<QuickAccessRow>,
}

impl Block {
    pub(crate) fn new<T>(
        key: &'static str,
        heading: &'static str,
        tab: QuickAccessTab,
        cap: usize,
        mut found: Vec<Ranked<T>>,
        row: impl FnMut(T) -> QuickAccessRow,
    ) -> Self {
        rank(&mut found);
        Self {
            key,
            heading,
            tab,
            cap,
            total: found.len(),
            best: found.first().map_or(0.0, |found| found.score),
            rows: found
                .into_iter()
                .take(ROWS_READY)
                .map(|found| found.item)
                .map(row)
                .collect(),
        }
    }

    fn group(self, all: bool) -> (QuickAccessGroup, usize) {
        let cap = if all { self.cap } else { ROWS_READY };
        (
            QuickAccessGroup {
                key: self.key.to_string(),
                heading: self.heading.to_string(),
                separated: false,
                more: self.total.saturating_sub(cap) as u64,
                // Its own kind already lists it, so there is nowhere further to go.
                more_tab: if all { self.tab.wire() } else { "" },
                rows: self.rows,
            },
            cap,
        )
    }
}

/// A chat found by its name or its messages.
#[derive(Clone, Copy)]
pub(crate) enum FoundChat<'a> {
    Open {
        key: &'a str,
        group: &'a QuickAccessStoreGroup,
        session: &'a QuickAccessSession,
    },
    Closed {
        machine: &'a str,
        chat: &'a ChatName,
    },
}

impl<'a> FoundChat<'a> {
    pub(crate) fn title(&self) -> String {
        match self {
            Self::Open { session, .. } => card_title(*session),
            Self::Closed { chat, .. } => chat.title.text.clone(),
        }
    }

    /// `open:<sidebar id>` or `closed:<history id>`, the keys of the unfiltered Chats list too.
    fn key(&self) -> String {
        match self {
            Self::Open { key, .. } => format!("open:{key}"),
            Self::Closed { machine, chat } => format!(
                "closed:{}",
                session_history_id(&session_key(machine, &chat.project_id, &chat.session_id))
            ),
        }
    }

    fn at(&self) -> i64 {
        match self {
            Self::Open { session, .. } => {
                parse_timestamp(session.last_interaction_at.as_deref()).unwrap_or(0)
            }
            Self::Closed { chat, .. } => chat.closed_at,
        }
    }

    pub(crate) fn agent_name(&self) -> &'static str {
        let icon = match self {
            Self::Open { session, .. } => session.agent_icon.as_deref().unwrap_or(""),
            Self::Closed { chat, .. } => chat.agent_icon.as_str(),
        };
        agent_name_by_icon(icon).unwrap_or("Agent")
    }

    /// Its project, its computer when that is another one, and whether it is closed.
    pub(crate) fn detail(&self, data: &QuickAccessData) -> String {
        let (project, machine, state) = match self {
            Self::Open { key, group, .. } => (
                js_trim(&group.title),
                SessionKey::parse_sidebar_session_id(key)
                    .map(|key| machine_of(&key))
                    .unwrap_or_default(),
                "",
            ),
            Self::Closed { machine, chat } => (
                chat.project.text.as_str(),
                (*machine).to_string(),
                if chat.outside {
                    "From outside Ghostex"
                } else {
                    "Closed"
                },
            ),
        };
        [project, data.machine_name(&machine), state]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" · ")
    }

    fn icon(&self, catalog: &TagCatalog, tags_enabled: bool) -> QuickAccessIcon {
        match self {
            Self::Open { session, .. } => session_icon(*session, catalog, tags_enabled),
            Self::Closed { chat, .. } => {
                QuickAccessIcon::image(colored_agent_logo(&chat.agent_icon))
                    .unwrap_or_else(|| QuickAccessIcon::asset("message", None))
            }
        }
    }

    fn can_open(&self) -> bool {
        match self {
            Self::Open { .. } => true,
            Self::Closed { chat, .. } => !chat.cannot_open,
        }
    }
}

/// The parts of a row most kinds leave empty.
pub(crate) fn found_row(
    key: String,
    title: &str,
    detail: String,
    icon: QuickAccessIcon,
    matcher: &Matcher<'_>,
) -> QuickAccessRow {
    QuickAccessRow::Found {
        key: format!("{FOUND}{key}"),
        title: title.to_string(),
        title_highlights: matcher.mark(title),
        detail,
        icon,
        trailing: String::new(),
        trailing_is_key: false,
        armed: false,
        can_activate: true,
        chat_match: None,
        picture: None,
    }
}

/// The parts that say something, with dots between.
pub(crate) fn joined<const N: usize>(parts: [&str; N]) -> String {
    parts
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

pub(crate) fn with_time(mut row: QuickAccessRow, at: i64, now_ms: i64) -> QuickAccessRow {
    if let QuickAccessRow::Found { trailing, .. } = &mut row {
        *trailing = super::text::time_since(at, now_ms);
    }
    row
}

impl QuickAccessController {
    /// Whether the chats' messages are searched in the kind on screen.
    pub(crate) fn searches_chats(&self) -> bool {
        matches!(
            self.tab,
            QuickAccessTab::All | QuickAccessTab::RecentSessions
        )
    }

    /// CDXC:QuickAccess 2026-12-29 DECISION:
    /// A previous ID hit must still match when acted on, even for Delete. Matching again by name counts.
    pub(crate) fn current_hit(&self, key: &str, context: &QuickAccessContext<'_>) -> bool {
        if !self.search.id_hits.contains(key) {
            return true;
        }
        if !self.open || !self.searches_chats() || js_trim(&self.query).is_empty() {
            return false;
        }
        let terms = folded_terms(&self.query);
        let [chats, _] = self.chat_blocks(
            &Matcher::new(&terms),
            context.data,
            context.clock.now_ms(),
            &mut Vec::new(),
            Some(key),
        );
        chats.rows.iter().any(|row| row.key() == key)
    }

    /// The groups of a kind this module lists, each with how many rows it shows.
    pub(crate) fn found_groups(
        &mut self,
        context: &QuickAccessContext<'_>,
        armed_command: Option<&str>,
    ) -> Vec<(QuickAccessGroup, usize)> {
        let data = context.data;
        let now_ms = context.clock.now_ms();
        let terms = folded_terms(&self.query);
        let matcher = Matcher::new(&terms);
        let all = self.tab == QuickAccessTab::All;
        let mut blocks: Vec<Block> = Vec::new();
        if self.searches_chats() {
            let mut ids = Vec::new();
            blocks.extend(self.chat_blocks(&matcher, data, now_ms, &mut ids, None));
            self.search.exact = ids;
        }
        if self.searches_pages() {
            // Under the chats found by name, over the ones found by their messages.
            let at = blocks.len().min(1);
            blocks.insert(at, self.page_block(&matcher, data, now_ms));
        }
        if all {
            blocks.push(self.project_block(&matcher, data));
            blocks.push(self.space_block(&matcher, data));
        }
        if all || self.tab == QuickAccessTab::Inbox {
            let pages = blocks.iter().find(|block| block.key == "pages");
            let listed = pages.map_or(&[][..], |pages| {
                &pages.rows[..pages.rows.len().min(pages.cap)]
            });
            let inbox = self.inbox_block(&matcher, data, now_ms, listed);
            blocks.push(inbox);
            blocks.push(self.work_block(&matcher, data, now_ms));
        }
        if all {
            blocks.push(self.command_block(&matcher, data, armed_command));
        }
        if all || self.tab == QuickAccessTab::Settings {
            blocks.push(setting_block(&matcher, data));
        }
        if all {
            blocks.push(self.file_block(&matcher, data));
        }
        if all || self.tab == QuickAccessTab::Commands {
            blocks.push(self.bot_block(&matcher, data));
        }
        if all {
            blocks.push(self.prompt_block(&matcher, now_ms));
        }
        let best = if all { take_best(&mut blocks) } else { None };
        best.into_iter()
            .chain(
                blocks
                    .into_iter()
                    .filter(|block| !block.rows.is_empty())
                    .map(|block| block.group(all)),
            )
            .collect()
    }

    /// The chat a key names, open or closed.
    pub(crate) fn find_chat<'a>(
        &'a self,
        key: &'a str,
        data: &'a QuickAccessData,
    ) -> Option<FoundChat<'a>> {
        if let Some(id) = key.strip_prefix("open:") {
            return data.groups.iter().find_map(|group| {
                group
                    .sessions
                    .iter()
                    .find(|session| session.session_id == id)
                    .map(|session| FoundChat::Open {
                        key: id,
                        group,
                        session,
                    })
            });
        }
        let session = super::names::parse_history_id(key.strip_prefix("closed:")?)?;
        let (machine, names) = self.search.names.get_key_value(&machine_of(&session))?;
        names
            .chat(&session.project_id, &session.session_id)
            .map(|chat| FoundChat::Closed { machine, chat })
    }

    /// Whether the Chats kind's filters keep a chat. Everywhere else there are none.
    fn passes_filters(&self, chat: &FoundChat<'_>, data: &QuickAccessData) -> bool {
        if self.tab != QuickAccessTab::RecentSessions {
            return true;
        }
        let state = &self.sessions;
        let (project_id, tag, outside, open) = match chat {
            FoundChat::Open { group, session, .. } => {
                (group_project_id(group), session_tag(*session), false, true)
            }
            FoundChat::Closed { machine, chat } => (
                Some(
                    session_key(machine, &chat.project_id, "")
                        .project_key()
                        .to_workspace_project_id(),
                ),
                Some(chat.tag.clone()).filter(|tag| !tag.is_empty()),
                chat.outside,
                false,
            ),
        };
        let scoped = match state.scope {
            SessionScope::All => true,
            SessionScope::Closed => !open,
            SessionScope::External => outside,
        };
        scoped
            && state.matches_project(project_id.as_deref())
            && (!session_tags_enabled(data)
                || matches_tag_filters(tag.as_deref(), &state.tag_filters))
    }

    fn chat_blocks<'a>(
        &'a self,
        matcher: &Matcher<'_>,
        data: &'a QuickAccessData,
        now_ms: i64,
        ids: &mut Vec<String>,
        checking: Option<&str>,
    ) -> [Block; 2] {
        let mut open: Vec<(Option<SessionKey>, FoundChat<'_>)> = Vec::new();
        for group in &data.groups {
            for session in &group.sessions {
                open.push((
                    SessionKey::parse_sidebar_session_id(&session.session_id),
                    FoundChat::Open {
                        key: &session.session_id,
                        group,
                        session,
                    },
                ));
            }
        }
        let in_sidebar: std::collections::HashSet<&SessionKey> =
            open.iter().filter_map(|(key, _)| key.as_ref()).collect();
        let is_gone = |machine: &str, chat: &ChatName| {
            let key = session_key(machine, &chat.project_id, &chat.session_id);
            in_sidebar.contains(&key)
                || (!self.search.gone.is_empty()
                    && self.search.gone.contains(&session_history_id(&key)))
        };
        let mut named: Vec<Ranked<FoundChat<'_>>> = Vec::new();
        for (_, chat) in &open {
            let title = Name::new(&chat.title());
            let FoundChat::Open { group, .. } = chat else {
                continue;
            };
            if super::session_titles::is_default_session_search_title(&title.text) {
                continue;
            }
            let project = Name::new(&group.title);
            let score = matcher
                .score(&title.folded, &project.folded)
                // An open chat before a closed one of the same name.
                .map(|score| score + 0.05)
                .or_else(|| matcher.nearly(&title.folded).then_some(NEARLY));
            if let Some(score) = score.filter(|_| self.passes_filters(chat, data)) {
                named.push(Ranked {
                    score,
                    at: chat.at(),
                    item: *chat,
                });
            }
        }
        for (machine, names) in self.computers(data) {
            for chat in names.chats.iter().filter(|chat| !chat.unlisted) {
                let Some(score) = matcher.score(&chat.title.folded, &chat.project.folded) else {
                    continue;
                };
                let found = FoundChat::Closed { machine, chat };
                if is_gone(machine, chat) || !self.passes_filters(&found, data) {
                    continue;
                }
                named.push(Ranked {
                    score,
                    at: chat.closed_at,
                    item: found,
                });
            }
        }
        // A word typed wrong is worth a slower look only when nothing has it as typed.
        if named.iter().all(|found| found.score < 1.0) {
            for (machine, names) in self.computers(data) {
                for chat in names.chats.iter().filter(|chat| !chat.unlisted) {
                    let found = FoundChat::Closed { machine, chat };
                    if matcher.nearly(&chat.title.folded)
                        && matcher
                            .score(&chat.title.folded, &chat.project.folded)
                            .is_none()
                        && !is_gone(machine, chat)
                        && self.passes_filters(&found, data)
                    {
                        named.push(Ranked {
                            score: NEARLY,
                            at: chat.closed_at,
                            item: found,
                        });
                    }
                }
            }
        }
        rank(&mut named);
        let named_keys: std::collections::HashSet<String> = named
            .iter()
            .filter(|found| found.score >= 1.0)
            .take(ROWS_READY)
            .map(|found| found.item.key())
            .collect();
        let said = self.message_hits(matcher, data, |machine, project_id, session_id| {
            let key = session_key(machine, project_id, session_id);
            let chat = open
                .iter()
                .find(|(open, _)| open.as_ref() == Some(&key))
                .map(|(_, chat)| *chat)
                .or_else(|| {
                    let (machine, names) = self.search.names.get_key_value(machine)?;
                    let chat = names.chat(project_id, session_id)?;
                    (!is_gone(machine, chat)).then_some(FoundChat::Closed { machine, chat })
                })?;
            // A chat listed by its name is not listed again for its words.
            (self.passes_filters(&chat, data) && !named_keys.contains(&chat.key())).then_some(chat)
        });
        let catalog = merged_catalog(data);
        let tags_enabled = session_tags_enabled(data);
        let row = |chat: FoundChat<'_>, prefix: String, matcher: &Matcher<'_>| {
            let mut row = found_row(
                format!("{prefix}{}", chat.key()),
                &chat.title(),
                chat.detail(data),
                chat.icon(&catalog, tags_enabled),
                matcher,
            );
            if let QuickAccessRow::Found { can_activate, .. } = &mut row {
                *can_activate = chat.can_open();
            }
            row
        };
        // CDXC:QuickAccess 2026-12-29 DECISION:
        // Keep the original name scores for Best match and message suppression. Exact IDs
        // lead only inside Chats, including titles normally omitted by the name index.
        let best = named.first().map_or(0.0, |hit| hit.score);
        let mut promoted = Vec::new();
        let words = if data.settings()["showShortSessionIds"].as_bool() == Some(true) {
            raw_terms(&self.query)
        } else {
            Vec::new()
        };
        let codes: Vec<_> = words
            .iter()
            .filter_map(|w| SessionKey::short_id_word(w))
            .collect();
        if !codes.is_empty() {
            let mut exact = Vec::new();
            let mut seen = std::collections::HashSet::new();
            let mut add = |key: &SessionKey, chat: FoundChat<'a>, project: &str| {
                if !words.iter().any(|w| key.matches_short_id_word(w)) {
                    return;
                }
                let rest: Vec<_> = words
                    .iter()
                    .filter(|w| !key.matches_short_id_word(w))
                    .map(|w| Folded::new(&w.to_lowercase()).text)
                    .filter(|w| !w.is_empty())
                    .collect();
                let other = Matcher::new(&rest);
                let title = chat.title();
                if self.passes_filters(&chat, data)
                    && (other.score_text(&title, project).is_some()
                        || other.nearly(&Folded::new(&title).text))
                {
                    let target = chat.key();
                    let id = format!("{FOUND}{target}");
                    let prior = self.search.exact.iter().position(|k| k == &id);
                    let name = named.iter().position(|hit| hit.item.key() == target);
                    let rank = (prior.unwrap_or(usize::MAX), name.unwrap_or(usize::MAX));
                    exact.push((rank, std::cmp::Reverse(chat.at()), chat, id));
                }
            };
            for (key, chat) in &open {
                if let (Some(key), FoundChat::Open { group, .. }) = (key, chat) {
                    add(key, *chat, &group.title);
                }
            }
            for (machine, names) in self.computers(data) {
                for chat in names.chats.iter().filter(|chat| {
                    codes
                        .iter()
                        .any(|id| id.eq_ignore_ascii_case(&chat.session_id))
                }) {
                    let key = session_key(machine, &chat.project_id, &chat.session_id);
                    if names.chat(&chat.project_id, &chat.session_id).is_some()
                        && !is_gone(machine, chat)
                    {
                        add(
                            &key,
                            FoundChat::Closed { machine, chat },
                            &chat.project.text,
                        );
                    }
                }
            }
            exact.sort_by_key(|(rank, time, ..)| (*rank, *time));
            for (_, _, chat, id) in exact {
                if seen.insert(chat.key()) {
                    ids.push(id);
                    promoted.push(chat);
                }
            }
            if !seen.is_empty() {
                named.retain(|hit| seen.insert(hit.item.key()));
            }
        }
        // Check a bound action against all matches, not just the rows ready to draw.
        // For display only the held previews need rows beyond the normal batch.
        let total = named.len() + promoted.len();
        let (ready, rest) = named.split_at(named.len().min(ROWS_READY));
        let tail = if checking.is_none() && self.search.previewed.is_empty() {
            &[][..]
        } else {
            rest
        };
        let extra = tail.iter().filter(|hit| {
            let key = format!("{FOUND}{}", hit.item.key());
            checking == Some(key.as_str()) || self.search.previewed.contains(&key)
        });
        let chats = Block {
            key: "chats",
            heading: "Chats",
            tab: QuickAccessTab::RecentSessions,
            cap: 4,
            total,
            best,
            rows: promoted
                .into_iter()
                .chain(ready.iter().chain(extra).map(|hit| hit.item))
                .map(|chat| with_time(row(chat, String::new(), matcher), chat.at(), now_ms))
                .collect(),
        };
        [
            chats,
            Block::new(
                "messages",
                "In messages",
                QuickAccessTab::RecentSessions,
                5,
                said,
                |(chat, hit)| {
                    let message_id = hit["messageId"].as_str().unwrap_or("");
                    let mut row = row(chat, format!("msg:{message_id}\u{1f}"), &Matcher::new(&[]));
                    if let QuickAccessRow::Found { chat_match, .. } = &mut row {
                        *chat_match = Some(message_line(hit, &chat, matcher));
                    }
                    let at = hit["messageAtMs"].as_i64().unwrap_or_else(|| chat.at());
                    with_time(row, at, now_ms)
                },
            ),
        ]
    }

    /// The names read from this computer and every connected one the sidebar still has.
    pub(crate) fn computers<'a>(
        &'a self,
        data: &'a QuickAccessData,
    ) -> impl Iterator<Item = (&'a str, &'a ComputerNames)> {
        self.search
            .names
            .iter()
            .filter(|(machine, _)| {
                machine.is_empty() || data.machines.iter().any(|known| known.id == **machine)
            })
            .map(|(machine, names)| (machine.as_str(), names))
    }

    /// The messages that hold the words, one per chat. While the answer for what is typed now is
    /// on its way, the last answer's that hold these words too.
    fn message_hits<'a, 'b>(
        &'a self,
        matcher: &Matcher<'_>,
        data: &QuickAccessData,
        chat_of: impl Fn(&str, &str, &str) -> Option<FoundChat<'b>>,
    ) -> Vec<Ranked<(FoundChat<'b>, &'a Value)>> {
        let query = js_trim(&self.query);
        let mut found = Vec::new();
        for (machine, search) in &self.search.messages {
            if !machine.is_empty() && !data.machines.iter().any(|known| known.id == *machine) {
                continue;
            }
            for hit in &search.hits {
                let text = |key: &str| hit[key].as_str().unwrap_or("");
                if search.query != query
                    && matcher
                        .scorer
                        .score(&Folded::new(text("snippet")).text)
                        .is_none()
                {
                    continue;
                }
                if let Some(chat) = chat_of(machine, text("projectId"), text("sessionId")) {
                    found.push(Ranked {
                        score: hit["quality"].as_f64().unwrap_or(0.0),
                        at: hit["messageAtMs"].as_i64().unwrap_or(0),
                        item: (chat, hit),
                    });
                }
            }
        }
        found
    }

    fn project_block(&self, matcher: &Matcher<'_>, data: &QuickAccessData) -> Block {
        let mut found: Vec<Ranked<QuickAccessRow>> = Vec::new();
        let mut listed: Vec<String> = Vec::new();
        for project in self.projects.iter().flat_map(|recent| &recent.projects) {
            let text = |key: &str| project[key].as_str().unwrap_or("");
            listed.push(text("projectId").to_string());
            let Some(score) = matcher.score_text(text("title"), text("path")) else {
                continue;
            };
            let open = project["isOpen"] == Value::Bool(true);
            found.push(Ranked {
                score: if open { score + 0.05 } else { score },
                at: parse_timestamp(project["updatedAt"].as_str()).unwrap_or(0),
                item: found_row(
                    project_row_key(text("projectId")),
                    text("title"),
                    [text("path"), if open { "" } else { "Closed" }]
                        .into_iter()
                        .filter(|part| !part.is_empty())
                        .collect::<Vec<_>>()
                        .join(" · "),
                    recent_project_icon(project),
                    matcher,
                ),
            });
        }
        // The projects of the connected computers, as the sidebar has them.
        for project in search_projects(data) {
            if listed.contains(&project.workspace_id) {
                continue;
            }
            let computer = data.machine_name(project.machine_id.as_deref().unwrap_or(""));
            if let Some(score) = matcher.score_text(&project.name, computer) {
                found.push(Ranked {
                    score,
                    at: 0,
                    item: found_row(
                        project_row_key(&project.workspace_id),
                        &project.name,
                        computer.to_string(),
                        QuickAccessIcon::asset("folder", None),
                        matcher,
                    ),
                });
            }
        }
        Block::new(
            "projects",
            "Projects",
            QuickAccessTab::RecentProjects,
            3,
            found,
            |row| row,
        )
    }

    /// What is in the Inbox, and for a search what is snoozed there and what the user answered.
    /// `listed` are the Live pages a group of their own shows already.
    fn inbox_block(
        &self,
        matcher: &Matcher<'_>,
        data: &QuickAccessData,
        now_ms: i64,
        listed: &[QuickAccessRow],
    ) -> Block {
        let mut found: Vec<Ranked<QuickAccessRow>> = Vec::new();
        for item in &data.inbox {
            if item.snoozed && matcher.is_empty() {
                continue;
            }
            let Some(score) = matcher.score_text(&item.title, &item.detail) else {
                continue;
            };
            let shown = |row: &QuickAccessRow| match row {
                QuickAccessRow::Found {
                    picture: Some(picture),
                    ..
                } => picture.page_id == item.page_id,
                _ => false,
            };
            if !item.page_id.is_empty() && listed.iter().any(shown) {
                continue;
            }
            let state = if item.snoozed {
                "Snoozed"
            } else if item.waiting {
                "Waiting for you"
            } else {
                ""
            };
            found.push(Ranked {
                score: if item.waiting && !item.snoozed {
                    score + 0.05
                } else {
                    score
                },
                at: item.at,
                item: with_time(
                    found_row(
                        format!("inbox:{}", item.id),
                        &item.title,
                        joined([item.detail.as_str(), state]),
                        QuickAccessIcon::asset(&item.icon, None),
                        matcher,
                    ),
                    item.at,
                    now_ms,
                ),
            });
        }
        if !matcher.is_empty() {
            for (machine, names) in self.computers(data) {
                let computer = data.machine_name(machine);
                for ask in &names.answered {
                    let Some(score) = matcher.score(&ask.question.folded, &ask.answer.folded)
                    else {
                        continue;
                    };
                    let answer = format!("You answered {}", ask.answer.text);
                    found.push(Ranked {
                        score,
                        at: ask.at,
                        item: with_time(
                            found_row(
                                format!(
                                    "answered:{machine}\u{1f}{}\u{1f}{}\u{1f}{}",
                                    ask.opens.0, ask.opens.1, ask.tag
                                ),
                                &ask.question.text,
                                joined([ask.project.as_str(), computer, answer.as_str()]),
                                QuickAccessIcon::asset("circle-check", None),
                                matcher,
                            ),
                            ask.at,
                            now_ms,
                        ),
                    });
                }
            }
        }
        Block::new("inbox", "Inbox", QuickAccessTab::Inbox, 3, found, |row| row)
    }

    /// The coordinators' work items by number and title, open and finished. Only for a search: a
    /// coordinator's own sheet lists them.
    fn work_block(&self, matcher: &Matcher<'_>, data: &QuickAccessData, now_ms: i64) -> Block {
        let mut found = Vec::new();
        let searched = self
            .computers(data)
            .filter(|_| !matcher.is_empty())
            .flat_map(|(machine, names)| names.work.iter().map(move |item| (machine, item)));
        for (machine, item) in searched {
            let Some(score) = matcher.score(&item.title.folded, &item.project.folded) else {
                continue;
            };
            let open = item.status != "finished";
            found.push(Ranked {
                score: if open { score + 0.05 } else { score },
                at: item.at,
                item: (machine, item),
            });
        }
        Block::new(
            "work",
            "Work items",
            QuickAccessTab::Inbox,
            3,
            found,
            |(machine, item)| {
                let status = match item.status.as_str() {
                    "finished" => "Finished",
                    "moving" => "In progress",
                    "waiting" => "Waiting",
                    _ => "Later",
                };
                with_time(
                    found_row(
                        format!(
                            "work:{machine}\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{}\u{1f}{}",
                            item.opens.0,
                            item.opens.1,
                            item.coordinator.0,
                            item.coordinator.1,
                            item.number
                        ),
                        &item.title.text,
                        joined([
                            item.project.text.as_str(),
                            data.machine_name(machine),
                            status,
                        ]),
                        QuickAccessIcon::asset("list-check", None),
                        matcher,
                    ),
                    item.at,
                    now_ms,
                )
            },
        )
    }

    /// The Spaces of the sidebar, by name.
    fn space_block(&self, matcher: &Matcher<'_>, data: &QuickAccessData) -> Block {
        const SHOWN: usize = 5;
        let mut found = Vec::new();
        for space in data.spaces.iter().filter(|_| !matcher.is_empty()) {
            if let Some(score) = matcher.score_text(&space.name, "space") {
                found.push(Ranked {
                    score,
                    at: 0,
                    item: space,
                });
            }
        }
        // No kind lists the Spaces, so none are held back behind a "more".
        rank(&mut found);
        found.truncate(SHOWN);
        Block::new(
            "spaces",
            "Spaces",
            QuickAccessTab::RecentProjects,
            SHOWN,
            found,
            |space| {
                let icon = QuickAccessIcon::image(space.logo.as_deref())
                    .unwrap_or_else(|| QuickAccessIcon::asset("stack", Some(space.color.as_str())));
                found_row(
                    format!("space:{}", space.id),
                    &space.name,
                    "Space".to_string(),
                    icon,
                    matcher,
                )
            },
        )
    }

    fn command_block(
        &self,
        matcher: &Matcher<'_>,
        data: &QuickAccessData,
        armed: Option<&str>,
    ) -> Block {
        let score = |title: &str, words: &str| matcher.score_text(title, words);
        let found = found_commands(&self.query, data, armed, score)
            .into_iter()
            .map(|(score, row)| Ranked {
                score,
                at: 0,
                item: row,
            })
            .collect();
        Block::new(
            "commands",
            "Commands",
            QuickAccessTab::Commands,
            3,
            found,
            |row| command_found(row, matcher),
        )
    }

    fn file_block(&self, matcher: &Matcher<'_>, data: &QuickAccessData) -> Block {
        let mut found = Vec::new();
        for (order, file) in self.found_files(data).into_iter().enumerate() {
            let (folder, name) = file.path.rsplit_once('/').unwrap_or(("", &file.path));
            // The files of an older answer may not hold what is typed now.
            if let Some(score) = matcher.score_text(name, folder) {
                let detail = [file.project.as_str(), folder]
                    .into_iter()
                    .filter(|part| !part.is_empty())
                    .collect::<Vec<_>>()
                    .join(" · ");
                found.push(Ranked {
                    score,
                    // The current project's files before the others', as gxserver ranked them.
                    at: -(order as i64),
                    item: found_row(
                        file.key.clone(),
                        name,
                        detail,
                        QuickAccessIcon::asset(file_icon(&file.path), None),
                        matcher,
                    ),
                });
            }
        }
        Block::new("files", "Files", QuickAccessTab::Files, 3, found, |row| row)
    }

    fn bot_block(&self, matcher: &Matcher<'_>, data: &QuickAccessData) -> Block {
        let mut found = Vec::new();
        for (machine, names) in self.computers(data) {
            let computer = data.machine_name(machine);
            let detail = |kind: &str, more: &str| {
                [kind, more, computer]
                    .into_iter()
                    .filter(|part| !part.is_empty())
                    .collect::<Vec<_>>()
                    .join(" · ")
            };
            for bot in &names.bots {
                if let Some(score) = matcher.score(&bot.name.folded, &bot.title.folded) {
                    found.push(Ranked {
                        score,
                        at: 1,
                        item: found_row(
                            format!("bot:{machine}\u{1f}{}", bot.bot_id),
                            &bot.name.text,
                            detail("GBot", &bot.title.text),
                            QuickAccessIcon::asset("robot", Some(&bot.color)),
                            matcher,
                        ),
                    });
                }
            }
            for automation in &names.automations {
                if let Some(score) = matcher.score(&automation.name.folded, "automation") {
                    let paused = if automation.enabled { "" } else { "Off" };
                    found.push(Ranked {
                        score,
                        at: 0,
                        item: found_row(
                            format!(
                                "automation:{machine}\u{1f}{}\u{1f}{}",
                                automation.project_id, automation.automation_id
                            ),
                            &automation.name.text,
                            detail("Automation", paused),
                            QuickAccessIcon::asset("settings-automation", None),
                            matcher,
                        ),
                    });
                }
            }
        }
        Block::new(
            "bots",
            "GBots and automations",
            QuickAccessTab::Commands,
            3,
            found,
            |row| row,
        )
    }

    fn prompt_block(&self, matcher: &Matcher<'_>, now_ms: i64) -> Block {
        let mut found = Vec::new();
        for prompt in self.prompts.prompts.iter().flatten() {
            let text = |key: &str| prompt[key].as_str().unwrap_or("");
            let Some(score) = matcher.score_text(text("content"), text("projectName")) else {
                continue;
            };
            let at = parse_timestamp(prompt["updatedAt"].as_str()).unwrap_or(0);
            found.push(Ranked {
                score,
                at,
                item: with_time(
                    found_row(
                        prompt_row_key(text("promptId")),
                        &around_match(text("content"), matcher),
                        text("projectName").to_string(),
                        QuickAccessIcon::asset("note", None),
                        matcher,
                    ),
                    at,
                    now_ms,
                ),
            });
        }
        Block::new(
            "prompts",
            "Saved prompts",
            QuickAccessTab::SavedPrompts,
            3,
            found,
            |row| row,
        )
    }
}

fn setting_block(matcher: &Matcher<'_>, data: &QuickAccessData) -> Block {
    let mut found = Vec::new();
    for setting in shown_settings(data) {
        let page = setting.key.is_empty();
        if matcher.is_empty() && !page {
            continue;
        }
        let Some(score) = matcher.score(&setting.title.folded, &setting.extra) else {
            continue;
        };
        // What a setting says about itself counts only where a typed word starts a word of it.
        if score < 0.4 {
            continue;
        }
        found.push(Ranked {
            score: if page { score + 0.05 } else { score },
            at: 0,
            item: setting,
        });
    }
    Block::new(
        "settings",
        "Settings",
        QuickAccessTab::Settings,
        3,
        found,
        |setting| {
            found_row(
                format!("setting:{}\u{1f}{}", setting.page, setting.key),
                &setting.title.text,
                setting.detail.clone(),
                QuickAccessIcon::asset("settings", None),
                matcher,
            )
        },
    )
}

/// The one row on top when what matches best is no chat: every typed word starts a word of its
/// name, and no chat is named as well. A file is never it, because files arrive after the rest.
fn take_best(blocks: &mut [Block]) -> Option<(QuickAccessGroup, usize)> {
    let mut best: Option<usize> = None;
    for (at, block) in blocks.iter().enumerate() {
        if matches!(block.key, "messages" | "files") {
            continue;
        }
        if best.is_none_or(|best| block.best > blocks[best].best) {
            best = Some(at);
        }
    }
    let block = &mut blocks[best?];
    if block.key == "chats" || block.best < NAMED || block.rows.is_empty() {
        return None;
    }
    let row = block.rows.remove(0);
    block.total -= 1;
    Some((
        QuickAccessGroup {
            key: "best".to_string(),
            heading: "Best match".to_string(),
            separated: false,
            more: 0,
            more_tab: "",
            rows: vec![row],
        },
        1,
    ))
}

/// A Commands row as a found one: the same key, icon and hotkey, with the words marked.
fn command_found(row: QuickAccessRow, matcher: &Matcher<'_>) -> QuickAccessRow {
    let QuickAccessRow::Command {
        key,
        title,
        icon,
        hotkey,
        armed,
    } = row
    else {
        return row;
    };
    let nothing = Matcher::new(&[]);
    let mut found = found_row(
        format!("command:{key}"),
        &title,
        String::new(),
        icon,
        if armed { &nothing } else { matcher },
    );
    if let QuickAccessRow::Found {
        trailing,
        trailing_is_key,
        armed: found_armed,
        ..
    } = &mut found
    {
        *trailing_is_key = !hotkey.is_empty();
        *trailing = hotkey;
        *found_armed = armed;
    }
    found
}

fn message_line(hit: &Value, chat: &FoundChat<'_>, matcher: &Matcher<'_>) -> QuickAccessChatMatch {
    let text = hit["snippet"].as_str().unwrap_or("");
    QuickAccessChatMatch {
        who: if hit["source"].as_str() == Some("user") {
            "You".to_string()
        } else {
            chat.agent_name().to_string()
        },
        highlights: matcher.mark(text),
        text: text.to_string(),
    }
}

/// A saved prompt on one line, from a little before the first typed word when that is far in.
fn around_match(content: &str, matcher: &Matcher<'_>) -> String {
    const LEAD: usize = 24;
    const LENGTH: usize = 160;
    let line = content.split_whitespace().collect::<Vec<_>>().join(" ");
    let at = matcher.mark(&line).first().map_or(0, |range| range[0]);
    let before = line[..at].chars().count();
    if before <= 60 {
        return line.chars().take(LENGTH).collect();
    }
    let rest: String = line.chars().skip(before - LEAD).take(LENGTH).collect();
    format!("…{rest}")
}

/// The project a workspace id names on this computer or another.
pub(crate) fn project_machine(workspace_id: &str) -> Option<String> {
    match ProjectKey::parse_workspace_project_id(workspace_id)?.machine {
        MachineId::Local => None,
        MachineId::Remote(machine) => Some(machine),
    }
}
