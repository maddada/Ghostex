//! The menu of New pane's arrow in the sidebar (native_sidebar/flow/new_pane_row.rs): the views of
//! the project in view, each in one click.
//!
//! CDXC:Islands 2026-12-26 DECISION:
//! User, of New pane: "please also have dropdown for it", and of the pictures they picked the one with what to open. So it has what the empty pane's picker offers, in the user's order. Terminal and Browser are left out: they start something new and are in New session's menu, right above. New pane itself still opens the empty pane.

use gpui::Context;
use serde_json::{Value, json};

use super::menu::TYPE;
use crate::GhostexGpuiApp;
use crate::app::helpers::titlebar::mode_switcher::view_shown_at_once;
use crate::app::model::{TitlebarMode, TitlebarModeSwitcherItem};
use crate::app::native_sidebar::images::svg_data_url;

impl GhostexGpuiApp {
    /// The menu's rows. With every view turned off there are none, and the empty pane opens instead,
    /// which says where to turn them on.
    pub(crate) fn new_pane_menu(&mut self, cx: &mut Context<Self>) -> Value {
        let rows = self.new_pane_menu_rows();
        if rows.is_empty() {
            self.islands_open_new_pane(cx);
        }
        rows.into()
    }

    fn new_pane_menu_rows(&mut self) -> Vec<Value> {
        // What a project offers is asked for the strip's, as the picker does.
        self.in_view_scope(Some(&Default::default()), |app| {
            let views = app.view_picker_entries().into_iter();
            let views = views.filter(|view| {
                !matches!(view.mode, TitlebarMode::Browser | TitlebarMode::Terminal)
            });
            let (views, more): (Vec<_>, Vec<_>) =
                views.partition(|view| view_shown_at_once(view.mode));
            let row = |view| app.new_pane_menu_row(view);
            let mut rows: Vec<Value> = views.into_iter().map(row).collect();
            if !more.is_empty() {
                let more: Vec<Value> = more.into_iter().map(row).collect();
                rows.push(json!({ "label": "More views", "icon": "dots", "children": more }));
            }
            rows
        })
    }

    fn new_pane_menu_row(&self, view: TitlebarModeSwitcherItem) -> Value {
        let mode = view.mode;
        let mut row = json!({
            "label": mode.tab_label(),
            "command": { "type": TYPE, "do": "openView", "mode": mode.element_slug() },
            "disabled": !view.is_available,
            // Why it is greyed out, as the picker says it.
            "tooltip": view.disabled_reason,
        });
        let installed = &self.extensions_snapshot.installed;
        let extension = match mode {
            TitlebarMode::Extension(id) if mode.is_addon_view() => installed.get(id.as_str()),
            _ => None,
        };
        match extension {
            Some(extension) => row["imageDataUrl"] = svg_data_url(&extension.icon_image).into(),
            None => {
                let icon = mode.tab_icon();
                let icon = icon.strip_prefix("titlebar/").unwrap_or(icon);
                row["icon"] = icon.strip_suffix(".svg").unwrap_or(icon).into();
            }
        }
        row
    }
}
