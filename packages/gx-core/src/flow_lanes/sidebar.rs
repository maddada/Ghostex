//! The rows of Ghostex Flow's sidebar, top to bottom, from the list and how the user left it. The
//! renderer only draws them, so what shows is decided here for every client.

use std::ops::Range;
use std::sync::Arc;

use crate::keys::MachineId;
use crate::presentation_store::PresentationStore;
use crate::sidebar_view::active_projects::row_keeps_active;
use crate::sidebar_view::{
    is_finished_thread, is_recent_thread, lay_out_tree, session_is_snoozed, CoordinatorBadge,
    CoordinatorBadgeTone, FoldedStatus, RowNesting, SessionRow, SidebarInputs, SpacesState,
    ThreadTally, TreeChildren, TreeSpot, TreeStep, OTHER_SPACE_ID,
};
use crate::unified_sidebar::{crew_team_status, picked_space_scope, space_row_spaces};

use super::document::FlowSpaceRef;
use super::folds::{FlowFold, FlowSidebarState};
use super::list::{FlowChat, FlowLane, FlowList, FlowSpace};

/// A chat nobody used for this long waits behind its lane's older chats, as a coordinator's
/// threads do in Classic (`is_recent_thread`).
const RECENT_MS: i64 = 2 * 60 * 60 * 1000;

/// A quiet lane still lists its newest chats up to this many.
const LEAST_LISTED: usize = 5;

/// The lanes the Space row has picked.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FlowScope {
    /// Indexes into [`FlowList::spaces`]; `None` shows every lane (Spaces are off).
    spaces: Option<Vec<usize>>,
    /// Only lanes with something going on: the Active projects tile.
    active: bool,
    /// Show Hidden is on: the lanes the user hid are listed too.
    hidden: bool,
    /// The Space a new lane goes in.
    pub space: Option<FlowSpaceRef>,
}

impl FlowScope {
    /// Whether `lane` is one of the picked Space's that show.
    pub fn has(&self, list: &FlowList, lane: &str) -> bool {
        self.all(list).any(|known| known.id == lane)
    }

    /// Whether the picked Space has `lane`, hidden or not. The Active projects tile has every lane,
    /// so opening a chat while it is picked never switches the Space (as in Classic).
    fn holds(&self, list: &FlowList, lane: &str) -> bool {
        self.picked(list).any(|known| known.id == lane)
    }

    /// Whether what is picked has no lane that shows.
    pub fn is_empty(&self, list: &FlowList) -> bool {
        self.all(list).next().is_none()
    }

    /// Whether there are Spaces to pick from.
    pub fn has_space_row(&self) -> bool {
        self.spaces.is_some() || self.active
    }

    /// What a scroll position belongs to.
    pub(super) fn key(&self) -> String {
        match (&self.space, self.active) {
            (_, true) => "flow|active".to_string(),
            (Some(space), _) => format!("flow|{}", space.id),
            (None, _) => "flow|".to_string(),
        }
    }

    /// The lanes that show, in the sidebar's order.
    pub fn lanes<'a>(
        &'a self,
        list: &'a FlowList,
        now_ms: u64,
    ) -> impl Iterator<Item = &'a FlowLane> {
        self.all(list)
            .filter(move |lane| !self.active || lane_is_active(lane, now_ms))
    }

    /// The lanes of the picked Space that show, whether anything goes on in them or not.
    pub(super) fn all<'a>(&'a self, list: &'a FlowList) -> impl Iterator<Item = &'a FlowLane> {
        self.picked(list).filter(|lane| self.hidden || !lane.hidden)
    }

    fn picked<'a>(&'a self, list: &'a FlowList) -> impl Iterator<Item = &'a FlowLane> {
        list.spaces
            .iter()
            .enumerate()
            .filter(|(index, _)| {
                self.spaces
                    .as_ref()
                    .is_none_or(|shown| shown.contains(index))
            })
            .flat_map(|(_, space)| &space.lanes)
    }
}

/// What the Space row has picked, over the lanes of `list`. A Space no tile stands for (another
/// computer's, while each computer has its own row) shows under Other, so no lane is ever out of
/// reach.
pub fn flow_scope(
    store: &PresentationStore,
    list_inputs: &SidebarInputs,
    list: &FlowList,
) -> FlowScope {
    let hidden = list_inputs.ui.show_hidden;
    let Some(scope) = picked_space_scope(store, list_inputs) else {
        return FlowScope {
            hidden,
            ..FlowScope::default()
        };
    };
    if scope.is_active_projects() {
        return FlowScope {
            active: true,
            hidden,
            ..FlowScope::default()
        };
    }
    let row = space_row_spaces(store, list_inputs, &scope.machine).unwrap_or_default();
    let (spaces, space) = if scope.space_id == OTHER_SPACE_ID {
        let outside = |space: &FlowSpace| tile_of(&row, &space.space).is_none();
        (indexes(list, outside), None)
    } else {
        let picked = |space: &FlowSpace| tile_of(&row, &space.space) == Some(&scope.space_id);
        let space = FlowSpaceRef {
            id: scope.space_id.clone(),
            name: scope.label.clone(),
        };
        (indexes(list, picked), Some(space))
    };
    FlowScope {
        spaces: Some(spaces),
        active: false,
        hidden,
        space,
    }
}

