//! The card itself: open, folded to a line, or only its last row.

use super::super::appearance::SidebarAppearance;
use super::super::github_star::card_fill;
use super::ring::percent_ring;
use super::state::{Board, with_state};
use super::steps::{Opens, STEPS, Step};
use crate::{GhostexGpuiApp, app::helpers::*};
use ghostex_gx_core::MachineId;
use ghostex_gx_core::extension_panel::panel_project_coordinator;
use ghostex_i18n::tr;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ParentElement, Stateful,
    StatefulInteractiveElement, Styled, Window, div, img, px,
};
use gpui_component::tooltip::{ManagedTooltipExt as _, ManagedTooltipPlacement};
use gpui_component::{h_flex, v_flex};
use serde_json::json;

const PHONE_ICON: &str = "modals/settings/device-mobile.svg";
const PHONE_LABEL: &str = "Connect phone";
const FEEDBACK_ICON: &str = "titlebar/message-circle.svg";
const FEEDBACK_LABEL: &str = "Feedback or Bug";
/// Under this window height (times the zoom) the card starts as a line, so chats keep their room.
const LOW_WINDOW: f32 = 640.0;
const REMOVE_ADVICE: &str = "Before it goes, this is how to get the most out of Ghostex:\n\
    • Give all your work to one coordinator. It runs many tasks at once.\n\
    • Check your Inbox for what needs you.\n\
    • Want to see a plan, a design or a result? Ask for a Live page.\n\
    • The coordinator starts other chats for its tasks. You can leave those to it.\n\
    • Use a strong model for the coordinator, such as Sol or Opus.";

impl GhostexGpuiApp {
    /// The card, and with it `notice`, the phone or star card that is due above it.
    pub(crate) fn render_native_sidebar_getting_started(
        &self,
        notice: Option<AnyElement>,
        appearance: &SidebarAppearance,
        window: &Window,
        cx: &mut gpui::Context<Self>,
    ) -> Vec<AnyElement> {
        self.keep_getting_started_fresh(cx);
        let (board, unanswered, opened_over) =
            with_state(|state| (state.board.clone(), state.unanswered, state.opened_over));
        let phone = self.native_sidebar_offers_phone(cx);
        let Some(board) = board.filter(|board| !board.ended()) else {
            // Nothing until gxserver first answered, so the row never turns into a card.
            let known = unanswered || with_state(|state| state.board.is_some());
            let row = known
                .then(|| self.getting_started_last_row_alone(phone, appearance, cx))
                .flatten();
            return notice.into_iter().chain(row).collect();
        };
        let low = window.viewport_size().height < px(LOW_WINDOW * appearance.scale);
        let folded = board.folded || ((notice.is_some() || low) && !opened_over);
        let card = if folded {
            self.getting_started_line(&board, phone, appearance, cx)
        } else {
            self.getting_started_list(&board, phone, appearance, cx)
        };
        // Opened over a notice, the card has the place until it is folded again.
        notice
            .filter(|_| folded)
            .into_iter()
            .chain(Some(card))
            .collect()
    }

    fn getting_started_frame(&self, appearance: &SidebarAppearance) -> Stateful<gpui::Div> {
        let scale = appearance.scale;
        let insets = self.native_sidebar_side_insets(scale);
        v_flex()
            .id("native-sidebar-getting-started")
            .flex_shrink_0()
            .ml(px(insets.left))
            .mr(px(insets.right))
            .my(px(5.0 * scale))
            .p(px(5.0 * scale))
            .rounded(px(9.0 * scale))
            .border_1()
            .border_color(appearance.foreground.opacity(0.12))
            .bg(card_fill(appearance))
            .occlude()
            .text_size(px(12.5 * scale))
            .text_color(appearance.foreground)
    }

