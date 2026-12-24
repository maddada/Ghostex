//! What Ghostex Flow's list keeps between frames.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use ghostex_gx_core::RowNesting;
use ghostex_gx_core::flow_lanes::{
    FlowAway, FlowBlock, FlowChatRow, FlowFold, FlowRow, FlowSuggestion, FlowTile,
};
use gpui::{Bounds, Pixels, SharedString};
use serde_json::Value;

use super::agent_row::AgentRow;
use super::drag::LaidRow;
use super::merge_card::MergeCard;
use super::new_lane::NewLaneBox;
use super::space_panel::{AddedFor, SpacePanel};
use crate::GhostexGpuiApp;
use crate::app::native_sidebar::decorations::{PUT_AWAY, UNDER_PINNED};
use crate::app::native_sidebar::focus_order::session_stop_key;
use crate::app::native_sidebar::model::{NativeSidebarGroup, NativeSidebarSession};
use crate::app::native_sidebar::status::TileCounts;
use crate::app::native_sidebar::threads::LIST_LEVEL;
use crate::app::native_sidebar::unified::threads::with_live_labels;
use crate::fold_motion::FoldMotion;

/// The rows of the list, as gx_store/flow_sidebar.rs last worked them out.
pub(crate) struct FlowView {
    pub(crate) rows: Vec<FlowRow>,
    /// The rows behind each fold.
    pub(crate) blocks: Vec<FlowBlock>,
    /// The tiles of the Space row, when that picks what the list holds.
    pub(crate) spaces: Option<Vec<FlowTile>>,
    /// The chat with Flow, above the list.
    pub(super) agent: Option<AgentRow>,
    /// The merges Flow suggests, for the card under the list.
    pub(super) suggestions: Vec<FlowSuggestion>,
    /// What the keyboard's focus order calls each row.
    pub(super) stops: Arc<[Option<SharedString>]>,
    /// The lines under each chat's title; empty while no row has any.
    extra_lines: Vec<u8>,
}

impl FlowView {
    pub(crate) fn new(
        rows: Vec<FlowRow>,
        blocks: Vec<FlowBlock>,
        extra_lines: Vec<u8>,
        spaces: Option<Vec<FlowTile>>,
        agent: Option<AgentRow>,
        suggestions: Vec<FlowSuggestion>,
    ) -> Self {
        let stops = rows
            .iter()
            .map(|row| Some(session_stop_key(&row_id(row)?)))
            .collect();
        Self {
            rows,
            blocks,
            spaces,
            agent,
            suggestions,
            stops,
            extra_lines,
        }
    }

    /// Whether the sidebar would draw the same.
    pub(crate) fn is_same(&self, other: &Self) -> bool {
        self.spaces == other.spaces
            && self.agent == other.agent
            && self.suggestions == other.suggestions
            && self.extra_lines == other.extra_lines
            && self.blocks == other.blocks
            && self.rows == other.rows
    }

    /// What a Space's tile counts, and whether it has the open chat.
    pub(crate) fn space_tile(&self, space: &str) -> Option<(TileCounts, bool)> {
        let tiles = self.spaces.as_ref()?;
        let Some(tile) = tiles.iter().find(|tile| tile.id == space) else {
            return Some(Default::default());
        };
        let counts = TileCounts {
            approval: tile.counts.approval_count,
            failed: tile.counts.failed_count,
            question: tile.counts.question_count,
            attention: tile.counts.attention_count,
            working: tile.counts.working_count,
            background_work: tile.counts.background_work_count,
        };
        Some((counts, tile.holds_focus))
    }

    pub(super) fn extra_lines(&self, index: usize) -> u8 {
        self.extra_lines.get(index).copied().unwrap_or(0)
    }
}

/// What the hover, the focus order and a toast beside the list know a row by: a chat by its
/// session, everything else by a name of its own.
pub(super) fn row_id(row: &FlowRow) -> Option<String> {
    match row {
        FlowRow::Lane(lane) => Some(lane_row_id(&lane.id)),
        FlowRow::Chat(chat) => Some(chat.chat.row.sidebar_session_id.clone()),
        FlowRow::Heading(heading) => Some(heading_row_id(&heading.fold)),
        FlowRow::Page(page) => Some(page_row_id(&page.id)),
        FlowRow::Older(_) | FlowRow::Nothing => None,
    }
}

