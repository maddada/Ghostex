//! The Unified sidebar's list: Drafts on top, then the cards and the shelves pushed to the bottom,
//! or each project's group with its own shelves, or what an empty list says.

use gpui::prelude::FluentBuilder;
use gpui::{AnyElement, IntoElement, ParentElement, Styled, div, px};
use gpui_component::v_flex;
use serde_json::{Value, json};

use super::model::{UnifiedShelfView, UnifiedSidebarSnapshot};
use crate::GhostexGpuiApp;
use crate::app::helpers::chrome_ink;
use crate::app::native_sidebar::appearance::SidebarAppearance;
use crate::app::window::native_modal_kit::{NoticeAction, NoticeCard, bind_press};

impl GhostexGpuiApp {
    pub(in crate::app::native_sidebar) fn render_native_unified_list(
        &mut self,
        unified: &UnifiedSidebarSnapshot,
        hud: &Value,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        self.keep_unified_timers_ticking(unified, cx);
        let scale = appearance.scale;
        let empty = unified
            .is_empty()
            .then(|| self.render_native_unified_empty(unified, appearance, cx));
        let drafts = (!unified.drafts.is_empty()).then(|| UnifiedShelfView {
            shelf: ghostex_gx_core::unified_sidebar::UnifiedShelf::Drafts,
            cards: unified.drafts.clone(),
        });
        let pinned = (!unified.pinned.is_empty()).then(|| UnifiedShelfView {
            shelf: ghostex_gx_core::unified_sidebar::UnifiedShelf::Pinned,
            cards: unified.pinned.clone(),
        });
        let sessions_below = !unified.groups.is_empty()
            || !unified.list.is_empty()
            || !unified.shelves.is_empty()
            || !unified.pinned.is_empty()
            || !unified.status_groups.is_empty()
            || !unified.ungrouped.is_empty();
        v_flex()
            .w_full()
            .children(empty)
            .children(drafts.map(|drafts| {
                // CDXC:Sidebar 2026-11-05 DECISION: User: "put a separator line below drafts area in unified sidebar so it's diffrentiated from othrr sessions". A hairline in the sidebar's divider ink (the Links panel's rule, which follows dark and light and glass), inset to the shelf header's text and evenly spaced above and below, stands where the 10px gap was; with nothing below Drafts it stays a plain gap, so no rule dangles.
                v_flex()
                    .w_full()
                    .child(self.render_native_unified_shelf(&drafts, None, hud, appearance, cx))
                    .child(if sessions_below {
                        v_flex()
                            .w_full()
                            .py(px(6.0 * scale))
                            .child(
                                div()
                                    .mx(px(9.0 * scale))
                                    .h(px(1.0 * scale))
                                    .bg(chrome_ink().opacity(0.12)),
                            )
                            .into_any_element()
                    } else {
                        div().h(px(10.0 * scale)).into_any_element()
                    })
            }))
            // Group sessions by tags: Pinned above the groups with a heading of its own, the
            // groups, then the cards no enabled entry applies to, unheaded.
            .children(
                pinned.map(|pinned| {
                    self.render_native_unified_shelf(&pinned, None, hud, appearance, cx)
                }),
            )
            .children(
                unified.status_groups.iter().map(|group| {
                    self.render_native_unified_status_group(group, hud, appearance, cx)
                }),
            )
            .children(
                unified
                    .ungrouped
                    .iter()
                    .map(|card| self.render_native_unified_card(card, hud, appearance, cx)),
            )
            .children(
                unified
                    .groups
                    .iter()
                    .map(|group| self.render_native_unified_group(group, hud, appearance, cx)),
            )
            .children(
                unified
                    .list
                    .iter()
                    .map(|card| self.render_native_unified_card(card, hud, appearance, cx)),
            )
            .when(!unified.shelves.is_empty(), |column| {
                column.child(div().h(px(10.0 * scale)))
            })
            .children(
                unified.shelves.iter().map(|shelf| {
                    self.render_native_unified_shelf(shelf, None, hud, appearance, cx)
                }),
            )
            .into_any_element()
    }

