//! What an island's menu does with the view in it: Classic has the same rows on the tab of its side
//! panel (view_tab_menus.rs).

use ghostex_islands_core::ContentId;
use gpui::{Bounds, Context, EventEmitter};

use super::stage::IslandsStage;
use super::view_pages::ViewScope;
use crate::GhostexGpuiApp;
use crate::app::helpers::gpui_custom_view;
use crate::app::model::titlebar_mode::*;
use crate::app::project_views::ProjectViewCommand;

#[derive(Clone)]
pub(super) struct ViewRow {
    pub(super) does: &'static str,
    pub(super) label: &'static str,
    pub(super) icon: &'static str,
}

/// A row of the menu was picked for `view`.
#[derive(Clone)]
pub(super) struct ViewAsked {
    pub(super) view: ContentId,
    pub(super) does: String,
}

impl EventEmitter<ViewAsked> for IslandsStage {}

impl GhostexGpuiApp {
    pub(super) fn view_rows(&self, scope: &ViewScope) -> Vec<ViewRow> {
        let row = |does, label, icon| ViewRow { does, label, icon };
        let mode = scope.mode();
        let mut rows = Vec::new();
        if mode.is_canvas() {
            rows.push(row("drawings", "Drawings…", "list"));
        }
        if mode.is_storybook() {
            // As Classic's button calls it (`render_storybook_controls`).
            rows.push(row("annotate", "Annotate with Agentation", "pencil"));
        }
        if scope.is_page() {
            let label = if mode.is_storybook() {
                "Rebuild Storybook"
            } else {
                "Reload"
            };
            rows.push(row("reload", label, "refresh"));
        }
        let TitlebarMode::Extension(id) = mode else {
            return rows;
        };
        if let Some(website) = mode.website_provider() {
            if !website.automatic() {
                rows.push(row("home", "Modify home URL…", "pencil"));
            }
        } else if gpui_custom_view(id).is_some_and(|view| view.definition.get("source").is_some()) {
            rows.push(row("output", "Command output", "terminal-2"));
            rows.push(row("configure", "Configure view", "settings"));
        }
        rows
    }

    pub(super) fn island_view_asked(&mut self, asked: ViewAsked, cx: &mut Context<Self>) {
        let Some(scope) = self
            .islands
            .contents
            .view(asked.view)
            .and_then(|view| view.scope())
        else {
            return;
        };
        self.defer_in_main_window(cx, move |app, window, cx| {
            app.in_view_scope(Some(&scope), |app| {
                match (asked.does.as_str(), scope.mode()) {
                    ("drawings", _) => {
                        let at = Bounds::new(window.mouse_position(), Default::default());
                        app.show_canvas_switcher_at(at, window, cx);
                    }
                    ("annotate", _) => app.annotate_storybook(window, cx),
                    ("reload", mode) => app.reload_titlebar_view(mode, window, cx),
                    (operation, TitlebarMode::Extension(id)) => {
                        let command = ProjectViewCommand {
                            id: id.as_str().into(),
                            operation: operation.into(),
                        };
                        app.project_view_command(&command, window, cx);
                    }
                    _ => {}
                }
            });
            app.island_view_pages_due(cx);
            cx.notify();
        });
    }
}
