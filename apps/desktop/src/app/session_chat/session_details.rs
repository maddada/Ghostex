//! The Session details panel at the app's level: each chat's choice behind the header's context
//! ring (a chat's Tasks pill opens that chat's too), the chat it opens the panel of (the focused
//! session's, while it shows its chat), and the jobs the panel's rows hand to the app (Agents Hub
//! on a skill, Settings > Connectors, the Git menu's Commit and Create PR). The panel itself is the
//! chat's (native_chat/session_details/).
//!
//! CDXC:SessionDetails 2026-10-25 DECISION:
//! User (Q3): the button lives "only in the app header": one button for the window, which in a split opens the panel of the chat last clicked (the focused session's). Whether the panel is open is each chat's own and remembered across restarts (`SessionDetailsChoices`, which supersedes Q6's app-wide switch).

use crate::app::core::*;
use crate::app::model::agents_terminal_startup::runtime_sessions::*;
use crate::app::model::app_modal_kind::*;
use crate::app::native_chat::session_details::{DISMISS_SETTLE, SessionDetailsChoices};
use crate::app::window::menu_press::MenuClosed;
use serde_json::Value;
use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

/// Each chat's choice and where the header's button was painted.
pub(crate) struct SessionDetailsSwitch {
    choices: SessionDetailsChoices,
    /// The same for the Work panel's list, which shares the spot beside the chat.
    work: SessionDetailsChoices,
    /// The button's bounds in the window's content, which the floating card opens under.
    pub(crate) button_bounds: Rc<Cell<gpui::Bounds<gpui::Pixels>>>,
    /// The bounds of the header's ⋯, which has Work in it and which the Work panel's floating card opens under
    /// (render/workarea_header/header_pins.rs).
    pub(crate) work_button_bounds: Rc<Cell<gpui::Bounds<gpui::Pixels>>>,
    dismissed_at: Option<MenuClosed>,
    /// The chat session that last had focus, which the button keeps following while focus is
    /// somewhere that is not a chat (the sidebar, Files, a terminal, another window).
    last_chat: Cell<Option<TerminalSessionId>>,
}

fn switch_path() -> PathBuf {
    crate::app::helpers::ghostex_state_root().join("gpui-session-details-panel.json")
}

impl Default for SessionDetailsSwitch {
    fn default() -> Self {
        let saved = std::fs::read_to_string(switch_path())
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .unwrap_or_default();
        Self {
            choices: SessionDetailsChoices::from_json(&saved),
            work: SessionDetailsChoices::from_json(&saved["work"]),
            button_bounds: Rc::default(),
            work_button_bounds: Rc::default(),
            dismissed_at: None,
            last_chat: Cell::new(None),
        }
    }
}

impl SessionDetailsSwitch {
    fn save(&self) {
        let mut saved = self.choices.to_json();
        saved["work"] = self.work.to_json();
        let _ = std::fs::write(switch_path(), saved.to_string());
    }
}

impl GhostexGpuiApp {
    /// The session whose chat the button opens the panel of: the focused session's while it shows
    /// its chat, else the chat session that last had focus.
    ///
    /// CDXC:SessionDetails 2026-10-25 DECISION:
    /// User: "when i click away from the chat session it hides the Show session details button. this shouldn't happen please, should keep it for the last focused chat session". Focus moving to the sidebar, Files, a terminal or another window keeps the button on the last focused chat; only another chat taking focus moves it, and it hides only while no chat has had focus (or that chat is gone).
    /// In Ghostex Flow each pane has a bar of its own, so there it is the focused pane's chat or none.
    pub(crate) fn session_details_target_session(&self) -> Option<TerminalSessionId> {
        if self.islands_on() {
            let focused = self.islands_focused_shell_session();
            return focused.filter(|id| self.island_chat_view_for_shell_session(*id).is_some());
        }
        // The card of a chat that did not start has no details, and is no place for another chat's.
        #[cfg(not(ghostex_web))]
        if self
            .focused_agents_or_companion_shell_session_id()
            .is_some_and(|tab| self.start_failure_in_tab(tab).is_some())
        {
            return None;
        }
        let shows_chat = |session_id: &TerminalSessionId| {
            self.agents_chat_mode_sessions.contains(session_id)
                && self.native_chat_views.contains_key(session_id)
        };
        let focused = self
            .focused_agents_or_companion_shell_session_id()
            .filter(shows_chat);
        if focused.is_some() {
            self.session_details.last_chat.set(focused);
        }
        focused.or_else(|| self.session_details.last_chat.get().filter(shows_chat))
    }

