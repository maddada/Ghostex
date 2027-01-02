//! What was turned off with the x in the rail's ⋯ menu (CDXC:Sidebar 2026-12-27 on gx-core
//! `sidebar_rail_off`), each with its switch, on the tab that menu's last row opens.

use ghostex_gx_core::sidebar_rail::{rail_extension_pin_id, rail_extension_pin_key};
use ghostex_gx_core::sidebar_rail_off::{
    rail_entry_name, rail_is_off, rail_off_keys, rail_turn_off_patch, rail_turn_on_patch,
};
use gpui::{AnyElement, Context, IntoElement as _};
use serde_json::json;

use super::super::super::fields::{RowSpec, settings_section, toggle_field_with};
use super::super::super::palette::SettingsPalette;
use super::ExtensionsTab;
use super::cards::card_group_about;

impl ExtensionsTab {
    /// None while nothing is off, and in the browser, whose rail has no x. A row turned on here
    /// stays until the tab is left, as on the On tab.
    pub(super) fn rail_off_group(
        &mut self,
        p: &SettingsPalette,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if cfg!(ghostex_web) {
            return None;
        }
        let settings = self.store.read(cx).settings().clone();
        let shown = |key: &str| format!("rail-{key}");
        for key in rail_off_keys(&settings) {
            let off = match rail_extension_pin_id(&key) {
                Some(id) => self
                    .browser
                    .installed_extension(id)
                    .is_some_and(|it| !it.enabled()),
                None => true,
            };
            if off {
                self.on_tab_kept.insert(shown(&key));
            }
        }
        let extensions = self.browser.installed.iter();
        let extensions = extensions.map(|it| (rail_extension_pin_key(&it.id()), it.title()));
        let entries: Vec<(String, String)> = ghostex_gx_core::sidebar_rail_off::rail_entry_keys()
            .filter_map(|key| {
                let name = ghostex_i18n::tr(rail_entry_name(&key)?).to_string();
                Some((key, name))
            })
            .chain(extensions)
            .filter(|(key, _)| self.on_tab_kept.contains(&shown(key)))
            .collect();
        if entries.is_empty() {
            return None;
        }
        let mut rows = Vec::new();
        for (key, name) in entries {
            let on = match rail_extension_pin_id(&key) {
                Some(id) => self
                    .browser
                    .installed_extension(id)
                    .is_some_and(|it| it.enabled()),
                None => !rail_is_off(&settings, &key),
            };
            rows.push(toggle_field_with(
                p,
                shown(&key),
                RowSpec::named(name),
                on,
                None,
                move |page: &mut Self, on, _, cx| {
                    page.store.update(cx, |store, cx| {
                        let patch = if on {
                            rail_turn_on_patch(store.settings(), &key)
                        } else {
                            rail_turn_off_patch(store.settings(), &key)
                        };
                        store.apply_patch(patch, "settings:control", cx);
                    });
                    if let Some(id) = rail_extension_pin_id(&key) {
                        page.set_extension_state(id.to_string(), json!({ "enabled": on }), cx);
                    }
                },
                cx,
            ));
        }
        let about = "Not on the rail or in its three dots. Turn one on to bring it back.";
        let rows = settings_section(p, "", None, None, rows)?;
        let title = "Off on the rail";
        Some(card_group_about(
            p,
            title,
            about,
            true,
            rows.into_any_element(),
        ))
    }
}