/// The tile of the Space row to pick so `lane` shows, when it doesn't now.
pub fn flow_space_to_show(
    store: &PresentationStore,
    list_inputs: &SidebarInputs,
    list: &FlowList,
    lane: &str,
) -> Option<(MachineId, String)> {
    let scope = picked_space_scope(store, list_inputs)?;
    if flow_scope(store, list_inputs, list).holds(list, lane) {
        return None;
    }
    let space = list
        .spaces
        .iter()
        .find(|space| space.lanes.iter().any(|known| known.id == lane))?;
    let row = space_row_spaces(store, list_inputs, &scope.machine)?;
    let tile = tile_of(&row, &space.space).map_or(OTHER_SPACE_ID, String::as_str);
    Some((scope.machine, tile.to_string()))
}

/// A Space a lane can move to.
#[derive(Clone, Debug, PartialEq)]
pub struct FlowSpaceTile {
    pub space: FlowSpaceRef,
    pub icon: String,
}

/// The Spaces a lane can move to, in the Space row's order; empty while Spaces are off.
pub fn flow_spaces(store: &PresentationStore, list_inputs: &SidebarInputs) -> Vec<FlowSpaceTile> {
    let Some(scope) = picked_space_scope(store, list_inputs) else {
        return Vec::new();
    };
    let row = space_row_spaces(store, list_inputs, &scope.machine).unwrap_or_default();
    row.order
        .iter()
        .filter(|id| *id != OTHER_SPACE_ID)
        .filter_map(|id| row.spaces.get(id))
        .map(|space| FlowSpaceTile {
            space: FlowSpaceRef {
                id: space.space_id.clone(),
                name: space.name.clone(),
            },
            icon: space.own_look().0.to_string(),
        })
        .collect()
}

fn indexes(list: &FlowList, shown: impl Fn(&FlowSpace) -> bool) -> Vec<usize> {
    list.spaces
        .iter()
        .enumerate()
        .filter(|(_, space)| shown(space))
        .map(|(index, _)| index)
        .collect()
}

/// The tile that stands for `space`: its own, or the one with its name.
pub(super) fn tile_of<'a>(row: &'a SpacesState, space: &FlowSpaceRef) -> Option<&'a String> {
    if let Some(known) = row.spaces.get(&space.id) {
        return Some(&known.space_id);
    }
    let name = space.name.trim();
    row.spaces
        .values()
        .find(|known| !name.is_empty() && known.name.trim().eq_ignore_ascii_case(name))
        .map(|known| &known.space_id)
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct FlowSidebar {
    pub rows: Vec<FlowRow>,
    /// The rows behind each open fold; the ones inside another come after it.
    pub blocks: Vec<FlowBlock>,
    /// When a listed chat stops being a recent one, so the rows change with no store change.
    pub deadline_ms: Option<u64>,
}

/// What a fold opens and folds away.
#[derive(Clone, Debug, PartialEq)]
pub struct FlowBlock {
    pub fold: FlowFold,
    pub rows: Range<usize>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum FlowRow {
    Lane(FlowLaneRow),
    Chat(FlowChatRow),
    /// "12 older chats, 2 parked", or what folds them away again.
    Older(FlowOlderRow),
    /// Threads, Pinned or Chats in a lane; Ungrouped, Recent or More chats.
    Heading(FlowHeadingRow),
    /// A web page in no lane, with no chat beside it.
    Page(FlowPageRow),
    /// Nothing in this Space and nothing without a lane.
    Nothing,
}

/// A lane: its coordinator under the lane's name.
///
/// CDXC:Islands 2026-12-23 DECISION: User (Q11): a lane's row is its coordinator, so clicking the lane opens the coordinator and it is not listed again among the lane's chats.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FlowLaneRow {
    pub id: String,
    pub name: String,
    pub coordinator: Option<FlowRowChat>,
    pub open: bool,
    /// It has chats beside its coordinator.
    pub folds: bool,
    /// Its coordinator's dots; folded, the one most urgent dot of all its chats.
    pub status: FoldedStatus,
    /// The user is in one of its chats and the lane is folded.
    pub holds_focus: bool,
    /// Something typed and not sent is in its coordinator, or in one of its chats and the lane is
    /// folded.
    pub draft: bool,
    /// The user hid it, and it is listed because Show Hidden is on.
    pub hidden: bool,
}

/// A chat a row stands for.
#[derive(Clone, Debug, PartialEq)]
pub struct FlowRowChat {
    pub id: String,
    pub row: Arc<SessionRow>,
    pub focused: bool,
    pub away: Option<FlowAway>,
}

