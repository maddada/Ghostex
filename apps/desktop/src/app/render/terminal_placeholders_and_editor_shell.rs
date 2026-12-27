// C1 wave-4 re-cluster: further split out of app/render.rs (~7,340
// lines, itself moved verbatim out of main.rs) into descriptively named
// modules; pure move, no logic changes. Cluster: terminal missing-session/state placeholders and the project-editor shell entry.

use gpui::AnyElement;
use gpui::FontWeight;
use gpui::InteractiveElement as _;
use gpui::IntoElement;
use gpui::MouseButton;
use gpui::MouseDownEvent;
use gpui::ParentElement as _;
use gpui::Styled as _;
use gpui::div;
use gpui::px;
use gpui_component::v_flex;

use crate::app::consts::*;
use crate::app::core::*;
use crate::app::helpers::chrome_palette::*;
use crate::app::helpers::project::colors::*;
use crate::app::helpers::window_glass::*;
use crate::app::model::agents_terminal_startup::runtime_sessions::*;
use crate::app::model::terminal_session_state::*;
use crate::app::model::workspace_tree::*;
use crate::app::window::native_modal_kit::{NoticeAction, NoticeCard, NoticeColors, bind_press};

/// The colours of a notice card in a workspace pane (a terminal or chat tab): the pane's own
/// placeholder card fill and hairline, with its title and message inks.
pub(crate) fn workspace_pane_notice_colors() -> NoticeColors {
    NoticeColors::new(
        chrome_uses_light_appearance(),
        glass_card(chrome_color(0x11151b, 0xf5f6f8).into(), 1.0).into(),
        chrome_ink().opacity(0.12),
        workspace_terminal_placeholder_title_color().into(),
        workspace_terminal_placeholder_message_color().into(),
    )
}

/// A notice card centred in a whole pane, no wider than a card reads well.
pub(crate) fn workspace_pane_notice(id: String, card: AnyElement) -> AnyElement {
    v_flex()
        .id(id)
        .flex_1()
        .size_full()
        .min_w_0()
        .min_h_0()
        .p(px(16.0))
        .items_center()
        .justify_center()
        .child(div().w_full().max_w(px(380.0)).child(card))
        .into_any_element()
}

impl GhostexGpuiApp {
    /// The tab's terminal is gone: its record went away while the tab stayed. There is nothing
    /// left to restart, so the card offers closing the tab.
    pub(crate) fn render_terminal_missing_session_placeholder(
        &self,
        pane_id: WorkspacePaneId,
        session_id: TerminalSessionId,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        /*
        CDXC:Terminal 2026-06-24-07:38:
        Missing-session visible copy must describe the terminal surface state without exposing source records or private details. Keep this source-only for the parity pass because runtime checks are user-side and validation commands are deferred.
        */
        let card = NoticeCard::new(
            format!("terminal-missing-{}", session_id.0),
            "titlebar/terminal-2.svg",
            "This terminal is gone",
        )
        .body("Ghostex can't find what this tab was showing. Close the tab and open the agent again from the sidebar.")
        .action(NoticeAction::primary(
            "Close the tab",
            bind_press(cx, move |this: &mut Self, _window, cx| {
                this.close_agents_tab_from_action(pane_id, session_id, cx);
            }),
        ))
        .render(&workspace_pane_notice_colors());
        workspace_pane_notice(
            format!(
                "ghostex-gpui-terminal-missing-session-placeholder-{}",
                session_id.0
            ),
            card,
        )
    }

