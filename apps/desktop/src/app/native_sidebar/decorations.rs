use super::{appearance::SidebarAppearance, model::NativeSidebarSession};
use crate::{GhostexGpuiApp, app::helpers::*};
use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, div, px, rgb,
};
use gpui_component::tooltip::ManagedTooltipExt as _;
use serde_json::{Value, json};

impl GhostexGpuiApp {
    pub(crate) fn render_native_session_identity(
        &self,
        session: &NativeSidebarSession,
        icon: AnyElement,
        hovered: bool,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let (delayed, closing) = session_clock_marks(session);
        let id = session.session_id.clone();
        // CDXC:Coordinators 2026-10-06 DECISION: User: the fold chevron replaces the coordinator's crown while its card is hovered, with no chevron slot of its own. The crown's spot is the single fold hit area and the accessibility button, hovered or not; a pending delayed send or close-after-done keeps its own clock icon and click.
        let fold = coordinator_fold_button(session);
        let icon = match fold {
            Some(collapsed) if hovered => {
                super::threads::coordinator_fold_chevron(collapsed, appearance)
            }
            // CDXC:Coordinators 2026-10-22 SEE-ALSO: the user's decision on gx-core `RowNesting::contains_active_session` (the hollow circle in the crown's spot while the card is not hovered).
            Some(true) if super::threads::coordinator_holds_active(session) => {
                super::threads::contains_active_marker(appearance)
            }
            _ => icon,
        };
        // CDXC:Coordinators 2026-11-25 WHY: the crown is what names a coordinator, and a user who did not know it could not tell the coordinator from its workers, so it says so in the sidebar's tooltip (a gold one says main coordinator, CDXC:Coordinators 2026-11-12), plus what a click does while it folds threads. Chief of Staff's crown and a clock keep their own meaning.
        let is_coord = super::threads::is_coordinator(session);
        let crown_tooltip = (((is_coord && !session.is_chief) || (!is_coord && fold.is_some()))
            && !(delayed || closing)
            && self.native_sidebar.pointer_inside
            && self.native_sidebar.menu.is_none()
            && !cx.has_active_drag())
        .then(|| {
            if !is_coord {
                return match fold {
                    Some(true) => "Lead: click to show its workers".to_string(),
                    Some(false) => "Lead: click to hide its workers".to_string(),
                    None => "Lead".to_string(),
                };
            }
            let role = if super::threads::is_main_coordinator(session) {
                "Main coordinator"
            } else {
                "Coordinator"
            };
            match fold {
                Some(true) => format!("{role}: click to show its threads"),
                Some(false) => format!("{role}: click to hide its threads"),
                None => role.to_string(),
            }
        });
        let tooltip_span = self
            .native_sidebar
            .session_card_bounds
            .get(&session.session_id)
            .map(|card| super::tooltips::SidebarTooltipSpan {
                left: card.left().as_f32(),
                right: card.right().as_f32(),
            })
            .unwrap_or_else(|| self.native_sidebar_tooltip_span(appearance.scale));
        div().id(format!("native-session-identity-{id}")).size(px(15.0 * appearance.scale)).flex_shrink_0().flex().items_center().justify_center().child(icon)
            .when_some(fold, |identity, collapsed| {
                let id = id.clone();
                let takes_focus = super::threads::fold_takes_focus(session);
                // A Unified sidebar row folds under its own key (gx_store/unified_sidebar.rs).
                let unified_key = super::threads::unified_fold_key(session).map(str::to_owned);
                let scale = appearance.scale;
                let (light, glass, hover) = (appearance.light, appearance.glass, appearance.hover);
                // CDXC:Coordinators 2026-10-06 DECISION: User: "please make the chevron button have a highlight button behind it when i hover over it (rounded bg behind it)". Same radius and colours as the card's hover action buttons (`hover_actions.rs`); the spot grows to 18px with a negative margin so the row's layout stays that of the 15px crown.
                identity
                    .size(px(18.0 * scale))
                    .m(px(-1.5 * scale))
                    .rounded(px(4.0 * scale))
                    .hover(move |item| {
                        item.bg(if light && glass {
                            gpui::Hsla::from(gpui::rgb(0xffffff)).opacity(0.85)
                        } else if light {
                            gpui::Hsla::from(gpui::rgb(0xe4e4e7))
                        } else {
                            hover
                        })
                    })
                    .role(gpui::Role::Button)
                    .aria_label(match (is_coord, collapsed) {
                        (true, true) => "Show threads",
                        (true, false) => "Hide threads",
                        (false, true) => "Show workers",
                        (false, false) => "Hide workers",
                    })
                    .cursor_pointer()
                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |app, _, window, cx| {
                        cx.stop_propagation();
                        if takes_focus { app.select_coordinator_before_fold(&id, window, cx); }
                        match &unified_key {
                            Some(key) => app.gx_store_toggle_unified_coordinator(key, false, cx),
                            None => app.dispatch_native_sidebar_ui(json!({"type": "toggleCoordinator", "sessionId": id}), cx),
                        }
                    }))
                    // After the mouse-down above, so a press moves focus here before it stops.
                    .map(|toggle| {
                        self.sidebar_focus_stop(
                            toggle,
                            super::focus_order::coordinator_fold_stop_key(&session.session_id),
                            super::focus_order::SidebarStopPlace::List,
                            appearance,
                            cx,
                        )
                    })
            })
            .when_some(crown_tooltip, |identity, tooltip| {
                let scale = appearance.scale;
                identity.managed_discrete_tooltip_with_placement(
                    tooltip_span.placement(),
                    appearance.tooltip_delay,
                    move |window, cx| {
                        super::tooltips::sidebar_tooltip(tooltip.clone(), tooltip_span, scale, window, cx)
                    },
                )
            })
            .when(delayed || closing, |identity| identity.cursor_pointer().on_click(cx.listener(move |app, _, _, cx| {
                cx.stop_propagation();
                if delayed { app.dispatch_native_sidebar_ui(json!({"type": "sessionAction", "sessionId": id, "action": "delayedSend"}), cx); }
                else { app.dispatch_native_sidebar_command(json!({"type": "toggleCloseAfterDone", "sessionId": id}), cx); }
            })))
            .into_any_element()
    }

    pub(crate) fn render_native_session_decorations(
        &self,
        session: &NativeSidebarSession,
        appearance: &SidebarAppearance,
        _cx: &mut gpui::Context<Self>,
    ) -> Vec<AnyElement> {
        let scale = appearance.scale;
        let mut decorations = Vec::new();
        // CDXC:Sessions 2026-09-17 DECISION:
        // User: remove the sidebar row's floating pin and unpin icons.
        if session
            .session_note
            .as_ref()
            .is_some_and(|note| !note.trim().is_empty())
        {
            decorations.push(
                div()
                    .absolute()
                    .left(px(0.0))
                    .top(px(15.0 * scale))
                    .size(px(4.0 * scale))
                    .rounded_full()
                    .bg(chrome_color(0xffffff, 0x262626))
                    .into_any_element(),
            );
        }
        if session.has_composer_draft {
            // CDXC:Sessions 2026-09-21 DECISION:
            // User: the composer-draft dot is #B9D8FA in both themes (was white on dark, near-black on light).
            let level = super::threads::list_level(session) * super::threads::THREAD_INDENT;
            decorations.push(composer_draft_dot(level, scale).into_any_element());
        }
        decorations
    }
}