/// How a chat was put away, which its row says once the line it is behind is open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlowAway {
    Parked,
    /// Until this moment (`timing.snoozed_until_ms`).
    Snoozed(i64),
}

#[derive(Clone, Debug, PartialEq)]
pub struct FlowChatRow {
    pub chat: FlowRowChat,
    /// Its lane; `None` in Ungrouped.
    pub lane: Option<String>,
    /// Its place among the threads of the coordinators above it inside the lane.
    pub nesting: RowNesting,
    /// The coordinator it is a drawn thread of, whose fold it goes with.
    pub under: Option<String>,
    /// The heading it is under: Pinned in a lane, Recent or More chats in Ungrouped.
    pub heading: Option<FlowFold>,
}

impl FlowChatRow {
    /// Whether the heading right above it says that it is pinned.
    pub fn under_pinned(&self) -> bool {
        self.under.is_none() && matches!(self.heading, Some(FlowFold::LanePinned(_)))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct FlowOlderRow {
    pub fold: FlowFold,
    pub lane: Option<String>,
    pub under: Option<String>,
    /// How many are only older, and how many the user put away.
    pub older: usize,
    pub parked: usize,
    pub snoozed: usize,
    /// They are threads, and the work of every one is over.
    pub finished: bool,
    pub shown: bool,
    pub depth: u8,
    pub passing_lines: u8,
}

#[derive(Clone, Debug, PartialEq)]
pub struct FlowHeadingRow {
    pub fold: FlowFold,
    pub count: usize,
    pub open: bool,
    pub status: FoldedStatus,
    pub holds_focus: bool,
    /// Something typed and not sent is in one of its chats, and it is folded.
    pub draft: bool,
    /// The coordinator's own badge in Classic, on what folds a lane's threads away.
    pub crew: Option<CoordinatorBadge>,
}

/// A web page open in this window. Only the app knows it: the lanes are the same on every
/// computer, and a page is in one window.
#[derive(Clone, Debug, PartialEq)]
pub struct FlowPageRow {
    pub id: String,
    pub title: String,
    pub address: String,
    pub focused: bool,
}

/// Where the user is while that is no chat, so the chat they were in before is not marked. A web
/// page has a row only while it stands alone.
#[derive(Clone, Debug, PartialEq)]
pub enum FlowMark {
    /// On one of the pages with a row, which says so itself.
    Page,
    /// On a page in this lane.
    Lane(String),
    /// On a page beside this ungrouped chat (its `sidebar_session_id`).
    Chat(String),
}

/// Everything the sidebar draws under its header, `pages` last in More chats. The rows of a fold in
/// `closing` are still there, for the renderer to fold away.
pub fn flow_sidebar(
    list: &FlowList,
    pages: &[FlowPageRow],
    mark: Option<&FlowMark>,
    scope: &FlowScope,
    state: &FlowSidebarState,
    closing: &[FlowFold],
    now_ms: u64,
) -> FlowSidebar {
    let on_page = pages.iter().position(|page| page.focused);
    let mut rows = Rows {
        state,
        closing,
        mark,
        now_ms,
        out: FlowSidebar::default(),
    };
    for lane in scope.lanes(list, now_ms) {
        rows.lane(lane);
    }
    let loose = !list.recent.is_empty() || !list.more.is_empty() || !pages.is_empty();
    let any = !rows.out.rows.is_empty() || loose;
    // Also with nothing in it: a drag never changes the list, so it is there to be dropped on.
    if any {
        let (chats, count) = (list.recent.iter().chain(&list.more), pages.len());
        let all = list.recent.len() + list.more.len() + count;
        rows.heading(FlowFold::Ungrouped, chats, all, |rows| {
            if !list.recent.is_empty() {
                let count = list.recent.len();
                rows.heading(FlowFold::Recent, list.recent.iter(), count, |rows| {
                    for chat in &list.recent {
                        rows.chat(chat, None, Some(&FlowFold::Recent));
                    }
                });
            }
            if list.more.is_empty() && pages.is_empty() {
                return;
            }
            // The chat or page the user is on shows while the rest is folded too, so it is between
            // what folds above it and what folds under it.
            let (more, away): (Vec<&FlowChat>, _) = list
                .more
                .iter()
                .partition(|chat| !chat.resting || rows.is_wanted(chat));
            let on_chat = match on_page {
                None => more.iter().position(|chat| rows.is_on(chat)),
                Some(_) => None,
            };
            let (chats, chats_under) = more.split_at(on_chat.unwrap_or(more.len()));
            let (above, under) = pages.split_at(match on_chat {
                None => on_page.unwrap_or(count),
                Some(_) => 0,
            });
            // The ones put away are the last thing in it, on one side or the other of that one.
            let (away, away_under) = match on_chat.or(on_page) {
                None => (away, Vec::new()),
                Some(_) => (Vec::new(), away),
            };
            let all = list.more.len() + count;
            rows.heading(FlowFold::More, list.more.iter(), all, |rows| {
                rows.more(chats, above, away);
            });
            let (chat, chats) = chats_under.split_at(chats_under.len().min(1));
            let (page, pages) = under.split_at(on_page.map_or(0, |_| 1));
            rows.more(chat, page, Vec::new());
            let none = chats.is_empty() && pages.is_empty() && away_under.is_empty();
            if rows.has_rows(&FlowFold::More) && !none {
                rows.block(FlowFold::More, |rows| rows.more(chats, pages, away_under));
            }
        });
    }
    if rows.out.rows.is_empty() {
        rows.out.rows.push(FlowRow::Nothing);
    }
    rows.out
}

/// The dots of a lane, one at most: the most urgent state of every chat in it.
pub(super) fn lane_status(lane: &FlowLane) -> FoldedStatus {
    status_of(lane.coordinator.iter().chain(&lane.chats))
}

pub(super) fn status_of<'a>(chats: impl Iterator<Item = &'a FlowChat>) -> FoldedStatus {
    fn add(all: &mut FoldedStatus, chat: &FlowChat) {
        if let Some(row) = chat.row.as_deref().filter(|_| !chat.resting) {
            let mut own = FoldedStatus::default();
            if row.is_worker() {
                own.approval = row.needs_user_only;
                own.working = row.worker_is_working();
            } else {
                own.add(row);
            }
            all.approval |= own.approval;
            all.question |= own.question;
            all.attention |= own.attention;
            all.working |= own.working;
            all.background_work |= own.background_work;
        }
        for thread in &chat.threads {
            add(all, thread);
        }
    }
    let mut all = FoldedStatus::default();
    for chat in chats {
        add(&mut all, chat);
    }
    most_urgent(all)
}

/// What waits for the user first, then what runs.
fn most_urgent(all: FoldedStatus) -> FoldedStatus {
    let mut one = FoldedStatus::default();
    if all.approval {
        one.approval = true;
    } else if all.question {
        one.question = true;
    } else if all.attention {
        one.attention = true;
    } else if all.working {
        one.working = true;
    } else {
        one.background_work = all.background_work;
    }
    one
}

fn lane_is_active(lane: &FlowLane, now_ms: u64) -> bool {
    fn active(chat: &FlowChat, now_ms: u64) -> bool {
        chat.focused
            || chat
                .row
                .as_deref()
                .is_some_and(|row| row_keeps_active(row, now_ms).0)
            || chat.threads.iter().any(|thread| active(thread, now_ms))
    }
    lane.coordinator
        .iter()
        .chain(&lane.chats)
        .any(|chat| active(chat, now_ms))
}

/// The dot of something typed and not sent, on what folds `chats` away.
fn has_draft<'a>(mut chats: impl Iterator<Item = &'a FlowChat>) -> bool {
    chats.any(FlowChat::has_draft)
}

