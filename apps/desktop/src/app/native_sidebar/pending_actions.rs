//! The sidebar's pending actions (`ghostex_gx_core::pending_actions`): one row per action still on
//! its way to gxserver, floating at the bottom of the list, where it never moves the rows. On its
//! way it is a pill with a spinner; when it failed it is a small card with Retry and Dismiss, and
//! the reason in its tooltip. It goes away once the action landed.
//!
//! CDXC:PendingActions 2026-12-07 WHY:
//! The rows float like the machine notice (machine_notice.rs), with its raised glass fill, pill and
//! buttons, so a row coming and going never shifts the list under the pointer. Nothing in them is
//! coloured: the failed mark is the muted warning icon.
//! SEE-ALSO: apps/desktop/src/app/pending_actions.rs (the desktop's queue, which fills
//! `SidebarPendingActions`), packages/gx-core/src/pending_actions.rs (the rules and the words).

use std::rc::Rc;

use ghostex_gx_core::pending_actions::PendingActionRow;
use gpui::{
    AnyElement, App, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, div, px,
};
use gpui_component::{h_flex, v_flex};

use super::appearance::SidebarAppearance;
use super::machine_notice::{notice_button, notice_fill, spinning_loader};
use crate::{GhostexGpuiApp, app::helpers::*};

/// What a row's buttons ask the queue.
#[derive(Clone, Debug)]
pub(crate) enum PendingActionCommand {
    Retry(String),
    Dismiss(String),
}

/// What the sidebar shows of the queue, which a client with a queue keeps current (the desktop's
/// app/pending_actions.rs). A client without one shows nothing.
pub(crate) struct SidebarPendingActions {
    pub(crate) rows: Vec<PendingActionRow>,
    pub(crate) command: Rc<dyn Fn(PendingActionCommand, &mut App)>,
}

impl gpui::Global for SidebarPendingActions {}

const PILL_HEIGHT: f32 = 26.0;

impl GhostexGpuiApp {
    /// The rows, floating over the bottom of the list; `None` while nothing is pending.
    pub(crate) fn render_native_sidebar_pending_actions(
        &self,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> Option<AnyElement> {
        let pending = cx.try_global::<SidebarPendingActions>()?;
        if pending.rows.is_empty() {
            return None;
        }
        let rows = pending.rows.clone();
        let command = pending.command.clone();
        let scale = appearance.scale;
        let insets = self.native_sidebar_side_insets(scale);
        let stack = v_flex()
            .id("native-sidebar-pending-actions")
            .pl(px(insets.left))
            .pr(px(insets.right))
            .pb(px(8.0 * scale))
            .gap(px(6.0 * scale))
            .items_center()
            .children(rows.into_iter().map(|row| {
                if row.failure.is_some() {
                    failed_card(row, command.clone(), appearance)
                } else {
                    pending_pill(row, appearance)
                }
            }));
        Some(
            gpui::deferred(div().absolute().bottom_0().left_0().right_0().child(stack))
                .with_priority(6)
                .into_any_element(),
        )
    }
}

/// An action on its way: a spinner, what is happening and what it is about.
fn pending_pill(row: PendingActionRow, appearance: &SidebarAppearance) -> AnyElement {
    let scale = appearance.scale;
    let tip = format!("{}: {}", row.title, row.subject);
    h_flex()
        .id(gpui::ElementId::Name(
            format!("native-sidebar-pending-action-{}", row.id).into(),
        ))
        .role(gpui::Role::Status)
        .aria_label(tip.clone())
        .max_w_full()
        .min_w_0()
        .h(px(PILL_HEIGHT * scale))
        .px(px(12.0 * scale))
        .gap(px(7.0 * scale))
        .rounded_full()
        .border_1()
        .border_color(appearance.foreground.opacity(0.12))
        .bg(notice_fill(appearance))
        .shadow_sm()
        .occlude()
        .text_size(px(12.0 * scale))
        .text_color(appearance.muted)
        .tooltip(move |window, cx| super::tooltips::sidebar_style_tooltip(tip.clone(), window, cx))
        .child(spinning_loader(
            format!("native-sidebar-pending-action-spin-{}", row.id),
            12.0 * scale,
            appearance.muted,
        ))
        .child(div().flex_shrink_0().child(row.title))
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_color(appearance.foreground)
                .child(crate::app::screenshot_mode::masked_string(row.subject)),
        )
        .into_any_element()
}

/// An action that failed: what did not happen, what it was about (the reason in the tooltip), and
/// Retry and Dismiss.
fn failed_card(
    row: PendingActionRow,
    command: Rc<dyn Fn(PendingActionCommand, &mut App)>,
    appearance: &SidebarAppearance,
) -> AnyElement {
    let scale = appearance.scale;
    let reason = row.failure.clone().unwrap_or_default();
    let indent = px(20.0 * scale);
    let (retry_id, dismiss_id) = (row.id.clone(), row.id.clone());
    let (retry, dismiss) = (command.clone(), command);
    v_flex()
        .id(gpui::ElementId::Name(
            format!("native-sidebar-pending-action-failed-{}", row.id).into(),
        ))
        .role(gpui::Role::Alert)
        .aria_label(format!("{}: {}. {reason}", row.title, row.subject))
        .w_full()
        .px(px(10.0 * scale))
        .pt(px(8.0 * scale))
        .pb(px(9.0 * scale))
        .rounded(px(9.0 * scale))
        .border_1()
        .border_color(appearance.foreground.opacity(0.12))
        .bg(notice_fill(appearance))
        .shadow_sm()
        .occlude()
        .text_size(px(12.0 * scale))
        .tooltip(move |window, cx| {
            super::tooltips::sidebar_style_tooltip(reason.clone(), window, cx)
        })
        .child(
            h_flex()
                .gap(px(7.0 * scale))
                .child(titlebar_svg_icon(
                    "titlebar/alert-triangle.svg",
                    13.0 * scale,
                    appearance.muted,
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .text_size(px(12.5 * scale))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(appearance.foreground)
                        .child(row.title),
                ),
        )
        .child(
            div()
                .pl(indent)
                .mt(px(1.0 * scale))
                .min_w_0()
                .truncate()
                .text_color(appearance.muted)
                .child(crate::app::screenshot_mode::masked_string(row.subject)),
        )
        .child(
            h_flex()
                .mt(px(7.0 * scale))
                .pl(indent)
                .gap(px(6.0 * scale))
                .child(
                    notice_button(
                        "native-sidebar-pending-action-retry",
                        "Retry",
                        "titlebar/refresh.svg",
                        true,
                        appearance,
                    )
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        retry(PendingActionCommand::Retry(retry_id.clone()), cx);
                    }),
                )
                .child(
                    notice_button(
                        "native-sidebar-pending-action-dismiss",
                        "Dismiss",
                        "titlebar/x.svg",
                        false,
                        appearance,
                    )
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        dismiss(PendingActionCommand::Dismiss(dismiss_id.clone()), cx);
                    }),
                ),
        )
        .into_any_element()
}