    /// The chat the button opens the panel of.
    pub(crate) fn session_details_target_chat(
        &self,
    ) -> Option<gpui::Entity<crate::app::native_chat::state::NativeChatView>> {
        self.native_chat_view_for_shell_session(self.session_details_target_session()?)
    }

    /// The saved name of a chat's choice: its gxserver session, which outlives the app's tab ids.
    fn session_details_chat_key(&self, session_id: TerminalSessionId) -> Option<String> {
        self.workspace_terminal_session_key(session_id)
            .map(|key| key.to_sidebar_session_id())
    }

    /// The button's chat has its panel open.
    pub(crate) fn session_details_target_open(&self) -> bool {
        self.session_details_target_session()
            .is_some_and(|session_id| self.session_details_open(session_id))
    }

    /// `session_id`'s chat has its panel open.
    pub(crate) fn session_details_open(&self, session_id: TerminalSessionId) -> bool {
        self.session_details_chat_key(session_id)
            .is_some_and(|key| self.session_details.choices.is_open(&key))
    }

    /// The header button.
    pub(crate) fn toggle_session_details(&mut self, cx: &mut gpui::Context<Self>) {
        let Some(key) = self
            .session_details_target_session()
            .and_then(|session_id| self.session_details_chat_key(session_id))
        else {
            return;
        };
        let open = !self.session_details.choices.is_open(&key);
        if open
            && self
                .session_details
                .dismissed_at
                .is_some_and(MenuClosed::by_this_press)
        {
            return;
        }
        self.session_details.choices.set(&key, open);
        self.session_details.save();
        // One panel at a time in the spot beside the chat: the Work panel makes way
        // (native_chat/work_topic.rs).
        if open {
            if let Some(chat) = self.session_details_target_chat() {
                chat.update(cx, |chat, cx| chat.close_work_panel(cx));
            }
        }
        cx.notify();
    }

    /// The header's Work row: the focused chat's Work panel opens or closes, and Session
    /// details makes way while it opens (one panel at a time beside the chat).
    pub(crate) fn toggle_work_panel(
        &mut self,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(session_id) = self.session_details_target_session() else {
            return;
        };
        let anchor = self.session_details.work_button_bounds.get();
        self.toggle_work_panel_for(session_id, anchor, window, cx);
    }

    /// `session_id`'s chat's Work panel opens (under `anchor` when it can't dock) or closes; its
    /// Session details makes way while it opens. The main header's button and a popup's.
    pub(crate) fn toggle_work_panel_for(
        &mut self,
        session_id: TerminalSessionId,
        anchor: gpui::Bounds<gpui::Pixels>,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(chat) = self.native_chat_view_for_shell_session(session_id) else {
            return;
        };
        let (opening, details_shown) = {
            let chat = chat.read(cx);
            (
                !chat.work_panel_shown_or_closing(),
                chat.session_details_wanted(),
            )
        };
        let key = self.session_details_chat_key(session_id);
        // Only a panel on screen for this chat makes way: a saved choice for a chat the header
        // doesn't show it for (a popup's) stays as it is.
        let details_put_away = opening
            && details_shown
            && key
                .as_ref()
                .is_some_and(|key| self.session_details.choices.is_open(key));
        if let Some(key) = key.filter(|_| details_put_away) {
            self.session_details.choices.set(&key, false);
            self.session_details.save();
            self.sync_session_details_chats(cx);
        }
        chat.update(cx, |chat, cx| {
            chat.toggle_work_panel_from_header(anchor, details_put_away, window, cx)
        });
        cx.notify();
    }

