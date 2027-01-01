//! An island's terminal: the view today's window draws in its panes, or what stands in for it while
//! it starts, sleeps or is gone. `terminals` attaches it and says what to show.
//!
//! CDXC:Islands 2026-12-23 WHY:
//! A zmx session has one size, set by the terminal that said last that it is on screen, and every new size makes the agent in it draw all of its screen again. So a terminal here says so only at rest: while the strip slides or a gap is dragged it keeps the size it has, and takes the one it ended up with once. Where its island goes to another size for good (`IslandFrame::resizes`), it takes that as the island sets off, so nothing in it shifts after the island is there. Off screen it says that it is hidden, with the messages today's window uses (terminal_sync/gpui_engine_terminal_visibility.rs), and so does today's window while this one shows Islands: the two never ask for a size at the same time.

use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable as _, InteractiveElement as _,
    IntoElement, MouseButton, ParentElement as _, Pixels, Render, Size, Styled as _, Subscription,
    WeakEntity, Window, canvas, div, px,
};
use gpui_component::input::InputState;

use crate::GhostexGpuiApp;
use crate::app::helpers::project::colors::*;
use crate::app::helpers::project::terminal_state_types::*;
use crate::app::helpers::window_glass::*;
use crate::app::model::agents_terminal_startup::runtime_sessions::*;
use crate::app::model::command_pane_geometry::*;
use crate::app::model::runtime_state::*;
use crate::app::model::terminal_session_state::*;
use crate::app::native_chat::start_failure_card::StartFailureCard;
use crate::app::render::sleeping_card::{sleeping_card, sleeping_card_layer};
use crate::app::render::terminal_content_layout::terminal_content_frame;
use crate::app::render::terminal_placeholders_and_editor_shell::{
    workspace_pane_notice, workspace_pane_notice_colors,
};
use crate::app::view_skeletons::{ViewSkeletonKind, render_view_skeleton};
use crate::app::window::native_modal_kit::{NoticeAction, NoticeCard};
use crate::shared_settings::shared_sidebar_settings_snapshot;
use crate::terminal_element::TerminalView;
use crate::terminal_model::zmx_client_hidden_sequence;

/// An island has a border and round corners, which text without any room runs into, so there is some
/// besides what the user set in Settings. On the left it starts under the bar's icon.
const ROOM_LEFT: f32 = 14.0;
const ROOM_AROUND: f32 = 6.0;

#[derive(Clone, PartialEq)]
pub(super) enum Shows {
    /// It is not attached and nobody can read it, as in the overview.
    Nothing,
    Starting,
    Live(Entity<TerminalView>),
    /// With its title.
    Asleep(String),
    /// Its process ended, or it could not be reached.
    Gone,
    /// It could not be attached.
    Refused(Entity<StartFailureCard>),
}

/// The open search bar: what is searched for and the field it is typed in.
#[derive(Clone, PartialEq)]
pub(super) struct Search {
    pub(super) state: GpuiTerminalSearchState,
    pub(super) input: Option<Entity<InputState>>,
}

pub(crate) struct TerminalPane {
    app: WeakEntity<GhostexGpuiApp>,
    shell_session_id: TerminalSessionId,
    shows: Shows,
    search: Option<Search>,
    /// It is a zmx client, which hears whether it is on screen.
    claims: bool,
    /// What the live terminal last told zmx: on screen or not.
    told: Option<bool>,
    on_screen: bool,
    /// The strip moves or a gap is held (`IslandsStage::busy`); never in a popup.
    busy: Rc<Cell<bool>>,
    /// It may take its size although the strip moves (`Body::may_resize`).
    resizes: Cell<bool>,
    /// The room the terminal has, for starting it at its size.
    room: Rc<Cell<Option<Size<Pixels>>>>,
    /// The terminal had the keyboard when it was last drawn. One that did not hears no letters.
    painted_focused: Cell<bool>,
    watched: Vec<Subscription>,
}

impl TerminalPane {
    pub(super) fn new(
        app: WeakEntity<GhostexGpuiApp>,
        shell_session_id: TerminalSessionId,
        busy: Rc<Cell<bool>>,
    ) -> Self {
        Self {
            app,
            shell_session_id,
            shows: Shows::Nothing,
            search: None,
            claims: false,
            told: None,
            on_screen: false,
            busy,
            resizes: Cell::default(),
            room: Rc::default(),
            painted_focused: Cell::default(),
            watched: Vec::new(),
        }
    }