/// How a lane's row id starts.
pub(super) const LANE_ROW: &str = "flow-lane:";

pub(crate) fn lane_row_id(lane: &str) -> String {
    format!("{LANE_ROW}{lane}")
}

/// How a web page's row id starts.
pub(super) const PAGE_ROW: &str = "flow-page:";

pub(super) fn page_row_id(page: &str) -> String {
    format!("{PAGE_ROW}{page}")
}

pub(crate) fn ungrouped_row_id() -> String {
    heading_row_id(&FlowFold::Ungrouped)
}

pub(super) fn heading_row_id(fold: &FlowFold) -> String {
    format!("flow-{}", fold.key())
}

#[derive(Default)]
pub(crate) struct FlowListState {
    /// `None` until the lanes are read, and while the window shows Classic.
    pub(crate) view: Option<Arc<FlowView>>,
    folds: HashMap<FlowFold, FoldMotion>,
    drawn: RefCell<HashMap<String, DrawnChat>>,
    /// Where the rows on screen are, for a drag to find the one under the pointer.
    pub(super) laid: RefCell<Vec<LaidRow>>,
    /// The row under the pointer when the list was last drawn, and where it was.
    pub(super) pointed: RefCell<Option<(String, Bounds<Pixels>)>>,
    /// Escape while a row is dragged.
    pub(super) escape: Option<gpui::Subscription>,
    pub(crate) new_lane: Option<NewLaneBox>,
    pub(crate) space_panel: Option<SpacePanel>,
    pub(super) connecting: Option<AddedFor>,
    pub(super) adding: Option<AddedFor>,
    pub(super) merge_card: RefCell<MergeCard>,
    /// Running while a chat on screen counts its agent's time.
    pub(super) tick: Option<gpui::Task<()>>,
}

impl FlowListState {
    /// Nothing is dragged any more.
    pub(crate) fn drag_ended(&mut self) {
        self.escape = None;
    }

    /// Starts folding from where the fold is drawn now.
    pub(crate) fn fold_to(&mut self, fold: FlowFold, collapsed: bool, duration: Duration) {
        self.folds
            .entry(fold)
            .or_insert_with(|| FoldMotion::settled(!collapsed))
            .fold_to(collapsed, duration);
    }

    pub(crate) fn is_folding(&self, fold: &FlowFold) -> bool {
        self.folds.get(fold).is_some_and(FoldMotion::animating)
    }

    pub(crate) fn forget_resting_folds(&mut self) {
        self.folds.retain(|_, motion| motion.animating());
    }

    /// How open a fold in motion is.
    pub(super) fn moving(&self, fold: &FlowFold) -> Option<f32> {
        let motion = self.folds.get(fold)?;
        // One that has just closed stays closed until its rows are gone.
        (motion.animating() || motion.collapsed()).then(|| motion.fraction())
    }
}

/// A chat's row as the sidebar's own session row draws it, kept while nothing about it changes.
struct DrawnChat {
    base: Arc<NativeSidebarSession>,
    nesting: RowNesting,
    level: u8,
    away: Option<FlowAway>,
    under_pinned: bool,
    session: Arc<NativeSidebarSession>,
}

impl GhostexGpuiApp {
    /// Whether the lanes are what the sidebar lists: this window shows Flow, and the rail has put
    /// no list of its own (the Hermes bots, the GBots, Autopilot, an extension's) in their place.
    ///
    /// CDXC:Islands 2026-12-24 WHY:
    /// The rail's buttons do in Flow what they do in Classic: the list they stand for takes the place of the lanes, with Classic's own header and rows, and the same button, the Flow button or opening a lane's chat brings the lanes back. The islands stay as they are meanwhile, so everything about them goes on from Flow's list whatever the sidebar shows.
    pub(crate) fn flow_lanes_listed(&self) -> bool {
        if !self.islands_on() {
            return false;
        }
        // Until the list on its way out has faded, it is the one that is drawn.
        let leaving = self.native_sidebar.space_gesture.exiting_snapshot();
        let snapshot = leaving.or(self.native_sidebar.snapshot.as_ref());
        if snapshot.is_some_and(|snapshot| snapshot.lists_a_rail_list()) {
            return false;
        }
        self.gx_store_sidebar_mode().extension_id().is_none()
            || self.native_extension_sidebar_view().active.is_none()
    }

