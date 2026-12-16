// The Skills flyout of the terminal bar's ⋯ menu: the Ghostex skills the session's agent has
// installed, each typing its invocation into the agent's input (never Enter), then Configure /
// Install more (Settings > Integrations > Agent skills). The rule, and the user's decision, live in
// gx-chat-core's `composer/ghostex_skills.rs`, which the chat's More actions menu reads too; the rows
// come from gxserver's `readSessionChatSkills`, the read the chat's `$` picker makes.

use std::time::Duration;

use gpui::AnyElement;
use gpui::InteractiveElement as _;
use gpui::IntoElement;
use gpui::MouseButton;
use gpui::MouseDownEvent;
use gpui::ParentElement as _;
use gpui::Styled as _;
use gpui::div;
use gpui::prelude::FluentBuilder as _;
use gpui::px;
use gpui_component::h_flex;
use gpui_component::v_flex;
use serde_json::{Value, json};

use super::palette::*;
use super::{TERMINAL_AGENT_BAR_MENU_ICON_SIZE, TerminalAgentBarSurface, terminal_agent_bar_icon};
use crate::app::helpers::gpui_gxserver_rpc_result;
use crate::app::model::*;
use crate::*;

pub(super) const SKILLS_FLYOUT_WIDTH: f32 = 300.0;
const SETTINGS_ICON: &str = "titlebar/settings.svg";