    pub(crate) fn render_terminal_state_placeholder(
        &self,
        pane_id: WorkspacePaneId,
        session_id: TerminalSessionId,
        title: String,
        presentation_state: TerminalSessionPresentationState,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        if self
            .agents_workspace
            .session(session_id)
            .is_some_and(|session| session.local_viewer_disconnected)
        {
            let card = NoticeCard::new(
                format!("terminal-disconnected-{}", session_id.0),
                "titlebar/terminal-2.svg",
                "Terminal disconnected",
            )
            .body("Select Retry to reconnect to this terminal.")
            .action(NoticeAction::primary(
                "Retry",
                bind_press(cx, move |this: &mut Self, _window, cx| {
                    this.activate_agents_terminal_placeholder(pane_id, session_id, cx);
                }),
            ))
            .render(&workspace_pane_notice_colors());
            return workspace_pane_notice(
                format!("terminal-disconnected-notice-{}", session_id.0),
                card,
            );
        }
        v_flex()
            .id(format!(
                "ghostex-gpui-terminal-state-placeholder-{}-{}",
                session_id.0,
                presentation_state.element_slug()
            ))
            .flex_1()
            .min_w_0()
            .min_h_0()
            .w_full()
            .items_center()
            .justify_center()
            .child(
                v_flex()
                    .max_w(px(WORKSPACE_STATE_PLACEHOLDER_MAX_WIDTH))
                    .items_center()
                    .justify_center()
                    .rounded(px(6.0))
                    .border_1()
                    .border_color(workspace_terminal_placeholder_border_color(
                        presentation_state,
                    ))
                    .bg(workspace_terminal_placeholder_card_color(
                        presentation_state,
                    ))
                    .px(px(28.0))
                    .py(px(24.0))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(px(4.0))
                            .bg(workspace_terminal_placeholder_badge_background(
                                presentation_state,
                            ))
                            .px(px(8.0))
                            .py(px(3.0))
                            .text_size(px(11.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(workspace_terminal_placeholder_badge_text_color(
                                presentation_state,
                            ))
                            .child(presentation_state.placeholder_label()),
                    )
                    .child(
                        div()
                            .mt(px(14.0))
                            .text_size(px(18.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(workspace_terminal_placeholder_title_color())
                            .child(presentation_state.placeholder_title()),
                    )
                    .child(
                        div()
                            .mt(px(7.0))
                            .max_w(px(390.0))
                            .text_size(px(12.5))
                            .line_height(px(18.0))
                            .text_color(workspace_terminal_placeholder_message_color())
                            .child(
                                match (
                                    presentation_state,
                                    self.agents_terminal_spawn_failures.get(&session_id),
                                ) {
                                    (
                                        TerminalSessionPresentationState::StartupFailed,
                                        Some(failure),
                                    ) => failure.placeholder_message(),
                                    _ => presentation_state.placeholder_message(),
                                },
                            ),
                    )
                    .child(
                        div()
                            .mt(px(9.0))
                            .max_w(px(390.0))
                            .overflow_hidden()
                            .whitespace_nowrap()
                            .text_ellipsis()
                            .text_size(px(12.0))
                            .text_color(workspace_terminal_placeholder_session_color())
                            .child(crate::app::screenshot_mode::masked_string(title)),
                    )
                    .child(
                        div()
                            .id(format!(
                                "ghostex-gpui-terminal-state-action-{}-{}",
                                session_id.0,
                                presentation_state.element_slug()
                            ))
                            .flex()
                            .h(px(29.0))
                            .mt(px(18.0))
                            .items_center()
                            .justify_center()
                            .rounded(px(5.0))
                            .border_1()
                            .border_color(workspace_terminal_placeholder_action_border_color(
                                presentation_state,
                            ))
                            .bg(workspace_terminal_placeholder_action_color(
                                presentation_state,
                            ))
                            .px(px(12.0))
                            .text_size(px(12.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(workspace_terminal_placeholder_action_text_color(
                                presentation_state,
                            ))
                            .hover(|this| {
                                this.bg(workspace_terminal_placeholder_action_hover_color(
                                    presentation_state,
                                ))
                            })
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _event: &MouseDownEvent, window, cx| {
                                    window.prevent_default();
                                    cx.stop_propagation();
                                    this.activate_agents_terminal_placeholder(
                                        pane_id, session_id, cx,
                                    );
                                }),
                            )
                            .child(presentation_state.placeholder_action_label()),
                    ),
            )
            .into_any_element()
    }
}