/// The chats of one parent, the listed ones first.
struct Listed<'a> {
    chats: Vec<&'a FlowChat>,
    listed: usize,
}

struct Rows<'a> {
    state: &'a FlowSidebarState,
    closing: &'a [FlowFold],
    mark: Option<&'a FlowMark>,
    now_ms: u64,
    out: FlowSidebar,
}

impl<'a> Rows<'a> {
    /// Whether the rows behind `fold` are there: it is open, or folding away.
    fn has_rows(&self, fold: &FlowFold) -> bool {
        self.state.is_open(fold) || self.closing.contains(fold)
    }

    /// Adds the rows of `fold` and notes which they are.
    fn block(&mut self, fold: FlowFold, add: impl FnOnce(&mut Self)) {
        let (at, first) = (self.out.blocks.len(), self.out.rows.len());
        self.out.blocks.push(FlowBlock {
            fold,
            rows: first..first,
        });
        add(self);
        self.out.blocks[at].rows.end = self.out.rows.len();
    }

    fn lane(&mut self, lane: &'a FlowLane) {
        let threads = lane.coordinator.iter().flat_map(|chat| &chat.threads);
        let chats: Vec<&FlowChat> = threads.chain(&lane.chats).collect();
        let own_draft = lane
            .coordinator
            .as_ref()
            .and_then(|chat| chat.row.as_deref());
        let own_draft = own_draft.is_some_and(|row| row.has_composer_draft);
        let folds = !chats.is_empty();
        let fold = FlowFold::Lane(lane.id.clone());
        let open = folds && self.state.is_open(&fold);
        let status = match lane.coordinator.as_ref() {
            Some(coordinator) if open => own_status(coordinator),
            _ if open => FoldedStatus::default(),
            _ => lane_status(lane),
        };
        self.out.rows.push(FlowRow::Lane(FlowLaneRow {
            id: lane.id.clone(),
            name: lane.name.clone(),
            coordinator: lane
                .coordinator
                .as_ref()
                .and_then(|chat| self.row_chat(chat)),
            open,
            folds,
            status,
            holds_focus: self.mark == Some(&FlowMark::Lane(lane.id.clone()))
                || !open && chats.iter().any(|chat| self.is_on(chat)),
            draft: own_draft || !open && has_draft(chats.iter().copied()),
            hidden: lane.hidden,
        }));
        if folds && self.has_rows(&fold) {
            self.block(fold, |rows| rows.lane_chats(lane));
        }
    }

