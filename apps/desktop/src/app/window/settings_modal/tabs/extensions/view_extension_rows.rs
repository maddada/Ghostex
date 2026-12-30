//! The views of installed extensions, each with its switch, on the Views tab: the page that Views
//! opens, at the end of New pane's menu and under the cards of `Open a view`, has every view that
//! an x there turned off (CDXC:Workarea 2026-12-28 in app/workarea/view_switch.rs). Their cards are
//! on the Installed tab.

use gpui::{AnyElement, Context, IntoElement as _};
use serde_json::json;

use super::super::super::fields::{RowSpec, settings_section, toggle_field_with};
use super::super::super::palette::SettingsPalette;
use super::ExtensionsTab;

impl ExtensionsTab {
    /// None without such an extension.
    pub(super) fn render_extension_views(
        &mut self,
        p: &SettingsPalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let installed = self.browser.installed.iter();
        let has_view = installed.filter(|it| {
            it.declares_side_panel() || it.state_placement().as_deref() == Some("view")
        });
        let mut views: Vec<_> = has_view
            .map(|it| (it.title(), it.id(), it.enabled()))
            .collect();
        views.sort();
        let rows = views.into_iter().map(|(title, id, on)| {
            toggle_field_with(
                p,
                format!("extension-view-{id}"),
                RowSpec::named(title),
                on,
                None,
                move |page: &mut Self, on, _, cx| {
                    page.set_extension_state(id.clone(), json!({ "enabled": on }), cx);
                },
                cx,
            )
        });
        let rows = rows.collect();
        settings_section(p, "Views of extensions", None, None, rows)
            .map(|section| section.into_any_element())
    }
}