    pub(super) fn slide_with(&mut self, busy: Rc<Cell<bool>>, cx: &mut Context<Self>) {
        self.busy = busy;
        cx.notify();
    }

    pub(super) fn may_resize(&self, may: bool) {
        self.resizes.set(may);
    }

    pub(super) fn room(&self) -> Option<Size<Pixels>> {
        self.room.get()
    }

    pub(super) fn keyboard(&self, cx: &App) -> Option<FocusHandle> {
        match &self.shows {
            Shows::Live(view) => Some(view.focus_handle(cx)),
            Shows::Refused(card) => Some(card.read(cx).focus_handle()),
            _ => None,
        }
    }

    pub(super) fn waits(&self) -> bool {
        matches!(self.shows, Shows::Nothing | Shows::Starting)
    }

    /// It has nothing to show yet: what runs in it has not been heard from.
    #[cfg(not(target_os = "macos"))]
    pub(super) fn was_blank(&self, cx: &App) -> bool {
        matches!(&self.shows, Shows::Live(view) if view.read(cx).was_blank())
    }

    pub(super) fn sleeps(&self) -> bool {
        matches!(self.shows, Shows::Asleep(_))
    }

    pub(super) fn painted_focused(&self) -> bool {
        self.painted_focused.get()
    }

    pub(super) fn set_painted_focused(&self, focused: bool) {
        self.painted_focused.set(focused);
    }

    pub(super) fn show(
        &mut self,
        shows: Shows,
        claims: bool,
        search: Option<Search>,
        cx: &mut Context<Self>,
    ) {
        if self.shows == shows && self.search == search && self.claims == claims {
            return;
        }
        if self.shows != shows {
            self.told = None;
        }
        self.shows = shows;
        self.claims = claims;
        self.search = search;
        // Both are drawn inside this view, which is drawn again only when it is told.
        self.watched.clear();
        if let Shows::Live(view) = &self.shows {
            self.watched.push(cx.observe(view, |_, _, cx| cx.notify()));
        }
        if let Some(input) = self
            .search
            .as_ref()
            .and_then(|search| search.input.as_ref())
        {
            self.watched.push(cx.observe(input, |_, _, cx| cx.notify()));
        }
        if !self.on_screen {
            self.leave(cx);
        }
        cx.notify();
    }

    pub(super) fn set_on_screen(&mut self, on_screen: bool, cx: &mut Context<Self>) {
        if self.on_screen == on_screen {
            return;
        }
        self.on_screen = on_screen;
        if on_screen {
            cx.notify();
        } else {
            self.leave(cx);
        }
    }

    /// Off screen it keeps the size it was last shown at, as a hidden tab of today's window does.
    fn leave(&mut self, cx: &mut Context<Self>) {
        let Shows::Live(view) = &self.shows else {
            return;
        };
        let tell = self.claims && self.told != Some(false);
        view.update(cx, |view, cx| {
            view.set_displayed(false);
            view.set_zmx_grid_claim_held(true);
            if tell {
                let (cols, rows) = view.model().size();
                view.resize_grid(cols, rows, cx);
                let hidden = zmx_client_hidden_sequence(rows, cols);
                let _ = view.model().write_input(hidden.as_bytes());
            }
        });
        if tell {
            self.told = Some(false);
        }
    }

    /// What it may do in the draw that follows: take the size of its room and say so, or neither.
    fn settle(&mut self, view: &Entity<TerminalView>, cx: &mut Context<Self>) {
        let held = self.busy.get() && !self.resizes.get() || !self.on_screen;
        let tell = !held && self.claims && self.told != Some(true);
        view.update(cx, |view, _| {
            view.set_displayed(self.on_screen);
            view.set_zmx_grid_claim_held(held);
            if tell {
                view.request_zmx_visible_announce();
            }
        });
        if tell {
            self.told = Some(true);
        }
    }