    /// Redraws once a second while a card counts a working agent's time, and stops when none does.
    fn keep_unified_timers_ticking(
        &mut self,
        unified: &UnifiedSidebarSnapshot,
        cx: &mut gpui::Context<Self>,
    ) {
        if !unified.has_running_timer() {
            self.native_sidebar.unified_tick = None;
            return;
        }
        if self.native_sidebar.unified_tick.is_some() {
            return;
        }
        self.native_sidebar.unified_tick = Some(cx.spawn(async move |view, cx| {
            cx.background_executor()
                .timer(std::time::Duration::from_secs(1))
                .await;
            let _ = view.update(cx, |app, cx| {
                app.native_sidebar.unified_tick = None;
                cx.notify();
            });
        }));
    }
}

/// What an empty Unified list says, and the one action that fixes it where there is one.
struct UnifiedEmptyNotice {
    icon: &'static str,
    title: String,
    body: Option<String>,
    /// The button's label and the sidebar command it runs.
    action: Option<(&'static str, Value)>,
}

fn unified_empty_notice(unified: &UnifiedSidebarSnapshot) -> UnifiedEmptyNotice {
    let query = unified.filter.query.trim();
    if !unified.has_projects {
        // CDXC:Onboarding 2026-11-11 WHY: the hands-on check of the new setup ended in this empty
        // list with no way to add a project in sight. With no project at all it offers Add Project,
        // as the Project sidebar's empty state does (native_sidebar/empty.rs).
        return UnifiedEmptyNotice {
            icon: "titlebar/folder-plus.svg",
            title: "No projects yet".to_string(),
            body: Some("Add a project folder to start agents in it.".to_string()),
            action: Some((
                "Add Project",
                json!({"type": "sidebarAction", "action": "addProject"}),
            )),
        };
    }
    if !query.is_empty() {
        return UnifiedEmptyNotice {
            icon: "titlebar/search.svg",
            title: "Nothing matches your search".to_string(),
            body: Some(format!("No agents match \"{query}\".")),
            action: Some((
                "Clear the search",
                json!({"type": "unifiedFilter", "kind": "text", "text": ""}),
            )),
        };
    }
    if unified.total > 0 {
        return UnifiedEmptyNotice {
            icon: "titlebar/filter.svg",
            title: "Nothing matches this filter".to_string(),
            body: Some("None of your agents match what the filter picks.".to_string()),
            action: Some((
                "Clear the filter",
                json!({"type": "unifiedFilter", "kind": "clear"}),
            )),
        };
    }
    // The New session row above the list starts an agent, so these cards name no button of their
    // own (a second New session here would show the same action twice). Leaving the Active Space
    // means picking another Space, which this list has no single answer for.
    if unified.space.as_deref() == Some(ghostex_gx_core::ACTIVE_SPACE_LABEL) {
        return UnifiedEmptyNotice {
            icon: "titlebar/state-idle.svg",
            title: "Nothing active right now".to_string(),
            body: Some("Agents that are working show up here.".to_string()),
            action: None,
        };
    }
    if let Some(space) = &unified.space {
        // The total counts the active Space's agents only.
        return UnifiedEmptyNotice {
            icon: "titlebar/inbox.svg",
            title: format!("Nothing in {space} yet"),
            body: Some("Start an agent here and it shows up in this list.".to_string()),
            action: None,
        };
    }
    UnifiedEmptyNotice {
        icon: "titlebar/inbox.svg",
        title: "No agents yet".to_string(),
        body: Some("Start one and it shows up here.".to_string()),
        action: None,
    }
}

impl GhostexGpuiApp {
    fn render_native_unified_empty(
        &self,
        unified: &UnifiedSidebarSnapshot,
        appearance: &SidebarAppearance,
        cx: &mut gpui::Context<Self>,
    ) -> AnyElement {
        let scale = appearance.scale;
        let notice = unified_empty_notice(unified);
        let mut card = NoticeCard::new("native-unified-empty", notice.icon, notice.title);
        if let Some(body) = notice.body {
            card = card.body(body);
        }
        if let Some((label, command)) = notice.action {
            card = card.action(NoticeAction::primary(
                label,
                bind_press(cx, move |app: &mut Self, _window, cx| {
                    app.dispatch_native_sidebar_ui(command.clone(), cx);
                }),
            ));
        }
        // A new user's import card (native_sidebar/import_card.rs) under the No projects card.
        let import_card = (!unified.has_projects)
            .then(|| self.render_native_sidebar_import_card_for(0, appearance, cx))
            .flatten();
        div()
            .w_full()
            .px(px(9.0 * scale))
            .py(px(8.0 * scale))
            .child(card.render(&appearance.notice_colors().scaled(scale)))
            .children(import_card)
            .into_any_element()
    }
}
