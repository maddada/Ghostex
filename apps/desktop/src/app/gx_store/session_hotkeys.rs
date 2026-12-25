//! Shared store helpers for the Q5426 (Reopen Closed Session) and Q5432 (Pin / Snooze / Park /
//! Copy Link on focused session) hotkeys. Compiled by both the desktop app and the browser build.

use ghostex_gx_core::{
    FocusedSessionMenuAction, MenuHost, SessionKey, SidebarMenus, session_history_id,
};
use gpui::{Point, Window, px};
use serde_json::{Value, json};

use super::host::now_ms;
use crate::GhostexGpuiApp;

impl GhostexGpuiApp {
    /// Pushes a confirmed-closed restorable session onto the in-memory reopen stack.
    pub(crate) fn gx_store_record_closed_session(&mut self, session: SessionKey) {
        self.gx_store.recently_closed.push(session);
    }

    /// Removes `history_id` from the reopen stack when it is restored through another path (such
    /// as Quick Access > Reopen a Session).
    pub(crate) fn gx_store_forget_closed_session_history_id(&mut self, history_id: &str) {
        self.gx_store.recently_closed.remove_history_id(history_id);
    }

    /// Pops the most recently closed session's `historyId`, or `None` when the stack is empty.
    pub(crate) fn gx_store_pop_recently_closed_history_id(&mut self) -> Option<String> {
        let session = self.gx_store.recently_closed.pop()?;
        Some(session_history_id(&session))
    }

    /// The session menus' old Generate Title row: the sidebar's own `renameSession` message (gx-core
    /// sidebar_menu/commands.rs `generate_session_title`). The row's text, the saved first prompt,
    /// never reaches this client, so it goes empty and gxserver names the session from its recent
    /// prompts (gx_store/terminal_lifecycle/session_edits.rs).
    pub(crate) fn gx_store_generate_session_title(
        &mut self,
        session: &SessionKey,
        cx: &mut gpui::Context<Self>,
    ) {
        self.dispatch_native_sidebar_command(
            json!({
                "type": "renameSession",
                "sessionId": session.to_sidebar_session_id(),
                "title": "",
                "shouldGenerateTitle": true,
            }),
            cx,
        );
    }

    /// Runs one of the focused-session menu actions (Pin / Unpin, Snooze / Unsnooze, Park /
    /// Unpark, Copy Link) using the exact `MenuItem` gx-core builds for that session's menu.
    ///
    /// Direct commands (Pin/Unpin, Park/Unpark without tag menu, Unsnooze, Copy Link) execute
    /// immediately through `dispatch_native_sidebar_ui`. Submenus (Snooze presets, or Park with
    /// tag prompt enabled) open the existing native sidebar menu with keyboard focus.
    pub(crate) fn gx_store_run_focused_session_menu_action(
        &mut self,
        sidebar_session_id: &str,
        action: FocusedSessionMenuAction,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        if !self.gx_store_sidebar_list_ready() {
            return false;
        }
        let Some(payload) =
            self.gx_store_resolve_focused_session_menu_item(sidebar_session_id, action)
        else {
            return false;
        };
        if let Some(command) = payload.get("command").filter(|value| !value.is_null()) {
            self.dispatch_native_sidebar_ui(command.clone(), cx);
            return true;
        }
        let Some(children) = payload
            .get("children")
            .filter(|value| value.as_array().is_some_and(|items| !items.is_empty()))
        else {
            return false;
        };
        // Asked from a popup, the menu is in the window behind it.
        window.activate_window();
        let scale = self.native_sidebar_menu_scale();
        let card_bounds = (!self.sidebar_layout_collapsed())
            .then(|| {
                self.native_sidebar
                    .session_card_bounds
                    .get(sidebar_session_id)
                    .copied()
            })
            .flatten();
        let fallback_x = if self.sidebar_layout_collapsed() {
            24.0
        } else {
            self.sidebar_width + 24.0
        };
        let fallback = Point::new(px(fallback_x), px(56.0));
        if card_bounds.is_some() {
            Self::show_native_sidebar_menu_hung(
                children,
                card_bounds,
                None,
                None,
                fallback,
                scale,
                window,
                cx,
            );
        } else {
            Self::show_native_sidebar_menu(children, fallback, scale, window, cx);
        }
        true
    }

    fn gx_store_resolve_focused_session_menu_item(
        &self,
        sidebar_session_id: &str,
        action: FocusedSessionMenuAction,
    ) -> Option<Value> {
        let now_ms = now_ms();
        let host = MenuHost::default();
        self.gx_store
            .unified_sidebar
            .row_focused_action(
                &self.gx_store.core,
                &host,
                sidebar_session_id,
                action,
                now_ms,
            )
            .or_else(|| {
                let list = &self.gx_store.sidebar_list;
                SidebarMenus::new(
                    &self.gx_store.core,
                    list.view(),
                    &list.last_inputs,
                    &host,
                    now_ms,
                )
                .row_focused_action(sidebar_session_id, action)
            })
            .map(|item| item.to_json())
            .or_else(|| {
                // Fallback for Copy Link when the focused session's project is filtered out of
                // the active Space's sidebar view (e.g. another Space or machine tab): build the
                // exact same `https://ghostex.dev/open/session#<Global Ref>` URL from the store.
                if action != FocusedSessionMenuAction::CopyLink {
                    return None;
                }
                let key = SessionKey::parse_sidebar_session_id(sidebar_session_id)?;
                let server_id = &self
                    .gx_store
                    .core
                    .presentation()
                    .loaded(&key.machine)?
                    .server_id;
                if server_id.is_empty() {
                    return None;
                }
                let url = ghostex_gx_protocol::session_page_url(&format!(
                    "{server_id}:{}:{}",
                    key.project_id, key.session_id
                ));
                Some(json!({
                    "command": {
                        "type": "command",
                        "message": {
                            "type": "copyText",
                            "text": url,
                        },
                    },
                }))
            })
    }

    fn native_sidebar_menu_scale(&self) -> f32 {
        crate::shared_settings::shared_sidebar_settings_snapshot()
            .object()
            .get("interfaceScalePercent")
            .and_then(Value::as_f64)
            .map(|percent| (percent as f32 / 100.0).clamp(0.75, 1.5))
            .unwrap_or(1.0)
    }
}
