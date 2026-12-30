//! The Automate page frame: the header (eyebrow, project title, the Automations / Runs / Triage
//! tabs, refresh and + Automation), the notice line, and the list | detail split per tab.

use super::layout::{DETAIL_MIN_WIDTH, LIST_MIN_WIDTH, PAGE_PADDING};
use super::style::{
    AutomatePalette, ICON_ALERT, ICON_BELL, ICON_CLOCK, ICON_PLUS, ICON_REFRESH, ROW_RADIUS,
    empty_state, icon_button, secondary_button, truncated,
};
use super::view::{AutomateTab, NativeAutomateView};
use crate::app::helpers::{
    CHROME_LIGHT_APPEARANCE, glass_clear, window_glass_active_in, workspace_background_color,
};
use crate::app::view_skeletons::{ViewSkeletonKind, render_view_skeleton};
use crate::app::window::native_modal_kit::{NoticeAction, NoticeCard, NoticeColors, bind_press};
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, ClickEvent, Context, InteractiveElement as _, IntoElement, ParentElement as _,
    Render, StatefulInteractiveElement as _, Styled as _, Window, div, px, relative, rgb,
};
use gpui_component::{h_flex, v_flex};

impl NativeAutomateView {
    fn render_header(&self, p: &AutomatePalette, cx: &mut Context<Self>) -> AnyElement {
        let all = self.is_all_projects();
        let scope = self.scope.as_ref();
        let title = scope
            .map(|scope| scope.project_name.clone())
            .unwrap_or_default();
        let show_controls = scope.is_some_and(|scope| !scope.coming_soon);
        // CDXC:Automations 2026-09-17 DECISION:
        // User: rename Automations Overview to All Automations, drop the Experimental label, and use Overview as the all-project page eyebrow. The project Automate surface still uses Automations so the page title is not repeated. This supersedes the 2026-06-30 eyebrow copy.
        let eyebrow = if all { "Overview" } else { "Automations" };
        let tabs = h_flex()
            .flex_wrap()
            .gap(px(4.0))
            .children(AutomateTab::ALL.map(|tab| {
                let active = self.tab == tab;
                let hover = p.foreground.opacity(0.8);
                div()
                    .id(("automate-tab", tab as usize))
                    .h(px(32.0))
                    .px(px(12.0))
                    .flex()
                    .items_center()
                    .rounded(px(ROW_RADIUS))
                    .text_size(px(14.0))
                    .cursor_pointer()
                    .when(active, |this| this.bg(p.selected).text_color(p.foreground))
                    .when(!active, |this| {
                        this.text_color(p.muted)
                            .hover(move |this| this.text_color(hover))
                    })
                    .on_click(cx.listener(move |this, _: &ClickEvent, _window, cx| {
                        this.set_tab(tab, cx);
                    }))
                    .child(tab.label())
            }));
        let narrow = self.is_narrow();
        let titles = v_flex()
            .flex_1()
            .min_w_0()
            .child(div().text_size(px(12.0)).text_color(p.muted).child(eyebrow))
            .child(
                truncated(title)
                    .text_size(px(15.0))
                    .text_color(p.foreground),
            );
        let buttons = h_flex()
            // On one line they grow like the titles, so the tabs sit in the middle.
            .when(!narrow, |this| this.flex_grow(1.0).flex_basis(px(0.0)))
            .flex_shrink_0()
            .justify_end()
            .gap(px(6.0))
            .when(show_controls, |this| {
                this.child(icon_button(
                    p,
                    "automate-refresh",
                    ICON_REFRESH,
                    "Refresh automations",
                    self.loading,
                    |this: &mut Self, _window, cx| this.load(cx),
                    cx,
                ))
                .when(self.state.is_some(), |this| {
                    this.child(secondary_button(
                        p,
                        "automate-new",
                        Some(ICON_PLUS),
                        "Automation",
                        |this: &mut Self, _window, cx| this.open_create_dialog(cx),
                        cx,
                    ))
                })
            });
        if narrow {
            return v_flex()
                .w_full()
                .flex_shrink_0()
                .gap(px(10.0))
                .child(
                    h_flex()
                        .w_full()
                        .items_center()
                        .gap(px(16.0))
                        .child(titles)
                        .child(buttons),
                )
                .when(show_controls, |this| this.child(tabs))
                .into_any_element();
        }
        h_flex()
            .w_full()
            .flex_shrink_0()
            .items_center()
            .gap(px(16.0))
            .child(titles)
            .when(show_controls, |this| this.child(tabs))
            .child(buttons)
            .into_any_element()
    }

