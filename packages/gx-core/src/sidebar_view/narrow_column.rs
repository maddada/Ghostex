//! What the closed sidebar's narrow column shows of the list: one entry for each lane, or each
//! project in Classic, in the list's order, with one dot for all of its chats.
//!
//! CDXC:Sidebar 2026-12-24 DECISION:
//! User, on what a closed sidebar leaves: "The lanes stay", from a page that showed Home and every lane as two letters with a dot. With Home picked, which has no lanes, the column keeps those of the Space picked before it, or of the first one.
//!
//! SEE-ALSO: apps/desktop/src/app/gx_store/narrow_column.rs (what keeps it up to date),
//! apps/desktop/src/app/native_sidebar/narrow_column.rs (what draws it).

use std::collections::BTreeSet;

use super::home_space::HOME_SPACE_ID;
use super::spaces::OTHER_SPACE_ID;
use super::{owner_project_group_id, FoldedStatus, OrderKind, SidebarInputs, SidebarView};
use crate::flow_lanes::{FLOW_GHOSTEX_AI_GROUP, FLOW_UNGROUPED_GROUP};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColumnEntry {
    pub group_id: String,
    pub title: String,
    /// Two letters of the title.
    pub letters: String,
    /// A lane's own colour (`flow_lanes/lane_tile.rs`), as in the list.
    pub color: Option<u32>,
    /// One dot at most: the most urgent of all its chats.
    pub status: FoldedStatus,
    /// The user is in one of its chats.
    pub holds_focus: bool,
}

/// The entries for `view`, from top to bottom.
pub fn column_entries(view: &SidebarView) -> Vec<ColumnEntry> {
    let mut entries: Vec<ColumnEntry> = Vec::new();
    let ids = view.order.iter().flat_map(|item| match item.kind {
        OrderKind::Project => std::slice::from_ref(&item.id),
        OrderKind::Collection => view
            .collections
            .iter()
            .find(|collection| collection.collection_id == item.id)
            .map_or(&[][..], |collection| &collection.group_ids),
    });
    for id in ids {
        // Home's own rows are behind its entry.
        if [FLOW_GHOSTEX_AI_GROUP, FLOW_UNGROUPED_GROUP].contains(&id.as_str()) {
            continue;
        }
        let Some(group) = view.group(id) else {
            continue;
        };
        let core = &group.core;
        let lane_focus = core.lane.as_ref().is_some_and(|lane| lane.holds_focus);
        let holds_focus = core.is_active || group.holds_active_session_group || lane_focus;
        // A session group stands under its project, which then speaks for its chats too.
        let owner = owner_project_group_id(id);
        if let Some(owner) = entries
            .iter_mut()
            .find(|entry| Some(&entry.group_id) == owner.as_ref())
        {
            owner.status = owner.status.and(core.all);
            owner.holds_focus |= holds_focus;
            continue;
        }
        let tile = core.lane.as_ref().and_then(|lane| lane.plan.tile.as_ref());
        entries.push(ColumnEntry {
            group_id: id.clone(),
            title: core.title.clone(),
            letters: tile.map_or_else(String::new, |tile| tile.letters.clone()),
            color: tile.map(|tile| tile.color),
            status: core.all,
            holds_focus,
        });
    }
    let mut taken = BTreeSet::new();
    for entry in entries.iter_mut().filter(|entry| entry.color.is_none()) {
        entry.letters = two_letters(&entry.title, &taken);
        taken.insert(entry.letters.clone());
    }
    entries
}

/// The one dot of what `view` lists of Home: Ghostex Flow's two rows of it, and in Classic, where
/// this is only asked with Home picked, the whole list.
pub fn column_status_of_home(view: &SidebarView) -> FoldedStatus {
    let own = |id: &str| [FLOW_GHOSTEX_AI_GROUP, FLOW_UNGROUPED_GROUP].contains(&id);
    let in_flow = view.groups.iter().any(|group| own(&group.core.group_id));
    let groups = view.groups.iter().map(|group| &group.core);
    groups
        .filter(|core| !in_flow || own(&core.group_id))
        .fold(FoldedStatus::default(), |all, core| all.and(core.all))
}

/// The chat of `view`, which is Home's list, that the user was in last: the first of `recent` (the
/// sidebar session ids Home remembers) that is still there, or else the one last written in.
pub fn column_last_chat_at_home(view: &SidebarView, recent: &[String]) -> Option<String> {
    let rows = || {
        let groups = view.groups.iter().flat_map(|group| &group.core.sessions);
        groups
            .map(|session| &session.row)
            .filter(|row| !row.is_browser && !row.is_parked)
    };
    let known = recent
        .iter()
        .find(|id| rows().any(|row| row.sidebar_session_id == **id));
    known.cloned().or_else(|| {
        let last = rows().max_by_key(|row| row.timing.last_interaction_ms)?;
        Some(last.sidebar_session_id.clone())
    })
}

/// The first two letters, or the first with a later one while another entry has those.
pub(crate) fn two_letters(title: &str, taken: &BTreeSet<String>) -> String {
    let words: Vec<&str> = title
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    let mut letters = words.iter().flat_map(|word| word.chars());
    let Some(first) = letters.next() else {
        return title.trim().chars().take(1).collect();
    };
    let with =
        |second: char| -> String { first.to_uppercase().chain(second.to_lowercase()).collect() };
    let rest: Vec<char> = letters.collect();
    let initials = words.iter().skip(1).filter_map(|word| word.chars().next());
    let Some(plain) = rest.first().copied().map(with) else {
        return first.to_uppercase().collect();
    };
    let mut others = std::iter::once(plain.clone())
        .chain(initials.map(with))
        .chain(rest.iter().copied().map(with));
    others.find(|pair| !taken.contains(pair)).unwrap_or(plain)
}

/// The Space whose list the column keeps while Home is picked: `before`, the one picked before it,
/// while the row still has it, and the first one otherwise. `None` while Home is not picked.
pub fn column_space_at_home(view: &SidebarView, before: Option<&str>) -> Option<String> {
    let picked = view.spaces.iter().find(|space| space.selected)?;
    if picked.id != HOME_SPACE_ID {
        return None;
    }
    let others = || {
        view.spaces
            .iter()
            .map(|space| space.id.as_str())
            .filter(|id| *id != HOME_SPACE_ID)
    };
    let before = before.and_then(|before| others().find(|id| *id == before));
    let first = || others().find(|id| *id != super::ACTIVE_SPACE_ID && *id != OTHER_SPACE_ID);
    before
        .or_else(first)
        .or_else(|| others().next())
        .map(str::to_string)
}

/// `inputs` with another Space picked.
pub fn inputs_in_space(inputs: &SidebarInputs, space: &str) -> SidebarInputs {
    let mut inputs = inputs.clone();
    let section = inputs.ui.section_key();
    let picked = &mut inputs.ui.collapse.selected_space_by_section;
    picked.insert(section, space.to_string());
    inputs
}