    /// What is in an open lane: its coordinator's threads, its pinned chats and the others, each
    /// under a heading. The chats need none while they are alone, and neither do the threads: the
    /// lane's own fold is their coordinator's then.
    ///
    /// CDXC:Islands 2026-12-24 DECISION: User, of a lane that listed the pinned chats first with a pin on each row and nothing else to tell them apart: "why did we lose the pinned and sessions separation in my ghostex folder that got converted to a lane basically?" So a lane has the two headings a project has in Ghostex Classic, and like there the second one is left out while it would be the only one.
    ///
    /// CDXC:Islands 2026-12-24 DECISION: User, of a lane whose coordinator had 501 finished or resting threads, all counted as the lane's own chats: "why the f do i see 500+ older chats in the ghostex lane???? this doesn't make sense i had way lower when i was in the classic layout". So the threads of the coordinator a lane's row stands for are not mixed with its chats: they have a fold of their own that starts closed, like a coordinator's in Classic (CDXC:Coordinators 2026-11-20 in sidebar_view/inputs.rs), and the lane's older chats are only its own.
    fn lane_chats(&mut self, lane: &'a FlowLane) {
        let parts = lane.parts();
        let headed = !parts.pinned.is_empty() || !parts.threads.is_empty();
        if let Some(coordinator) = lane
            .coordinator
            .as_ref()
            .filter(|_| !parts.threads.is_empty())
        {
            let alone = parts.pinned.is_empty() && parts.chats.is_empty();
            self.lane_threads(lane, coordinator, parts.threads, alone);
        }
        if !parts.pinned.is_empty() {
            let fold = FlowFold::LanePinned(lane.id.clone());
            let (chats, count) = (parts.pinned.iter().copied(), parts.pinned.len());
            self.heading(fold.clone(), chats, count, |rows| {
                for chat in &parts.pinned {
                    rows.chat(chat, Some(&lane.id), Some(&fold));
                }
            });
        }
        let older = FlowFold::LaneOlder(lane.id.clone());
        match (parts.chats, headed) {
            (chats, false) => self.listed(lane, chats, LEAST_LISTED, older),
            (chats, true) if !chats.is_empty() => {
                let fold = FlowFold::LaneChats(lane.id.clone());
                self.heading(fold, chats.clone().into_iter(), chats.len(), |rows| {
                    rows.listed(lane, chats, LEAST_LISTED, older);
                });
            }
            _ => {}
        }
    }

    /// The threads of the lane's own coordinator, whose row is the lane's: what Classic has under
    /// the coordinator's row and in its badge.
    fn lane_threads(
        &mut self,
        lane: &'a FlowLane,
        coordinator: &'a FlowChat,
        threads: Vec<&'a FlowChat>,
        alone: bool,
    ) {
        let older = FlowFold::ThreadsOlder(coordinator.id.clone());
        if alone {
            self.listed(lane, threads, 0, older);
            return;
        }
        // Its number goes down as they come to rest, also while it is folded.
        for thread in &threads {
            self.watch(thread);
        }
        let fold = FlowFold::Threads(coordinator.id.clone());
        let badge = self
            .nesting(coordinator, TreeSpot::default())
            .coordinator_badge();
        let listed = self.sort(threads.clone(), 0, &older).listed;
        let at = self.out.rows.len();
        self.heading(fold, threads.clone().into_iter(), listed, |rows| {
            rows.listed(lane, threads, 0, older);
        });
        if let Some(FlowRow::Heading(heading)) = self.out.rows.get_mut(at) {
            if !heading.open && badge.tone != CoordinatorBadgeTone::Idle {
                // What the badge says needs no dot beside it.
                heading.status.approval &= badge.tone != CoordinatorBadgeTone::Approval;
                heading.status.working &= badge.tone != CoordinatorBadgeTone::Working;
                heading.crew = Some(badge);
            }
        }
    }

    /// Chats right under a lane's row or a heading in it, the ones `sort` finds older behind a line
    /// at their end.
    fn listed(
        &mut self,
        lane: &'a FlowLane,
        chats: Vec<&'a FlowChat>,
        least: usize,
        fold: FlowFold,
    ) {
        let sorted = self.sort(chats, least, &fold);
        let (listed, older) = sorted.chats.split_at(sorted.listed);
        for chat in listed {
            self.chat(chat, Some(&lane.id), None);
        }
        if older.is_empty() {
            return;
        }
        if self.has_rows(&fold) {
            self.block(fold.clone(), |rows| {
                for chat in older {
                    rows.chat(chat, Some(&lane.id), None);
                }
            });
        }
        self.older_row(fold, Some(&lane.id), older);
    }