    /// A chat as `render_native_sidebar_session` draws it in this list: `level` levels in, under
    /// the coordinators this list has it under, and without its folder and branch.
    ///
    /// CDXC:Islands 2026-12-23 DECISION: User (Q6): folders and git branches are not shown in Ghostex Flow, "agent should manage it for the user automatically". So a row drops the worktree's branch and the project of a thread that works in another one.
    pub(super) fn drawn_flow_chat(
        &self,
        row: &FlowChatRow,
        level: u8,
    ) -> Option<(Arc<NativeSidebarSession>, Arc<NativeSidebarGroup>)> {
        let (chat, nesting, under_pinned) = (&row.chat, &row.nesting, row.under_pinned());
        let (base, group) = self.gx_store.unified_sidebar.drawn_row(&chat.row)?;
        let mut kept = self.native_sidebar.flow.drawn.borrow_mut();
        if let Some(known) = kept.get(&chat.id).filter(|known| {
            Arc::ptr_eq(&known.base, &base)
                && known.nesting == *nesting
                && known.level == level
                && known.away == chat.away
                && known.under_pinned == under_pinned
        }) {
            return Some((with_live_labels(&known.session, &chat.row), group));
        }
        let nested = crate::app::gx_store::unified_sidebar::with_own_nesting(
            &base,
            &chat.row,
            nesting,
            Some(&chat.id),
        );
        let mut session = (*nested).clone();
        for folder in ["worktree", "threadProject", "machineFold", "threadOf"] {
            session.details.remove(folder);
        }
        session
            .details
            .insert(LIST_LEVEL.to_string(), Value::from(level));
        if under_pinned {
            session
                .details
                .insert(UNDER_PINNED.to_string(), Value::Bool(true));
        }
        if let Some(away) = chat.away {
            // It asks for nobody until it wakes.
            session.hides_status |= matches!(away, FlowAway::Snoozed(_));
            let wakes = match away {
                FlowAway::Snoozed(until) => Value::from(until),
                FlowAway::Parked => Value::Null,
            };
            session.details.insert(PUT_AWAY.to_string(), wakes);
        }
        let session = Arc::new(session);
        kept.insert(
            chat.id.clone(),
            DrawnChat {
                base,
                nesting: *nesting,
                level,
                away: chat.away,
                under_pinned,
                session: session.clone(),
            },
        );
        Some((with_live_labels(&session, &chat.row), group))
    }

    /// Forgets the drawn chats the list no longer has, once they are many.
    pub(super) fn trim_drawn_flow_chats(&self, on_screen: usize) {
        let mut kept = self.native_sidebar.flow.drawn.borrow_mut();
        if kept.len() > on_screen * 4 + 200 {
            kept.clear();
        }
    }

    /// The lines each row draws under its title; empty while none does, which is how Settings
    /// starts ("Session links in the sidebar").
    pub(crate) fn flow_rows_extra_lines(&self, rows: &[FlowRow]) -> Vec<u8> {
        use ghostex_gx_core::SessionLinksDisplay::{Always, OpenOnly, Selected};
        if !matches!(
            self.native_session_links_display(),
            Always | OpenOnly | Selected
        ) {
            return Vec::new();
        }
        rows.iter()
            .map(|row| match row {
                FlowRow::Chat(chat) => self
                    .gx_store
                    .unified_sidebar
                    .drawn_row(&chat.chat.row)
                    .map_or(0, |(session, _)| {
                        u8::from(!self.native_session_links_row(&session).line.is_empty())
                    }),
                _ => 0,
            })
            .collect()
    }

    /// Whether resting the pointer on a row opens its links.
    pub(crate) fn flow_row_opens_links_card(&self, id: &str) -> bool {
        let Some(view) = self.native_sidebar.flow.view.as_ref() else {
            return false;
        };
        view.rows
            .iter()
            .find_map(|row| match row {
                FlowRow::Chat(chat) if chat.chat.row.sidebar_session_id == id => Some(&chat.chat),
                _ => None,
            })
            .and_then(|chat| self.gx_store.unified_sidebar.drawn_row(&chat.row))
            .is_some_and(|(session, _)| self.session_opens_links_card(&session))
    }
}
