//! A session's row of the sidebar dragged onto the strip. It lands where a dragged island would, and
//! opens there as a click on its row opens it. What can't stand here says where it opens instead.
//!
//! CDXC:Islands 2026-12-26 DECISION:
//! User: "in flow mode i can't drag directly from the sidebar onto the main area to place a sessino from sidebar". A strip has one project's sessions only (flow.rs), so a session of another project gets no place between them: letting go opens it in its own strip. Over a message box the row is a link, whatever its project (user, 2026-11-12, gx_store/session_mentions.rs).
//!
//! CDXC:Islands 2026-12-27 DECISION:
//! User, of several selected sessions of which a drag moved one: "i tried select a bunch and drag them to sessinos elow and it didn't work". Several selected rows land here together in the sidebar's order: next to each other beside an island, or as its tabs in the middle of one. Those of another project stay out, and the drag says so.
//!
//! SEE-ALSO: apps/desktop/src/app/session_pane_placement.rs, the same drag onto Classic's panes.

use ghostex_gx_core::SessionKey;
use ghostex_i18n::{tr, tr_args};
use ghostex_islands_core::{Content, ContentId, LaneId};
use gpui::{
    App, Bounds, Context, CursorStyle, DispatchPhase, DragMoveEvent, Entity, Hitbox, MouseButton,
    MouseMoveEvent, MouseUpEvent, SharedString, Subscription, Window, point, px, size,
};
use serde_json::json;

use super::stage::{IslandsStage, on_stage};
use crate::GhostexGpuiApp;
use crate::app::connect_computer_lifecycle::saved_machine_name;
use crate::app::native_chat::state::NativeChatView;
use crate::app::native_sidebar::drag::SidebarDrag;

/// The row that is over the strip.
pub(super) struct Carried {
    row: String,
    /// All the selected rows in the sidebar's order when it is one of several, else none.
    selection: std::rc::Rc<[String]>,
    /// What is said of the selected rows that have no place in its strip.
    stay_out: Option<SharedString>,
    /// What it is in the strip, if it is open there.
    open: Option<ContentId>,
    /// The strip it opens in, and what is said while another one is in view.
    lane: LaneId,
    elsewhere: SharedString,
    /// It has no place in any strip, and this says what it does instead.
    instead: Option<&'static str>,
    /// The chat whose message box it is over, which takes the session's link.
    into: Option<Entity<NativeChatView>>,
    /// Kept for as long as the row is over the strip.
    escape: Option<Subscription>,
}

impl Carried {
    /// Rings the message box the row is over, and only that one. Returns whether it changed.
    fn over_box(&mut self, chat: Option<Entity<NativeChatView>>, cx: &mut App) -> bool {
        if self.into == chat {
            return false;
        }
        let left = std::mem::replace(&mut self.into, chat.clone());
        for (chat, over) in [(left, false), (chat, true)] {
            if let Some(chat) = chat {
                chat.update(cx, |chat, cx| chat.set_composer_drop_hover(over, cx));
            }
        }
        true
    }
}

/// The release of a row over the strip. `lid` is over the whole stage.
pub(super) fn listen(stage: &Entity<IslandsStage>, lid: Hitbox, window: &mut Window) {
    // The drag ended without a release here: something else stopped it.
    let ended = stage.clone();
    window.on_mouse_event(move |_: &MouseMoveEvent, phase, window, cx| {
        if phase == DispatchPhase::Capture && !cx.has_active_drag() {
            ended.update(cx, |stage, cx| stage.row_left(window, cx));
        }
    });
    let stage = stage.clone();
    window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
        if phase != DispatchPhase::Bubble || event.button != MouseButton::Left {
            return;
        }
        if !cx.has_active_drag() || !lid.is_hovered(window) {
            stage.update(cx, |stage, cx| stage.row_left(window, cx));
            return;
        }
        let carried = stage.update(cx, |stage, _| stage.carried.take());
        let Some(app) = stage.read(cx).app.upgrade() else {
            return;
        };
        let position = event.position;
        if app.update(cx, |app, cx| app.drop_row(carried, position, window, cx)) {
            window.prevent_default();
            cx.stop_propagation();
        }
    });
}