impl GhostexGpuiApp {
    /// Opens or shuts the flyout; opening asks gxserver for the session's skills.
    pub(super) fn toggle_terminal_agent_bar_skills(
        &mut self,
        session_id: TerminalSessionId,
        cx: &mut gpui::Context<Self>,
    ) {
        self.agents_terminal_action_bar_account_submenu_open = false;
        self.agents_terminal_action_bar_account_page = None;
        if self.agents_terminal_action_bar_skills.take().is_some() {
            cx.notify();
            return;
        }
        // Like Switch Account, the list is read for sessions on this computer.
        let Some(key) = self
            .local_workspace_session_mappings
            .iter()
            .find_map(|(key, mapped)| (*mapped == session_id).then(|| key.clone()))
        else {
            self.agents_terminal_action_bar_skills = Some(vec![
                json!({"label": "Skills are listed for sessions on this computer."}),
            ]);
            cx.notify();
            return;
        };
        self.agents_terminal_action_bar_skills = Some(vec![json!({"label": "Loading skills…"})]);
        cx.notify();
        let params = json!({"projectId": key.project_id, "sessionId": key.session_id});
        // The menu's session by its ids: the open menu outlives a project switch, whose tabs
        // reuse this tab's number, and another session's rows would type its skills there.
        let session = GpuiWorkspaceTerminalSessionKey::Local(key);
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    gpui_gxserver_rpc_result(
                        "/api/readSessionChatSkills",
                        &params,
                        Duration::from_secs(20),
                    )
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if this.agents_terminal_action_bar_menu_session != Some(session_id)
                    || this.agents_terminal_action_bar_skills.is_none()
                    || this.shell_session_if_still(session_id, &session).is_none()
                {
                    return;
                }
                this.agents_terminal_action_bar_skills = Some(terminal_skill_rows(result));
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn render_terminal_agent_bar_skills_flyout(
        &self,
        surface: TerminalAgentBarSurface,
        session_id: TerminalSessionId,
        rows: &[Value],
        place: &super::flyout_host::FlyoutPlace,
        suffix: &str,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let hover = place.hover();
        let hosted_parent = place.hosted_parent();
        let mut flyout = place.frame(
            format!("ghostex-gpui-terminal-agent-bar-skills-{suffix}"),
            SKILLS_FLYOUT_WIDTH,
        );
        for (index, row) in rows.iter().enumerate() {
            // A status line can carry the read's error (a path); masked like the other flyouts.
            let label = crate::app::screenshot_mode::masked_string(
                row["label"].as_str().unwrap_or_default(),
            );
            let Some(invocation) = row["invocation"].as_str().map(str::to_owned) else {
                // A status line: loading, nothing installed, or the read failed.
                flyout = flyout.child(
                    div()
                        .px(px(9.0))
                        .py(px(6.0))
                        .text_size(px(13.0))
                        .text_color(terminal_agent_bar_disabled_icon_color())
                        .child(label),
                );
                continue;
            };
            let description = row["description"]
                .as_str()
                .map(crate::app::screenshot_mode::masked_string);
            flyout = flyout.child(
                v_flex()
                    .id(format!(
                        "ghostex-gpui-terminal-agent-bar-skill-{index}-{suffix}"
                    ))
                    .w_full()
                    .px(px(9.0))
                    .py(px(6.0))
                    .rounded(px(7.0))
                    .cursor_default()
                    .hover(move |this| this.bg(hover))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _event: &MouseDownEvent, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            let invocation = invocation.clone();
                            super::flyout_host::run_in_terminal_bar_window(
                                this,
                                hosted_parent,
                                window,
                                cx,
                                move |this, window, cx| {
                                    this.type_terminal_agent_bar_skill(
                                        surface,
                                        session_id,
                                        &invocation,
                                        window,
                                        cx,
                                    );
                                },
                            );
                        }),
                    )
                    .child(
                        div()
                            .text_size(px(13.0))
                            .text_color(terminal_agent_bar_menu_text_color())
                            .whitespace_nowrap()
                            .overflow_hidden()
                            .text_ellipsis()
                            .child(label),
                    )
                    .when_some(description, |this, description| {
                        this.child(
                            div()
                                .mt(px(2.0))
                                .text_size(px(12.0))
                                .text_color(terminal_agent_bar_session_id_color())
                                .whitespace_nowrap()
                                .overflow_hidden()
                                .text_ellipsis()
                                .child(description),
                        )
                    }),
            );
        }
        flyout
            .child(place.separator())
            .child(
                h_flex()
                    .id(format!(
                        "ghostex-gpui-terminal-agent-bar-skills-configure-{suffix}"
                    ))
                    .w_full()
                    .items_center()
                    .gap(px(9.0))
                    .px(px(9.0))
                    .py(px(6.0))
                    .rounded(px(7.0))
                    .cursor_default()
                    .text_size(px(13.0))
                    .text_color(terminal_agent_bar_menu_text_color())
                    .hover(move |this| this.bg(hover))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _event: &MouseDownEvent, window, cx| {
                            window.prevent_default();
                            cx.stop_propagation();
                            super::flyout_host::run_in_terminal_bar_window(
                                this,
                                hosted_parent,
                                window,
                                cx,
                                |this, window, cx| {
                                    this.close_terminal_agent_action_bar_menu(cx);
                                    this.open_gpui_settings_agent_skills(Some(window), cx);
                                },
                            );
                        }),
                    )
                    .child(terminal_agent_bar_icon(
                        SETTINGS_ICON,
                        TERMINAL_AGENT_BAR_MENU_ICON_SIZE,
                        terminal_agent_bar_icon_color(),
                    ))
                    .child("Configure / Install more"),
            )
            .into_any_element()
    }

    /// Types the skill into the agent's input the way dictation does (`dictation.rs`), with a
    /// trailing space and no Enter, and gives the terminal the keyboard.
    fn type_terminal_agent_bar_skill(
        &mut self,
        surface: TerminalAgentBarSurface,
        session_id: TerminalSessionId,
        invocation: &str,
        window: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) {
        self.close_terminal_agent_action_bar_menu(cx);
        let TerminalAgentBarSurface::AgentsPane(pane_id) = surface;
        self.focus_agents_terminal_mount_slot(
            AgentsTerminalBodyMountSlotId {
                pane_id,
                session_id,
            },
            window,
            cx,
        );
        let Some(view) = self
            .agents_gpui_engine_terminals
            .get(&session_id)
            .map(|record| record.view.clone())
        else {
            return;
        };
        let typed = format!("{invocation} ");
        view.update(cx, |view, cx| view.paste_text(&typed, cx));
        cx.notify();
    }

    /// Settings > Integrations, scrolled to Agent skills, where Ghostex's skills are installed.
    pub(crate) fn open_gpui_settings_agent_skills(
        &mut self,
        window: Option<&mut gpui::Window>,
        cx: &mut gpui::Context<Self>,
    ) {
        let modal = GpuiAppModalKind::Settings;
        let sidebar_state_message = self.gpui_app_modal_sidebar_state_message_for_open(modal, cx);
        let mut open_message = json!({
            "initialSection": "agentSkills",
            "initialTab": "integrations",
            "modal": modal.modal_id(),
            "type": "open",
        });
        open_message["latestSidebarStateMessage"] = sidebar_state_message.clone();
        self.open_gpui_app_modal_window(modal, open_message, sidebar_state_message, window, cx);
    }
}

/// The flyout's rows from the skill read: gx-chat-core's Ghostex skill rows, or one status line.
fn terminal_skill_rows(result: Result<Value, String>) -> Vec<Value> {
    let Ok(result) = result else {
        return vec![json!({"label": "Skills could not be loaded."})];
    };
    let skills: Vec<ghostex_gx_chat_core::composer::trigger::Skill> = result
        .get("skills")
        .and_then(|skills| serde_json::from_value(skills.clone()).ok())
        .unwrap_or_default();
    let rows = ghostex_gx_chat_core::composer::ghostex_skills::ghostex_skill_rows(&skills);
    if rows.is_empty() {
        return vec![json!({"label": "No Ghostex skills installed"})];
    }
    rows.into_iter()
        .filter_map(|skill| {
            Some(json!({
                "label": skill.name,
                "description": skill.description,
                "invocation": skill.invocation?,
            }))
        })
        .collect()
}
