//! What Settings shows for a page whose built-in extension is off, when a link, a button or the
//! rail's open page leads there (CDXC:Settings 2026-12-27 DECISION in page_listing.rs): that it is
//! off, and Turn on, which opens the page in its place.
use super::fields::{
    ButtonVariant, FieldStates, SettingsPage, explained, settings_button, settings_list_item,
    settings_section,
};
use super::model::SettingsTabId;
use super::page::{PageBlock, settings_page};
use super::store::SettingsStore;
use ghostex_settings_catalog::built_in_extensions as built_in;
use gpui::{Context, Entity, IntoElement, ParentElement as _, Render, Window, div};
use serde_json::json;

pub(crate) struct OffPage {
    store: Entity<SettingsStore>,
    fields: FieldStates,
}

impl OffPage {
    pub(crate) fn new(store: Entity<SettingsStore>, cx: &mut Context<Self>) -> Self {
        cx.observe(&store, |_, _, cx| cx.notify()).detach();
        Self {
            store,
            fields: FieldStates::default(),
        }
    }
}

impl SettingsPage for OffPage {
    fn settings_store(&self) -> &Entity<SettingsStore> {
        &self.store
    }

    fn field_states(&mut self) -> &mut FieldStates {
        &mut self.fields
    }
}

/// Writes built-in extension `id`'s switch, as its card in Settings > Extensions does.
pub(crate) fn switch_built_in(
    store: &mut SettingsStore,
    id: &'static str,
    on: bool,
    cx: &mut Context<SettingsStore>,
) {
    let Some((key, enables)) = built_in::switch_key(id) else {
        return;
    };
    store.update_setting(key, json!(on == enables), cx);
    crate::app::helpers::telemetry::record_gpui_built_in_extension_toggled_telemetry(id, on);
}

impl Render for OffPage {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (p, tab, off) = {
            let store = self.store.read(cx);
            let tab = store.active_tab();
            (store.palette(), tab, store.page_turned_off(tab))
        };
        let Some(id) = off else {
            return div().into_any_element();
        };
        let turn_on = settings_button(
            &p,
            "settings-page-turn-on",
            "Turn on",
            None,
            ButtonVariant::Default,
            false,
            None,
            move |page: &mut Self, _window, cx| {
                page.store
                    .update(cx, |store, cx| switch_built_in(store, id, true, cx));
            },
            cx,
        );
        let title =
            ghostex_i18n::tr_args("{page} is off", &[("page", &ghostex_i18n::tr(tab.title()))]);
        let row = settings_list_item(
            &p,
            None,
            None,
            explained(
                &p,
                "settings-page-off",
                title,
                "Turn it on to use it and change its settings.",
            ),
            None,
            Some(turn_on),
        );
        let blocks = settings_section(&p, "", None, None, vec![row])
            .map(|section| PageBlock::section("off", section))
            .into_iter()
            .collect();
        settings_page(&self.store, tab, &p, blocks, cx).into_any_element()
    }
}

/// Whether Settings draws [`OffPage`] for `tab`.
pub(crate) fn page_is_off(store: &SettingsStore, tab: SettingsTabId) -> bool {
    store.page_turned_off(tab).is_some()
}