impl GhostexGpuiApp {
    /// A drag of the sidebar moved, anywhere in the window.
    pub(super) fn row_moved(
        &mut self,
        event: &DragMoveEvent<SidebarDrag>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let drag = event.drag(cx).clone();
        let Some(stage) = self.islands_strip().filter(|_| drag.kind == "session") else {
            return;
        };
        let position = event.event.position;
        if !stage.read(cx).takes_row_at(position, window) {
            if stage.update(cx, |stage, cx| stage.row_left(window, cx)) {
                *drag.hint.borrow_mut() = None;
            }
            return;
        }
        let known = stage.read(cx).carried.as_ref();
        if known.is_none_or(|carried| carried.row != drag.id) {
            let Some(mut carried) = self.carried(&drag.id, cx) else {
                return;
            };
            let stage_too = stage.downgrade();
            let here = window.window_handle().window_id();
            carried.escape = Some(cx.intercept_keystrokes(move |event, window, cx| {
                if window.window_handle().window_id() != here || event.keystroke.key != "escape" {
                    return;
                }
                let left = stage_too.update(cx, |stage, cx| {
                    stage.row_left(window, cx) && stage.use_escape(cx)
                });
                if left.unwrap_or(false) {
                    cx.stop_active_drag(window);
                    cx.stop_propagation();
                }
            }));
            carried.stay_out = self.says_who_stays_out(&drag.selection, carried.lane, cx);
            carried.selection = drag.selection.clone();
            stage.update(cx, |stage, _| stage.carried = Some(carried));
        }
        // A click just before the drag can still be opening it.
        let session = SessionKey::parse_sidebar_session_id(&drag.id);
        let open = session.and_then(|session| self.islands.contents.id_of(&session));
        let open = open.filter(|id| self.island_content(*id, cx).is_some());
        let into = self.message_box_at(&stage, open, position, cx);
        let boxed = into.is_some();
        let (changed, hint) = stage.update(cx, |stage, cx| {
            let changed = stage.carried.as_mut().is_some_and(|carried| {
                carried.open = open;
                carried.over_box(into, cx)
            });
            (changed, stage.row_over(position, window, cx))
        });
        if changed {
            let cursor = match boxed {
                true => CursorStyle::DragCopy,
                false => CursorStyle::Arrow,
            };
            cx.set_active_drag_cursor_style(cursor, window);
        }
        *drag.hint.borrow_mut() = hint;
    }

    /// The chat whose message box is at `position`, with the panes where they rest.
    fn message_box_at(
        &self,
        stage: &Entity<IslandsStage>,
        open: Option<ContentId>,
        position: gpui::Point<gpui::Pixels>,
        cx: &App,
    ) -> Option<Entity<NativeChatView>> {
        let stage = stage.read(cx);
        let at = on_stage(position, stage.origin);
        let (content, rests) = stage.scene.front_at(open, at)?;
        let chat = self.islands.chats.get(&content)?;
        let pane = Bounds::new(
            stage.origin + point(px(rests.x), px(rests.y)),
            size(px(rests.w), px(rests.h)),
        );
        let over = chat.view().read(cx).composer_drop_target_in(pane, position);
        (chat.shown() && over).then(|| chat.view().clone())
    }

    /// What the row is to the strip; `None` for one that is no session.
    fn carried(&mut self, row: &str, cx: &mut Context<Self>) -> Option<Carried> {
        let session = SessionKey::parse_sidebar_session_id(row)?;
        let open = self.islands.contents.id_of(&session);
        let popped = open.is_some_and(|id| self.is_popped_out(id));
        let open = open.filter(|id| self.island_content(*id, cx).is_some());
        let instead = if popped {
            Some("Open in its own window")
        } else if open.is_none() && self.island_kind(&session, None).is_none() {
            Some("Opens as a web page")
        } else {
            None
        };
        let (strip, _) = self.islands_row_for(&session, open, cx);
        let project = ("project", strip.name.as_str());
        let elsewhere = match session.machine.remote_id() {
            _ if strip.name.is_empty() => tr("Opens on its own").to_string(),
            // Both computers can have a project of that name.
            Some(id) => {
                let computer = saved_machine_name(id);
                let names = [project, ("computer", computer.as_str())];
                tr_args("Opens in {project} on {computer}", &names)
            }
            None => tr_args("Opens in {project}", &[project]),
        };
        Some(Carried {
            row: row.to_string(),
            selection: [].into(),
            stay_out: None,
            open,
            lane: strip.lane,
            elsewhere: elsewhere.into(),
            instead,
            into: None,
            escape: None,
        })
    }