    /// The line that stands for `older`, what `fold` folds away in a list of chats.
    fn older_row(&mut self, fold: FlowFold, lane: Option<&str>, older: &[&FlowChat]) {
        let row = self.older(fold, older);
        self.out.rows.push(FlowRow::Older(FlowOlderRow {
            lane: lane.map(str::to_string),
            ..row
        }));
    }

    fn older(&self, fold: FlowFold, older: &[&FlowChat]) -> FlowOlderRow {
        let away = older.iter().filter_map(|chat| self.away(chat));
        let (parked, snoozed): (Vec<_>, Vec<_>) = away.partition(|away| *away == FlowAway::Parked);
        FlowOlderRow {
            shown: self.state.is_open(&fold),
            lane: None,
            under: None,
            older: older.len() - parked.len() - snoozed.len(),
            parked: parked.len(),
            snoozed: snoozed.len(),
            finished: matches!(fold, FlowFold::ThreadsOlder(_))
                && older.iter().all(|chat| {
                    let row = chat.row.as_deref();
                    row.is_some_and(is_finished_thread)
                }),
            fold,
            depth: 0,
            passing_lines: 0,
        }
    }

    /// How `chat` was put away; a snooze goes before parking, as in Classic (`section_of`).
    fn away(&self, chat: &FlowChat) -> Option<FlowAway> {
        let row = chat.row.as_deref().filter(|_| chat.resting)?;
        let until = row.timing.snoozed_until_ms;
        let snoozed = until.filter(|_| session_is_snoozed(until, self.now_ms));
        Some(snoozed.map_or(FlowAway::Parked, FlowAway::Snoozed))
    }

    fn row_chat(&self, chat: &FlowChat) -> Option<FlowRowChat> {
        Some(FlowRowChat {
            id: chat.id.clone(),
            row: chat.row.clone()?,
            focused: chat.focused,
            away: self.away(chat),
        })
    }

    /// A heading over `chats` that says `count`, and what `add` adds under it while it is open.
    fn heading(
        &mut self,
        fold: FlowFold,
        chats: impl Iterator<Item = &'a FlowChat>,
        count: usize,
        add: impl FnOnce(&mut Self),
    ) {
        let chats: Vec<&FlowChat> = chats.collect();
        let open = self.state.is_open(&fold);
        let hides_page = self.mark == Some(&FlowMark::Page) && fold == FlowFold::Ungrouped;
        let hides_focus = hides_page || chats.iter().any(|chat| self.is_on(chat));
        self.out.rows.push(FlowRow::Heading(FlowHeadingRow {
            fold: fold.clone(),
            count,
            open,
            status: match open {
                true => FoldedStatus::default(),
                false => status_of(chats.iter().copied()),
            },
            // More chats keeps the row of the chat or page the user is on.
            holds_focus: !open && hides_focus && fold != FlowFold::More,
            draft: !open && has_draft(chats.iter().copied()),
            crew: None,
        }));
        if self.has_rows(&fold) {
            self.block(fold, add);
        }
    }

    /// Whether the user is on `chat` or on one under it.
    fn is_on(&self, chat: &FlowChat) -> bool {
        let here = match self.mark {
            None => chat.focused,
            Some(FlowMark::Chat(id)) => {
                let row = chat.row.as_deref();
                row.is_some_and(|row| row.sidebar_session_id == *id)
            }
            Some(_) => false,
        };
        here || chat.threads.iter().any(|thread| self.is_on(thread))
    }

