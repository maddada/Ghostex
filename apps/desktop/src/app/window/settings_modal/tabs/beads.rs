//! The Beads page, shown in the rail only while the Beads extension is on (Settings > Extensions):
//! the Beads view's layout and card status colours, plus the global ticket key and Beads directory
//! defaults that projects inherit unless they set their own.
use super::super::catalog::{module, settings_catalog};
use super::super::fields::{
    CONTROL_LANE_WIDTH, FieldStates, RowSpec, SettingsPage, reset_key, segmented_field,
    select_field, setting_row, settings_section, settings_text_input, text_field,
};
use super::super::model::SettingsTabId;
use super::super::page::{PageBlock, settings_page};
use super::super::rail::{rail_pages, render_no_matches};
use super::super::store::SettingsStore;
use gpui::{
    AnyElement, AnyView, App, AppContext as _, Context, Entity, Render, SharedString, Window,
};
use serde_json::{Value, json};

pub(crate) fn beads_tab_view(store: &Entity<SettingsStore>, cx: &mut App) -> AnyView {
    cx.new(|cx| BeadsTab::new(store.clone(), cx)).into()
}

pub(crate) struct BeadsTab {
    store: Entity<SettingsStore>,
    fields: FieldStates,
}

impl BeadsTab {
    fn new(store: Entity<SettingsStore>, cx: &mut Context<Self>) -> Self {
        cx.observe(&store, |_, _, cx| cx.notify()).detach();
        Self {
            store,
            fields: FieldStates::default(),
        }
    }

    fn save_setting(&mut self, key: &'static str, value: Value, cx: &mut Context<Self>) {
        let store = self.store.clone();
        store.update(cx, |store, cx| {
            if store.value(key) != value {
                store.update_setting(key, value, cx);
            }
        });
    }
}

impl SettingsPage for BeadsTab {
    fn settings_store(&self) -> &Entity<SettingsStore> {
        &self.store
    }

    fn field_states(&mut self) -> &mut FieldStates {
        &mut self.fields
    }
}

/// Uppercase alphanumeric ticket prefix, at most three characters.
fn ticket_key(value: &str) -> String {
    value
        .to_uppercase()
        .chars()
        .filter(|ch| ch.is_ascii_uppercase() || ch.is_ascii_digit())
        .take(3)
        .collect()
}

impl Render for BeadsTab {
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
                store.tab_search(SettingsTabId::Beads),
                matching,
            )
        };
        let catalog = settings_catalog();
        let mut blocks: Vec<PageBlock> = Vec::new();
        if search.tab.is_searching && !search.has_matches() {
            let store = self.store.clone();
            blocks.push(PageBlock::plain(render_no_matches(
                &p,
                SettingsTabId::Beads,
                &matching,
                move |tab, _window, cx| store.update(cx, |store, cx| store.set_active_tab(tab, cx)),
            )));
        }

        if search.section("display").has_visible() {
            let mut rows: Vec<AnyElement> = Vec::new();
            if search.row_visible("display", "beadsViewLayout") {
                let options = catalog.options(module::SETTINGS, "BEADS_VIEW_LAYOUT_OPTIONS");
                let allowed: Vec<String> = options.iter().map(|opt| opt.value.clone()).collect();
                let value = values.choice("beadsViewLayout", &allowed);
                rows.push(segmented_field(
                    &p,
                    "beadsViewLayout",
                    RowSpec::new("Beads view layout")
                        .description("Choose whether the Beads view opens as a Tree (every bead under its epic) or as the Board. The Tree | Board switch in the view's header changes this too.")
                        .keyed(&values, "beadsViewLayout"),
                    Some(reset_key::<Self>("beadsViewLayout")),
                    &options,
                    Some(&value),
                    None,
                    |page: &mut Self, next, _window, cx| {
                        page.save_setting("beadsViewLayout", json!(next), cx);
                    },
                    cx,
                ));
            }
            if search.row_visible("display", "beadsCardStatusColors") {
                let options = catalog.options(module::SETTINGS, "BEADS_CARD_STATUS_COLORS_OPTIONS");
                let allowed: Vec<String> = options.iter().map(|opt| opt.value.clone()).collect();
                let value = values.choice("beadsCardStatusColors", &allowed);
                rows.push(select_field(
                    self,
                    &p,
                    "beadsCardStatusColors",
                    RowSpec::new("Card status colours")
                        .description("Show each bead's status on Beads board cards: Off (neutral cards), Dot (a small dot beside the ticket ID), Stripe (a thin coloured top edge), or Tint (a soft wash over the card). The Board's Card details menu changes this too.")
                        .keyed(&values, "beadsCardStatusColors"),
                    Some(reset_key::<Self>("beadsCardStatusColors")),
                    &options,
                    &value,
                    None,
                    |page: &mut Self, next, _window, cx| {
                        page.save_setting("beadsCardStatusColors", json!(next), cx);
                    },
                    window,
                    cx,
                ));
            }
            blocks.extend(
                settings_section(&p, "Display", None, None, rows)
                    .map(|section| PageBlock::section("display", section)),
            );
        }

        if search.section("defaults").has_visible() {
            let mut rows: Vec<AnyElement> = Vec::new();
            if search.row_visible("defaults", "globalBeadsDisplayKey") {
                let value = values.string("globalBeadsDisplayKey");
                let id = SharedString::from("globalBeadsDisplayKey");
                let input = FieldStates::text_state(
                    self,
                    &id,
                    &value,
                    Some("ZMX"),
                    |page: &mut Self, text, window, cx| {
                        let next = ticket_key(&text);
                        if next != text
                            && let Some(state) = page
                                .fields
                                .texts
                                .get(&SharedString::from("globalBeadsDisplayKey"))
                        {
                            let input = state.input.clone();
                            let formatted = next.clone();
                            input.update(cx, |input, cx| input.set_value(formatted, window, cx));
                        }
                        page.save_setting("globalBeadsDisplayKey", Value::String(next), cx);
                    },
                    window,
                    cx,
                );
                let control =
                    settings_text_input(&p, &input, Some(CONTROL_LANE_WIDTH), false, window, cx);
                rows.push(setting_row(
                    &p,
                    "globalBeadsDisplayKey",
                    RowSpec::new("Global ticket key")
                        .description("Default three-letter ticket prefix shown on Beads cards for every project unless the project sets its own key.")
                        .keyed(&values, "globalBeadsDisplayKey"),
                    Some(reset_key::<Self>("globalBeadsDisplayKey")),
                    control,
                    cx,
                ));
            }
            if search.row_visible("defaults", "globalBeadsDirectory") {
                let value = values.string("globalBeadsDirectory");
                rows.push(text_field(
                    self,
                    &p,
                    "globalBeadsDirectory",
                    RowSpec::new("Global Beads directory")
                        .description("Absolute path every project reads its Beads workspace (.beads) from unless the project sets its own directory. Leave blank to keep using each project root.")
                        .keyed(&values, "globalBeadsDirectory"),
                    Some(reset_key::<Self>("globalBeadsDirectory")),
                    &value,
                    Some("/Users/you/code/my-repo"),
                    None,
                    None,
                    window,
                    cx,
                ));
            }
            blocks.extend(
                settings_section(
                    &p,
                    "Project defaults",
                    Some(
                        "Applied to every project that does not set its own value in Settings > Projects."
                            .into(),
                    ),
                    None,
                    rows,
                )
                .map(|section| PageBlock::section("defaults", section)),
            );
        }

        settings_page(&self.store, SettingsTabId::Beads, &p, blocks, cx)
    }
}