/// The dot that says something is typed in a chat and not sent.
pub(crate) fn draft_dot(scale: f32) -> gpui::Div {
    div()
        .flex_shrink_0()
        .size(px(6.0 * scale))
        .rounded_full()
        .bg(rgb(0xb9d8fa))
}

/// The same at the top of a row's icon, `indent` to the right of where a row's icon stands.
pub(crate) fn composer_draft_dot(indent: f32, scale: f32) -> gpui::Div {
    draft_dot(scale)
        .absolute()
        .left(px((15.0 + indent) * scale))
        .top(px(8.5 * scale))
}

/// In a session's details: when it wakes, or null while it is parked. Only the rows of Ghostex
/// Flow's list have it (flow/state.rs): Ghostex Classic has a heading over such rows instead.
pub(super) const PUT_AWAY: &str = "putAway";

/// A row right under the Pinned heading of a lane in Ghostex Flow, so it shows no pin.
pub(super) const UNDER_PINNED: &str = "underPinned";

/// What stands at the end of a row for a chat the user put away: when it wakes, as in the Unified
/// sidebar's Snoozed shelf, or the icon of Park.
pub(super) fn put_away_mark(
    session: &NativeSidebarSession,
    appearance: &SidebarAppearance,
) -> Option<AnyElement> {
    let scale = appearance.scale;
    let until = session.details.get(PUT_AWAY)?.as_i64();
    Some(match until {
        Some(until) => super::unified::wake_mark(until, scale),
        None => titlebar_svg_icon("titlebar/archive.svg", 13.0 * scale, appearance.muted)
            .into_any_element(),
    })
}