    fn render_notice(&self, p: &AutomatePalette) -> Option<AnyElement> {
        let message = self.error_message.as_ref()?;
        Some(
            h_flex()
                .w_full()
                .flex_shrink_0()
                .gap(px(8.0))
                .px(px(12.0))
                .py(px(8.0))
                .items_center()
                .rounded(px(ROW_RADIUS))
                .border_1()
                .border_color(p.danger.opacity(0.35))
                .bg(p.danger.opacity(0.08))
                .text_size(px(13.0))
                .text_color(p.danger)
                .child(super::style::icon(ICON_ALERT, 15.0, p.danger))
                .child(
                    div()
                        .min_w_0()
                        .child(crate::app::screenshot_mode::masked_string(message.clone())),
                )
                .into_any_element(),
        )
    }

    /// The list on the left and the detail on the right (`minmax(280px, 0.9fr)` |
    /// `minmax(320px, 1.1fr)`), split by a hairline. Where both don't fit, the list, or the detail
    /// behind a back bar once a row was opened that is still there (`opened`).
    fn split(
        &self,
        p: &AutomatePalette,
        list: AnyElement,
        detail: AnyElement,
        opened: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.shows_one_side() {
            if !(self.detail_open && opened) {
                return list;
            }
            return v_flex()
                .size_full()
                .min_h_0()
                .child(self.render_back_bar(p, cx))
                .child(div().flex_1().min_h_0().w_full().child(detail))
                .into_any_element();
        }
        h_flex()
            .size_full()
            .min_h_0()
            .items_stretch()
            .child(
                div()
                    .w(relative(0.45))
                    .min_w(px(LIST_MIN_WIDTH))
                    .h_full()
                    .min_h_0()
                    .border_r_1()
                    .border_color(p.border)
                    .child(list),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(DETAIL_MIN_WIDTH))
                    .h_full()
                    .min_h_0()
                    .child(detail),
            )
            .into_any_element()
    }

    fn render_automations_tab(&self, p: &AutomatePalette, cx: &mut Context<Self>) -> AnyElement {
        let Some(state) = self.state.as_ref() else {
            return div().into_any_element();
        };
        if state.automations.is_empty() {
            // One centred empty state, not an empty list beside a "No automation selected" detail.
            let action = secondary_button(
                p,
                "automate-empty-create",
                None,
                "Create automation",
                |this: &mut Self, _window, cx| this.open_create_dialog(cx),
                cx,
            )
            .into_any_element();
            return empty_state(
                p,
                ICON_CLOCK,
                "No automations yet",
                "Schedule agents with a timer, a specific date, or a repeating cadence.",
                Some(action),
            );
        }
        let list = self.render_automation_list(p, state, cx);
        let detail = self.render_automation_detail(p, state, cx);
        let opened = state
            .automations
            .iter()
            .any(|automation| Some(&automation.id) == self.selected_automation_id.as_ref());
        self.split(p, list, detail, opened, cx)
    }

    fn render_runs_tab(
        &self,
        p: &AutomatePalette,
        triage: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(state) = self.state.as_ref() else {
            return div().into_any_element();
        };
        let active_filter = (!triage).then_some(self.run_filter.as_ref()).flatten();
        let runs: Vec<_> = if triage {
            state.triage_runs()
        } else if let Some(filter) = active_filter {
            state
                .visible_runs()
                .filter(|run| {
                    run.automation_id == filter.automation_id
                        && (!filter.unread_only || run.is_unread)
                })
                .collect()
        } else {
            state.visible_runs().collect()
        };
        if runs.is_empty() {
            if let Some(filter) = active_filter {
                let name = state
                    .automations
                    .iter()
                    .find(|automation| automation.id == filter.automation_id)
                    .map(|automation| automation.name.as_str())
                    .unwrap_or(&filter.automation_id);
                let action = secondary_button(
                    p,
                    "automate-clear-run-filter",
                    None,
                    "Show all runs",
                    |this: &mut Self, _window, cx| this.clear_run_filter(cx),
                    cx,
                )
                .into_any_element();
                return empty_state(
                    p,
                    ICON_BELL,
                    "All caught up",
                    format!("No unread runs left for {name}."),
                    Some(action),
                );
            }
            // Like the Automations tab: one centred empty state instead of the split view.
            let (title, description) = if triage {
                (
                    "No automation results need triage",
                    "When an automation reports findings or needs attention, the result appears here for review.",
                )
            } else {
                (
                    "No automation runs yet",
                    "Runs appear here after automations execute on their schedule or when you run them manually.",
                )
            };
            return empty_state(p, ICON_BELL, title, description, None);
        }
        let selected = self
            .selected_run_id
            .as_deref()
            .and_then(|id| runs.iter().find(|run| run.id == id))
            .or_else(|| runs.first())
            .copied();
        let run_list =
            self.render_run_list(p, state, &runs, selected.map(|run| run.id.as_str()), cx);
        let list = if let Some(filter) = active_filter {
            let name = state
                .automations
                .iter()
                .find(|automation| automation.id == filter.automation_id)
                .map(|automation| automation.name.clone())
                .unwrap_or_else(|| filter.automation_id.clone());
            let mark_all_id = filter.automation_id.clone();
            let busy = self.busy_id.as_deref() == Some(filter.automation_id.as_str());
            let has_unread = runs.iter().any(|run| run.is_unread);
            let hover = p.hover;
            v_flex()
                .size_full()
                .min_h_0()
                .child(
                    h_flex()
                        .w_full()
                        .flex_shrink_0()
                        .px(px(12.0))
                        .py(px(8.0))
                        .gap(px(8.0))
                        .items_center()
                        .justify_between()
                        .border_b_1()
                        .border_color(p.border)
                        .child(
                            truncated(format!("Unread \u{b7} {name}"))
                                .text_size(px(12.0))
                                .text_color(p.muted),
                        )
                        .child(
                            h_flex()
                                .flex_shrink_0()
                                .gap(px(4.0))
                                .items_center()
                                .when(has_unread, |this| {
                                    this.child(
                                        div()
                                            .id("automate-filter-mark-all-read")
                                            .role(gpui::Role::Button)
                                            .aria_label("Mark all runs read")
                                            .px(px(8.0))
                                            .py(px(3.0))
                                            .rounded(px(ROW_RADIUS))
                                            .text_size(px(12.0))
                                            .text_color(p.accent)
                                            .when(busy, |this| this.opacity(0.4))
                                            .when(!busy, |this| {
                                                this.cursor_pointer()
                                                    .hover(move |this| this.bg(hover))
                                                    .on_click(cx.listener(
                                                        move |this, _: &ClickEvent, _window, cx| {
                                                            this.mark_all_runs_read(
                                                                &mark_all_id,
                                                                cx,
                                                            );
                                                        },
                                                    ))
                                            })
                                            .child("Mark all read"),
                                    )
                                })
                                .child(
                                    div()
                                        .id("automate-filter-clear")
                                        .role(gpui::Role::Button)
                                        .aria_label("Show all runs")
                                        .px(px(8.0))
                                        .py(px(3.0))
                                        .rounded(px(ROW_RADIUS))
                                        .text_size(px(12.0))
                                        .text_color(p.muted)
                                        .cursor_pointer()
                                        .hover(move |this| this.bg(hover))
                                        .on_click(cx.listener(
                                            |this, _: &ClickEvent, _window, cx| {
                                                this.clear_run_filter(cx);
                                            },
                                        ))
                                        .child("Show all"),
                                ),
                        ),
                )
                .child(div().flex_1().min_h_0().w_full().child(run_list))
                .into_any_element()
        } else {
            run_list
        };
        let detail = self.render_run_detail(p, state, selected, cx);
        let opened = selected.is_some_and(|run| Some(&run.id) == self.selected_run_id.as_ref());
        self.split(p, list, detail, opened, cx)
    }

    fn render_body(&self, p: &AutomatePalette, cx: &mut Context<Self>) -> AnyElement {
        if let Some(scope) = self.scope.as_ref()
            && scope.coming_soon
        {
            // Turn on the preview sets the switch Settings > Extensions > Experimental's All
            // Automations card sets; the page shows the board once the setting reaches it.
            let card = NoticeCard::new(
                "automate-all-coming-soon",
                ICON_CLOCK,
                "All Automations is coming soon",
            )
            .body("Turn on the preview to try it before launch.")
            .action(NoticeAction::primary(
                "Turn on the preview",
                bind_press(cx, |this: &mut Self, _window, cx| {
                    let _ = this.app.update(cx, |app, cx| {
                        app.handle_gpui_app_modal_update_settings_patch_message(
                            &serde_json::json!({
                                "patch": { "allAutomationsEnabled": true },
                                "source": "automate:allAutomationsPreview",
                            }),
                            cx,
                        );
                    });
                }),
            ))
            .render(&NoticeColors::new(
                p.light,
                p.card.into(),
                p.border.into(),
                p.foreground.into(),
                p.muted.into(),
            ));
            return v_flex()
                .size_full()
                .min_h_0()
                .p(px(32.0))
                .items_center()
                .justify_center()
                .child(div().w_full().max_w(px(380.0)).child(card))
                .into_any_element();
        }
        if self.state.is_none()
            && let Some(error) = self.load_error.clone()
        {
            let retry = secondary_button(
                p,
                "automate-retry",
                Some(ICON_REFRESH),
                "Try again",
                |this: &mut Self, _window, cx| this.load(cx),
                cx,
            )
            .into_any_element();
            return empty_state(
                p,
                ICON_ALERT,
                "Could not load automations",
                error,
                Some(retry),
            );
        }
        match self.tab {
            AutomateTab::Automations => self.render_automations_tab(p, cx),
            AutomateTab::Runs => self.render_runs_tab(p, false, cx),
            AutomateTab::Triage => self.render_runs_tab(p, true, cx),
            AutomateTab::Reminders => self.render_reminders_tab(p, cx),
        }
    }
}