    /// Rows of More chats: `chats`, then `pages`, then what stands for the ones put `away`.
    fn more(&mut self, chats: &[&'a FlowChat], pages: &[FlowPageRow], away: Vec<&'a FlowChat>) {
        for chat in chats {
            self.chat(chat, None, Some(&FlowFold::More));
        }
        let pages = pages.iter().cloned().map(FlowRow::Page);
        self.out.rows.extend(pages);
        if away.is_empty() {
            return;
        }
        if self.has_rows(&FlowFold::MoreAway) {
            self.block(FlowFold::MoreAway, |rows| {
                for chat in &away {
                    rows.chat(chat, None, Some(&FlowFold::More));
                }
            });
        }
        self.older_row(FlowFold::MoreAway, None, &away);
    }

    /// A chat and what is open under it.
    fn chat(&mut self, chat: &'a FlowChat, lane: Option<&str>, heading: Option<&FlowFold>) {
        let mut steps: Vec<(bool, &FlowChat, TreeSpot)> = Vec::new();
        lay_out_tree(
            chat,
            TreeSpot::default(),
            &|chat: &'a FlowChat| {
                let open = self.has_rows(&FlowFold::Threads(chat.id.clone()));
                let list = match open {
                    true => self.drawn_threads(chat),
                    false => Vec::new(),
                };
                TreeChildren {
                    drawn: list.len(),
                    list,
                    open,
                }
            },
            &mut |step| match step {
                TreeStep::Row(chat, spot) => steps.push((true, chat, spot)),
                TreeStep::Done(chat, spot) => steps.push((false, chat, spot)),
            },
        );
        // The coordinators the row being added is under, each with where its threads start.
        let mut above: Vec<(&FlowChat, Vec<usize>)> = Vec::new();
        for (is_row, chat, spot) in steps {
            let at = self.out.rows.len();
            if is_row {
                if let Some((_, threads)) = above.last_mut() {
                    threads.push(at);
                }
                if let Some(row) = self.row_chat(chat) {
                    let nesting = self.nesting(chat, spot);
                    self.out.rows.push(FlowRow::Chat(FlowChatRow {
                        chat: row,
                        lane: lane.map(str::to_string),
                        nesting,
                        under: above.last().map(|(chat, _)| chat.id.clone()),
                        heading: heading.cloned(),
                    }));
                }
                above.push((chat, Vec::new()));
                continue;
            }
            let threads = above.pop().map(|(_, threads)| threads).unwrap_or_default();
            let fold = FlowFold::Threads(chat.id.clone());
            if chat.threads.is_empty() || !self.has_rows(&fold) {
                continue;
            }
            let older = FlowFold::ThreadsOlder(chat.id.clone());
            let sorted = self.sort(chat.threads.iter().collect(), 0, &older);
            let first = threads.first().copied().unwrap_or(at);
            let block = self
                .out
                .blocks
                .partition_point(|block| block.rows.start < first);
            if sorted.listed < sorted.chats.len() {
                if let Some(first) = threads.get(sorted.listed) {
                    let at_block = self
                        .out
                        .blocks
                        .partition_point(|block| block.rows.start < *first);
                    self.out.blocks.insert(
                        at_block,
                        FlowBlock {
                            fold: older.clone(),
                            rows: *first..at,
                        },
                    );
                }
                let row = self.older(older, &sorted.chats[sorted.listed..]);
                self.out.rows.push(FlowRow::Older(FlowOlderRow {
                    lane: lane.map(str::to_string),
                    under: Some(chat.id.clone()),
                    depth: spot.depth,
                    passing_lines: spot.lines_below,
                    ..row
                }));
            }
            self.out.blocks.insert(
                block,
                FlowBlock {
                    fold,
                    rows: first..self.out.rows.len(),
                },
            );
        }
        self.watch(chat);
    }

    /// Has the rows worked out again when `chat` stops being a recent one.
    fn watch(&mut self, chat: &FlowChat) {
        if let Some(until) = self.listed_until(chat) {
            let known = self.out.deadline_ms;
            self.out.deadline_ms = Some(known.map_or(until, |known| known.min(until)));
        }
    }