    fn getting_started_line(
        &self,
        board: &Board,
        phone: bool,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let scale = appearance.scale;
        let (name, _) = board.part();
        let percent = board.percent();
        let hover = appearance.hover;
        self.getting_started_frame(appearance)
            .child(
                h_flex()
                    .gap(px(2.0 * scale))
                    .child(
                        h_flex()
                            .id("native-sidebar-getting-started-open")
                            .role(gpui::Role::Button)
                            .aria_label(format!("{name}, {percent}% done. Show the steps"))
                            .flex_1()
                            .min_w_0()
                            .h(px(26.0 * scale))
                            .px(px(5.0 * scale))
                            .gap(px(7.0 * scale))
                            .rounded(px(6.0 * scale))
                            .cursor_pointer()
                            .hover(move |row| row.bg(hover))
                            .on_click(cx.listener(|app, _, _, cx| {
                                cx.stop_propagation();
                                app.open_getting_started_card(cx);
                            }))
                            .child(percent_ring(percent, 16.0 * scale, 2.4 * scale, appearance))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(tr(name)),
                            )
                            .child(percent_label(percent, appearance)),
                    )
                    .when(phone, |row| {
                        row.child(
                            icon_button(
                                "native-sidebar-getting-started-phone",
                                PHONE_ICON,
                                PHONE_LABEL,
                                appearance,
                            )
                            .on_click(cx.listener(|app, _, _, cx| {
                                cx.stop_propagation();
                                app.open_connect_phone(cx);
                            })),
                        )
                    })
                    .child(
                        icon_button(
                            "native-sidebar-getting-started-feedback",
                            FEEDBACK_ICON,
                            FEEDBACK_LABEL,
                            appearance,
                        )
                        .on_click(cx.listener(|app, _, _, cx| {
                            cx.stop_propagation();
                            app.open_native_sidebar_feedback(cx);
                        })),
                    ),
            )
            .into_any_element()
    }

    fn getting_started_list(
        &self,
        board: &Board,
        phone: bool,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let scale = appearance.scale;
        let (name, part) = board.part();
        let percent = board.percent();
        let next = part.clone().find(|index| !board.earned[*index]);
        let header = h_flex()
            .h(px(26.0 * scale))
            .pl(px(5.0 * scale))
            .gap(px(2.0 * scale))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr(name)),
            )
            .child(percent_label(percent, appearance))
            .child(
                icon_button(
                    "native-sidebar-getting-started-fold",
                    "titlebar/chevron-down.svg",
                    "Fold up",
                    appearance,
                )
                .on_click(cx.listener(|app, _, _, cx| {
                    cx.stop_propagation();
                    let fold = |state: &mut super::state::CardState| {
                        state.opened_over = false;
                        if let Some(board) = state.board.as_mut() {
                            board.folded = true;
                        }
                    };
                    app.act_on_getting_started("folded", None, fold, cx);
                })),
            )
            .child(
                icon_button(
                    "native-sidebar-getting-started-remove",
                    "titlebar/x.svg",
                    "Remove",
                    appearance,
                )
                .on_click(cx.listener(|app, _, _, cx| {
                    cx.stop_propagation();
                    app.ask_to_remove_getting_started(cx);
                })),
            );
        let bar = div()
            .mx(px(5.0 * scale))
            .mt(px(2.0 * scale))
            .mb(px(5.0 * scale))
            .h(px(4.0 * scale))
            .rounded_full()
            .overflow_hidden()
            .bg(appearance.foreground.opacity(0.14))
            .child(
                div()
                    .h_full()
                    .rounded_full()
                    .w(gpui::relative(f32::from(percent) / 100.0))
                    .bg(appearance.foreground.opacity(0.85)),
            );
        self.getting_started_frame(appearance)
            .child(header)
            .child(bar)
            .children(part.map(|index| {
                self.getting_started_step(
                    &STEPS[index],
                    board.earned[index],
                    board.counts[index],
                    next == Some(index),
                    appearance,
                    cx,
                )
            }))
            .child(
                div()
                    .my(px(5.0 * scale))
                    .mx(px(-5.0 * scale))
                    .h(px(1.0))
                    .bg(appearance.foreground.opacity(0.12)),
            )
            .child(self.getting_started_last_row(phone, true, appearance, cx))
            .into_any_element()
    }

    fn getting_started_step(
        &self,
        step: &'static Step,
        earned: bool,
        count: Option<(u64, u64)>,
        next: bool,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let scale = appearance.scale;
        let hover = appearance.hover;
        let hint = format!("{}: {}", tr(step.badge), tr(step.hint));
        let count = count.filter(|(progress, _)| !earned && *progress > 0);
        h_flex()
            .id(step.id)
            .role(gpui::Role::Button)
            .aria_label(if earned {
                format!("{}, done", tr(step.label))
            } else {
                tr(step.label).to_string()
            })
            .h(px(28.0 * scale))
            .px(px(5.0 * scale))
            .gap(px(7.0 * scale))
            .rounded(px(6.0 * scale))
            .cursor_pointer()
            .when(next, |row| row.bg(appearance.foreground.opacity(0.06)))
            .hover(move |row| row.bg(hover))
            .when(earned, |row| row.text_color(appearance.muted))
            .on_click(cx.listener(move |app, _, window, cx| {
                cx.stop_propagation();
                app.act_on_getting_started("step_pressed", Some(step.id), |_| {}, cx);
                app.open_getting_started_step(step.opens, window, cx);
            }))
            .managed_discrete_tooltip_with_placement(
                ManagedTooltipPlacement::Right,
                appearance.tooltip_delay,
                move |window, cx| {
                    super::super::tooltips::sidebar_style_tooltip(hint.clone(), window, cx)
                },
            )
            .child(
                img(step.picture(earned))
                    .flex_shrink_0()
                    .size(px(21.0 * scale)),
            )
            .child(div().flex_1().min_w_0().truncate().child(tr(step.label)))
            .children(count.map(|(progress, needed)| {
                div()
                    .flex_shrink_0()
                    .text_size(px(11.5 * scale))
                    .text_color(appearance.muted)
                    .child(format!("{progress} of {needed}"))
            }))
            .when(earned, |row| {
                row.child(titlebar_svg_icon(
                    "titlebar/check.svg",
                    13.0 * scale,
                    appearance.muted,
                ))
            })
            .into_any_element()
    }

    /// Connect phone and Feedback or Bug, side by side.
    fn getting_started_last_row(
        &self,
        phone: bool,
        feedback: bool,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> gpui::Div {
        let scale = appearance.scale;
        h_flex()
            .flex_1()
            .min_w_0()
            .gap(px(1.0 * scale))
            .when(phone, |row| {
                row.child(
                    last_row_button(
                        "native-sidebar-connect-phone",
                        PHONE_ICON,
                        PHONE_LABEL,
                        appearance,
                    )
                    .on_click(cx.listener(|app, _, _, cx| {
                        cx.stop_propagation();
                        app.open_connect_phone(cx);
                    })),
                )
            })
            .when(feedback, |row| {
                row.child(
                    last_row_button(
                        "native-sidebar-feedback",
                        FEEDBACK_ICON,
                        FEEDBACK_LABEL,
                        appearance,
                    )
                    .on_click(cx.listener(|app, _, _, cx| {
                        cx.stop_propagation();
                        app.open_native_sidebar_feedback(cx);
                    })),
                )
            })
    }

    /// What stays once the steps are done or removed: the last row, until its × hides it. What was
    /// hidden on the bars it replaced stays hidden.
    fn getting_started_last_row_alone(
        &self,
        phone: bool,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> Option<AnyElement> {
        let scale = appearance.scale;
        let phone = phone && !super::super::phone_card::connect_hidden();
        let feedback = !super::super::feedback_bar::dismissed();
        if !phone && !feedback {
            return None;
        }
        let insets = self.native_sidebar_side_insets(scale);
        Some(
            h_flex()
                .id("native-sidebar-last-row")
                .flex_shrink_0()
                .ml(px(insets.left))
                .mr(px(insets.right))
                .my(px(3.0 * scale))
                .occlude()
                .child(self.getting_started_last_row(phone, feedback, appearance, cx))
                .child(
                    icon_button(
                        "native-sidebar-last-row-hide",
                        "titlebar/x.svg",
                        "Hide (still in the ☰ menu)",
                        appearance,
                    )
                    .on_click(cx.listener(
                        move |app, event: &gpui::ClickEvent, window, cx| {
                            cx.stop_propagation();
                            super::super::phone_card::hide_connect();
                            if feedback {
                                app.dismiss_native_sidebar_feedback(event.position(), window, cx);
                            }
                            cx.refresh_windows();
                        },
                    )),
                )
                .into_any_element(),
        )
    }

    /// Unfolds the card, also over a notice or in a low window.
    pub(super) fn open_getting_started_card(&mut self, cx: &mut gpui::Context<Self>) {
        let open = |state: &mut super::state::CardState| {
            state.opened_over = true;
            if let Some(board) = state.board.as_mut() {
                board.folded = false;
            }
        };
        self.act_on_getting_started("unfolded", None, open, cx);
    }

    fn ask_to_remove_getting_started(&mut self, cx: &mut gpui::Context<Self>) {
        self.act_on_getting_started("remove_asked", None, |_| {}, cx);
        self.gx_store_confirm_in_app_or(
            ghostex_gx_core::CloseConfirmation {
                title: tr("Remove Getting started?").to_owned(),
                message: tr(REMOVE_ADVICE).to_owned(),
                confirm_label: tr("Remove").to_owned(),
            },
            tr("Keep it"),
            Box::new(|app, cx| {
                let remove = |state: &mut super::state::CardState| {
                    if let Some(board) = state.board.as_mut() {
                        board.removed = true;
                    }
                };
                app.act_on_getting_started("removed", None, remove, cx);
            }),
            cx,
        );
    }

    fn open_getting_started_step(
        &mut self,
        opens: Opens,
        window: &mut Window,
        cx: &mut gpui::Context<Self>,
    ) {
        match opens {
            Opens::Coordinator => self.start_new_coordinator_draft(None, cx),
            Opens::Inbox => self.show_inbox_page(cx),
            Opens::CloudMachines => self.open_app_modal_from_bridge(
                json!({ "modal": "settings", "type": "open", "initialTab": "cloudBoxes" }),
                cx,
            ),
            Opens::Ask(words) => match self.getting_started_coordinator() {
                Some((project_id, session_id)) => {
                    self.open_local_chat_with_draft(
                        &project_id,
                        &session_id,
                        tr(words),
                        window,
                        cx,
                    );
                }
                None => self.start_new_coordinator_draft(None, cx),
            },
        }
        cx.notify();
    }

    /// The coordinator of the open chat's project, else the one used last on this computer.
    fn getting_started_coordinator(&self) -> Option<(String, String)> {
        let loaded = self
            .gx_store
            .core
            .presentation()
            .loaded_live(&MachineId::Local)?;
        #[cfg(not(ghostex_web))]
        let open = self.gx_store_focused_session();
        #[cfg(ghostex_web)]
        let open = self.open_session.clone();
        let here = open
            .filter(|session| session.machine == MachineId::Local)
            .map(|session| session.project_id);
        if let Some(project_id) = here
            && let Some(session_id) =
                panel_project_coordinator(&project_id, loaded.server_sessions())
        {
            return Some((project_id, session_id));
        }
        loaded
            .server_sessions()
            .into_iter()
            .filter(|session| session.coordinator_role.as_deref() == Some("coordinator"))
            .max_by(|left, right| left.last_active_at.cmp(&right.last_active_at))
            .map(|session| (session.project_id.clone(), session.session_id.clone()))
    }
}

fn percent_label(percent: u8, appearance: &SidebarAppearance) -> impl IntoElement {
    div()
        .flex_shrink_0()
        .px(px(4.0 * appearance.scale))
        .text_size(px(11.5 * appearance.scale))
        .text_color(appearance.muted)
        .child(format!("{percent}%"))
}

fn icon_button(
    id: &'static str,
    icon: &'static str,
    label: &'static str,
    appearance: &SidebarAppearance,
) -> Stateful<gpui::Div> {
    let label = tr(label);
    let scale = appearance.scale;
    let hover = appearance.hover;
    div()
        .id(id)
        .role(gpui::Role::Button)
        .aria_label(label)
        .flex_shrink_0()
        .size(px(24.0 * scale))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.0 * scale))
        .cursor_pointer()
        .hover(move |button| button.bg(hover))
        .tooltip(move |window, cx| crate::app::screenshot_mode::tooltip(label).build(window, cx))
        .child(titlebar_svg_icon(icon, 13.0 * scale, appearance.muted))
}

fn last_row_button(
    id: &'static str,
    icon: &'static str,
    label: &'static str,
    appearance: &SidebarAppearance,
) -> Stateful<gpui::Div> {
    let label = tr(label);
    let scale = appearance.scale;
    let hover = appearance.hover;
    h_flex()
        .id(id)
        .role(gpui::Role::Button)
        .aria_label(label)
        .flex_auto()
        .min_w_0()
        .h(px(26.0 * scale))
        .px(px(1.0 * scale))
        .gap(px(4.0 * scale))
        .justify_center()
        .rounded(px(6.0 * scale))
        // Both labels fit side by side at the sidebar's usual width.
        .text_size(px(11.5 * scale))
        .text_color(appearance.muted)
        .cursor_pointer()
        .hover(move |button| button.bg(hover))
        .child(titlebar_svg_icon(icon, 12.0 * scale, appearance.muted))
        .child(div().min_w_0().truncate().child(label))
}
