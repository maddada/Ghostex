//! The lanes Flow thinks belong together, in one card under the list: a tick per suggestion, and
//! nothing is merged until the user says so.
//!
//! CDXC:Islands 2026-12-23 WHY:
//! It stands in the place of the sidebar's other cards (phone_card.rs, github_star.rs), so there is one card at a time, it is in view however long the list is, and it takes its room from the list instead of lying over it. It comes and goes only while nothing is dragged, and it comes only while the pointer is somewhere else, so no row leaves from under a click.

use std::collections::HashSet;

use gpui::prelude::FluentBuilder;
use gpui::{
    AnyElement, FontWeight, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, px,
};
use gpui_component::{h_flex, v_flex};

use ghostex_gx_core::flow_lanes::FlowSuggestion;

use super::lane_header::flow_row_button;
use super::new_lane::flow_tick;
use crate::GhostexGpuiApp;
use crate::app::native_sidebar::appearance::{SIDEBAR_ROW_RADIUS, SidebarAppearance};
use crate::app::native_sidebar::github_star::{card_button, card_fill};

/// The list scrolls inside the card past this height.
const MOST_HEIGHT: f32 = 214.0;

/// The card as it is on screen.
#[derive(Default)]
pub(crate) struct MergeCard {
    shown: Vec<FlowSuggestion>,
    /// What the user took the tick off.
    off: HashSet<String>,
}

impl MergeCard {
    fn show(&mut self, suggestions: &[FlowSuggestion]) {
        if self.shown != suggestions {
            self.shown = suggestions.to_vec();
            let shown = &self.shown;
            self.off.retain(|id| shown.iter().any(|one| one.id == *id));
        }
    }

    /// The ticked ones, and the others.
    fn answer(&self) -> (Vec<FlowSuggestion>, Vec<FlowSuggestion>) {
        let shown = self.shown.iter().cloned();
        shown.partition(|suggestion| !self.off.contains(&suggestion.id))
    }
}