    /// Those of `rows` that can stand in `lane`.
    fn rows_along(&mut self, rows: &[String], lane: LaneId, cx: &mut Context<Self>) -> Vec<String> {
        let mut along = rows.to_vec();
        along.retain(|row| {
            let carried = self.carried(row, cx);
            carried.is_some_and(|carried| carried.lane == lane && carried.instead.is_none())
        });
        along
    }

    /// The line under the drag for those of `rows` that can't stand in `lane`.
    fn says_who_stays_out(
        &mut self,
        rows: &[String],
        lane: LaneId,
        cx: &mut Context<Self>,
    ) -> Option<SharedString> {
        let out = rows.len() - self.rows_along(rows, lane, cx).len();
        // One in a window of its own, or that opens as a web page, can be of this project.
        let elsewhere = |row: &&String| {
            let carried = self.carried(row, cx);
            carried.is_some_and(|carried| carried.lane != lane)
        };
        let other_projects = rows.iter().filter(elsewhere).count() == out;
        let count = out.to_string();
        let count = [("count", count.as_str())];
        Some(match (out, other_projects) {
            (0, _) => return None,
            (1, true) => tr("One chat of another project stays out").into(),
            (1, false) => tr("One chat can’t open here").into(),
            (_, true) => tr_args("{count} chats of other projects stay out", &count).into(),
            (_, false) => tr_args("{count} chats can’t open here", &count).into(),
        })
    }

    /// What the strip shows of a row's session, open there already or not.
    fn row_content(&mut self, row: &str, cx: &mut Context<Self>) -> Option<Content> {
        let session = SessionKey::parse_sidebar_session_id(row)?;
        let open = self.islands.contents.id_of(&session);
        let open = open.and_then(|id| self.island_content(id, cx));
        open.or_else(|| {
            let kind = self.island_kind(&session, None)?;
            Some(self.island_opened(session, kind))
        })
    }

    /// Puts the row's session where it was let go of, if it can stand there, and opens it. Returns
    /// whether it was one.
    fn drop_row(
        &mut self,
        carried: Option<Carried>,
        position: gpui::Point<gpui::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(stage) = self.islands_strip() else {
            return false;
        };
        if !stage.read(cx).takes_row_at(position, window) {
            stage.update(cx, |stage, cx| stage.row_put_back(window, cx));
            return false;
        }
        // A quick drag begins with the last move before the release, over the row it came from.
        let mut selection: std::rc::Rc<[String]> = [].into();
        let row = match carried {
            Some(mut carried) => {
                carried.over_box(None, cx);
                selection = carried.selection;
                Some(carried.row)
            }
            None => {
                selection = self.native_sidebar.drag_selection.clone();
                let dragging = self.native_sidebar.dragging.clone();
                dragging.and_then(|(kind, row)| (kind == "session").then_some(row))
            }
        };
        // Read again: it can have been opened, or have got a window of its own, on the way here.
        let Some((row, carried)) = row.and_then(|row| {
            let carried = self.carried(&row, cx)?;
            Some((row, carried))
        }) else {
            return false;
        };
        if let Some(chat) = self.message_box_at(&stage, carried.open, position, cx) {
            stage.update(cx, |stage, cx| stage.row_put_back(window, cx));
            if let Some(link) = self.session_row_mentions(&row) {
                chat.update(cx, |chat, cx| {
                    chat.insert_composer_drop_text(&link, window, cx);
                });
                self.dropped_native_sidebar_selection(&row, cx);
            }
            return true;
        }
        let own = Some(&row).filter(|_| carried.instead.is_none());
        let content = own.and_then(|row| self.row_content(row, cx));
        // Where the row lands. In another project's strip it only opens in its own.
        let (empty, lands) = {
            let stage = stage.read(cx);
            let current = stage.scene.lanes.current().map(|lane| lane.id);
            let empty = stage.takes_whole_strip_of(&carried);
            let own = current == Some(carried.lane) || stage.scene.in_overview();
            (empty, empty || own)
        };
        let mut all: Vec<Content> = Vec::new();
        if content.is_some() && lands {
            for row in self.rows_along(&selection, carried.lane, cx) {
                all.extend(self.row_content(&row, cx));
            }
        }
        let session = SessionKey::parse_sidebar_session_id(&row);
        match content.zip(session).filter(|_| empty && !all.is_empty()) {
            // All of them are in the strip before the click below: it opens the row now or a moment
            // later, and what has no place in a strip by then is forgotten (`islands_reconcile`).
            Some((content, session)) => {
                let (strip, order) = self.islands_row_for(&session, Some(content.id), cx);
                stage.update(cx, |stage, cx| {
                    stage.carried = None;
                    stage.open_content(content, &strip, &order, &[], cx);
                    stage.scene.gather(&all, content.id, false);
                    stage.note_change();
                    stage.announce(cx);
                });
            }
            None => stage.update(cx, |stage, cx| {
                stage.row_dropped(carried, content, &all, position, window, cx);
            }),
        }
        // From here it is a click on the row: it goes there, and wakes it.
        self.dispatch_native_sidebar_ui(
            json!({"type": "selectSession", "sessionId": row, "mode": "focus"}),
            cx,
        );
        let _ = self.react_to_native_sidebar_session_click(&row, cx);
        cx.notify();
        true
    }
}