/// CDXC:Automations 2026-09-30 DECISION:
/// The user chose to delete the React Kanban/Automate page on 2026-09-30 because the web app it was kept for is gone, so this native GPUI page is the only Automate view; it sits on the window glass like the chat. This supersedes the 2026-09-23 decision that kept the React page (the deleted apps/desktop/views/project-board/automations.tsx, in git history) as the behaviour spec.
impl Render for NativeAutomateView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.is_initial_loading() {
            let light = CHROME_LIGHT_APPEARANCE.load(std::sync::atomic::Ordering::Relaxed);
            return render_view_skeleton(
                ViewSkeletonKind::Automate,
                "view-skeleton-automate",
                glass_clear(if light {
                    rgb(0xffffff).into()
                } else {
                    workspace_background_color()
                }),
            );
        }
        let p = AutomatePalette::resolve(window_glass_active_in(window));
        let header = self.render_header(&p, cx);
        let notice = self.render_notice(&p);
        let body = self.render_body(&p, cx);
        v_flex()
            .id("ghostex-gpui-native-automate")
            .size_full()
            .min_w_0()
            .min_h_0()
            .overflow_hidden()
            .bg(p.page)
            .font_family(p.font.clone())
            .text_color(p.foreground)
            .p(px(PAGE_PADDING))
            .child(self.width_probe(cx))
            .gap(px(14.0))
            .child(header)
            .children(notice)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .border_t_1()
                    .border_color(p.border)
                    .pt(px(4.0))
                    .child(body),
            )
            .into_any_element()
    }
}
