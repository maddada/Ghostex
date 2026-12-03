//! Dropping files from Finder onto a chat's row in the sidebar: the row lights up while files are
//! over it, and the drop opens that chat with the files in its chat box.
//!
//! CDXC:Sidebar 2026-12-03 DECISION:
//! User (28 Nov chat features page, Q5433; "Build now" on 3 Dec): "Dragging files from Finder onto a
//! chat's row opens that chat with the files attached." The row's look while files are over it is
//! the sidebar's own drop wash, the one a section heading takes when a chat is dragged onto it
//! (`sections.rs` `section_drop_highlight`), with "Attach N" at the row's end (options page Q5885,
//! recommended A). The files go through the chat box's own attach path (native_chat/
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

use std::cell::RefCell;
use std::collections::HashMap;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    Div, ExternalPaths, InteractiveElement as _, ParentElement as _, Stateful, Styled as _, div,
    px, rgb,
};
use serde_json::json;

use super::model::NativeSidebarSession;
use crate::GhostexGpuiApp;
use crate::app::helpers::chrome_palette::chrome_color;

thread_local! {
    /// The row files are over now, and how many.
    static OVER: RefCell<Option<(String, usize)>> = const { RefCell::new(None) };
    /// Files dropped on a row whose chat box is not ready yet, by the row's id.
    static HELD: RefCell<HashMap<String, Vec<String>>> = RefCell::new(HashMap::new());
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
        let over = cx.has_active_drag()
            && OVER
                .with(|over| {
                    over.borrow()
                        .as_ref()
                        .filter(|(row, _)| *row == id)
                        .map(|(_, count)| *count)
                })
                .is_some();
        let count = OVER.with(|over| over.borrow().as_ref().map(|(_, count)| *count));
        let move_id = id.clone();
        let drop_id = id.clone();
        row.drag_over::<ExternalPaths>(|style, _, _, _| style.bg(rgb(0x60a5fa).opacity(0.18)))
            .on_drag_move::<ExternalPaths>(cx.listener(
                move |_app, event: &gpui::DragMoveEvent<ExternalPaths>, _window, cx| {
                    let inside = event.bounds.contains(&event.event.position);
                    let count = event.drag(cx).paths().len();
                    let changed = OVER.with(|over| {
                        let mut over = over.borrow_mut();
                        let next = match (inside, over.as_ref()) {
                            (true, _) => Some((move_id.clone(), count)),
                            (false, Some((row, _))) if *row == move_id => None,
                            (false, current) => current.cloned(),
                        };
                        let changed = *over != next;
                        *over = next;
                        changed
                    });
                    if changed {
                        cx.notify();
                    }
                },
            ))
            .on_drop(cx.listener(move |app, paths: &ExternalPaths, window, cx| {
                cx.stop_propagation();
                OVER.with(|over| over.borrow_mut().take());
                let paths = paths
                    .paths()
                    .iter()
                    .map(|path| path.to_string_lossy().into_owned())
                    .collect::<Vec<_>>();
                app.drop_files_on_sidebar_session(&drop_id, paths, window, cx);
            }))
            .when(over, |row| {
                let label = match count {
                    Some(count) if count > 1 => format!("Attach {count}"),
                    _ => "Attach".to_string(),
                };
                row.child(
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

    /// Opens the chat the files were dropped on, as a click on its row does, and puts the files
    /// in its chat box now or once the chat box is ready.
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
        self.close_sidebar_extension_view(window, cx);
        self.dispatch_native_sidebar_ui(
            json!({"type": "selectSession", "sessionId": sidebar_session_id, "mode": "focus"}),
            cx,
        );
        let _ = self.react_to_native_sidebar_session_click(sidebar_session_id, cx);
        self.reveal_floating_sessions(cx);
        HELD.with(|held| {
            held.borrow_mut()
                .entry(sidebar_session_id.to_string())
                .or_default()
                .extend(paths)
        });
        let ready = self
            .native_chat_views
            .iter()
            .filter(|(_, view)| view.read(cx).composer_ready)
            .map(|(session_id, _)| *session_id)
            .find(|session_id| {
                self.workspace_terminal_session_key(*session_id)
                    .is_some_and(|key| key.to_sidebar_session_id() == sidebar_session_id)
            });
        if let Some(session_id) = ready {
            self.deliver_held_sidebar_file_drop(session_id, cx);
        }
        cx.notify();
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
            .native_chat_views
            .get(&session_id)
            .filter(|view| view.read(cx).composer_ready)
            .cloned()
        else {
            return;
        };
        let Some(paths) = HELD.with(|held| held.borrow_mut().remove(&key)) else {
            return;
        };
        view.update(cx, |view, cx| view.attach_dropped_paths(paths, cx));
    }
}