impl IslandsStage {
    /// Whether a row of the sidebar can be let go of here: on the strip, and nothing covers it.
    fn takes_row_at(&self, position: gpui::Point<gpui::Pixels>, window: &Window) -> bool {
        let lid = self.lid.as_ref();
        lid.is_some_and(|lid| lid.is_hovered(window))
            && self.scene.in_reach(on_stage(position, self.origin))
    }

    /// Shows where the row over the strip would land. Returns what to say of one that does not.
    fn row_over(
        &mut self,
        position: gpui::Point<gpui::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<SharedString> {
        self.catch_up();
        let at = on_stage(position, self.origin);
        let carried = self.carried.as_ref()?;
        let boxed = carried.into.is_some();
        if let Some(instead) = carried.instead.filter(|_| !boxed) {
            return Some(tr(instead).into());
        }
        // With nothing open the whole strip is its place (`takes_whole_strip`).
        let stay_out = carried.stay_out.clone().filter(|_| !boxed);
        if self.scene.lanes.list().is_empty() {
            cx.notify();
            return stay_out;
        }
        let current = self.scene.lanes.current().map(|lane| lane.id);
        let own = current == Some(carried.lane);
        let (open, lane) = (carried.open, carried.lane);
        let elsewhere = carried.elsewhere.clone();
        self.note_tab_spots();
        let lands = (own || self.scene.in_overview()) && self.scene.carry(open, lane, at, boxed);
        self.wake(window, cx);
        match !lands && !boxed && (!own || self.scene.in_overview()) {
            true => Some(elsewhere),
            false => stay_out.filter(|_| lands),
        }
    }

    /// Whether a row let go of now has the empty strip to itself.
    pub(super) fn takes_whole_strip(&self) -> bool {
        let carried = self.carried.as_ref();
        carried.is_some_and(|carried| self.takes_whole_strip_of(carried))
    }

    fn takes_whole_strip_of(&self, carried: &Carried) -> bool {
        carried.instead.is_none() && self.scene.lanes.list().is_empty()
    }

    /// The row is not over the strip any more. Returns whether it was.
    fn row_left(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(mut carried) = self.carried.take() else {
            return false;
        };
        carried.over_box(None, cx);
        self.row_put_back(window, cx);
        true
    }

    fn row_put_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.scene.carrying() {
            self.catch_up();
            self.scene.drag_cancel();
        }
        self.wake(window, cx);
    }

    fn row_dropped(
        &mut self,
        carried: Carried,
        content: Option<Content>,
        all: &[Content],
        position: gpui::Point<gpui::Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.carried = Some(carried);
        self.row_over(position, window, cx);
        self.carried = None;
        let at = on_stage(position, self.origin);
        let tabs = self.scene.lands_as_tab();
        if let Some(content) = content.filter(|content| self.scene.carry_end(*content, at)) {
            if !all.is_empty() {
                self.scene.gather(all, content.id, tabs);
            }
            self.note_change();
        }
        self.row_put_back(window, cx);
        self.announce(cx);
    }
}