// In the row's flex layout so the title gives up exactly the badge's width.
pub(crate) fn queue_badge(session: &NativeSidebarSession, scale: f32) -> Option<AnyElement> {
    let failed = session
        .details
        .get("queuedPromptFailedCount")
        .and_then(Value::as_u64)
        .unwrap_or(0)
        > 0;
    (session.queued_prompt_count > 0 || failed).then(|| {
        div()
            .flex_shrink_0()
            .min_w(px(14.0 * scale))
            .h(px(14.0 * scale))
            .px(px(3.0 * scale))
            .flex()
            .items_center()
            .justify_center()
            .rounded_full()
            .bg(rgb(if failed { 0xff6b6b } else { 0xf6c945 }))
            .text_color(rgb(0x1d1704))
            .text_size(px(11.0 * scale))
            .font_weight(FontWeight::BOLD)
            .child(if session.queued_prompt_count == 0 {
                "!".to_owned()
            } else if session.queued_prompt_count > 99 {
                "99+".to_owned()
            } else {
                session.queued_prompt_count.to_string()
            })
            .into_any_element()
    })
}

pub(crate) fn selected_outline(appearance: &SidebarAppearance) -> AnyElement {
    outline(appearance, appearance.selected_outline)
}

pub(crate) fn session_outline(appearance: &SidebarAppearance) -> AnyElement {
    outline(appearance, appearance.session_outline)
}

/// The blue outline of a session card in a multi-selection.
///
/// CDXC:Sidebar 2026-10-25 WHY: drawn over the card rather than as the card's own border, because a border moves everything the card places inside it by its width: the row's icon and title, and its tree lines, so the line of an outer level jogged sideways beside a selected thread.
pub(crate) fn multi_selected_outline(scale: f32) -> AnyElement {
    div()
        .absolute()
        .inset_0()
        .rounded(px(super::appearance::SIDEBAR_ROW_RADIUS * scale))
        .border_1()
        .border_color(rgb(0x2f8cff))
        .into_any_element()
}

fn outline(appearance: &SidebarAppearance, outline: gpui::Hsla) -> AnyElement {
    let highlight = appearance.selected_highlight;
    let scale = appearance.scale;
    gpui::canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            window.paint_quad(gpui::quad(
                bounds,
                px(super::appearance::SIDEBAR_ROW_RADIUS * scale),
                gpui::transparent_black(),
                px(1.0),
                outline,
                gpui::BorderStyle::Solid,
            ));
            let inset = px(super::appearance::SIDEBAR_ROW_RADIUS * scale);
            let line = gpui::Bounds {
                origin: gpui::point(bounds.left() + inset, bounds.top() + px(1.0)),
                size: gpui::size((bounds.size.width - inset * 2.0).max(px(0.0)), px(1.0)),
            };
            window.paint_quad(gpui::quad(
                line,
                px(0.0),
                highlight,
                px(0.0),
                highlight,
                gpui::BorderStyle::Solid,
            ));
        },
    )
    .absolute()
    .inset_0()
    .into_any_element()
}

/// Whether a row shows a pending delayed send's clock and a close-after-done mark, which take the
/// crown's spot and its click.
pub(crate) fn session_clock_marks(session: &NativeSidebarSession) -> (bool, bool) {
    let delayed = session
        .details
        .get("delayedSendDeadlineAt")
        .and_then(Value::as_str)
        .is_some()
        || session
            .details
            .get("delayedSendRemainingLabel")
            .and_then(Value::as_str)
            .is_some();
    let closing = session
        .details
        .get("closeAfterDone")
        .and_then(Value::as_bool)
        == Some(true)
        || session
            .details
            .get("closeAfterDoneDeadlineAt")
            .and_then(Value::as_str)
            .is_some();
    (delayed, closing)
}

/// A coordinator row's fold button, in the crown's spot: `Some(collapsed)` while it shows.
pub(crate) fn coordinator_fold_button(session: &NativeSidebarSession) -> Option<bool> {
    let (delayed, closing) = session_clock_marks(session);
    super::threads::coordinator_fold_state(session).filter(|_| !(delayed || closing))
}
