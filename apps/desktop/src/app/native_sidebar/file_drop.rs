//! Dropping files from Finder onto a chat's row in the sidebar: the row takes the chat box's drop
//! ring while files are over it, holding still on it for 2 seconds opens that chat, and the drop
//! opens it with the files in its chat box.
//!
//! CDXC:Sidebar 2026-12-03 DECISION:
//! User (28 Nov chat features page, Q5433; "Build now" on 3 Dec): "Dragging files from Finder onto a
//! chat's row opens that chat with the files attached." The row's look while files are over it is
//! the chat box's drop ring (options page Q5885, user's pick: "ring", not the drop wash): the focus
//! ring colour with its soft 3-point glow (native_chat/composer.rs `composer_drop_hover`), drawn
//! over the row so nothing moves, with "Attach N" at the row's end. User, with that pick: "also pls
//! when i pause on the session while dragging files onto it u need to focus it after i pause on it
//! for 2 seconds or when i let go and we attach there". Files held on one row for `OPEN_AFTER` open
//! and focus that chat as a click on the row does, the drag still going (the user can carry on to
//! the chat box, or let go on the row); letting go on the row opens and focuses it too and attaches
//! the files there. The files go through the chat box's own attach path (native_chat/
//! composer_attach.rs), so they land exactly as if dropped on the chat box: copied onto the chat's
//! computer when it is another one, with a tile each.
//!
//! CDXC:Sidebar 2026-12-03 WHY:
//! - Only an agent's row takes files: a browser row, a plain terminal and a row of a computer that
//!   is not connected have no chat box to put them in, so they don't light up.
//! - The chat the row opens may not have its chat box yet (a sleeping chat wakes, a chat of another
//!   project mounts on the next frames), so the files wait here, keyed by the row's id, until the
//!   chat box reports ready (`deliver_held_sidebar_file_drop`, called beside the held text in
//!   session_chat/host_actions.rs).
//! - Each row the files enter starts a new wait (`HOVER_GEN`), so a wait that began on a row the
//!   files have since left, or left and came back to, never opens anything.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::time::Duration;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    Div, ExternalPaths, Hsla, InteractiveElement as _, ParentElement as _, Stateful, Styled as _,
    div, px,
};
use serde_json::json;

use super::model::NativeSidebarSession;
use crate::GhostexGpuiApp;
use crate::app::helpers::chrome_palette::chrome_color;

/// How long files held still on one row take to open its chat.
const OPEN_AFTER: Duration = Duration::from_secs(2);

thread_local! {
    /// The row files are over now, and how many.
    static OVER: RefCell<Option<(String, usize)>> = const { RefCell::new(None) };
    /// Files dropped on a row whose chat box is not ready yet, by the row's id.
    static HELD: RefCell<HashMap<String, Vec<String>>> = RefCell::new(HashMap::new());
    /// Bumped whenever the row under the files changes; a wait opens its row only while it is
    /// still the latest.
    static HOVER_GEN: Cell<u64> = const { Cell::new(0) };
}

