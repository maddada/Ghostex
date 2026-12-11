//! The native Kanban's state, kept on the app like the native sidebar's so the board can call the
//! app's own Beads bridge, conversation routing and toasts directly.

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui::{Bounds, Entity, FocusHandle, ListState, Pixels, ScrollHandle, Subscription, Task};
use gpui_component::input::{InputState, TextareaState};

use super::filters::{KanbanCardView, KanbanViewPreferences};
use super::model::{BeadsIssue, BoardColumn, BoardTicket, KanbanConversationState};

/// The project a board belongs to. A change of any part reloads the board from scratch.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct KanbanProjectKey {
    pub(crate) project_id: Option<String>,
    pub(crate) project_path: String,
    pub(crate) remote_machine_id: Option<String>,
}

/// What the render resolves from the live sidebar project snapshot each frame.
#[derive(Clone, Debug)]
pub(crate) struct KanbanProject {
    pub(crate) key: KanbanProjectKey,
    pub(crate) display_name: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum KanbanLoadState {
    Idle,
    Loading,
    Ready,
    Error,
}

/// `BoardRefreshMode`: initial and manual loads also reconcile the issue prefix and the required
/// statuses; background and post-mutation loads only read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum KanbanRefreshMode {
    Initial,
    Manual,
    Mutation,
    Background,
}

impl KanbanRefreshMode {
    pub(crate) fn reconciles(self) -> bool {
        matches!(self, Self::Initial | Self::Manual)
    }

    /// Which of two queued refreshes to keep: anything beats a background poll.
    pub(crate) fn stronger(self, other: Self) -> Self {
        if self == Self::Background {
            other
        } else {
            self
        }
    }
}