    /// Runs `act` on the app from an event. Not a listener of this view: the app may want the view.
    fn on_app(
        &self,
        act: impl Fn(&mut GhostexGpuiApp, &mut Window, &mut Context<GhostexGpuiApp>) + 'static,
    ) -> impl Fn(&mut Window, &mut App) + 'static {
        let app = self.app.clone();
        move |window, cx| {
            let _ = app.update(cx, |app, cx| act(app, window, cx));
        }
    }

    fn sleeping(&self, title: &str) -> AnyElement {
        let session = self.shell_session_id;
        let click_wakes = gpui_click_to_wake_sleeping_sessions_from_shared_settings(
            &shared_sidebar_settings_snapshot(),
        );
        let card = sleeping_card_layer(sleeping_card(None, title.to_string(), click_wakes));
        let body = div().absolute().inset_0().child(card);
        if !click_wakes {
            return body.into_any_element();
        }
        let wake = self.on_app(move |app, _, cx| app.wake_island_terminal(session, cx));
        body.on_mouse_down(MouseButton::Left, move |_, window, cx| wake(window, cx))
            .into_any_element()
    }

    fn gone(&self) -> AnyElement {
        let session = self.shell_session_id;
        let retry = self.on_app(move |app, _, cx| app.retry_island_terminal(session, cx));
        let card = NoticeCard::new(
            format!("island-terminal-gone-{}", session.0),
            "titlebar/terminal-2.svg",
            "Terminal disconnected",
        )
        .body("Select Retry to reconnect to this terminal.")
        .action(NoticeAction::primary("Retry", Rc::new(retry)))
        .render(&workspace_pane_notice_colors());
        workspace_pane_notice(format!("island-terminal-gone-notice-{}", session.0), card)
    }

    fn search_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let search = self.search.as_ref()?;
        let session = self.shell_session_id;
        let bar = self.app.update(cx, |app, cx| {
            app.render_terminal_search_bar(
                AgentsTerminalRuntimeSessionId(session.0),
                &search.state,
                format!("island-{}", session.0),
                cx,
            )
        });
        bar.ok()
    }
}

impl Render for TerminalPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let session = self.shell_session_id;
        let keyboard = self.keyboard(cx);
        self.set_painted_focused(keyboard.is_some_and(|keyboard| keyboard.is_focused(window)));
        let shows = self.shows.clone();
        if let Shows::Live(view) = &shows {
            self.settle(view, cx);
        }
        let room = self.room.clone();
        let measure = canvas(
            move |bounds, _, _| room.set(Some(bounds.size)),
            |_, _, _, _| {},
        );
        let (horizontal, vertical, width) =
            shared_sidebar_settings_snapshot().terminal_pane_layout(true);
        let frame = |content| terminal_content_frame(content, horizontal, vertical, width);
        let inside = div()
            .size_full()
            .relative()
            .child(measure.absolute().inset_0());
        let body = div()
            .id(("island-terminal", session.0))
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .pl(px(ROOM_LEFT))
            .pr(px(ROOM_AROUND))
            .pb(px(ROOM_AROUND))
            .bg(workspace_terminal_body_color(Some(match &shows {
                Shows::Live(_) => TerminalSessionPresentationState::Running,
                _ => TerminalSessionPresentationState::Mounting,
            })));
        let body = match shows {
            Shows::Nothing => body.child(frame(inside)),
            Shows::Starting => body
                .child(frame(inside))
                .child(div().absolute().inset_0().child(render_view_skeleton(
                    ViewSkeletonKind::Terminal,
                    ("island-terminal-skeleton", session.0),
                    glass_clear(workspace_terminal_placeholder_color()),
                ))),
            Shows::Live(view) => {
                let press = self.on_app(move |app, window, cx| {
                    app.press_island_terminal(session, window, cx);
                });
                // Before the terminal hears the press, which it may hand on to its program.
                body.capture_any_mouse_down(move |_, window, cx| press(window, cx))
                    .child(frame(inside.child(view)))
            }
            Shows::Asleep(title) => body.child(frame(inside)).child(self.sleeping(&title)),
            Shows::Gone => body
                .child(frame(inside))
                .child(div().absolute().inset_0().flex().child(self.gone())),
            Shows::Refused(card) => body
                .child(frame(inside))
                .child(div().absolute().inset_0().child(card)),
        };
        div()
            .size_full()
            .flex()
            .flex_col()
            .children(self.search_bar(cx))
            .child(body)
    }
}
