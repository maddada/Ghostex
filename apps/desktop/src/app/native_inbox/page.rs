//! The page's own state: what is folded, what is unfolded, and when its rows last moved.

use std::collections::HashSet;
use std::rc::Rc;

use ghostex_gx_core::{
    InboxList, InboxProject, MachineId, SessionKey, project_sidebar_icon_data_url,
    project_sidebar_icon_tile,
};
use gpui::{AnyElement, Context, FocusHandle, KeyDownEvent, ScrollHandle, WeakEntity, Window};
use serde_json::Value;
use web_time::{Duration, Instant};

use super::folds::{FoldMotions, InboxFolds};
use super::motion::{Rows, SplitMotion};
use super::page_rows::PageRows;
use super::parts::at;
use super::run::RunView;
use crate::GhostexGpuiApp;
use crate::app::element::{FollowsFocus, on_screen};
use crate::app::gx_store::InboxItemRef;
use crate::app::native_sidebar::images::sidebar_image;
use crate::app::native_sidebar::project_tile::{ProjectMark, project_icon_element};
use crate::app::window::native_modal_kit::ModalPalette;

/// How long answers stay still after the rows moved, so a click meant for one row never lands on
/// the row that took its place.
const SETTLE: Duration = Duration::from_millis(400);
/// How often the ages are drawn again.
const AGES: Duration = Duration::from_secs(30);

pub(crate) struct InboxPage {
    pub(super) app: WeakEntity<GhostexGpuiApp>,
    pub(crate) focus: FocusHandle,
    pub(super) scroll: ScrollHandle,
    pub(super) follows_focus: FollowsFocus,
    pub(super) folds: InboxFolds,
    pub(super) fold_motions: FoldMotions,
    /// The projects whose finished work is unfolded.
    pub(super) finished: HashSet<String>,
    /// The rows whose whole command or details show, by [`row_key`].
    pub(super) whole: HashSet<String>,
    /// The row the pointer is on, by [`row_key`], and the one the keyboard is in.
    pub(super) pointed: Option<String>,
    pub(super) focused_row: Option<String>,
    /// Each drawn row's focus, which its buttons are inside of.
    pub(super) row_focus: std::cell::RefCell<std::collections::HashMap<String, FocusHandle>>,
    /// The rows of the list as last drawn, seen or not, each with its offer, and when they last
    /// moved.
    drawn: Vec<(String, String)>,
    /// The list and the unfolded projects `drawn` was noted for.
    drawn_for: Option<(Rc<PageRows>, HashSet<String>)>,
    pub(super) rows: std::cell::RefCell<Option<Rc<PageRows>>>,
    moved: Instant,
    /// Queue it or Dismiss was pressed on a row, so the next move of the rows is the reader's own.
    own_move: bool,
    /// Where the Projects button and each project's ⋯ were last painted.
    pub(super) projects_button: crate::app::native_sidebar::menus::MenuOwner,
    pub(super) page_bounds: crate::app::native_sidebar::menus::MenuOwner,
    pub(super) run_view: RunView,
    pub(super) split: SplitMotion,
    /// The run's cards and their background (run/deck.rs). Kept between runs, so the next one opens
    /// on its background at once.
    pub(super) deck: crate::app::native_chat::card_deck::CatchUpLook,
    /// In Flow, which draws the page's ground itself (islands/inbox.rs).
    pub(crate) in_flow: Option<InFlow>,
    /// The same of a Live page that has the whole window (run/full_page.rs).
    pub(super) in_window: Option<InFlow>,
}

/// The top row in Flow, where it is at the window's top as a chat's bar is.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct InFlow {
    pub(crate) height: f32,
    /// How far it starts past the window's lights.
    pub(crate) past_lights: f32,
    /// How far the window's own buttons reach in from its end.
    pub(crate) caption: f32,
}

/// A row's name in the page's own state.
pub(super) fn row_key(project: &InboxProject, row: &Value) -> String {
    format!(
        "{}:{}:{}",
        project.key(),
        row["sessionId"].as_str().unwrap_or_default(),
        row["id"].as_str().unwrap_or_default()
    )
}

/// A project of the list by its place there, for what runs after the page was drawn: a line that is
/// built only where it is seen, a menu that is made when it opens.
#[derive(Clone)]
pub(super) struct ListedProject {
    list: Rc<InboxList>,
    at: usize,
}

impl ListedProject {
    pub(super) fn all(list: &Rc<InboxList>) -> impl Iterator<Item = Self> {
        let list = list.clone();
        (0..list.projects.len()).map(move |at| Self {
            list: list.clone(),
            at,
        })
    }

    pub(super) fn list(&self) -> &Rc<InboxList> {
        &self.list
    }

    pub(super) fn get(&self) -> &InboxProject {
        &self.list.projects[self.at]
    }
}