/// A lane move shown before bd confirmed it, reapplied over refreshes until it lands.
#[derive(Clone, Debug)]
pub(crate) struct KanbanPendingMove {
    pub(crate) beads_status: String,
    pub(crate) token: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum KanbanFormMode {
    New,
    Edit { ticket_id: String },
}

/// The ticket panel's editable draft: New ticket or Edit ticket.
pub(crate) struct KanbanTicketForm {
    pub(crate) mode: KanbanFormMode,
    /// The ticket as last loaded, for the read-only parts (ids, comments, assignee).
    pub(crate) ticket: Option<BoardTicket>,
    pub(crate) title: Entity<InputState>,
    pub(crate) description: Entity<TextareaState>,
    pub(crate) comment: Entity<TextareaState>,
    pub(crate) label_input: Entity<InputState>,
    pub(crate) status: String,
    pub(crate) priority: String,
    pub(crate) tshirt: Option<&'static str>,
    pub(crate) labels: Vec<String>,
    /// The Blockers section's card search.
    pub(crate) blocker_query: Entity<InputState>,
    /// Which list a card picked in that search joins.
    pub(crate) blocker_direction: super::blockers::BlockerDirection,
    /// New ticket only: links bd gets once the ticket exists, the new card's side as `""`. Edit
    /// ticket writes each link to bd as it is added or removed.
    pub(crate) staged_blockers: Vec<super::blockers::BlockerEdge>,
    /// Why the last blocker add or remove did not happen.
    pub(crate) blocker_message: Option<String>,
    pub(crate) _subscriptions: Vec<Subscription>,
}

pub(crate) struct KanbanColumnsForm {
    pub(crate) name: Entity<InputState>,
    pub(crate) busy: bool,
    pub(crate) error: Option<String>,
    pub(crate) _subscription: Subscription,
}

pub(crate) enum KanbanPanel {
    Ticket(Box<KanbanTicketForm>),
    Columns(KanbanColumnsForm),
}

/// Which board request a pending sidebar-runtime conversation answer belongs to.
#[derive(Clone, Debug)]
pub(crate) enum KanbanConversationRequest {
    State,
    StartWork {
        ticket_id: String,
    },
    SendToCoordinator,
    /// Saving the project's default to a new session, then starting `then_start` that way.
    SetStartTarget {
        then_start: String,
    },
    Jump,
}

/// Trigger bounds for the toolbar menus, so a menu opens below its button.
#[derive(Clone, Default)]
pub(crate) struct KanbanMenuAnchors {
    pub(crate) filters: Rc<Cell<Bounds<Pixels>>>,
    pub(crate) card_view: Rc<Cell<Bounds<Pixels>>>,
    /// The ticket panel's Start work arrow.
    pub(crate) start_target: Rc<Cell<Bounds<Pixels>>>,
}

/// The notice's Install Beads button: gxserver's managed Beads tool and the install it runs.
#[derive(Default)]
pub(crate) struct KanbanBeadsInstall {
    /// `/api/managedTools` `read` for beads was asked for (answered or not).
    pub(crate) requested: bool,
    /// Tooltip: how Ghostex installs Beads.
    pub(crate) plan: Option<String>,
    /// Why Beads cannot be installed here (glibc too old, unsupported CPU, older gxserver…).
    pub(crate) blocked_reason: Option<String>,
    pub(crate) running: bool,
    /// The job's latest output line while it runs.
    pub(crate) progress: std::sync::Arc<std::sync::Mutex<Option<String>>>,
    pub(crate) error: Option<String>,
}

/// A lane's virtual card list and the key its measured card heights were taken under.
pub(crate) struct KanbanLaneList {
    pub(crate) list: ListState,
    pub(crate) measure_key: u64,
}

/// Cached board snapshot for a recently visited project, shown immediately on project switch
/// while a fresh Beads read runs in the background.
pub(crate) struct CachedKanbanProject {
    pub(crate) column_config: String,
    pub(crate) columns: Vec<BoardColumn>,
    pub(crate) hidden_columns: Option<Vec<String>>,
    pub(crate) issues: Vec<BeadsIssue>,
    pub(crate) tickets: Vec<BoardTicket>,
    pub(crate) issues_signature: String,
}

#[derive(Default)]
pub(crate) struct NativeKanbanState {
    pub(crate) project: Option<KanbanProjectKey>,
    pub(crate) project_cache: HashMap<KanbanProjectKey, CachedKanbanProject>,
    /// The project's computer can write a title for a bead created without one; `None` until it
    /// answered, which counts as no.
    pub(crate) title_generation: Option<bool>,
    pub(crate) title_generation_probing: bool,
    /// The project name the board's title shows.
    pub(crate) display_name: String,
    pub(crate) display_key: String,
    pub(crate) issue_prefix: String,
    /// Bumped on every project change; answers from an older board are dropped.
    pub(crate) generation: u64,
    pub(crate) load_state: Option<KanbanLoadState>,
    pub(crate) initial_load_done: bool,
    pub(crate) error: Option<String>,
    pub(crate) refreshing: bool,
    pub(crate) queued_refresh: Option<KanbanRefreshMode>,
    /// The raw `status.custom` value, kept so column edits preserve bd's category suffixes.
    pub(crate) column_config: String,
    pub(crate) columns: Vec<BoardColumn>,
    /// The built-in lanes the project hides (bd config, shared by every computer); `None` when
    /// the project's gxserver predates the setting.
    pub(crate) hidden_columns: Option<Vec<String>>,
    pub(crate) issues: Vec<BeadsIssue>,
    pub(crate) tickets: Vec<BoardTicket>,
    pub(crate) issues_signature: String,
    pub(crate) pending_moves: HashMap<String, KanbanPendingMove>,
    pub(crate) move_serial: u64,
    pub(crate) conversation: KanbanConversationState,
    pub(crate) conversation_requests: HashMap<String, KanbanConversationRequest>,
    /// The ticket whose Start work or session jump is in flight.
    pub(crate) busy_ticket: Option<String>,
    pub(crate) create_in_flight: bool,
    pub(crate) search: Option<Entity<InputState>>,
    pub(crate) search_query: String,
    pub(crate) view: KanbanViewPreferences,
    pub(crate) card_view: KanbanCardView,
    pub(crate) panel: Option<KanbanPanel>,
    pub(crate) focus: Option<FocusHandle>,
    pub(crate) anchors: KanbanMenuAnchors,
    pub(crate) refresh_timer: Option<Task<()>>,
    pub(crate) search_subscription: Option<Subscription>,
    /// The cached view the board draws in (`view.rs`).
    pub(crate) board_view: Option<Entity<super::view::NativeKanbanView>>,
    /// Bumped whenever tickets, columns, search or filters change; keys `derived`.
    pub(crate) revision: u64,
    pub(crate) derived: Option<super::derived::KanbanDerived>,
    /// Built from settings once per appearance change rather than every frame.
    pub(crate) palette: Option<super::palette::KanbanPalette>,
    /// Window glass, light chrome and card status colour style as last drawn; a change redraws the board.
    pub(crate) appearance_signature: Option<(bool, bool, super::filters::KanbanCardStatusColors)>,
    pub(crate) beads_install: KanbanBeadsInstall,
    /// Per lane key: the lane's card list, which builds only the cards in view.
    pub(crate) lane_lists: HashMap<String, KanbanLaneList>,
    /// The lanes' sideways scroll; lanes scrolled out of view skip their cards.
    pub(crate) lanes_scroll: ScrollHandle,
    /// The Edit / New ticket panel's form, for its scrollbar (`panel.rs`).
    pub(crate) ticket_panel_scroll: ScrollHandle,
    /// While a card is dragged near the board's left or right edge: how far the board scrolls per
    /// frame (negative towards the left) and the task that applies it (`board_scroll.rs`).
    pub(crate) drag_autoscroll_step: f32,
    pub(crate) drag_autoscroll: Option<Task<()>>,
    /// The board's own window while Open in New Window has it out of the panel (`window.rs`).
    pub(crate) detached: Option<super::window::KanbanDetachedWindow>,
    /// Bumped by every `native_kanban_notify`; the board's own window redraws when it moves.
    pub(crate) window_redraws: u64,
}

impl NativeKanbanState {
    /// Switches the board to `project`, caching the previous project's loaded board and restoring
    /// `project` from cache when available so switching back renders immediately while refreshing
    /// in the background.
    pub(crate) fn reset_for_project(&mut self, project: KanbanProjectKey) {
        let mut project_cache = std::mem::take(&mut self.project_cache);
        if self.initial_load_done
            && let Some(previous_key) = self.project.take()
        {
            if project_cache.len() >= 12 && !project_cache.contains_key(&previous_key) {
                if let Some(evict) = project_cache.keys().next().cloned() {
                    project_cache.remove(&evict);
                }
            }
            project_cache.insert(
                previous_key,
                CachedKanbanProject {
                    column_config: std::mem::take(&mut self.column_config),
                    columns: std::mem::take(&mut self.columns),
                    hidden_columns: self.hidden_columns.take(),
                    issues: std::mem::take(&mut self.issues),
                    tickets: std::mem::take(&mut self.tickets),
                    issues_signature: std::mem::take(&mut self.issues_signature),
                },
            );
        }
        let cached = project_cache.remove(&project);
        let generation = self.generation.wrapping_add(1);
        let view = std::mem::take(&mut self.view);
        let card_view = self.card_view;
        let search = self.search.take();
        let search_query = std::mem::take(&mut self.search_query);
        let search_subscription = self.search_subscription.take();
        let focus = self.focus.take();
        let anchors = std::mem::take(&mut self.anchors);
        let refresh_timer = self.refresh_timer.take();
        let board_view = self.board_view.take();
        let palette = self.palette.take();
        let appearance_signature = self.appearance_signature;
        // The board's window stays open across a project switch and shows the new board.
        let detached = self.detached.take();
        let window_redraws = self.window_redraws;
        let (
            column_config,
            columns,
            hidden_columns,
            issues,
            tickets,
            issues_signature,
            initial_load_done,
            load_state,
        ) = match cached {
            Some(cached) => (
                cached.column_config,
                cached.columns,
                cached.hidden_columns,
                cached.issues,
                cached.tickets,
                cached.issues_signature,
                true,
                Some(KanbanLoadState::Ready),
            ),
            None => (
                String::new(),
                super::model::build_board_columns(""),
                None,
                Vec::new(),
                Vec::new(),
                String::new(),
                false,
                None,
            ),
        };
        *self = Self {
            project: Some(project),
            project_cache,
            generation,
            load_state,
            initial_load_done,
            column_config,
            columns,
            hidden_columns,
            issues,
            tickets,
            issues_signature,
            view,
            card_view,
            search,
            search_query,
            search_subscription,
            focus,
            anchors,
            refresh_timer,
            board_view,
            palette,
            appearance_signature,
            detached,
            window_redraws,
            ..Self::default()
        };
    }

    /// The board's first load has not answered yet, so its lanes show skeleton cards.
    pub(crate) fn loading_first(&self) -> bool {
        !self.initial_load_done
            && matches!(
                self.load_state,
                Some(KanbanLoadState::Loading | KanbanLoadState::Idle)
            )
    }

    pub(crate) fn ticket(&self, ticket_id: &str) -> Option<&BoardTicket> {
        self.tickets
            .iter()
            .find(|ticket| ticket.issue.id == ticket_id)
    }
}