impl GhostexGpuiApp {
    /// The row's drop handlers and its look while files are over it.
    pub(crate) fn sidebar_file_drop_target(
        &self,
        row: Stateful<Div>,
        session: &NativeSidebarSession,
        stale: bool,
        scale: f32,
        cx: &mut gpui::Context<Self>,
    ) -> Stateful<Div> {
        if stale || session.is_browser() || session.agent_icon.is_none() {
            return row;
        }
        let id = session.session_id.clone();
        if !cx.has_active_drag() {
            // A drag that ended elsewhere (on the chat box, outside the window) leaves its row here;
            // forget it so the next drag's first move onto that row counts as entering it.
            OVER.with(|over| over.borrow_mut().take());
        }
        let count = cx
            .has_active_drag()
            .then(|| {
                OVER.with(|over| {
                    over.borrow()
                        .as_ref()
                        .filter(|(row, _)| *row == id)
                        .map(|(_, count)| *count)
                })
            })
            .flatten();
        let move_id = id.clone();
        let drop_id = id.clone();
        row.on_drag_move::<ExternalPaths>(cx.listener(
            move |_app, event: &gpui::DragMoveEvent<ExternalPaths>, window, cx| {
                let inside = event.bounds.contains(&event.event.position);
                let count = event.drag(cx).paths().len();
                let (changed, entered) = OVER.with(|over| {
                    let mut over = over.borrow_mut();
                    let was_here = over.as_ref().is_some_and(|(row, _)| *row == move_id);
                    let next = match (inside, over.as_ref()) {
                        (true, _) => Some((move_id.clone(), count)),
                        (false, Some((row, _))) if *row == move_id => None,
                        (false, current) => current.cloned(),
                    };
                    let changed = *over != next;
                    *over = next;
                    (changed, inside && !was_here)
                });
                if changed {
                    HOVER_GEN.with(|generation| generation.set(generation.get() + 1));
                    cx.notify();
                }
                if entered {
                    let generation = HOVER_GEN.with(Cell::get);
                    let id = move_id.clone();
                    cx.spawn_in(window, async move |this, cx| {
                        cx.background_executor().timer(OPEN_AFTER).await;
                        let _ = this.update_in(cx, |app, window, cx| {
                            let still_here = HOVER_GEN.with(Cell::get) == generation
                                && cx.has_active_drag()
                                && OVER.with(|over| {
                                    over.borrow().as_ref().is_some_and(|(row, _)| *row == id)
                                });
                            if still_here {
                                app.open_sidebar_session_for_file_drop(&id, window, cx);
                            }
                        });
                    })
                    .detach();
                }
            },
        ))
        .on_drop(cx.listener(move |app, paths: &ExternalPaths, window, cx| {
            cx.stop_propagation();
            OVER.with(|over| over.borrow_mut().take());
            HOVER_GEN.with(|generation| generation.set(generation.get() + 1));
            let paths = paths
                .paths()
                .iter()
                .map(|path| path.to_string_lossy().into_owned())
                .collect::<Vec<_>>();
            app.drop_files_on_sidebar_session(&drop_id, paths, window, cx);
        }))
        .when_some(count, |row, count| {
            let ring: Hsla = chrome_color(0x737373, 0x9f9fa9).into();
            let label = match count {
                count if count > 1 => format!("Attach {count}"),
                _ => "Attach".to_string(),
            };
            row.child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(px(super::appearance::SIDEBAR_ROW_RADIUS * scale))
                    .border_1()
                    .border_color(ring)
                    .shadow(vec![
                        gpui::BoxShadow::new(px(0.0), px(0.0), ring.opacity(0.2))
                            .spread_radius(px(3.0 * scale)),
                    ]),
            )
            .child(
                div()
                    .absolute()
                    .right(px(8.0 * scale))
                    .top_0()
                    .bottom_0()
                    .flex()
                    .items_center()
                    .text_size(px(12.0 * scale))
                    .text_color(chrome_color(0x9ca2ab, 0x626262))
                    .child(label),
            )
        })
    }

    /// Opens and focuses the chat of the row `sidebar_session_id`, as a click on the row does.
    fn open_sidebar_session_for_file_drop(
        &mut self,
        sidebar_session_id: &str,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) {
        self.close_sidebar_extension_view(window, cx);
        self.dispatch_native_sidebar_ui(
            json!({"type": "selectSession", "sessionId": sidebar_session_id, "mode": "focus"}),
            cx,
        );
        let _ = self.react_to_native_sidebar_session_click(sidebar_session_id, cx);
        self.reveal_floating_sessions(cx);
        cx.notify();
    }

    /// Opens the chat the files were dropped on and puts the files in its chat box now or once
    /// the chat box is ready.
    fn drop_files_on_sidebar_session(
        &mut self,
        sidebar_session_id: &str,
        paths: Vec<String>,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) {
        if paths.is_empty() {
            return;
        }
        self.open_sidebar_session_for_file_drop(sidebar_session_id, window, cx);
        HELD.with(|held| {
            held.borrow_mut()
                .entry(sidebar_session_id.to_string())
                .or_default()
                .extend(paths)
        });
        // In Ghostex Flow the chat is in its strip, whatever tab Classic has of it.
        let tabs = self
            .native_chat_views
            .values()
            .filter(|_| !self.islands_on());
        let ready = tabs
            .chain(self.island_chat_views())
            .map(|view| view.read(cx))
            .filter(|view| view.composer_ready)
            .map(|view| view.config.shell_session_id)
            .find(|session_id| {
                self.workspace_terminal_session_key(*session_id)
                    .is_some_and(|key| key.to_sidebar_session_id() == sidebar_session_id)
            });
        if let Some(session_id) = ready {
            self.deliver_held_sidebar_file_drop(session_id, cx);
        }
    }

    /// Files dropped on this chat's row while its chat box was not ready, put in it now.
    pub(crate) fn deliver_held_sidebar_file_drop(
        &mut self,
        session_id: crate::TerminalSessionId,
        cx: &mut gpui::Context<Self>,
    ) {
        if HELD.with(|held| held.borrow().is_empty()) {
            return;
        }
        let Some(key) = self
            .workspace_terminal_session_key(session_id)
            .map(|key| key.to_sidebar_session_id())
        else {
            return;
        };
        let Some(view) = self
            .native_chat_view_for_shell_session(session_id)
            .filter(|view| view.read(cx).composer_ready)
        else {
            return;
        };
        let Some(paths) = HELD.with(|held| held.borrow_mut().remove(&key)) else {
            return;
        };
        view.update(cx, |view, cx| view.attach_dropped_paths(paths, cx));
    }
}