/// A row of the list by its place there, as [`ListedProject`].
#[derive(Clone)]
pub(super) struct ListedRow {
    pub(super) project: ListedProject,
    part: usize,
    at: usize,
}

impl ListedRow {
    pub(super) fn all(project: &ListedProject) -> impl Iterator<Item = Self> {
        let parts = Self::parts(project.get()).map(<[Value]>::len);
        parts.into_iter().enumerate().flat_map(move |(part, rows)| {
            (0..rows).map(move |at| Self {
                project: project.clone(),
                part,
                at,
            })
        })
    }

    pub(super) fn get(&self) -> &Value {
        &Self::parts(self.project.get())[self.part][self.at]
    }

    fn parts(project: &InboxProject) -> [&[Value]; 5] {
        [
            &project.pings,
            &project.review,
            &project.finished,
            &project.suggestions,
            &project.snoozed,
        ]
    }
}

pub(super) fn session_of(project: &InboxProject, row: &Value) -> SessionKey {
    SessionKey {
        machine: project.machine.clone(),
        project_id: project.project_id.clone(),
        session_id: row["sessionId"].as_str().unwrap_or_default().to_string(),
    }
}

impl InboxPage {
    pub(crate) fn new(
        app: WeakEntity<GhostexGpuiApp>,
        folds: InboxFolds,
        cx: &mut Context<Self>,
    ) -> Self {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(AGES).await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    return;
                }
            }
        })
        .detach();
        crate::app::gx_store::watch_inbox_page(app.clone(), cx);
        Self {
            app,
            focus: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            follows_focus: Default::default(),
            folds,
            fold_motions: Default::default(),
            finished: HashSet::new(),
            whole: HashSet::new(),
            pointed: None,
            focused_row: None,
            row_focus: Default::default(),
            drawn: Vec::new(),
            drawn_for: None,
            rows: Default::default(),
            moved: Instant::now(),
            own_move: false,
            projects_button: Default::default(),
            page_bounds: Default::default(),
            run_view: Default::default(),
            split: Default::default(),
            deck: Default::default(),
            in_flow: None,
            in_window: None,
        }
    }

    /// Whether the row `key` is at rest, so it shows one word in place of its buttons: neither the
    /// pointer nor the keyboard is on it, and none of its menus is open
    /// (CDXC:Inbox 2026-12-27 in gx-chat-core extras/row_asks.rs).
    pub(super) fn at_rest(&self, key: &str, cx: &gpui::App) -> bool {
        let on = |name: &Option<String>| name.as_deref() == Some(key);
        !on(&self.pointed)
            && !on(&self.focused_row)
            && !self
                .open_menu(cx)
                .is_some_and(|menu| menu.starts_with("inbox-") && menu.ends_with(key))
    }

    /// The name of the button or row whose menu is open.
    pub(super) fn open_menu(&self, cx: &gpui::App) -> Option<String> {
        let app = self.app.upgrade()?;
        app.read(cx).native_sidebar.menu.as_ref()?.trigger.clone()
    }

    /// Makes `line` the row `key`: it knows when the pointer or the keyboard is on it.
    pub(super) fn rests(
        &self,
        line: gpui::Stateful<gpui::Div>,
        key: &str,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        use gpui::{InteractiveElement as _, StatefulInteractiveElement as _};
        let focus = (self.row_focus.borrow_mut().entry(key.to_string()))
            .or_insert_with(|| cx.focus_handle())
            .clone();
        let key = key.to_string();
        line.track_focus(&focus)
            .on_hover(cx.listener(move |this, on: &bool, _, cx| {
                if *on {
                    this.pointed = Some(key.clone());
                } else if this.pointed.as_ref() == Some(&key) {
                    this.pointed = None;
                } else {
                    return;
                }
                cx.notify();
            }))
    }

    /// Notes the row the keyboard is in, before the rows are drawn.
    pub(super) fn note_focused_row(&mut self, window: &gpui::Window, cx: &gpui::App) {
        self.focused_row = (window.last_input_was_keyboard())
            .then(|| {
                (self.row_focus.get_mut().iter()).find(|(_, row)| row.contains_focused(window, cx))
            })
            .flatten()
            .map(|(key, _)| key.clone());
    }

    /// A line of the list called `name`, `height` high, which `build` makes where it is seen.
    /// `always` builds it out of sight too.
    pub(super) fn line(
        &self,
        (name, title, height): (gpui::SharedString, (f32, f32), f32),
        always: bool,
        rows: &Rows,
        cx: &mut Context<Self>,
        build: impl FnOnce(&mut Self, &mut Context<Self>) -> AnyElement + 'static,
    ) -> AnyElement {
        let page = cx.entity();
        let line = on_screen(at(height), move |_, cx| page.update(cx, build))
            .always(always)
            .follows_focus(&self.scroll, &self.follows_focus);
        rows.row(name, title, line)
    }

    pub(super) fn list(&self, cx: &gpui::App) -> Rc<InboxList> {
        self.app
            .upgrade()
            .map(|app| app.read(cx).gx_store.inbox.list())
            .unwrap_or_default()
    }

    /// A project's icon as the sidebar draws it, else its first letter.
    pub(super) fn project_tile(
        &self,
        project: &InboxProject,
        p: &ModalPalette,
        cx: &gpui::App,
    ) -> AnyElement {
        self.tile_of(&project.machine, &project.project_id, &project.name, p, cx)
    }

    pub(super) fn tile_of(
        &self,
        machine: &MachineId,
        project_id: &str,
        name: &str,
        p: &ModalPalette,
        cx: &gpui::App,
    ) -> AnyElement {
        let mark = self.app.upgrade().and_then(|app| {
            let presentation = app.read(cx).gx_store.core.presentation();
            let machine = presentation.machine(machine)?;
            match project_sidebar_icon_tile(machine, project_id) {
                Some(tile) => Some(ProjectMark::Tile(tile)),
                None => project_sidebar_icon_data_url(machine, project_id)
                    .and_then(|url| sidebar_image(&url))
                    .map(ProjectMark::Picture),
            }
        });
        project_icon_element(mark.as_ref(), name, p.light, at(1.0).as_f32())
    }

    /// Notes the rows this draw shows; whether they moved since the last one.
    pub(super) fn note_rows(&mut self, page: &Rc<PageRows>) {
        let noted = (self.drawn_for.as_ref())
            .is_some_and(|(rows, open)| Rc::ptr_eq(rows, page) && *open == self.finished);
        if noted {
            return;
        }
        self.drawn_for = Some((page.clone(), self.finished.clone()));
        let rows: Vec<(String, String)> = (page.urgent.prints())
            .chain(page.projects.iter().flat_map(|project| {
                let finished = self.finished.contains(&project.key);
                let finished = finished.then(|| project.finished.prints());
                project.open.prints().chain(finished.into_iter().flatten())
            }))
            .chain(page.suggestions.prints())
            .collect();
        if rows != self.drawn {
            // A row that left the list is let go.
            let listed: HashSet<&String> = rows.iter().map(|(key, _)| key).collect();
            let focused = self.focused_row.as_ref();
            (self.row_focus.get_mut())
                .retain(|key, _| listed.contains(key) || focused == Some(key));
            self.drawn = rows;
            if !std::mem::take(&mut self.own_move) {
                self.moved = Instant::now();
            }
        }
    }

    pub(super) fn answer(
        &mut self,
        session: SessionKey,
        row: &Value,
        command: Value,
        words: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.moved.elapsed() < SETTLE {
            return;
        }
        let item = InboxItemRef {
            session,
            item: row["id"].as_str().unwrap_or_default().to_string(),
        };
        let offer = row["offer"].as_str().unwrap_or_default().to_string();
        self.with_app(cx, move |app, cx| {
            app.gx_store_answer_inbox_item(item, &offer, command, words, cx);
        });
    }

    /// Queue it or Dismiss on a suggestion's row: the next one takes its place under the pointer
    /// and answers at once, so many can be pressed in a row.
    pub(super) fn answer_on(
        &mut self,
        session: SessionKey,
        row: &Value,
        command: Value,
        words: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.moved.elapsed() < SETTLE {
            return;
        }
        self.own_move = true;
        self.answer(session, row, command, words, cx);
    }

    pub(super) fn with_app(
        &self,
        cx: &mut Context<Self>,
        run: impl FnOnce(&mut GhostexGpuiApp, &mut Context<GhostexGpuiApp>) + 'static,
    ) {
        let app = self.app.clone();
        // The app may be drawing this page's window right now.
        cx.defer(move |cx| {
            let _ = app.update(cx, run);
        });
    }

    pub(super) fn open_chat(
        &self,
        session: SessionKey,
        ask: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.with_app(cx, move |app, cx| app.open_inbox_chat(&session, ask, cx));
    }

    pub(super) fn open_page(&self, session: SessionKey, url: String, cx: &mut Context<Self>) {
        self.with_app(cx, move |app, cx| app.open_inbox_page(&session, &url, cx));
    }

    pub(super) fn on_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(run) = self.run(cx) {
            if self.on_run_key(&run, event, window, cx) {
                cx.stop_propagation();
            }
            return;
        }
        if event.keystroke.key != "escape" || event.keystroke.modifiers.modified() {
            return;
        }
        cx.stop_propagation();
        self.with_app(cx, |app, cx| app.leave_inbox_page(cx));
    }
}