impl GhostexGpuiApp {
    /// The card, when Flow has something to suggest that the user has neither answered nor put off.
    pub(in crate::app::native_sidebar) fn render_flow_merge_card(
        &self,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> Option<AnyElement> {
        let flow = &self.native_sidebar.flow;
        let view = flow.view.as_ref().filter(|_| self.flow_lanes_listed())?;
        let mut card = flow.merge_card.borrow_mut();
        let would_come = card.shown.is_empty() && self.native_sidebar.pointer_inside;
        if !cx.has_active_drag() && !would_come {
            card.show(&view.suggestions);
        }
        if card.shown.is_empty() {
            return None;
        }
        let scale = appearance.scale;
        let insets = self.native_sidebar_side_insets(scale);
        let (ticked, _) = card.answer();
        let rows: Vec<AnyElement> = card
            .shown
            .iter()
            .map(|suggestion| {
                let on = !card.off.contains(&suggestion.id);
                self.render_flow_suggestion(suggestion, on, appearance, cx)
            })
            .collect();
        let merge = card_button(
            "native-flow-merge-ticked",
            "Merge ticked",
            None,
            true,
            appearance,
        )
        .role(gpui::Role::Button)
        .aria_label("Merge ticked");
        let merge = match ticked.is_empty() {
            true => merge.opacity(0.5).cursor_default(),
            false => merge.on_click(cx.listener(|app, _, _, cx| {
                cx.stop_propagation();
                let (yes, no) = app.native_sidebar.flow.merge_card.borrow().answer();
                app.gx_store_answer_flow_suggestions(&yes, &no, cx);
            })),
        };
        let not_now = card_button(
            "native-flow-merge-later",
            "Not now",
            None,
            false,
            appearance,
        )
        .role(gpui::Role::Button)
        .aria_label("Not now")
        .on_click(cx.listener(|app, _, _, cx| {
            cx.stop_propagation();
            let shown = app.native_sidebar.flow.merge_card.borrow().shown.clone();
            app.gx_store_put_off_flow_suggestions(&shown, cx);
        }));
        let card = v_flex()
            .id("native-flow-merge-card")
            .role(gpui::Role::Group)
            .aria_label("These look like they belong together")
            .flex_shrink_0()
            .ml(px(insets.left))
            .mr(px(insets.right))
            .my(px(6.0 * scale))
            .px(px(10.0 * scale))
            .pt(px(8.0 * scale))
            .pb(px(9.0 * scale))
            .rounded(px(9.0 * scale))
            .border_1()
            .border_color(appearance.foreground.opacity(0.12))
            .bg(card_fill(appearance))
            .occlude()
            .text_size(px(12.0 * scale))
            .font_weight(FontWeight::NORMAL)
            .child(
                div()
                    .text_size(px(12.5 * scale))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(appearance.foreground)
                    .child(ghostex_i18n::tr("These look like they belong together")),
            )
            .child(
                div()
                    .id("native-flow-merge-rows")
                    .mt(px(4.0 * scale))
                    .mx(px(-5.0 * scale))
                    .max_h(px(MOST_HEIGHT * scale))
                    .overflow_y_scroll()
                    .children(rows),
            )
            .child(
                h_flex()
                    .mt(px(7.0 * scale))
                    .gap(px(6.0 * scale))
                    .flex_wrap()
                    .child(merge)
                    .child(not_now),
            );
        Some(card.into_any_element())
    }

    /// One suggestion: a click anywhere ticks it, and its button says the lanes stay apart.
    fn render_flow_suggestion(
        &self,
        suggestion: &FlowSuggestion,
        on: bool,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let scale = appearance.scale;
        let lanes = std::iter::once(&suggestion.into).chain(&suggestion.lanes);
        let names: Vec<String> = lanes
            .map(|lane| crate::app::screenshot_mode::masked_string(&lane.name))
            .collect();
        let names = names.join(" + ");
        let why = crate::app::screenshot_mode::masked_string(&suggestion.why);
        let id = suggestion.id.clone();
        let group = SharedString::from(format!("flow-suggestion-{id}"));
        let apart = suggestion.clone();
        h_flex()
            .id(group.clone())
            .group(group.clone())
            .role(gpui::Role::CheckBox)
            .aria_label(names.clone())
            .aria_toggled(crate::app::window::native_modal_kit::a11y_toggled(on))
            .items_start()
            .pl(px(5.0 * scale))
            .pr(px(3.0 * scale))
            .py(px(4.0 * scale))
            .gap(px(8.0 * scale))
            .rounded(px(SIDEBAR_ROW_RADIUS * scale))
            .cursor_pointer()
            .hover(|row| row.bg(appearance.hover))
            .child(div().mt(px(1.5 * scale)).child(flow_tick(on, appearance)))
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .line_clamp(2)
                            .text_color(appearance.foreground)
                            .child(names),
                    )
                    .when(!why.is_empty(), |text| {
                        text.child(div().line_clamp(2).text_color(appearance.muted).child(why))
                    }),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .invisible()
                    .group_hover(group, |button| button.visible())
                    .child(
                        flow_row_button("Keep apart", "titlebar/x.svg", &id, appearance)
                            .tooltip(|window, cx| {
                                crate::app::screenshot_mode::tooltip("Keep apart").build(window, cx)
                            })
                            .on_click(cx.listener(move |app, _, _, cx| {
                                cx.stop_propagation();
                                let apart = std::slice::from_ref(&apart);
                                app.gx_store_answer_flow_suggestions(&[], apart, cx);
                            })),
                    ),
            )
            .on_click(cx.listener(move |app, _, _, cx| {
                cx.stop_propagation();
                let off = &mut app.native_sidebar.flow.merge_card.borrow_mut().off;
                if !off.remove(&id) {
                    off.insert(id.clone());
                }
                app.notify_native_sidebar(cx);
            }))
            .into_any_element()
    }
}