    fn drawn_threads(&self, chat: &'a FlowChat) -> Vec<&'a FlowChat> {
        let older = FlowFold::ThreadsOlder(chat.id.clone());
        let sorted = self.sort(chat.threads.iter().collect(), 0, &older);
        let drawn = match self.has_rows(&older) {
            true => sorted.chats.len(),
            false => sorted.listed,
        };
        sorted.chats.into_iter().take(drawn).collect()
    }

    /// The listed chats first (pinned, waiting for the user, running, then the newest) and the
    /// older ones after them behind the fold `older`, filled up to `least` when few are listed, the
    /// ones put away last. The chat the user goes to keeps its place; from behind that fold it
    /// comes to the end of the listed ones.
    fn sort(&self, chats: Vec<&'a FlowChat>, least: usize, older: &FlowFold) -> Listed<'a> {
        let mut ranked: Vec<(bool, u8, &FlowChat)> = chats
            .into_iter()
            .map(|chat| {
                let listed = self.is_listed(chat);
                let rank = if listed { self.rank(chat) } else { u8::MAX };
                (!listed, rank, chat)
            })
            .collect();
        // Stable, so chats used at the same moment keep the list's order.
        ranked.sort_by_key(|(older, rank, chat)| (*older, *rank, chat.order()));
        let total = ranked.len();
        let mut listed = ranked.iter().filter(|(older, ..)| !older).count();
        while listed < least.min(total) && !ranked[listed].2.resting {
            listed += 1;
        }
        if !self.state.is_open(older) {
            let behind = &mut ranked[listed..];
            behind.sort_by_key(|(.., chat)| !self.is_wanted(chat));
            listed += behind.partition_point(|(.., chat)| self.is_wanted(chat));
        }
        // One chat takes no more room than the row that would hide it, but one put away has to go.
        if least > 0 && listed + 1 == total && !ranked[listed].2.resting {
            listed = total;
        }
        Listed {
            chats: ranked.into_iter().map(|(.., chat)| chat).collect(),
            listed,
        }
    }

    /// Whether the user is on `chat` or on one under it, or is being taken there. One put away goes
    /// as soon as they leave it.
    fn is_wanted(&self, chat: &FlowChat) -> bool {
        chat.focused
            || !chat.resting && self.state.reveal.as_deref() == Some(chat.id.as_str())
            || chat.threads.iter().any(|thread| self.is_wanted(thread))
    }

    fn is_listed(&self, chat: &FlowChat) -> bool {
        let own = !chat.resting
            && (chat.status.is_some()
                || chat.row.as_deref().is_some_and(|row| {
                    row.is_pinned
                        || row.has_composer_draft
                        || is_recent_thread(row, self.now_ms)
                        || !is_finished_thread(row)
                            && chat.last_used_ms + RECENT_MS > self.now_ms as i64
                }));
        own || chat.threads.iter().any(|thread| self.is_listed(thread))
    }

    fn rank(&self, chat: &FlowChat) -> u8 {
        fn busy(chat: &FlowChat) -> u8 {
            let own = chat.row.as_deref().map_or(2, |row| {
                let mut status = FoldedStatus::default();
                status.add(row);
                if chat.resting {
                    2
                } else if status.approval || status.question || status.attention {
                    0
                } else if status.working || row.worker_is_working() {
                    1
                } else {
                    2
                }
            });
            chat.threads.iter().map(busy).fold(own, u8::min)
        }
        match chat.is_pinned() {
            true => 0,
            false => 1 + busy(chat),
        }
    }

    /// When a chat listed only because it was used lately stops being listed.
    fn listed_until(&self, chat: &FlowChat) -> Option<u64> {
        let until = chat.last_used_ms + RECENT_MS;
        let own = (until > self.now_ms as i64).then_some(until as u64);
        let threads = chat
            .threads
            .iter()
            .filter_map(|thread| self.listed_until(thread));
        own.into_iter().chain(threads).min()
    }

    fn nesting(&self, chat: &FlowChat, spot: TreeSpot) -> RowNesting {
        let place = RowNesting {
            depth: spot.depth,
            last_child: spot.last,
            passing_lines: spot.passing_lines,
            lines_below: spot.lines_below,
            // CDXC:Islands 2026-12-23 DECISION: User (Q19), of folders and worktrees in Ghostex Flow: "i don't want anything in ghostex flow about this. let the agent handle it." So no row offers to clean up a merged worktree.
            cleanup_in_banner: true,
            ..RowNesting::default()
        };
        let Some(row) = chat.row.as_deref().filter(|_| !chat.threads.is_empty()) else {
            return place;
        };
        let open = self.state.open_coordinators.contains(&chat.id);
        let older_fold = FlowFold::ThreadsOlder(chat.id.clone());
        let sorted = self.sort(chat.threads.iter().collect(), 0, &older_fold);
        let older = &sorted.chats[sorted.listed..];
        let count = |chats: &[&FlowChat], test: &dyn Fn(&SessionRow) -> bool| {
            let found = chats
                .iter()
                .filter(|chat| chat.row.as_deref().is_some_and(test));
            u16::try_from(found.count()).unwrap_or(u16::MAX)
        };
        let threads = ThreadTally {
            total: count(&sorted.chats[..sorted.listed], &|_| true),
            working: count(&sorted.chats, &|row| {
                row.thread_state.as_deref() == Some("working")
                    || row.lead_linked && row.activity == "working"
            }),
            approval: approvals_below(chat),
        };
        let team_status = own_team_status(chat, row, threads.approval > 0);
        let below = chat.threads.iter().any(|thread| self.is_on(thread));
        RowNesting {
            thread_count: count(&sorted.chats, &|_| true),
            threads,
            collapsed: !open,
            older_threads: count(older, &|_| true),
            older_threads_shown: self.state.is_open(&older_fold),
            finished_threads: count(older, &is_finished_thread),
            // A focused thread always shows, so it hides only behind the fold.
            contains_active_session: below && !open,
            holds_active_below: below,
            folded_status: match open {
                true => FoldedStatus::default(),
                false => team_status,
            },
            team_status,
            ..place
        }
    }
}

fn walk<'a>(chat: &'a FlowChat, out: &mut Vec<&'a SessionRow>) {
    for thread in &chat.threads {
        out.extend(thread.row.as_deref());
        walk(thread, out);
    }
}

fn own_team_status(chat: &FlowChat, row: &SessionRow, crew_is_red: bool) -> FoldedStatus {
    let mut below = Vec::new();
    walk(chat, &mut below);
    crew_team_status(row, below.into_iter(), crew_is_red)
}

/// The dots of a coordinator's own row.
fn own_status(chat: &FlowChat) -> FoldedStatus {
    let Some(row) = chat.row.as_deref() else {
        return FoldedStatus::default();
    };
    let team = own_team_status(chat, row, false);
    if team.any() {
        return team;
    }
    let mut own = FoldedStatus::default();
    own.add(row);
    own
}

fn approvals_below(chat: &FlowChat) -> u16 {
    let mut below = Vec::new();
    walk(chat, &mut below);
    let waiting = below
        .iter()
        .filter(|row| row.thread_state.as_deref() != Some("done") && row.awaiting_approval);
    u16::try_from(waiting.count()).unwrap_or(u16::MAX)
}
