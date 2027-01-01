//! Settings > Interface > Flow: Ghostex Flow's own switch, the keys that move around it while it is
//! on, and its Power User Flags (the Back and Forward buttons). It is listed wherever Flow exists,
//! also while Flow is off (`switchPage` in packages/settings-catalog/src/built_in_extensions.rs).
//!
//! CDXC:Islands 2026-12-26 DECISION in packages/settings-catalog/src/pages/flow.rs (the rows).
use super::super::catalog::{SettingRowDef, settings_catalog};
use super::super::fields::{
    FieldStates, RowSpec, SettingsPage, push_power_user_flags, reset_key, settings_section,
    toggle_field_with,
};
use super::super::model::SettingsTabId;
use super::super::page::{PageBlock, settings_page};
use super::super::rail::{rail_pages, render_no_matches};
use super::super::search::{should_show_section, should_show_setting};
use super::super::store::SettingsStore;
use super::swipe_keys::{Refused, SwipeKeysPage};
use ghostex_settings_catalog::{
    FLOW_ASK_BEFORE_WINDOW_CLOSE, FLOW_BACK_FORWARD, FLOW_PAGE, Platform, built_in_extensions,
    swipe_keys,
};
use gpui::{
    AnyElement, AnyView, App, AppContext as _, Context, Entity, IntoElement, Render, Window,
};
use serde_json::json;

const TAB: SettingsTabId = SettingsTabId::Flow;
/// The section with the switch and the buttons.
const SECTION: &str = FLOW_PAGE;
const SWITCH: &str = ghostex_settings_catalog::flow::SWITCH_KEY;

pub(crate) fn flow_tab_view(store: &Entity<SettingsStore>, cx: &mut App) -> AnyView {
    cx.new(|cx| FlowTab::new(store.clone(), cx)).into()
}

pub(crate) struct FlowTab {
    store: Entity<SettingsStore>,
    fields: FieldStates,
    refused_swipe_keys: Option<Refused>,
}

impl SettingsPage for FlowTab {
    fn settings_store(&self) -> &Entity<SettingsStore> {
        &self.store
    }

    fn field_states(&mut self) -> &mut FieldStates {
        &mut self.fields
    }
}

impl SwipeKeysPage for FlowTab {
    fn refused_swipe_keys(&mut self) -> &mut Option<Refused> {
        &mut self.refused_swipe_keys
    }
}

/// The catalog's title and line of `key`.
fn row_def(key: &str) -> Option<&'static SettingRowDef> {
    settings_catalog()
        .extra_tab(FLOW_PAGE)?
        .sections
        .iter()
        .flat_map(|section| section.settings.iter())
        .find(|row| row.key == key)
}

impl FlowTab {
    fn new(store: Entity<SettingsStore>, cx: &mut Context<Self>) -> Self {
        cx.observe(&store, |_, _, cx| cx.notify()).detach();
        Self {
            store,
            fields: FieldStates::default(),
            refused_swipe_keys: None,
        }
    }

    fn switch_row(&mut self, key: &'static str, cx: &mut Context<Self>) -> Option<AnyElement> {
        let row = row_def(key)?;
        let (p, values, on) = {
            let store = self.store.read(cx);
            (store.palette(), store.values(), store.bool(key))
        };
        let spec = RowSpec::new(row.title.clone())
            .description(row.subtitle.clone())
            .keyed(&values, key);
        let spec = match key == FLOW_ASK_BEFORE_WINDOW_CLOSE {
            true => spec.dependent(),
            false => spec,
        };
        Some(toggle_field_with(
            &p,
            key,
            spec,
            on,
            // On for a new install and off for an older one, so Flow has no one default to go to.
            (key != SWITCH).then(|| reset_key::<Self>(key)),
            move |page: &mut Self, next, _window, cx| {
                page.store
                    .update(cx, |store, cx| store.update_setting(key, json!(next), cx));
                // Counted as the switches of Settings > Extensions are.
                if key == SWITCH {
                    crate::app::helpers::telemetry::record_gpui_built_in_extension_toggled_telemetry(
                        built_in_extensions::ISLANDS,
                        next,
                    );
                }
            },
            cx,
        ))
    }
}

impl Render for FlowTab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (p, search, searching, hidden) = {
            let store = self.store.read(cx);
            (
                store.palette(),
                store.tab_search(TAB),
                store.is_searching(),
                store.general_search().hidden_keys.clone(),
            )
        };
        let switches = search.section(SECTION);
        let moving = search.section(swipe_keys::FLOW_SECTION_ID);
        let mut blocks: Vec<PageBlock> = Vec::new();
        if !should_show_section(&switches, None) && !should_show_section(&moving, None) {
            let store = self.store.clone();
            let matching: Vec<SettingsTabId> = rail_pages(self.store.read(cx))
                .into_iter()
                .map(|page| page.tab)
                .collect();
            blocks.push(PageBlock::plain(render_no_matches(
                &p,
                TAB,
                &matching,
                move |tab, _, cx| store.update(cx, |store, cx| store.set_active_tab(tab, cx)),
            )));
            return settings_page(&self.store, TAB, &p, blocks, cx);
        }

        let mut rows: Vec<AnyElement> = Vec::new();
        if should_show_setting(&switches, SWITCH, None) {
            rows.extend(self.switch_row(SWITCH, cx));
        }
        // It does nothing in Classic, so it is there only while Flow is on.
        if self.store.read(cx).bool(SWITCH)
            && !hidden.contains(&FLOW_ASK_BEFORE_WINDOW_CLOSE)
            && should_show_setting(&switches, FLOW_ASK_BEFORE_WINDOW_CLOSE, None)
        {
            rows.extend(self.switch_row(FLOW_ASK_BEFORE_WINDOW_CLOSE, cx));
        }
        let buttons = (!hidden.contains(&FLOW_BACK_FORWARD)
            && should_show_setting(&switches, FLOW_BACK_FORWARD, None))
        .then(|| self.switch_row(FLOW_BACK_FORWARD, cx))
        .flatten();
        // A search lists the flags it finds in place; the fold is for browsing.
        let flag_rows: Vec<AnyElement> = if searching {
            rows.extend(buttons);
            Vec::new()
        } else {
            buttons.into_iter().collect()
        };
        blocks.extend(
            settings_section(&p, "", None, None, rows)
                .map(|section| PageBlock::section(SECTION, section)),
        );
        let group = swipe_keys::flow_group(Platform::current());
        let moving_rows = self.swipe_rows(&group, &p, &moving, &hidden, window, cx);
        blocks.extend(
            settings_section(&p, group.title, None, None, moving_rows)
                .map(|section| PageBlock::section(group.id, section)),
        );
        let flag_blocks = settings_section(&p, "", None, None, flag_rows)
            .map(|section| PageBlock::section("flowPowerUserFlags", section))
            .into_iter()
            .collect();
        let store = self.store.clone();
        push_power_user_flags::<Self>(&store, &p, TAB, &mut blocks, flag_blocks, cx);
        settings_page(&self.store, TAB, &p, blocks, cx)
    }
}
