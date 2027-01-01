//! The Hotkeys page (packages/core-ui/settings-modal/tabs/hotkeys.tsx (deleted 2026-10-01)): the six sections of
//! `HOTKEY_SETTINGS_SECTIONS`, one recorder per action (duplicates marked), the Jump to Project
//! and Skip sleeping sessions toggles, and Reset Hotkeys. The same top search filters the rows
//! (`rail::hotkey_section_searches`). The page shows one category at a time, which the rail's rows
//! pick (`SettingsStore::hotkey_category`), and opens on Most used (hotkeys/most_used.rs); a search
//! shows its matches in all of them.
use super::super::super::native_modal_kit::*;
use super::super::catalog::settings_catalog;
use super::super::fields::{
    ButtonVariant, CONTROL_LANE_WIDTH, FieldStates, HotkeyRecorder, HotkeyRecorderHost,
    ROW_MIN_HEIGHT, RowCardTone, RowSpec, SettingsPage, TERMINAL_ROW_PREFIX, hotkey_recorder_field,
    normalize_hotkey_text, row_card, row_card_dismiss, row_card_folded, row_card_reopen,
    setting_row, settings_button, settings_section, settings_section_heading, toggle_field,
    with_row_card,
};
use super::super::model::SettingsTabId;
use super::super::page::{PageBlock, settings_page};
use super::super::palette::SettingsPalette;
use super::super::rail::{MOST_USED_HOTKEYS, MOST_USED_HOTKEYS_TITLE, hotkey_section_searches};
use super::super::search::{SectionSearch, should_show_section, should_show_setting};
use super::super::store::{SettingsStore, SettingsValues};
use super::swipe_keys::SwipeKeysPage;
use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AnyView, App, AppContext as _, AvailableSpace, Context, Entity, IntoElement,
    ParentElement as _, Render, Styled as _, Window, div, point, px, size,
};
use gpui_component::{h_flex, v_flex};
use serde_json::{Map, Value};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

mod most_used;

const HOTKEYS_MODULE: &str = super::super::catalog::module::HOTKEYS;
/// The fold key and title of Dictate's warning card when macOS takes its hotkey.
const INPUT_SOURCE_CARD: &str = "hotkeys-dictate-input-source";
const INPUT_SOURCE_TITLE: &str = "macOS takes this hotkey";

/// One `GHOSTEX_HOTKEY_DEFINITIONS` entry.
struct HotkeyDefinition {
    id: String,
    title: String,
    description: String,
    default_key: String,
    windows_linux_default_key: Option<String>,
    retired_default_keys: Vec<String>,
}

impl HotkeyDefinition {
    /// The default on this platform (`platformDefaultKey`).
    fn platform_default(&self) -> String {
        if cfg!(target_os = "macos") {
            self.default_key.clone()
        } else {
            self.windows_linux_default_key
                .clone()
                .unwrap_or_else(|| self.default_key.clone())
        }
    }
}

