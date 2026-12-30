//! Settings > Bots mode, listed under Extensions in the secondary sidebar while Bots mode is on.
//!
//! CDXC:GxAir 2026-12-30 DECISION:
//! User (Q3828): "please set a setting page for this on the 2ndary sidebar". Moves Bots mode's
//! three settings (Big picture, Open Live pages, Archive quiet projects) off its card in
//! Settings > Extensions onto this page under Extensions.
//! SEE-ALSO: packages/settings-catalog/src/pages/gx_air.rs (catalog rows),
//! apps/desktop/src/app/window/settings_modal/air/general.rs (the same three rows in Bots mode's own Settings).

use super::super::air::ARCHIVE_CHOICES;
use super::super::catalog::SettingOption;
use super::super::fields::{
    FieldStates, RowSpec, SettingsPage, reset_key, segmented_field, select_field, settings_section,
};
use super::super::model::SettingsTabId;
use super::super::page::{PageBlock, settings_page};
use super::super::rail::{rail_pages, render_no_matches};
use super::super::store::SettingsStore;
use gpui::{AnyElement, AnyView, App, AppContext as _, Context, Entity, Render, Window};
use serde_json::{Value, json};

const TAB: SettingsTabId = SettingsTabId::GxAir;
const SECTION: &str = "gxAir";

struct Choice {
    key: &'static str,
    label: &'static str,
    subtitle: &'static str,
    /// The first is the default.
    options: [(&'static str, &'static str); 2],
}

const CHOICES: [Choice; 2] = [
    Choice {
        key: "gxAirShowBig",
        label: "Big picture",
        subtitle: "Each project has a ghost and an icon. This picks the big one, for all projects.",
        options: [("Ghost", "ghost"), ("Icon", "icon")],
    },
    Choice {
        key: "gxAirOpenPages",
        label: "Open Live pages",
        subtitle: "A button at the top of a page moves it from one to the other.",
        options: [("Popup", "popup"), ("Beside the chat", "beside")],
    },
];

pub(crate) fn gx_air_tab_view(store: &Entity<SettingsStore>, cx: &mut App) -> AnyView {
    cx.new(|cx| GxAirTab::new(store.clone(), cx)).into()
}

pub(crate) struct GxAirTab {
    store: Entity<SettingsStore>,
    fields: FieldStates,
}

impl GxAirTab {
    fn new(store: Entity<SettingsStore>, cx: &mut Context<Self>) -> Self {
        cx.observe(&store, |_, _, cx| cx.notify()).detach();
        Self {
            store,
            fields: FieldStates::default(),
        }
    }
}

impl SettingsPage for GxAirTab {
    fn settings_store(&self) -> &Entity<SettingsStore> {
        &self.store
    }

    fn field_states(&mut self) -> &mut FieldStates {
        &mut self.fields
    }
}

impl Render for GxAirTab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl gpui::IntoElement {
        let (p, values, search, matching) = {
            let store = self.store.read(cx);
            let matching: Vec<SettingsTabId> = if store.is_searching() {
                rail_pages(store).into_iter().map(|page| page.tab).collect()
            } else {
                Vec::new()
            };
            (
                store.palette(),
                store.values(),
                store.tab_search(TAB),
                matching,
            )
        };
        let mut blocks: Vec<PageBlock> = Vec::new();
        if search.tab.is_searching && !search.has_matches() {
            let store = self.store.clone();
            blocks.push(PageBlock::plain(render_no_matches(
                &p,
                TAB,
                &matching,
                move |tab, _window, cx| store.update(cx, |store, cx| store.set_active_tab(tab, cx)),
            )));
            return settings_page(&self.store, TAB, &p, blocks, cx);
        }

        let mut rows: Vec<AnyElement> = Vec::new();
        for choice in CHOICES {
            if !search.row_visible(SECTION, choice.key) {
                continue;
            }
            let key = choice.key;
            let options = choice.options.map(|(label, value)| SettingOption {
                label: label.to_string(),
                value: value.to_string(),
            });
            let [(_, first), (_, second)] = choice.options;
            let saved = values.map().get(key).and_then(Value::as_str);
            let selected = if saved == Some(second) { second } else { first };
            rows.push(segmented_field(
                &p,
                key,
                RowSpec::new(choice.label)
                    .description(choice.subtitle)
                    .keyed(&values, key),
                Some(reset_key::<Self>(key)),
                &options,
                Some(selected),
                None,
                move |page: &mut Self, value, _, cx| {
                    page.store
                        .update(cx, |store, cx| store.update_setting(key, json!(value), cx));
                },
                cx,
            ));
        }
        let archive = "gxAirArchiveAfter";
        if search.row_visible(SECTION, archive) {
            let days = ARCHIVE_CHOICES.map(|(label, value)| SettingOption {
                label: label.to_string(),
                value: value.to_string(),
            });
            let saved = values.map().get(archive).and_then(Value::as_str);
            rows.push(select_field(
                self,
                &p,
                archive,
                RowSpec::new("Archive quiet projects")
                    .description("How long after your last message a project goes under Archived.")
                    .keyed(&values, archive),
                Some(reset_key::<Self>(archive)),
                &days,
                saved.unwrap_or("3"),
                None,
                move |page: &mut Self, value, _, cx| {
                    page.store.update(cx, |store, cx| {
                        store.update_setting(archive, json!(value), cx)
                    });
                },
                window,
                cx,
            ));
        }
        if let Some(section) = settings_section(&p, "", None, None, rows) {
            blocks.push(PageBlock::section(SECTION, section));
        }
        settings_page(&self.store, TAB, &p, blocks, cx)
    }
}