    /// A chat's Tasks pill: that chat's panel opens, and the chat becomes the focused one first
    /// when it was not (the panel shown is the focused session's chat's).
    fn show_session_details_for_chat(
        &mut self,
        session_id: TerminalSessionId,
        cx: &mut gpui::Context<Self>,
    ) {
        if self.record_shell_focus_for_session_chat(session_id) == Some(true) {
            self.persist_shell_layout_state();
        }
        let Some(key) = self.session_details_chat_key(session_id) else {
            return;
        };
        if !self.session_details.choices.is_open(&key) {
            self.session_details.choices.set(&key, true);
            self.session_details.save();
        }
        // One panel at a time beside the chat: the Work panel makes way.
        if let Some(chat) = self.native_chat_view_for_shell_session(session_id) {
            chat.update(cx, |chat, cx| chat.close_work_panel(cx));
        }
        cx.notify();
    }

    /// The floating card of `session_id`'s chat was dismissed: once the press that did it has
    /// landed, its panel goes off if that chat is still the one on screen.
    pub(crate) fn session_details_dismissed(
        &mut self,
        session_id: TerminalSessionId,
        cx: &mut gpui::Context<Self>,
    ) {
        let Some(key) = self.session_details_chat_key(session_id) else {
            return;
        };
        self.session_details.dismissed_at = Some(MenuClosed::now());
        self.session_details.choices.dismissed(&key, Instant::now());
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(DISMISS_SETTLE).await;
            let _ = this.update(cx, |this, cx| {
                let shown = this
                    .session_details_target_session()
                    .filter(|session_id| {
                        this.native_chat_visible_sessions.contains(session_id)
                            || this.island_chat_on_screen(*session_id)
                    })
                    .and_then(|session_id| this.session_details_chat_key(session_id));
                if this
                    .session_details
                    .choices
                    .settle(shown.as_deref(), Instant::now())
                {
                    this.session_details.save();
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The user may have opened or closed `session_id`'s Work panel: it is left so for the next
    /// time that chat is made.
    pub(crate) fn note_work_panel_choice(
        &mut self,
        session_id: TerminalSessionId,
        chat: &gpui::Entity<crate::app::native_chat::state::NativeChatView>,
        cx: &gpui::App,
    ) {
        let chat = chat.read(cx);
        let open = chat.work_panel_open();
        if !chat.work_panel_restored() {
            return;
        }
        if let Some(key) = self.session_details_chat_key(session_id)
            && self.session_details.work.is_open(&key) != open
        {
            self.session_details.work.set(&key, open);
            self.session_details.save();
        }
    }

    /// Tells every chat whether its panel is open, and which one the button serves. A chat in a
    /// popup has no panel but while the button serves it.
    pub(crate) fn sync_session_details_chats(&self, cx: &mut gpui::Context<Self>) {
        let anchor = self.session_details.button_bounds.clone();
        // The header's Work row serves the chat its Session details button does.
        let work_target = self
            .session_details_target_chat()
            .map(|chat| chat.entity_id());
        let work_anchor = self.session_details.work_button_bounds.clone();
        let classic = self.native_chat_views.iter().map(|(id, chat)| (*id, chat));
        for (session_id, chat) in classic.chain(self.island_chat_views_by_shell()) {
            let served = work_target == Some(chat.entity_id());
            let key = self.session_details_chat_key(session_id);
            let open = key
                .as_ref()
                .is_some_and(|key| self.session_details.choices.is_open(key));
            let wanted = open && (served || !self.session_popup_shows(session_id));
            chat.update(cx, |chat, cx| {
                if let Some(key) = &key
                    && !chat.work_panel_restored()
                {
                    // One panel at a time beside the chat.
                    chat.restore_work_panel(!open && self.session_details.work.is_open(key));
                }
                chat.set_session_details_wanted(wanted, served, Some(anchor.clone()), cx);
                chat.set_work_header_anchor(served.then(|| work_anchor.clone()));
            });
        }
    }

    fn open_agents_hub_on_skill(
        &mut self,
        name: &str,
        path: Option<&str>,
        _window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) {
        self.open_gpui_agents_hub_modal(
            &serde_json::json!({
                "initialTab": "skills",
                "initialSkill": name,
                "initialSkillPath": path,
            }),
            cx,
        );
    }

    fn open_settings_page_from_chat(
        &mut self,
        page: &str,
        search: Option<&str>,
        machine: Option<&str>,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let modal = GpuiAppModalKind::Settings;
        let sidebar_state_message = self.gpui_app_modal_sidebar_state_message_for_open(modal, cx);
        let mut open_message = serde_json::json!({
            "initialTab": page,
            "modal": modal.modal_id(),
            "type": "open",
        });
        if let Some(search) = search {
            open_message["initialSearchQuery"] = search.into();
        }
        if let Some(machine) = machine {
            open_message["initialMachineId"] = machine.into();
        }
        open_message["latestSidebarStateMessage"] = sidebar_state_message.clone();
        self.open_gpui_app_modal_window(
            modal,
            open_message,
            sidebar_state_message,
            Some(window),
            cx,
        );
    }

    /// Commit and Create PR are the Git menu's own (gx_store/git/actions.rs), on the window's project.
    fn run_session_details_git_action(
        &mut self,
        action: &str,
        _window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) {
        let selector = match action {
            "commit" => "commit",
            "createPullRequest" => "pr",
            _ => return,
        };
        self.dispatch_gpui_titlebar_git_action_selector(selector, cx);
    }

    /// The panel's jobs for the app, from the chat's host actions. True when `action` was one.
    pub(crate) fn handle_session_details_host_action(
        &mut self,
        session_id: TerminalSessionId,
        action: &str,
        message: &Value,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) -> bool {
        match action {
            "sessionDetailsDismissed" => self.session_details_dismissed(session_id, cx),
            "showSessionDetails" => self.show_session_details_for_chat(session_id, cx),
            // The chat's Work panel took the spot beside it (native_chat/work_topic.rs).
            "closeSessionDetails" => {
                if let Some(key) = self.session_details_chat_key(session_id) {
                    if self.session_details.choices.is_open(&key) {
                        self.session_details.choices.set(&key, false);
                        self.session_details.save();
                        cx.notify();
                    }
                }
            }
            "openAgentsHubSkill" => {
                let name = message
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let path = message
                    .get("path")
                    .and_then(Value::as_str)
                    .filter(|path| !path.is_empty())
                    .map(str::to_string);
                self.open_agents_hub_on_skill(&name, path.as_deref(), window, cx);
            }
            "openSettingsPage" => {
                let page = message
                    .get("page")
                    .and_then(Value::as_str)
                    .unwrap_or("connectors")
                    .to_string();
                let search = message
                    .get("search")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                // Opens for this computer, except from a button that fixes something where the chat
                // runs (`there`; CDXC:AgentProviders 2026-12-28 in native_chat/actions.rs).
                let machine = (message.get("there").and_then(Value::as_bool) == Some(true))
                    .then(|| self.workspace_terminal_session_key(session_id))
                    .flatten()
                    .and_then(|session| match session.machine {
                        ghostex_gx_core::MachineId::Local => None,
                        ghostex_gx_core::MachineId::Remote(machine) => Some(machine.to_string()),
                    });
                self.open_settings_page_from_chat(
                    &page,
                    search.as_deref(),
                    machine.as_deref(),
                    window,
                    cx,
                );
            }
            "gitAction" => {
                let git = message
                    .get("action")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                self.run_session_details_git_action(&git, window, cx);
            }
            _ => return false,
        }
        true
    }
}