fn definitions() -> Vec<HotkeyDefinition> {
    settings_catalog()
        .module_value(HOTKEYS_MODULE, "GHOSTEX_HOTKEY_DEFINITIONS")
        .and_then(Value::as_array)
        .map(|definitions| {
            definitions
                .iter()
                .filter_map(|definition| {
                    let text = |key: &str| definition.get(key)?.as_str().map(str::to_string);
                    Some(HotkeyDefinition {
                        id: text("id")?,
                        title: text("title").unwrap_or_default(),
                        description: text("description").unwrap_or_default(),
                        default_key: text("defaultKey").unwrap_or_default(),
                        windows_linux_default_key: text("windowsLinuxDefaultKey"),
                        retired_default_keys: definition
                            .get("retiredDefaultKeys")
                            .and_then(Value::as_array)
                            .map(|keys| {
                                keys.iter()
                                    .filter_map(Value::as_str)
                                    .map(str::to_string)
                                    .collect()
                            })
                            .unwrap_or_default(),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// `readLegacyHotkey`: Toggle View Panel keeps a saved Companion Pane chord, and Jump to Project
/// 1-5 keep the old Focus Group 1-5 chords.
fn legacy_hotkey<'a>(source: &'a Map<String, Value>, action_id: &str) -> Option<&'a Value> {
    if action_id == "toggleViewPanel" {
        return source.get("toggleCompanionPane");
    }
    let slot = action_id.strip_prefix("jumpToProject")?;
    matches!(slot, "1" | "2" | "3" | "4" | "5")
        .then(|| source.get(&format!("focusGroup{slot}")))
        .flatten()
}

/// `normalizeghostexHotkeySettings`: every action's chord, the platform default where nothing
/// (or a retired default, or the macOS default on another platform) is saved,
/// and an explicit blank kept as unassigned.
fn normalize_hotkeys(candidate: &Value, definitions: &[HotkeyDefinition]) -> Vec<(String, String)> {
    let empty = Map::new();
    let source = candidate.as_object().unwrap_or(&empty);
    definitions
        .iter()
        .map(|definition| {
            let platform_default = definition.platform_default();
            let value = source
                .get(&definition.id)
                .or_else(|| legacy_hotkey(source, &definition.id));
            let chord = match value.and_then(Value::as_str) {
                Some(value) => {
                    let text = if value.trim().is_empty() {
                        String::new()
                    } else {
                        normalize_hotkey_text(value)
                    };
                    let retired = definition.retired_default_keys.contains(&text);
                    let mac_default_elsewhere = !cfg!(target_os = "macos")
                        && definition
                            .windows_linux_default_key
                            .as_deref()
                            .is_some_and(|key| !key.is_empty())
                        && text == definition.default_key;
                    if retired || mac_default_elsewhere {
                        platform_default
                    } else {
                        text
                    }
                }
                None => platform_default,
            };
            (definition.id.clone(), chord)
        })
        .collect()
}

/// Every Terminal focused binding (CDXC:Hotkeys 2026-10-27 DECISION in
/// packages/settings-catalog/src/hotkey_definitions.rs): what `candidate` (the saved
/// `terminalHotkeys`) holds, or else the normal chord the user customized (`customized`), or else
/// the platform's Terminal focused default (`ghostex_settings_catalog::terminal_hotkey`).
fn terminal_hotkeys(
    candidate: &Value,
    customized: &HashMap<String, String>,
    definitions: &[HotkeyDefinition],
) -> Vec<(String, String)> {
    let platform = ghostex_settings_catalog::Platform::current();
    definitions
        .iter()
        .filter_map(|definition| {
            let saved = candidate
                .get(&definition.id)
                .and_then(Value::as_str)
                .map(normalize_hotkey_text);
            ghostex_settings_catalog::terminal_hotkey(
                &definition.id,
                saved.as_deref(),
                customized.get(&definition.id).map(String::as_str),
                platform,
            )
            .map(|chord| (definition.id.clone(), chord))
        })
        .collect()
}

/// `getDuplicateHotkeyIds`.
fn duplicate_ids(hotkeys: &[(String, String)]) -> Vec<String> {
    let mut by_chord: HashMap<String, Vec<String>> = HashMap::new();
    for (id, chord) in hotkeys {
        let chord = normalize_hotkey_text(chord);
        // A view-scoped hotkey (Search in Files) may share an app-wide chord on purpose.
        if ghostex_settings_catalog::hotkeys::is_reply_hotkey(id) {
            // Both rows share one scope. An Inbox or app-wide Enter is unrelated.
            if let Some(key) = ghostex_settings_catalog::hotkeys::reply_keystroke(
                &chord,
                super::super::fields::reply_platform(),
            ) {
                by_chord
                    .entry(format!("reply:{key}"))
                    .or_default()
                    .push(id.clone());
            }
            continue;
        }
        if chord.is_empty()
            || ghostex_settings_catalog::VIEW_SCOPED_HOTKEY_IDS.contains(&id.as_str())
        {
            continue;
        }
        by_chord.entry(chord).or_default().push(id.clone());
    }
    by_chord
        .into_values()
        .filter(|ids| ids.len() > 1)
        .flatten()
        .collect()
}

pub(crate) fn hotkeys_tab_view(store: &Entity<SettingsStore>, cx: &mut App) -> AnyView {
    cx.new(|cx| HotkeysTab::new(store.clone(), cx)).into()
}

struct HotkeySectionMeta {
    terminal: bool,
    ids: Vec<String>,
}

#[derive(Default)]
struct VirtualSectionHeights {
    width: f32,
    heights: Vec<f32>,
}

enum HotkeyRowSpec {
    ExpandCollapsed,
    SkipSleeping,
    Hotkey {
        def_idx: usize,
        row_id: String,
        value: String,
        original: String,
        duplicate: bool,
        terminal_section: bool,
    },
}

/// The page's hotkeys as the settings, the search and the hidden rows make them.
///
/// CDXC:Settings 2026-12-28 WHY: every chord was read, spelled out and compared with every other one again for each picture of a scroll, more work than drawing the page. Nothing here changes until one of the first three does.
struct Shown {
    values: SettingsValues,
    query: String,
    hidden: Vec<&'static str>,
    searches: Vec<(String, String, SectionSearch)>,
    hotkeys: HashMap<String, String>,
    defaults: HashMap<String, String>,
    duplicates: HashSet<String>,
    terminal_hotkeys: HashMap<String, String>,
    terminal_defaults: HashMap<String, String>,
    terminal_duplicates: HashSet<String>,
}

pub(crate) struct HotkeysTab {
    store: Entity<SettingsStore>,
    shown: RefCell<Option<Rc<Shown>>>,
    fields: FieldStates,
    recorder: HotkeyRecorder,
    definitions: Vec<HotkeyDefinition>,
    def_by_id: HashMap<String, usize>,
    sections_meta: HashMap<String, HotkeySectionMeta>,
    cached_normal_defaults: Vec<(String, String)>,
    section_row_heights: HashMap<String, Rc<RefCell<VirtualSectionHeights>>>,
    refused_swipe_keys: Option<super::swipe_keys::Refused>,
    /// The preview binary's `hotkeys-recording` state arms a recorder on the first frame.
    preview_recording: bool,
}

impl HotkeysTab {
    fn new(store: Entity<SettingsStore>, cx: &mut Context<Self>) -> Self {
        cx.observe(&store, |_, _, cx| cx.notify()).detach();
        let preview_state = store.read(cx).request().preview_state.clone();
        let preview_recording = preview_state.as_deref() == Some("hotkeys-recording");
        // The page opens at the top of its category, never at a remembered position.
        store.update(cx, |store, _| {
            store.take_scroll_restore(SettingsTabId::Hotkeys);
        });
        // Whether macOS takes Dictate's Ctrl+Alt+Space for input sources (the note under its row).
        if cfg!(target_os = "macos") {
            super::super::store::post_store_message(
                &store,
                serde_json::json!({ "type": "requestDictateDevices" }),
                cx,
            );
        }
        let defs = definitions();
        let def_by_id: HashMap<String, usize> = defs
            .iter()
            .enumerate()
            .map(|(idx, def)| (def.id.clone(), idx))
            .collect();
        let sections_meta: HashMap<String, HotkeySectionMeta> = settings_catalog()
            .module_value(
                super::super::catalog::module::SETTINGS_TYPES,
                "HOTKEY_SETTINGS_SECTIONS",
            )
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|section| {
                let id = section.get("id")?.as_str()?.to_string();
                let terminal = section
                    .get("terminal")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let ids = section
                    .get("ids")?
                    .as_array()?
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect();
                Some((id, HotkeySectionMeta { terminal, ids }))
            })
            .collect();
        let default_table = settings_catalog()
            .module_value(HOTKEYS_MODULE, "DEFAULT_GHOSTEX_HOTKEYS")
            .cloned()
            .unwrap_or_default();
        let cached_normal_defaults = normalize_hotkeys(&default_table, &defs)
            .into_iter()
            .filter(|(id, _)| ghostex_settings_catalog::hotkey_has_normal_binding(id))
            .collect();
        Self {
            store,
            shown: RefCell::default(),
            fields: FieldStates::default(),
            recorder: HotkeyRecorder::default(),
            definitions: defs,
            def_by_id,
            sections_meta,
            cached_normal_defaults,
            section_row_heights: HashMap::new(),
            refused_swipe_keys: None,
            preview_recording,
        }
    }

    fn shown(
        &self,
        values: &SettingsValues,
        query: &str,
        hidden: &[&'static str],
        cx: &App,
    ) -> Rc<Shown> {
        if let Some(kept) = self.shown.borrow().as_ref()
            && kept.values.is(values)
            && kept.query == query
            && kept.hidden == hidden
        {
            return kept.clone();
        }
        let searches = hotkey_section_searches(query, &|id| {
            !hidden.contains(&id)
                && ghostex_settings_catalog::built_in_extensions::hotkey_shown_with(id, |key| {
                    Some(values.bool(key))
                })
        });
        let hotkeys = self.current_hotkeys(cx);
        // CDXC:Hotkeys 2026-10-27 WHY:
        // The Terminal focused rows are a second table: conflicts are found within each section only, because the same keys may be set in both (one applies in a terminal, the other everywhere else).
        let terminal_hotkeys = self.current_terminal_hotkeys(cx);
        let shown = Rc::new(Shown {
            values: values.clone(),
            query: query.to_string(),
            hidden: hidden.to_vec(),
            searches,
            duplicates: duplicate_ids(&hotkeys).into_iter().collect(),
            hotkeys: hotkeys.into_iter().collect(),
            defaults: self.normal_defaults().into_iter().collect(),
            terminal_duplicates: duplicate_ids(&terminal_hotkeys).into_iter().collect(),
            terminal_hotkeys: terminal_hotkeys.into_iter().collect(),
            terminal_defaults: self.terminal_fallbacks(cx).into_iter().collect(),
        });
        *self.shown.borrow_mut() = Some(shown.clone());
        shown
    }

    /// The normal bindings: every hotkey but the terminal-only ones.
    fn current_hotkeys(&self, cx: &App) -> Vec<(String, String)> {
        normalize_hotkeys(&self.store.read(cx).value("hotkeys"), &self.definitions)
            .into_iter()
            .filter(|(id, _)| ghostex_settings_catalog::hotkey_has_normal_binding(id))
            .collect()
    }

    /// The normal defaults on this platform (`normalizeghostexHotkeySettings(DEFAULT_GHOSTEX_HOTKEYS)`):
    /// the macOS defaults, moved to the Windows/Linux chord where an action has one.
    fn normal_defaults(&self) -> Vec<(String, String)> {
        self.cached_normal_defaults.clone()
    }

    /// The normal chords the user changed from their default (`""` for a cleared one). `hotkeys`
    /// stores the whole table, so only a chord that differs from its default counts.
    fn customized_normal_hotkeys(&self, cx: &App) -> HashMap<String, String> {
        let defaults: HashMap<String, String> = self.normal_defaults().into_iter().collect();
        self.current_hotkeys(cx)
            .into_iter()
            .filter(|(id, chord)| defaults.get(id) != Some(chord))
            .collect()
    }

    fn saved_terminal_hotkeys(&self, cx: &App) -> Value {
        self.store
            .read(cx)
            .value(ghostex_settings_catalog::TERMINAL_HOTKEYS_SETTING_KEY)
    }

    /// The Terminal focused bindings, resolved the way the app binds them.
    fn current_terminal_hotkeys(&self, cx: &App) -> Vec<(String, String)> {
        terminal_hotkeys(
            &self.saved_terminal_hotkeys(cx),
            &self.customized_normal_hotkeys(cx),
            &self.definitions,
        )
    }

    /// What each Terminal focused row shows as its default: the customized normal chord it
    /// follows, or the Terminal focused default.
    fn terminal_fallbacks(&self, cx: &App) -> Vec<(String, String)> {
        terminal_hotkeys(
            &Value::Null,
            &self.customized_normal_hotkeys(cx),
            &self.definitions,
        )
    }

    fn save_terminal_hotkeys(&mut self, map: Map<String, Value>, cx: &mut Context<Self>) {
        let store = self.store.clone();
        store.update(cx, |store, cx| {
            store.update_setting(
                ghostex_settings_catalog::TERMINAL_HOTKEYS_SETTING_KEY,
                Value::Object(map),
                cx,
            )
        });
    }

    fn save_hotkeys(&mut self, hotkeys: Vec<(String, String)>, cx: &mut Context<Self>) {
        let mut map = Map::new();
        for (id, chord) in hotkeys {
            map.insert(id, Value::String(chord));
        }
        let store = self.store.clone();
        store.update(cx, |store, cx| {
            store.update_setting("hotkeys", Value::Object(map), cx)
        });
    }
}

impl super::HoldsUnsavedInput for HotkeysTab {
    /// A hotkey is being recorded.
    fn holds_unsaved_input(&self, _cx: &gpui::App) -> bool {
        self.recorder.recording().is_some()
    }
}

impl SettingsPage for HotkeysTab {
    fn settings_store(&self) -> &Entity<SettingsStore> {
        &self.store
    }

    fn field_states(&mut self) -> &mut FieldStates {
        &mut self.fields
    }
}

impl SwipeKeysPage for HotkeysTab {
    fn refused_swipe_keys(&mut self) -> &mut Option<super::swipe_keys::Refused> {
        &mut self.refused_swipe_keys
    }
}

impl HotkeyRecorderHost for HotkeysTab {
    fn hotkey_recorder(&mut self) -> &mut HotkeyRecorder {
        &mut self.recorder
    }

    /// `updateHotkey(id, value)`: the whole normalized table with this action's chord replaced.
    fn hotkey_recorded(&mut self, id: &str, hotkey: String, cx: &mut Context<Self>) {
        if let Some(id) = id.strip_prefix(TERMINAL_ROW_PREFIX) {
            // Only this row's own value is stored, so every other Terminal focused row keeps
            // following its normal key; a value equal to what the row would follow anyway is
            // dropped instead of pinned.
            let mut saved = self
                .saved_terminal_hotkeys(cx)
                .as_object()
                .cloned()
                .unwrap_or_default();
            let recorded = normalize_hotkey_text(&hotkey);
            let fallback = self
                .terminal_fallbacks(cx)
                .into_iter()
                .find(|(fallback_id, _)| fallback_id == id)
                .map(|(_, chord)| chord);
            if fallback.as_deref() == Some(recorded.as_str()) {
                saved.remove(id);
            } else {
                saved.insert(id.to_string(), Value::String(recorded));
            }
            self.save_terminal_hotkeys(saved, cx);
            return;
        }
        let mut hotkeys: Map<String, Value> = self
            .current_hotkeys(cx)
            .into_iter()
            .map(|(id, chord)| (id, Value::String(chord)))
            .collect();
        hotkeys.insert(
            id.to_string(),
            Value::String(normalize_hotkey_text(&hotkey)),
        );
        let normalized = normalize_hotkeys(&Value::Object(hotkeys), &self.definitions);
        self.save_hotkeys(normalized, cx);
    }
}

impl HotkeysTab {
    /// A toggle row of the Projects or Navigation section.
    fn toggle(
        &mut self,
        key: &'static str,
        label: &str,
        description: &str,
        dependent: bool,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let (p, values) = {
            let store = self.store.read(cx);
            (store.palette(), store.values())
        };
        let mut spec = RowSpec::new(label.to_string())
            .description(description.to_string())
            .keyed(&values, key);
        if dependent {
            spec = spec.dependent();
        }
        toggle_field(self, &p, key, spec, values.bool(key), cx)
    }
}

impl HotkeysTab {
    /// CDXC:Hotkeys 2026-09-19 DECISION:
    /// User: the Skip sleeping sessions option lives on the Hotkeys page right below the Previous/Next Session hotkeys it changes.
    /// `dependent`: drawn right below the Next Session hotkey (a search), not in the fold.
    fn skip_sleeping_row(&mut self, dependent: bool, cx: &mut Context<Self>) -> AnyElement {
        self.toggle(
            "sidebarSessionCycleSkipsSleeping",
            "Skip sleeping sessions",
            "Next Session and Previous Session jump over sleeping sessions in the sidebar.",
            dependent,
            cx,
        )
    }
    fn render_row_spec(
        &mut self,
        p: &SettingsPalette,
        spec: &HotkeyRowSpec,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match spec {
            HotkeyRowSpec::ExpandCollapsed => self.toggle(
                "expandCollapsedProjectsOnJump",
                "Expand Collapsed Projects on Jump",
                "Reveal a collapsed project row before focusing it from Jump to Project hotkeys.",
                false,
                cx,
            ),
            HotkeyRowSpec::SkipSleeping => self.skip_sleeping_row(true, cx),
            HotkeyRowSpec::Hotkey {
                def_idx,
                row_id,
                value,
                original,
                duplicate,
                terminal_section,
            } => {
                let definition = &self.definitions[*def_idx];
                let id = definition.id.clone();
                let title = definition.title.clone();
                let description = if *duplicate && id == "replySend" {
                    "Choose a different shortcut. This one adds your reply to the prompt."
                        .to_owned()
                } else {
                    definition.description.clone()
                };
                let recorder =
                    hotkey_recorder_field(self, p, row_id.clone(), value, original, *duplicate, cx);
                let control = div()
                    .w(px(CONTROL_LANE_WIDTH))
                    .max_w_full()
                    .child(recorder)
                    .into_any_element();
                // CDXC:VoiceMode 2026-11-05 DECISION: User (Q1271): when macOS already uses
                // Ctrl+Option+Space to switch input sources, Hotkeys says so under Dictate and
                // offers Option+Ctrl+D. Since 2026-12-09 that is a warning card inside Dictate's
                // row (fields/row_card.rs), folded into the row's yellow i once dismissed.
                let input_source_conflict = id == "toggleDictation"
                    && !*terminal_section
                    && value.trim().eq_ignore_ascii_case("ctrl+alt+space")
                    && super::voice_dictate::input_source_conflict(&self.store, cx);
                let folded =
                    input_source_conflict && row_card_folded(&self.store, INPUT_SOURCE_CARD, cx);
                let mut row_spec = RowSpec::new(title).description(description);
                if folded {
                    row_spec = row_spec.issue_opens(
                        INPUT_SOURCE_TITLE,
                        row_card_reopen(&self.store, INPUT_SOURCE_CARD),
                    );
                }
                let row = setting_row(
                    p,
                    format!("hotkey-row-{row_id}"),
                    row_spec,
                    None,
                    control,
                    cx,
                );
                let card = (input_source_conflict && !folded).then(|| {
                    let fallback = super::super::fields::format_hotkey_label("ctrl+alt+d");
                    row_card(
                        "hotkeys-dictate-input-source",
                        RowCardTone::Warning,
                        INPUT_SOURCE_TITLE,
                    )
                    .body(ghostex_i18n::tr_args("macOS uses {hotkey} to switch input sources, so Dictate never gets it. Use {fallback} instead, or turn off the input source shortcut in System Settings > Keyboard > Keyboard Shortcuts > Input Sources.", &[("hotkey", &super::super::fields::format_hotkey_label("ctrl+alt+space")), ("fallback", &fallback)]))
                    .action(NoticeAction::primary(
                        ghostex_i18n::tr_args("Use {fallback}", &[("fallback", &fallback)]),
                        bind_press(cx, |page: &mut Self, _window, cx| {
                            page.hotkey_recorded("toggleDictation", "ctrl+alt+d".to_string(), cx);
                        }),
                    ))
                    .action(row_card_dismiss(&self.store, INPUT_SOURCE_CARD, cx))
                    .render(p)
                });
                with_row_card(row, card)
            }
        }
    }

    fn render_virtual_hotkey_section(
        &mut self,
        p: &SettingsPalette,
        section_id: &str,
        title: String,
        items: Vec<HotkeyRowSpec>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let hairline = hsla(p.hairline);
        let cache = self
            .section_row_heights
            .entry(section_id.to_string())
            .or_default()
            .clone();
        let estimated_total: f32 = {
            let c = cache.borrow();
            if c.heights.len() == items.len() {
                c.heights.iter().sum()
            } else {
                // Rows of one line, with a hairline between them.
                items.len() as f32 * (ROW_MIN_HEIGHT + 1.0) - 1.0
            }
        };
        let items = Rc::new(items);
        let p_copy = *p;
        let view = cx.entity();
        let virtual_body = gpui::canvas(
            move |bounds, window, cx| {
                let width = f32::from(bounds.size.width);
                if width <= 0.0 || items.is_empty() {
                    return Vec::new();
                }
                let needs_measure = {
                    let c = cache.borrow();
                    c.heights.len() != items.len() || (c.width - width).abs() > 0.5
                };
                if needs_measure {
                    let mut measured = Vec::with_capacity(items.len());
                    for (index, spec) in items.iter().enumerate() {
                        let mut el = view.update(cx, |this, cx| {
                            div()
                                .w_full()
                                .when(index > 0, |this| this.border_t_1().border_color(hairline))
                                .child(this.render_row_spec(&p_copy, spec, cx))
                                .into_any_element()
                        });
                        let sz = el.layout_as_root(
                            size(
                                AvailableSpace::Definite(bounds.size.width),
                                AvailableSpace::MinContent,
                            ),
                            window,
                            cx,
                        );
                        measured.push(f32::from(sz.height).max(ROW_MIN_HEIGHT));
                    }
                    let measured_total: f32 = measured.iter().sum();
                    {
                        let mut c = cache.borrow_mut();
                        c.width = width;
                        c.heights = measured;
                    }
                    if (measured_total - estimated_total).abs() > 0.5 {
                        window.refresh();
                    }
                }
                let (tops, heights) = {
                    let c = cache.borrow();
                    let mut tops = Vec::with_capacity(c.heights.len());
                    let mut y = 0.0f32;
                    for h in &c.heights {
                        tops.push(y);
                        y += *h;
                    }
                    (tops, c.heights.clone())
                };
                let mask = window.content_mask().bounds.intersect(&bounds);
                if mask.size.width <= px(0.0) || mask.size.height <= px(0.0) {
                    return Vec::new();
                }
                let mask_top = f32::from(mask.top() - bounds.top());
                let mask_bottom = f32::from(mask.bottom() - bounds.top());
                let first = tops
                    .partition_point(|top| *top <= mask_top)
                    .saturating_sub(1);
                let end = tops.partition_point(|top| *top < mask_bottom);
                let mut built = Vec::with_capacity(end.saturating_sub(first));
                let mut height_changed = false;
                for index in first..end {
                    let mut el = view.update(cx, |this, cx| {
                        div()
                            .w_full()
                            .when(index > 0, |this| this.border_t_1().border_color(hairline))
                            .child(this.render_row_spec(&p_copy, &items[index], cx))
                            .into_any_element()
                    });
                    let sz = el.layout_as_root(
                        size(
                            AvailableSpace::Definite(bounds.size.width),
                            AvailableSpace::MinContent,
                        ),
                        window,
                        cx,
                    );
                    let h = f32::from(sz.height).max(ROW_MIN_HEIGHT);
                    if (h - heights[index]).abs() > 0.5 {
                        cache.borrow_mut().heights[index] = h;
                        height_changed = true;
                    }
                    el.prepaint_at(bounds.origin + point(px(0.0), px(tops[index])), window, cx);
                    built.push(el);
                }
                if height_changed {
                    window.refresh();
                }
                built
            },
            |_, rows, window, cx| {
                for mut row in rows {
                    row.paint(window, cx);
                }
            },
        )
        .w_full()
        .h(px(estimated_total))
        .flex_shrink_0();
        let heading = (!title.is_empty()).then(|| settings_section_heading(p, title, None, None));
        v_flex()
            .w_full()
            .gap(px(12.0))
            .children(heading)
            .child(
                v_flex()
                    .w_full()
                    .rounded(px(MODAL_RADIUS_SECTION))
                    .border_1()
                    .border_color(hairline)
                    .bg(hsla(p.raised))
                    .overflow_hidden()
                    .child(virtual_body),
            )
            .into_any_element()
    }
}

impl Render for HotkeysTab {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if std::mem::take(&mut self.preview_recording) {
            super::super::fields::start_recording(self, "focusChatComposer".into(), window, cx);
        }
        let (p, values, query) = {
            let store = self.store.read(cx);
            (
                store.palette(),
                store.values(),
                store.search_query().to_string(),
            )
        };
        // CDXC:Settings 2026-11-27: Expand Collapsed Projects on Jump and Skip sleeping sessions are
        // this page's Power User Flags: in the fold at the bottom while browsing, in place while a
        // search matches them, and nowhere while they are hidden (store.rs `hidden_keys`).
        let hidden_flags = self.store.read(cx).general_search().hidden_keys.clone();
        let searching = !query.trim().is_empty();
        let shown = self.shown(&values, &query, &hidden_flags, cx);
        let searches = &shown.searches;
        let mut blocks: Vec<PageBlock> = Vec::new();
        let mut any_visible = false;
        let category = self.store.read(cx).hotkey_category().to_string();
        let most_used = !searching && category == MOST_USED_HOTKEYS;
        let mut short: Vec<HotkeyRowSpec> = Vec::new();
        for (section_id, title, result) in searches {
            if !should_show_section(result, None) {
                continue;
            }
            any_visible = true;
            if !searching && !most_used && *section_id != category {
                continue;
            }
            if section_id == ghostex_settings_catalog::swipe_keys::SECTION_ID {
                if most_used && !self.swipe_keys_changed(cx) {
                    continue;
                }
                let group = ghostex_settings_catalog::swipe_keys::group(
                    ghostex_settings_catalog::Platform::current(),
                );
                let rows = self.swipe_rows(&group, &p, result, &hidden_flags, window, cx);
                blocks.extend(
                    settings_section(&p, title.clone(), None, None, rows)
                        .map(|section| PageBlock::section(section_id.clone(), section)),
                );
                continue;
            }
            let Some(meta) = self.sections_meta.get(section_id) else {
                continue;
            };
            let terminal_section = meta.terminal;
            let (section_hotkeys, section_defaults, section_duplicates) = if terminal_section {
                (
                    &shown.terminal_hotkeys,
                    &shown.terminal_defaults,
                    &shown.terminal_duplicates,
                )
            } else {
                (&shown.hotkeys, &shown.defaults, &shown.duplicates)
            };
            let mut specs: Vec<HotkeyRowSpec> = Vec::new();
            if searching
                && section_id == "projects"
                && !hidden_flags.contains(&"expandCollapsedProjectsOnJump")
                && should_show_setting(result, "expandCollapsedProjectsOnJump", None)
            {
                specs.push(HotkeyRowSpec::ExpandCollapsed);
            }
            for id in &meta.ids {
                let Some(&def_idx) = self.def_by_id.get(id) else {
                    continue;
                };
                let definition = &self.definitions[def_idx];
                if should_show_setting(result, &definition.id, None) {
                    let value = section_hotkeys
                        .get(id)
                        .cloned()
                        .unwrap_or_else(|| definition.default_key.clone());
                    let original = section_defaults.get(id).cloned().unwrap_or_default();
                    let row_id = if terminal_section {
                        format!("{TERMINAL_ROW_PREFIX}{id}")
                    } else {
                        id.clone()
                    };
                    specs.push(HotkeyRowSpec::Hotkey {
                        def_idx,
                        row_id,
                        value,
                        original,
                        duplicate: section_duplicates.contains(id),
                        terminal_section,
                    });
                }
                // Found on its own words too, not only with Next Session.
                if id == "focusNextSession"
                    && searching
                    && !terminal_section
                    && !hidden_flags.contains(&"sidebarSessionCycleSkipsSleeping")
                    && searches
                        .iter()
                        .find(|(id, _, _)| id == "navigation")
                        .is_some_and(|(_, _, navigation)| {
                            should_show_setting(
                                navigation,
                                "sidebarSessionCycleSkipsSleeping",
                                None,
                            )
                        })
                {
                    specs.push(HotkeyRowSpec::SkipSleeping);
                }
            }
            if most_used {
                specs.retain(|spec| self.in_most_used(spec));
                // The Terminal focused keys are a table of their own, so a changed one keeps its
                // section's name.
                if !terminal_section {
                    short.append(&mut specs);
                }
            }
            if specs.is_empty() {
                continue;
            }
            if specs.len() > 10 {
                let section =
                    self.render_virtual_hotkey_section(&p, section_id, title.clone(), specs, cx);
                blocks.push(PageBlock::section(section_id.clone(), section));
            } else {
                let rows: Vec<AnyElement> = specs
                    .iter()
                    .map(|spec| self.render_row_spec(&p, spec, cx))
                    .collect();
                blocks.extend(
                    settings_section(&p, title.clone(), None, None, rows)
                        .map(|section| PageBlock::section(section_id.clone(), section)),
                );
            }
        }
        if most_used {
            self.sort_most_used(&mut short);
            let rows: Vec<AnyElement> = short
                .iter()
                .map(|spec| self.render_row_spec(&p, spec, cx))
                .collect();
            blocks.splice(
                0..0,
                settings_section(&p, MOST_USED_HOTKEYS_TITLE, None, None, rows)
                    .map(|section| PageBlock::section(MOST_USED_HOTKEYS, section)),
            );
        }
        if most_used {
            let rows = vec![
                self.toggle(
                    "expandCollapsedProjectsOnJump",
                    "Expand Collapsed Projects on Jump",
                    "Reveal a collapsed project row before focusing it from Jump to Project hotkeys.",
                    false,
                    cx,
                ),
                self.skip_sleeping_row(false, cx),
            ];
            let flag_blocks: Vec<PageBlock> =
                settings_section(&p, "Jumping between sessions", None, None, rows)
                    .map(|section| PageBlock::section("hotkeysPowerUserFlags", section))
                    .into_iter()
                    .collect();
            super::super::fields::push_power_user_flags(
                &self.store,
                &p,
                SettingsTabId::Hotkeys,
                &mut blocks,
                flag_blocks,
                cx,
            );
        }
        if !any_visible {
            blocks.push(PageBlock::plain(
                div()
                    .w_full()
                    .px(px(16.0))
                    .py(px(24.0))
                    .flex()
                    .justify_center()
                    .text_size(px(14.0))
                    .line_height(px(20.0))
                    .text_color(hsla(p.muted))
                    .child(ghostex_i18n::tr("No hotkeys match your search.")),
            ));
        }
        // It resets every category, so it is on the page's first one only.
        if most_used {
            let defaults_for_reset = self.normal_defaults();

            blocks.push(PageBlock::plain(h_flex().w_full().justify_end().child(
                settings_button(
                    &p,
                    "hotkeys-reset",
                    "Reset Hotkeys",
                    None,
                    ButtonVariant::Outline,
                    false,
                    None,
                    move |page: &mut Self, _window, cx| {
                        page.recorder.stop();
                        page.save_hotkeys(defaults_for_reset.clone(), cx);
                        // Every Terminal focused row goes back to following its (now default) key.
                        page.save_terminal_hotkeys(Map::new(), cx);
                        page.reset_swipe_keys(ghostex_settings_catalog::swipe_keys::SPACES_KEY, cx);
                    },
                    cx,
                ),
            )));
        }
        settings_page(&self.store, SettingsTabId::Hotkeys, &p, blocks, cx)
    }
}
